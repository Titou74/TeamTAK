//! The reconciliation service: reads the desired state from PostgreSQL, runs a pass of
//! `teamtak_core::reconcile`, and records what it found.
//!
//! It runs after every change made through the API (so the change is live when the request
//! returns), on a timer, at startup, on an administrator's request, and at the instant an
//! event starts or ends.
//!
//! The groups of an account depend on the time: its team's group, plus, for every running
//! event its team takes part in, the channel of the group it plays in, or every channel of
//! the event in its read-only form when it observes (`teamtak_core::events::access_groups`).
//! Each pass computes them for the time it runs at, so an event needs no other mechanism
//! than a pass at the right moment, and a pass run late (the platform was stopped) still
//! gives the right result.
//!
//! Video streams follow the same clock: a pass gives TAK Server the feeds of the streams
//! valid at its time, each for the groups it must be listed to then (the group its team
//! plays in, for a stream of an event), and disconnects from the video server whoever still
//! uses a stream that is not. So do maps: a pass gives TAK Server the device profiles of
//! the groups that exist at its time, one per channel of each running event.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::{Context, Result};
use sqlx::PgPool;
use teamtak_core::directory::Directory;
use teamtak_core::events::{
    access_groups, clock_now, groups_due, memberships_due, next_boundary, GroupChannel, Placement, ScheduledEvent, TakAccess,
};
use teamtak_core::names::AccessKind;
use teamtak_core::reconcile::{run_pass_with, Change, DesiredAccount, DesiredState, PassOptions, PassReport};
use teamtak_core::secret::SecretBox;
use teamtak_core::tak::{IssuedCertificate, TakServer};
use time::OffsetDateTime;
use tokio::sync::{Mutex, MutexGuard, Notify};
use uuid::Uuid;

use crate::maps;
use crate::video::{self, VideoServer};

/// Context of the password column, authenticated with the ciphertext.
pub const PASSWORD_CONTEXT: &str = "tak_accesses.password";

/// Accounts unknown to the database that an automatic pass may delete; beyond that it stops
/// and asks for a manual run (see `PassOptions::max_unknown_accounts`).
const AUTOMATIC_DELETION_LIMIT: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// Right after a change made through the API, or by the platform itself (a map source
    /// that stops or starts working).
    Change,
    /// The timer.
    Periodic,
    /// An administrator asked for it.
    Manual,
    /// The server just started.
    Startup,
    /// An event starts or ends at this instant.
    Schedule,
}

impl Trigger {
    /// Every origin a pass can have; the UI has a text for each (`reconcile.triggers.<name>`).
    #[cfg_attr(not(test), allow(dead_code))]
    pub const ALL: &'static [Trigger] =
        &[Trigger::Change, Trigger::Periodic, Trigger::Manual, Trigger::Startup, Trigger::Schedule];

    pub fn as_str(self) -> &'static str {
        match self {
            Trigger::Change => "change",
            Trigger::Periodic => "periodic",
            Trigger::Manual => "manual",
            Trigger::Startup => "startup",
            Trigger::Schedule => "schedule",
        }
    }
}

pub struct Reconciler {
    db: PgPool,
    directory: Arc<dyn Directory>,
    tak: Arc<dyn TakServer>,
    secrets: SecretBox,
    protected_usernames: BTreeSet<String>,
    /// One pass at a time; also held by the API while it enrolls a certificate, so a pass
    /// never sees TAK Server and the database half-way through that.
    lock: Mutex<()>,
    /// Set when a pass that followed a change could not finish: what the next pass completes
    /// is then the end of that change, not drift.
    unfinished: AtomicBool,
    /// The time the latest pass computed the desired state for: every event boundary up to
    /// it has been given to a pass.
    last_clock: std::sync::Mutex<Option<OffsetDateTime>>,
    /// Wakes the scheduler when the dates of the events may have changed.
    schedule_changed: Notify,
    /// The video server; `None` when it is turned off, and TAK Server then lists none of
    /// the platform's video feeds.
    video: Option<Arc<VideoServer>>,
    /// Accounts of the platform's own, next to those of the accesses (CloudTAK's administrator).
    service_accounts: Vec<DesiredAccount>,
}

impl Reconciler {
    pub fn new(
        db: PgPool,
        directory: Arc<dyn Directory>,
        tak: Arc<dyn TakServer>,
        secrets: SecretBox,
        protected_usernames: BTreeSet<String>,
        video: Option<Arc<VideoServer>>,
        service_accounts: Vec<DesiredAccount>,
    ) -> Self {
        Self {
            db,
            directory,
            tak,
            secrets,
            protected_usernames,
            lock: Mutex::new(()),
            unfinished: AtomicBool::new(false),
            last_clock: std::sync::Mutex::new(None),
            schedule_changed: Notify::new(),
            video,
            service_accounts,
        }
    }

    /// Tells the scheduler that an event was created, moved or closed.
    pub fn schedule_changed(&self) {
        self.schedule_changed.notify_one();
    }

    /// Events that are not cancelled and end after `after`, with their groups, the teams
    /// that take part (the host and every team that accepted) and the placements.
    async fn events_ending_after(&self, after: OffsetDateTime) -> Result<Vec<ScheduledEvent>> {
        // One snapshot for the four readings: a group and the placements in it, or a team
        // and its placement, are never seen one without the other.
        let mut tx = self.db.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY").execute(&mut *tx).await?;
        let rows: Vec<(Uuid, OffsetDateTime, OffsetDateTime, Option<String>)> = sqlx::query_as(
            "SELECT id, starts_at, ends_at, observer_channel FROM events
              WHERE cancelled_at IS NULL AND ends_at > $1 ORDER BY starts_at, id",
        )
        .bind(after)
        .fetch_all(&mut *tx)
        .await?;
        let ids: Vec<Uuid> = rows.iter().map(|(id, ..)| *id).collect();
        let teams: Vec<(Uuid, Uuid)> = sqlx::query_as(
            "SELECT id, host_team_id FROM events WHERE id = ANY($1) AND host_team_id IS NOT NULL
             UNION
             SELECT event_id, team_id FROM event_teams WHERE event_id = ANY($1) AND status = 'accepted'",
        )
        .bind(&ids)
        .fetch_all(&mut *tx)
        .await?;
        let groups: Vec<(Uuid, Uuid, String)> = sqlx::query_as(
            "SELECT event_id, id, channel FROM event_groups WHERE event_id = ANY($1) ORDER BY position, created_at, id",
        )
        .bind(&ids)
        .fetch_all(&mut *tx)
        .await?;
        let placements: Vec<PlacementRow> =
            sqlx::query_as("SELECT event_id, team_id, access_id, role, group_id FROM event_placements WHERE event_id = ANY($1)")
                .bind(&ids)
                .fetch_all(&mut *tx)
                .await?;
        tx.commit().await?;

        let mut events: Vec<ScheduledEvent> = rows
            .iter()
            .map(|(id, starts_at, ends_at, observer_channel)| ScheduledEvent {
                id: *id,
                starts_at: *starts_at,
                ends_at: *ends_at,
                cancelled_at: None,
                groups: Vec::new(),
                observer_channel: observer_channel.clone(),
                teams: BTreeSet::new(),
                team_placements: BTreeMap::new(),
                access_placements: BTreeMap::new(),
            })
            .collect();
        let index: BTreeMap<Uuid, usize> = ids.iter().enumerate().map(|(i, id)| (*id, i)).collect();
        for (event_id, team_id) in teams {
            events[index[&event_id]].teams.insert(team_id);
        }
        for (event_id, id, channel) in groups {
            events[index[&event_id]].groups.push(GroupChannel { id, channel });
        }
        for row in placements {
            let event = &mut events[index[&row.event_id]];
            // A row the table's own checks forbid would be skipped: the team or the access
            // then stands where it would without it.
            let Some(placement) = Placement::from_row(&row.role, row.group_id) else { continue };
            match (row.team_id, row.access_id) {
                (Some(team), None) => event.team_placements.insert(team, placement),
                (None, Some(access)) => event.access_placements.insert(access, placement),
                _ => continue,
            };
        }
        Ok(events)
    }

    /// The next instant after `after` at which an event starts or ends.
    async fn next_boundary(&self, after: OffsetDateTime) -> Result<Option<OffsetDateTime>> {
        Ok(next_boundary(&self.events_ending_after(after).await?, after))
    }

    /// Holds reconciliation off while the caller changes TAK Server and the database together.
    pub async fn exclusive(&self) -> MutexGuard<'_, ()> {
        self.lock.lock().await
    }

    /// Every TAK access, with what decides its groups.
    async fn accesses(&self) -> Result<Vec<AccessRow>> {
        let rows: Vec<(Uuid, String, String, String, Uuid, String, String)> = sqlx::query_as(
            "SELECT a.id, a.username, a.password_enc, a.kind, t.id, t.slug, t.status
               FROM tak_accesses a JOIN teams t ON t.id = a.team_id
              ORDER BY a.username",
        )
        .fetch_all(&self.db)
        .await?;
        rows.into_iter()
            .map(|(id, username, password_enc, kind, team_id, team_slug, status)| {
                // An unreadable row aborts the pass: guessing here could show an observer.
                let kind = AccessKind::parse(&kind).with_context(|| format!("kind of access {username}: {kind}"))?;
                // Only an active team exists in TAK Server; its accounts keep no group otherwise.
                Ok(AccessRow { id, username, password_enc, kind, team_id, team_slug, team_is_active: status == "active" })
            })
            .collect()
    }

    /// What the database wants in the directory and in TAK Server at `now`, given the
    /// accesses and the events that may be running then.
    async fn desired(&self, accesses: &[AccessRow], now: OffsetDateTime, events: &[ScheduledEvent]) -> Result<DesiredState> {
        let mut accounts = Vec::with_capacity(accesses.len() + self.service_accounts.len());
        accounts.extend(self.service_accounts.iter().cloned());
        for access in accesses {
            let username = access.username.clone();
            // An unreadable password aborts the pass: guessing here could delete accounts.
            let password = self
                .secrets
                .open_string(PASSWORD_CONTEXT, &access.password_enc)
                .with_context(|| format!("password of {username} (was APP_SECRET changed?)"))?;
            let password_tag = self.secrets.password_tag(&username, &password);
            // The group of its team, and what each running event gives it: the channel of
            // its group as a player, every channel of the event read-only as an observer.
            let groups = access_groups(&access.rules(), events, now);
            accounts.push(DesiredAccount { username, password, password_tag, groups });
        }
        let revoke: Vec<(String,)> = sqlx::query_as(
            "SELECT fingerprint FROM tak_certificates WHERE revoke_requested_at IS NOT NULL AND inactive_at IS NULL",
        )
        .fetch_all(&self.db)
        .await?;
        // With the video server turned off, TAK Server must list none of its streams.
        let video_feeds = match &self.video {
            Some(server) => {
                // The groups of an event's stream come from the same reading of the events
                // as the groups of the accounts: its team's group, as placed there.
                let by_id: BTreeMap<Uuid, ScheduledEvent> = events.iter().map(|e| (e.id, e.clone())).collect();
                let streams = video::valid_streams(&self.db, now).await?;
                video::desired_feeds(&streams, &by_id, &server.endpoints, self.secrets.mac_key())
            }
            None => Vec::new(),
        };
        let device_profiles = maps::desired_profiles(&self.db, now).await?;
        Ok(DesiredState {
            accounts,
            revoke_fingerprints: revoke.into_iter().map(|(f,)| f).collect(),
            protected_usernames: self.protected_usernames.clone(),
            video_feeds: Some(video_feeds),
            device_profiles: Some(device_profiles),
        })
    }

    /// Runs a pass and records its outcome.
    pub async fn run(&self, trigger: Trigger) -> Result<PassReport> {
        let _guard = self.lock.lock().await;
        self.run_locked(trigger).await
    }

    /// Same as [`run`], for a caller that already holds [`exclusive`].
    pub async fn run_locked(&self, trigger: Trigger) -> Result<PassReport> {
        let outcome = self.pass(trigger).await;
        // The dates of the events may have changed, or this pass applied a boundary the
        // scheduler was waiting for: let it look again.
        self.schedule_changed.notify_one();
        outcome
    }

    /// The time the latest pass without error computed the desired state for.
    async fn last_desired_at(&self) -> Result<Option<OffsetDateTime>> {
        let (at,): (Option<OffsetDateTime>,) =
            sqlx::query_as("SELECT desired_at FROM reconcile_status WHERE id = 1").fetch_one(&self.db).await?;
        Ok(at)
    }

    async fn pass(&self, trigger: Trigger) -> Result<PassReport> {
        // One clock reading for the whole pass: the groups are those of that instant.
        let now = clock_now();
        *self.last_clock.lock().unwrap() = Some(now);
        let read = async {
            let since = self.last_desired_at().await?;
            // The accesses first: one created after this reading waits for the next pass,
            // so no access is ever given groups without the placement made for it since.
            let accesses = self.accesses().await?;
            let events = self.events_ending_after(since.map_or(now, |s| s.min(now))).await?;
            let desired = self.desired(&accesses, now, &events).await?;
            // What the events that started or ended since the last complete pass call for:
            // this pass is the one that applies it, whatever triggered it.
            let due = since.map(|s| Due::between(&accesses, &events, s, now)).unwrap_or_default();
            anyhow::Ok((desired, due))
        };
        let (desired, due) = match read.await {
            Ok(d) => d,
            Err(e) => {
                let message = format!("reading the desired state: {e:#}");
                self.record_failure(&message).await;
                return Err(e);
            }
        };
        let finishing_a_change = self.unfinished.load(Ordering::SeqCst);
        let automatic = matches!(trigger, Trigger::Periodic | Trigger::Startup | Trigger::Schedule) && !finishing_a_change;
        let options = PassOptions { max_unknown_accounts: automatic.then_some(AUTOMATIC_DELETION_LIMIT) };
        let mut report = run_pass_with(&desired, self.directory.as_ref(), self.tak.as_ref(), options).await;
        // TAK Server does not give the groups of a feed back: what this pass registered is
        // remembered at once, whatever becomes of the rest of the pass.
        video::remember_registered(&self.db, &report.registered_feeds).await;
        if let Some(server) = &self.video {
            // The video server is not a backend of the reconciliation: it being down is a
            // service down (monitoring), not a synchronisation failing.
            match video::valid_streams(&self.db, now).await {
                Ok(valid) => report.changes.extend(video::stop_invalid(server, &valid, self.secrets.mac_key()).await),
                Err(e) => tracing::warn!(error = %e, "video: valid streams not read"),
            }
        }

        // A change found by a pass nobody asked for is drift, unless it is the schedule of
        // an event at work: a membership of a group that was due to appear or disappear.
        let expected = matches!(trigger, Trigger::Change) || finishing_a_change;
        if expected {
            self.unfinished.store(!report.errors.is_empty(), Ordering::SeqCst);
        }
        // Nor is the account of a service just added to the stack, which the first pass creates.
        let is_service = |change: &Change| {
            matches!(change, Change::UserCreated { username } if self.service_accounts.iter().any(|a| a.username == *username))
        };
        let drift: Vec<bool> =
            report.changes.iter().map(|change| !expected && !is_scheduled(change, &due) && !is_service(change)).collect();
        for (change, is_drift) in report.changes.iter().zip(&drift) {
            tracing::info!(
                trigger = trigger.as_str(),
                kind = change.kind(),
                subject = change.subject(),
                group = change.group(),
                drift = is_drift,
                "reconciliation change"
            );
        }
        for error in &report.errors {
            tracing::warn!(trigger = trigger.as_str(), error, "reconciliation error");
        }
        // Not recorded as errors: the pass applied everything it had to.
        for warning in &report.warnings {
            tracing::warn!(trigger = trigger.as_str(), warning, "reconciliation warning");
        }
        if let Err(e) = self.persist(trigger, now, &drift, &report).await {
            tracing::error!(error = %format!("{e:#}"), "recording the reconciliation outcome");
        }
        Ok(report)
    }

    async fn record_failure(&self, message: &str) {
        tracing::error!(error = message, "reconciliation aborted");
        let _ = sqlx::query("UPDATE reconcile_status SET last_run_at = now(), last_errors = $1 WHERE id = 1")
            .bind(serde_json::json!([message]))
            .execute(&self.db)
            .await;
    }

    async fn persist(&self, trigger: Trigger, now: OffsetDateTime, drift: &[bool], report: &PassReport) -> Result<()> {
        let mut tx = self.db.begin().await?;
        for (change, is_drift) in report.changes.iter().zip(drift) {
            sqlx::query(
                "INSERT INTO reconcile_events (trigger, kind, subject, group_name, is_drift) VALUES ($1, $2, $3, $4, $5)",
            )
            .bind(trigger.as_str())
            .bind(change.kind())
            .bind(change.subject())
            .bind(change.group())
            .bind(is_drift)
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query(
            "UPDATE reconcile_status
                SET last_run_at = now(),
                    last_ok_at = CASE WHEN $1 THEN now() ELSE last_ok_at END,
                    desired_at = CASE WHEN $1 THEN $5 ELSE desired_at END,
                    directory_reachable = $2, tak_reachable = $3, last_errors = $4
              WHERE id = 1",
        )
        .bind(report.errors.is_empty())
        .bind(report.directory_reachable)
        .bind(report.tak_reachable)
        .bind(serde_json::json!(report.errors))
        .bind(now)
        .execute(&mut *tx)
        .await?;
        if let Some(active) = &report.active_certificates {
            sync_certificates(&mut tx, active).await?;
        }
        // Keep the journal bounded.
        sqlx::query("DELETE FROM reconcile_events WHERE occurred_at < now() - interval '90 days'").execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }
}

/// Brings the `tak_certificates` table in line with the certificates TAK Server lists as
/// active: new ones (enrolled by devices) are recorded with their expiry, and those no
/// longer listed are marked inactive.
pub async fn sync_certificates(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>, active: &[IssuedCertificate]) -> Result<()> {
    let accesses: Vec<(Uuid, String)> = sqlx::query_as("SELECT id, username FROM tak_accesses").fetch_all(&mut **tx).await?;
    let by_username: BTreeMap<String, Uuid> = accesses.into_iter().map(|(id, username)| (username, id)).collect();
    for cert in active {
        let Some(access_id) = by_username.get(&cert.username) else { continue };
        sqlx::query(
            "INSERT INTO tak_certificates (id, access_id, username, fingerprint, source, issued_at, expires_at)
             VALUES ($1, $2, $3, $4, 'device', $5, $6)
             ON CONFLICT (fingerprint) DO UPDATE
                SET access_id = EXCLUDED.access_id,
                    issued_at = COALESCE(EXCLUDED.issued_at, tak_certificates.issued_at),
                    expires_at = COALESCE(EXCLUDED.expires_at, tak_certificates.expires_at),
                    inactive_at = NULL",
        )
        .bind(Uuid::new_v4())
        .bind(access_id)
        .bind(&cert.username)
        .bind(&cert.fingerprint)
        .bind(cert.issued_at)
        .bind(cert.expires_at)
        .execute(&mut **tx)
        .await?;
    }
    let fingerprints: Vec<String> = active.iter().map(|c| c.fingerprint.clone()).collect();
    // The key material of a certificate that no longer works is of no use: drop it.
    sqlx::query(
        "UPDATE tak_certificates
            SET inactive_at = now(), p12_enc = NULL, p12_password_enc = NULL
          WHERE inactive_at IS NULL AND NOT (fingerprint = ANY($1))",
    )
    .bind(&fingerprints)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// A row of `event_placements`: a team or an access, in a group or among the observers.
#[derive(sqlx::FromRow)]
struct PlacementRow {
    event_id: Uuid,
    team_id: Option<Uuid>,
    access_id: Option<Uuid>,
    role: String,
    group_id: Option<Uuid>,
}

/// A TAK access as a pass reads it.
struct AccessRow {
    id: Uuid,
    username: String,
    password_enc: String,
    kind: AccessKind,
    team_id: Uuid,
    team_slug: String,
    team_is_active: bool,
}

impl AccessRow {
    /// What the rules of the groups need of it.
    fn rules(&self) -> TakAccess<'_> {
        TakAccess {
            id: self.id,
            kind: self.kind,
            team_id: self.team_id,
            team_slug: &self.team_slug,
            team_is_active: self.team_is_active,
        }
    }
}

/// What the schedule of the events alone changes between two passes.
#[derive(Debug, Default)]
struct Due {
    /// Channels of the events that started or ended in between, every group of each.
    channels: BTreeSet<String>,
    /// Memberships that appear or disappear with them, as (LDAP group, username): a channel
    /// for a player, `<channel>_READ` for an observer. Never the group of an access's own
    /// team: it keeps it whatever it does in an event.
    memberships: BTreeSet<(String, String)>,
}

impl Due {
    fn between(accesses: &[AccessRow], events: &[ScheduledEvent], since: OffsetDateTime, until: OffsetDateTime) -> Self {
        let memberships = accesses
            .iter()
            .flat_map(|a| memberships_due(&a.rules(), events, since, until).into_iter().map(|group| (group, a.username.clone())))
            .collect();
        Due { channels: groups_due(events, since, until), memberships }
    }
}

/// True when a change is what the start or the end of an event calls for: an account
/// entering or leaving a group as the event's dates say it must, or a video stream or the
/// maps of one of the event's channels appearing in TAK Server or leaving it.
fn is_scheduled(change: &Change, due: &Due) -> bool {
    match change {
        Change::MemberAdded { group, username } | Change::MemberRemoved { group, username } => {
            due.memberships.contains(&(group.clone(), username.clone()))
        }
        // A feed names every group it is listed to: all of them must be due.
        Change::VideoFeedAdded { .. }
        | Change::VideoFeedRemoved { .. }
        | Change::VideoStopped { .. }
        | Change::DeviceProfileAdded { .. }
        | Change::DeviceProfileRemoved { .. } => {
            change.group().is_some_and(|groups| !groups.is_empty() && groups.split(", ").all(|g| due.channels.contains(g)))
        }
        _ => false,
    }
}

/// Runs a pass at startup, then every `interval`, and at each instant an event starts or
/// ends, for ever.
///
/// The periodic pass alone would apply an event up to one period late. The scheduler sleeps
/// until the next start or end instead; it is woken when the dates change, and looks again
/// after every pass. If that pass fails (TAK Server down), the periodic one retries.
pub async fn run_periodically(reconciler: Arc<Reconciler>, interval: std::time::Duration) {
    if let Err(e) = reconciler.run(Trigger::Startup).await {
        tracing::error!(error = %format!("{e:#}"), "startup reconciliation failed");
    }
    let mut next_tick = tokio::time::Instant::now() + interval;
    loop {
        // Boundaries up to the latest pass's clock were given to that pass, successful or not.
        let handled = reconciler.last_clock.lock().unwrap().unwrap_or_else(clock_now);
        let boundary = match reconciler.next_boundary(handled).await {
            Ok(boundary) => boundary,
            Err(e) => {
                tracing::error!(error = %format!("{e:#}"), "reading the next event boundary");
                None
            }
        };
        let until_boundary = boundary.map(|at| std::time::Duration::try_from(at - clock_now()).unwrap_or_default());
        let trigger = tokio::select! {
            _ = tokio::time::sleep_until(next_tick) => Trigger::Periodic,
            _ = tokio::time::sleep(until_boundary.unwrap_or_default()), if until_boundary.is_some() => Trigger::Schedule,
            _ = reconciler.schedule_changed.notified() => continue,
        };
        match trigger {
            Trigger::Periodic => next_tick = tokio::time::Instant::now() + interval,
            _ => {
                // The pass must not read the clock a hair before the boundary it is run for.
                while boundary.is_some_and(|at| clock_now() < at) {
                    tokio::time::sleep(std::time::Duration::from_millis(1)).await;
                }
                tracing::info!(boundary = ?boundary, "an event starts or ends");
            }
        }
        if let Err(e) = reconciler.run(trigger).await {
            tracing::error!(trigger = trigger.as_str(), error = %format!("{e:#}"), "reconciliation failed");
        }
        // That pass notified the scheduler itself; it is already looking again.
        let _ = tokio::time::timeout(std::time::Duration::ZERO, reconciler.schedule_changed.notified()).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use time::macros::datetime;

    const START: OffsetDateTime = datetime!(2026-12-05 08:00 UTC);

    fn row(username: &str, kind: AccessKind) -> AccessRow {
        let team_slug = username.split('-').next().unwrap().to_string();
        let id = |name: &str| Uuid::from_u128(name.bytes().fold(0u128, |acc, b| acc.wrapping_mul(257).wrapping_add(b as u128)));
        AccessRow {
            id: id(username),
            username: username.into(),
            password_enc: String::new(),
            kind,
            team_id: id(&team_slug),
            team_slug,
            team_is_active: true,
        }
    }

    /// An event of two groups that starts at [`START`]: alpha plays in the first group,
    /// bravo in the second, and alpha's supervisor observes.
    fn due_at_the_start() -> Due {
        let accesses = [
            row("alpha-shared", AccessKind::Shared),
            row("alpha-x-supervisor", AccessKind::External),
            row("bravo-shared", AccessKind::Shared),
        ];
        let (blue, red) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let event = ScheduledEvent {
            id: Uuid::from_u128(7),
            starts_at: START,
            ends_at: START + time::Duration::hours(2),
            cancelled_at: None,
            groups: vec![
                GroupChannel { id: blue, channel: "evt-exercise-261205".into() },
                GroupChannel { id: red, channel: "evt-exercise-261205-red".into() },
            ],
            observer_channel: Some("evt-exercise-observers".into()),
            teams: [accesses[0].team_id, accesses[2].team_id].into(),
            team_placements: [(accesses[2].team_id, Placement::Group(red))].into(),
            access_placements: [(accesses[1].id, Placement::Observer)].into(),
        };
        Due::between(&accesses, &[event], START - time::Duration::minutes(1), START)
    }

    #[test]
    fn only_what_the_dates_of_an_event_call_for_is_the_schedule_at_work() {
        let due = due_at_the_start();
        let added = |group: &str, username: &str| Change::MemberAdded { group: group.into(), username: username.into() };
        let removed = |group: &str, username: &str| Change::MemberRemoved { group: group.into(), username: username.into() };
        // Each team enters the channel of its own group.
        assert!(is_scheduled(&added("evt-exercise-261205", "alpha-shared"), &due));
        assert!(is_scheduled(&added("evt-exercise-261205-red", "bravo-shared"), &due));
        assert!(is_scheduled(&removed("evt-exercise-261205", "alpha-shared"), &due), "and leaves it at the end");
        // The observer enters every channel read-only: none of that is drift. Its team's
        // group is not the schedule's to touch: it keeps it.
        for group in ["evt-exercise-261205_READ", "evt-exercise-261205-red_READ"] {
            assert!(is_scheduled(&added(group, "alpha-x-supervisor"), &due), "{group}");
        }
        assert!(!is_scheduled(&removed("alpha", "alpha-x-supervisor"), &due), "an observer taken out of its team by nobody");
        assert!(!is_scheduled(&added("alpha_READ", "alpha-x-supervisor"), &due), "nor made read-only in it");
        // Anything else found by the same pass is still drift.
        assert!(!is_scheduled(&added("evt-exercise-261205-red", "alpha-shared"), &due), "a team in the other group's channel");
        assert!(!is_scheduled(&added("evt-exercise-261205", "alpha-x-supervisor"), &due), "an observer made a player by nobody");
        assert!(!is_scheduled(&added("evt-exercise-261205_READ", "bravo-shared"), &due), "a player made an observer by nobody");
        assert!(!is_scheduled(&removed("alpha", "alpha-shared"), &due), "a team group, for an access that observes nothing");
        assert!(!is_scheduled(&added("evt-other", "alpha-shared"), &due), "an event that was not due");
        assert!(!is_scheduled(&added("evt-exercise-261205", "charlie-shared"), &due), "a team that does not take part");
        assert!(!is_scheduled(&Change::UserDeleted { username: "alpha-shared".into() }, &due));
        assert!(!is_scheduled(&Change::ForeignMemberRemoved { group: "evt-exercise-261205".into(), member: "x".into() }, &due));
        assert!(!is_scheduled(&Change::GroupsRefreshed { username: "alpha-x-supervisor".into() }, &due));
        assert!(!is_scheduled(&added("evt-exercise-261205", "alpha-shared"), &Due::default()), "nothing was due");
        // Video streams and maps follow the channels of the event, every group's.
        for channel in ["evt-exercise-261205", "evt-exercise-261205-red"] {
            let path = format!("{channel}/cam");
            let feed = Change::VideoFeedAdded { path: path.clone(), group: channel.into() };
            assert!(is_scheduled(&feed, &due), "an event's stream appears when the event starts");
            let stopped = Change::VideoStopped { path: path.clone(), group: channel.into() };
            assert!(is_scheduled(&stopped, &due), "and is cut when it ends");
            let updated = Change::VideoFeedUpdated { path, group: channel.into() };
            assert!(!is_scheduled(&updated, &due), "an address changed by nobody is drift");
            let name = format!("teamtak-maps-{channel}");
            let maps = Change::DeviceProfileAdded { name: name.clone(), group: channel.into() };
            assert!(is_scheduled(&maps, &due), "an event's maps reach its devices when it starts");
            let gone = Change::DeviceProfileRemoved { name: name.clone(), group: channel.into() };
            assert!(is_scheduled(&gone, &due), "and leave TAK Server when it ends");
            let edited = Change::DeviceProfileUpdated { name, group: channel.into() };
            assert!(!is_scheduled(&edited, &due), "a profile changed by nobody is drift");
        }
        // A stream listed to several groups when the event starts: its team observes, or
        // the organisers show it to every group.
        let every = "evt-exercise-261205, evt-exercise-261205-red";
        let shown = Change::VideoFeedAdded { path: "evt-exercise-261205/cam".into(), group: every.into() };
        assert!(is_scheduled(&shown, &due), "every group of the event was due");
        let beyond = Change::VideoFeedAdded { path: "evt-exercise-261205/cam".into(), group: format!("{every}, alpha") };
        assert!(!is_scheduled(&beyond, &due), "one group that was not due is enough for drift");
        let moved = Change::VideoFeedRelisted { path: "evt-exercise-261205/cam".into(), group: "evt-exercise-261205-red".into() };
        assert!(!is_scheduled(&moved, &due), "the schedule never moves a stream to another group");
        let elsewhere = Change::VideoFeedAdded { path: "alpha/cam".into(), group: "alpha".into() };
        assert!(!is_scheduled(&elsewhere, &due), "a team's stream is not the schedule's");
    }

    #[test]
    fn every_trigger_has_a_distinct_name() {
        let names: BTreeSet<&str> = Trigger::ALL.iter().map(|t| t.as_str()).collect();
        assert_eq!(names.len(), 5);
    }
}
