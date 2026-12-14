//! Cross-team events: a team creates a dated event and invites other teams; for its
//! duration the TAK accounts of the host and of every team that accepted share a dedicated
//! group, shown as a channel in ATAK.
//!
//! An event is created with one group (`event_groups`), whose channel is the event's and is
//! never given to another event (`channel_names`). `events.group_name` holds that first
//! channel. Its organisers (the leaders of the host team, or the administrators for an event
//! they organise) add other groups, and place each participating team, or a single access
//! of one, in a group or among the observers (`event_placements`). They see the whole
//! composition; a participating team sees where it stands itself and nothing of the other
//! groups.
//!
//! An administrator can also organise an event: it has no host team, and the teams the
//! administrator puts in it take part at once, without an invitation to answer
//! (`/admin/events/…`).
//!
//! Video, maps and files follow the groups: the pages of a team ask [`open_events_of`] where
//! the team stands in each event, and name the channel of its group (every channel of the
//! event for a team that observes), never `events.group_name`. The organisers send a data
//! package to several groups at once from the event's page (`crate::event_files`).
//!
//! Nothing here writes to OpenLDAP or TAK Server. A handler changes the database, then runs
//! a reconciliation pass, which gives each account the groups it must have at that instant
//! (`Reconciler::desired`). The start and the end of an event are applied the same way, by
//! a pass the scheduler runs at that time.
//!
//! Every request of a team names the team the caller acts for (`/teams/{id}/events/…`): the
//! same account can lead the host team and be a plain member of an invited one.

use std::collections::{BTreeMap, BTreeSet};

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use teamtak_core::events::{
    changed_event_dates, clock_now, end_now, group_channel_released, group_deletion, group_display_name, new_event_dates,
    next_participation, same_group_name, EventPhase, GroupChannel, Participation, ParticipationChange, Placement, ScheduledEvent,
    TakAccess, MAX_EVENT_GROUPS,
};
use teamtak_core::names::{
    channel_date_fits, event_channel, event_channel_of_part, group_channel, group_channel_of_part, observer_channel, parse_channel_date,
    AccessKind,
};
use teamtak_core::policy::{can, AccessRef, Action, Actor};
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::audit::{self, AuditAction, Detail, Details, Target};
use crate::auth::{Account, AdminAccount, CurrentAccount};
use crate::channels;
use crate::error::{ApiError, ApiResult};
use crate::event_files;
use crate::locale::{self, AccessPlace, Template};
use crate::maps;
use crate::state::SharedState;
use crate::teams::{apply_change, team_context, TeamContext};
use crate::video;

/// Events a team may host at the same time (scheduled or running).
const MAX_OPEN_EVENTS_PER_TEAM: i64 = 20;
/// Finished events shown in a team's list.
const SHOWN_PAST_EVENTS: usize = 20;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct EventRow {
    pub id: Uuid,
    pub name: String,
    pub group_name: String,
    /// The channel of the files meant for its observers alone; `None` for an event that was
    /// over before they had one.
    pub observer_channel: Option<String>,
    /// `team`: a team hosts it; `admin`: the administrators organise it, and it has no host.
    pub organizer: String,
    pub host_team_id: Option<Uuid>,
    /// Kept when the host team is deleted; `None` for an event the administrators organise.
    pub host_team_name: Option<String>,
    pub starts_at: OffsetDateTime,
    pub ends_at: OffsetDateTime,
    pub cancelled_at: Option<OffsetDateTime>,
    pub cancel_reason: Option<String>,
    /// The organisers let the observers write to the groups: what TeamTAK accepts from a
    /// team that observes. TAK Server knows nothing of it (`crate::files`).
    pub observers_may_write: bool,
}

/// Columns of [`EventRow`]. A macro, because sqlx only accepts SQL known at compile time.
macro_rules! event_columns {
    () => {
        "e.id, e.name, e.group_name, e.observer_channel, e.organizer, e.host_team_id, e.host_team_name, e.starts_at, e.ends_at, e.cancelled_at, \
         e.cancel_reason, e.observers_may_write"
    };
}

/// `events.organizer` of an event the administrators organise.
const ORGANIZED_BY_ADMIN: &str = "admin";

impl EventRow {
    pub(crate) fn phase(&self, now: OffsetDateTime) -> EventPhase {
        teamtak_core::events::phase(self.starts_at, self.ends_at, self.cancelled_at, now)
    }

    /// True for an event the administrators organise: no team hosts it.
    fn organized_by_admin(&self) -> bool {
        self.organizer == ORGANIZED_BY_ADMIN
    }

    /// Who is told when a team leaves: the leaders of the host, or the administrators.
    fn organizers(&self) -> Recipients {
        if self.organized_by_admin() {
            Recipients::Administrators
        } else {
            Recipients::Teams(self.host_team_id.into_iter().collect())
        }
    }
}

/// An event with the participation of the team it is looked at from, when that team was
/// invited to it.
#[derive(Debug, sqlx::FromRow)]
struct EventForTeam {
    participation: Option<String>,
    #[sqlx(flatten)]
    event: EventRow,
}

/// An invited team of an event.
#[derive(Debug, Clone, sqlx::FromRow)]
struct TeamLink {
    event_id: Uuid,
    team_id: Uuid,
    name: String,
    status: String,
}

/// How the team the caller acts for relates to an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Relation {
    Host,
    Invited,
    Accepted,
}

impl Relation {
    fn as_str(self) -> &'static str {
        match self {
            Relation::Host => "host",
            Relation::Invited => "invited",
            Relation::Accepted => "accepted",
        }
    }

    /// The relation a team has through its row in `event_teams`. A team that declined, left
    /// or was removed is no longer concerned: the event does not exist for it.
    fn of_status(status: &str) -> Option<Self> {
        match Participation::parse(status)? {
            Participation::Invited => Some(Relation::Invited),
            Participation::Accepted => Some(Relation::Accepted),
            Participation::Declined | Participation::Left | Participation::Removed => None,
        }
    }
}

fn rfc3339(t: OffsetDateTime) -> String {
    t.format(&Rfc3339).unwrap_or_default()
}

// ------------------------------------------------------------------ groups and placements

/// A group of an event: its display name, which can change, and its channel, which cannot.
#[derive(Debug, Clone, sqlx::FromRow)]
struct GroupRow {
    id: Uuid,
    event_id: Uuid,
    name: String,
    channel: String,
    position: i32,
}

/// An access of a team, as much of it as the organisers of an event need to recognise it:
/// no secret, no e-mail address.
#[derive(Debug, Clone, sqlx::FromRow)]
struct AccessLine {
    id: Uuid,
    team_id: Uuid,
    kind: String,
    username: String,
    /// The member an individual access belongs to; `None` for the others.
    account_id: Option<Uuid>,
    /// The label of an external access, the display name of the member for an individual
    /// one (empty when the member gave none).
    name: String,
}

/// Columns of [`AccessLine`], from `tak_accesses a` with its member in `accounts o`.
macro_rules! access_line_columns {
    () => {
        "a.id, a.team_id, a.kind, a.username, a.account_id, \
         CASE WHEN a.kind = 'external' THEN a.label ELSE coalesce(o.display_name, '') END AS name"
    };
}

impl AccessLine {
    fn kind(&self) -> AccessKind {
        AccessKind::parse(&self.kind).unwrap_or(AccessKind::External)
    }

    /// The access as the rules of the groups look at it. Its team's own group plays no part
    /// in where it stands in an event.
    fn rules(&self) -> TakAccess<'_> {
        TakAccess { id: self.id, kind: self.kind(), team_id: self.team_id, team_slug: "", team_is_active: true }
    }

    /// How an e-mail names it: its TAK username, and who it is for when that is known.
    fn said(&self) -> String {
        if self.name.is_empty() {
            self.username.clone()
        } else {
            format!("{} ({})", self.username, self.name)
        }
    }

    fn json(&self, placement: Option<Placement>) -> Value {
        json!({
            "id": self.id,
            "kind": self.kind,
            "name": self.name,
            "username": self.username,
            "placement": placement.map(placement_json),
        })
    }
}

/// A row of `event_placements`: a team, or an access with what names it (the columns of
/// [`AccessLine`], empty for a team's row).
#[derive(Debug, sqlx::FromRow)]
struct PlacementRow {
    event_id: Uuid,
    placed_team_id: Option<Uuid>,
    role: String,
    group_id: Option<Uuid>,
    id: Option<Uuid>,
    team_id: Option<Uuid>,
    kind: Option<String>,
    username: Option<String>,
    account_id: Option<Uuid>,
    name: Option<String>,
}

impl PlacementRow {
    /// The access this row places, when it places one.
    fn access(&self) -> Option<AccessLine> {
        Some(AccessLine {
            id: self.id?,
            team_id: self.team_id?,
            kind: self.kind.clone()?,
            username: self.username.clone()?,
            account_id: self.account_id,
            name: self.name.clone().unwrap_or_default(),
        })
    }
}

/// The groups of an event and where its organisers placed teams and single accesses, as
/// stored. Where a team or an access stands is told by the rule of the core
/// ([`ScheduledEvent::team_placement`], [`ScheduledEvent::access_placement`]), never
/// recomputed here: see [`Composition::standing`].
#[derive(Debug, Clone, Default)]
struct Composition {
    /// In their order: the first one is the event's first group.
    groups: Vec<GroupRow>,
    team_placements: BTreeMap<Uuid, Placement>,
    /// The accesses placed apart from their team, and where.
    placed: Vec<(AccessLine, Placement)>,
}

impl Composition {
    /// The event as the rules of the groups read it, with `teams` as the teams that stand
    /// in it. The reconciliation counts the host and the teams that accepted; a view or an
    /// e-mail also asks where an invited team would stand.
    fn standing(&self, event: &EventRow, teams: impl IntoIterator<Item = Uuid>) -> ScheduledEvent {
        ScheduledEvent {
            id: event.id,
            starts_at: event.starts_at,
            ends_at: event.ends_at,
            cancelled_at: event.cancelled_at,
            groups: self.groups.iter().map(|g| GroupChannel { id: g.id, channel: g.channel.clone() }).collect(),
            observer_channel: event.observer_channel.clone(),
            teams: teams.into_iter().collect(),
            team_placements: self.team_placements.clone(),
            access_placements: self.placed.iter().map(|(access, placement)| (access.id, *placement)).collect(),
        }
    }

    fn group(&self, id: Uuid) -> Option<&GroupRow> {
        self.groups.iter().find(|g| g.id == id)
    }

    /// The channel a placement gives: the one of its group, or every channel of the event
    /// for an observer.
    fn channels(&self, placement: Option<Placement>) -> String {
        match placement {
            Some(Placement::Group(id)) => self.group(id).map(|g| g.channel.clone()).unwrap_or_default(),
            Some(Placement::Observer) => self.groups.iter().map(|g| g.channel.as_str()).collect::<Vec<_>>().join(", "),
            None => String::new(),
        }
    }

    fn group_json(&self, group: &GroupRow, deletable: bool) -> Value {
        json!({
            "id": group.id,
            "name": group.name,
            "channel": group.channel,
            "position": group.position,
            "deletable": deletable,
        })
    }
}

fn placement_json(placement: Placement) -> Value {
    match placement {
        Placement::Group(id) => json!({ "role": placement.role(), "group_id": id }),
        Placement::Observer => json!({ "role": placement.role(), "group_id": null }),
    }
}

/// The groups and the placements of some events.
async fn compositions(db: &sqlx::PgPool, event_ids: &[Uuid]) -> sqlx::Result<BTreeMap<Uuid, Composition>> {
    let groups: Vec<GroupRow> = sqlx::query_as(
        "SELECT id, event_id, name, channel, position FROM event_groups
          WHERE event_id = ANY($1) ORDER BY position, created_at, id",
    )
    .bind(event_ids)
    .fetch_all(db)
    .await?;
    let placements: Vec<PlacementRow> = sqlx::query_as(concat!(
        "SELECT p.event_id, p.team_id AS placed_team_id, p.role, p.group_id, ",
        access_line_columns!(),
        " FROM event_placements p
           LEFT JOIN tak_accesses a ON a.id = p.access_id
           LEFT JOIN accounts o ON o.id = a.account_id
          WHERE p.event_id = ANY($1)
          ORDER BY a.kind DESC, a.created_at, a.id"
    ))
    .bind(event_ids)
    .fetch_all(db)
    .await?;
    let mut by_event: BTreeMap<Uuid, Composition> = BTreeMap::new();
    for group in groups {
        by_event.entry(group.event_id).or_default().groups.push(group);
    }
    for row in placements {
        let composition = by_event.entry(row.event_id).or_default();
        // A row the table's own checks forbid would be skipped, as the reconciliation does.
        let Some(placement) = Placement::from_row(&row.role, row.group_id) else { continue };
        match (row.placed_team_id, row.access()) {
            (Some(team), None) => {
                composition.team_placements.insert(team, placement);
            }
            (None, Some(access)) => composition.placed.push((access, placement)),
            _ => continue,
        }
    }
    Ok(by_event)
}

// ------------------------------------------------ where a team stands: video, maps and files

/// The events as the rules of the groups read them, each with the teams that take part in
/// it: its host and those that accepted.
pub async fn standings(db: &sqlx::PgPool, event_ids: &[Uuid]) -> sqlx::Result<BTreeMap<Uuid, ScheduledEvent>> {
    let events: Vec<EventRow> = sqlx::query_as(concat!("SELECT ", event_columns!(), " FROM events e WHERE e.id = ANY($1)"))
        .bind(event_ids)
        .fetch_all(db)
        .await?;
    standings_of(db, &events).await
}

async fn standings_of(db: &sqlx::PgPool, events: &[EventRow]) -> sqlx::Result<BTreeMap<Uuid, ScheduledEvent>> {
    let ids: Vec<Uuid> = events.iter().map(|e| e.id).collect();
    let accepted: Vec<(Uuid, Uuid)> =
        sqlx::query_as("SELECT event_id, team_id FROM event_teams WHERE event_id = ANY($1) AND status = 'accepted'")
            .bind(&ids)
            .fetch_all(db)
            .await?;
    let mut compositions = compositions(db, &ids).await?;
    Ok(events
        .iter()
        .map(|event| {
            let teams =
                event.host_team_id.into_iter().chain(accepted.iter().filter(|(e, _)| *e == event.id).map(|(_, team)| *team));
            (event.id, compositions.remove(&event.id).unwrap_or_default().standing(event, teams))
        })
        .collect())
}

/// An event that is not over and that a team takes part in (it hosts it, or accepted), with
/// where the team stands in it: what its video, maps and files pages go by.
#[derive(Debug, Clone)]
pub struct TeamEvent {
    pub id: Uuid,
    pub name: String,
    /// The event's own channel, the one of its first group. Not what the team has: see
    /// [`TeamEvent::channels`].
    pub channel: String,
    pub host_team_id: Option<Uuid>,
    pub phase: EventPhase,
    /// The event as the rules of the groups read it.
    pub standing: ScheduledEvent,
    /// The channels the team's devices have while the event runs: the one of the group it
    /// plays in, or every channel of the event when it observes.
    pub channels: Vec<String>,
    /// The team takes part as an observer.
    pub observes: bool,
    /// The organisers let the observers write to the groups of the event.
    pub observers_may_write: bool,
}

impl TeamEvent {
    pub fn is_running(&self) -> bool {
        self.phase == EventPhase::Running
    }

    /// What every page says of the event's channel for this team: `group` is the channel of
    /// the team's group (the event's first channel for a team that observes), `groups` every
    /// channel its devices have.
    pub fn channel_json(&self) -> serde_json::Map<String, Value> {
        let said = json!({
            "group": self.channels.first().unwrap_or(&self.channel),
            "groups": self.channels,
            "observes": self.observes,
            "kind": "event",
            "name": self.name,
            "event_id": self.id,
            "phase": self.phase.as_str(),
        });
        match said {
            Value::Object(map) => map,
            _ => serde_json::Map::new(),
        }
    }
}

/// The events of a team that are not over and that it takes part in, in the order they
/// start.
pub async fn open_events_of(db: &sqlx::PgPool, team_id: Uuid, now: OffsetDateTime) -> sqlx::Result<Vec<TeamEvent>> {
    let rows: Vec<EventRow> = sqlx::query_as(concat!(
        "SELECT ",
        event_columns!(),
        " FROM events e LEFT JOIN event_teams p ON p.event_id = e.id AND p.team_id = $1
          WHERE (e.host_team_id = $1 OR p.status = 'accepted') AND e.cancelled_at IS NULL AND e.ends_at > $2
          ORDER BY e.starts_at, e.id"
    ))
    .bind(team_id)
    .bind(now)
    .fetch_all(db)
    .await?;
    let rows: Vec<EventRow> = rows.into_iter().filter(|e| e.phase(now).is_open()).collect();
    let mut standings = standings_of(db, &rows).await?;
    Ok(rows
        .into_iter()
        .filter_map(|event| {
            let standing = standings.remove(&event.id)?;
            Some(TeamEvent {
                id: event.id,
                phase: event.phase(now),
                channels: standing.team_channels(team_id),
                observes: standing.team_is_observer(team_id),
                observers_may_write: event.observers_may_write,
                name: event.name,
                channel: event.group_name,
                host_team_id: event.host_team_id,
                standing,
            })
        })
        .collect())
}

/// Who looks at an event.
#[derive(Debug, Clone, Copy)]
struct Viewer {
    /// `None` in the administration area, where the event is not looked at from a team.
    relation: Option<Relation>,
    /// The team the event is looked at from.
    team_id: Option<Uuid>,
    account_id: Uuid,
    actor: Actor,
}

/// An event as JSON for one viewer.
///
/// Everyone who sees the event sees its name, dates and state. Those who run it, the
/// leaders of the host team, and the administrators in their own area see everything: the
/// whole invitation list (waiting, declined, left, removed) with the team identifiers,
/// every group, and where each team and each access placed apart stands, observers included.
///
/// A participating team sees where it stands itself: its own group, by name and channel,
/// the teams that play in that same group, and the placement of its own accesses (a member,
/// of the accesses they may use). The channel of the observers' files, and whether the
/// observers may write to the groups, are told to those who observe: a team that does, and
/// whoever may use an access of the team that does. It learns nothing of the other groups, nor of who
/// observes: with a single group, that is every team that takes part, as before groups
/// existed. The page of a team shows what that team is given, whoever reads it: an
/// administrator who looks at an event from a team that takes part in it, or is invited to
/// it, sees no more than its leaders do. Who plays against whom is not on a page a player
/// of the event may have open; the whole of it is in the administration area.
///
/// An event the administrators organise is run from the administration area only: seen from
/// a team, it is one the team takes part in, which its leaders can leave.
fn event_view(event: &EventRow, links: &[&TeamLink], composition: &Composition, viewer: Viewer, now: OffsetDateTime) -> Value {
    let Viewer { relation, actor, .. } = viewer;
    let phase = event.phase(now);
    let open = phase.is_open();
    let hosts = relation == Some(Relation::Host);
    let in_admin_area = relation.is_none() && actor.is_admin;
    let runs = (hosts && can(actor, Action::ManageEvent))
        || (in_admin_area && event.organized_by_admin() && can(actor, Action::OrganizeEvent));
    let manage = runs && open;
    let everything = in_admin_area || (hosts && can(actor, Action::ViewEventComposition));
    let id_of = |id: Uuid| everything.then_some(id);

    // Where everyone stands, an invited team included: it is told where it would be.
    let concerned = links.iter().filter(|l| Relation::of_status(&l.status).is_some()).map(|l| l.team_id);
    let standing = composition.standing(event, event.host_team_id.into_iter().chain(concerned));
    let own = viewer.team_id.and_then(|team| standing.team_placement(team));
    // Two teams see each other in the event when they play in the same group.
    let beside = |team: Uuid| {
        Some(team) == viewer.team_id
            || matches!((own, standing.team_placement(team)), (Some(Placement::Group(a)), Some(Placement::Group(b))) if a == b)
    };
    let team_json = |id: Uuid, name: &str, status: &str| {
        json!({
            "team_id": id_of(id),
            "name": name,
            "status": status,
            "placement": standing.team_placement(id).map(placement_json),
        })
    };

    let mut teams = Vec::new();
    if let Some(host) = &event.host_team_name {
        match event.host_team_id {
            Some(id) if everything || beside(id) => teams.push(team_json(id, host, "host")),
            Some(_) => {}
            // The host team was deleted: its name is all that is left of it.
            None => teams.push(json!({ "team_id": null, "name": host, "status": "host", "placement": null })),
        }
    }
    for link in links {
        if everything || (link.status == Participation::Accepted.as_str() && beside(link.team_id)) {
            teams.push(team_json(link.team_id, &link.name, &link.status));
        }
    }

    // The accesses of the viewer's team placed apart from it, those the viewer may use.
    let own_accesses: Vec<(&AccessLine, Placement)> = composition
        .placed
        .iter()
        .filter(|(access, _)| Some(access.team_id) == viewer.team_id)
        .filter(|(access, _)| {
            let own_access = AccessRef { kind: access.kind(), owned_by_actor: access.account_id == Some(viewer.account_id) };
            // An administrator is shown the team's accesses as its leaders are.
            everything || actor.is_admin || can(actor, Action::UseAccess(own_access))
        })
        .filter_map(|(access, _)| Some((access, standing.access_placement(&access.rules())?)))
        .collect();
    let shown = |group: &GroupRow| {
        everything
            || own == Some(Placement::Group(group.id))
            || own_accesses.iter().any(|(_, placement)| *placement == Placement::Group(group.id))
    };
    let groups: Vec<Value> = composition
        .groups
        .iter()
        .enumerate()
        .filter(|(_, group)| shown(group))
        .map(|(index, group)| composition.group_json(group, manage && group_deletion(phase, index == 0).is_ok()))
        .collect();

    // The channel of the observers' files, for those who hold it and those who see everything.
    let observes =
        own == Some(Placement::Observer) || own_accesses.iter().any(|(_, placement)| *placement == Placement::Observer);
    let observer_channel = event.observer_channel.as_deref().filter(|_| everything || observes);

    json!({
        "id": event.id,
        "name": event.name,
        "group_name": event.group_name,
        "observer_channel": observer_channel,
        "observers_may_write": (everything || observes).then_some(event.observers_may_write),
        "starts_at": rfc3339(event.starts_at),
        "ends_at": rfc3339(event.ends_at),
        "cancelled_at": event.cancelled_at.map(rfc3339),
        "cancel_reason": event.cancel_reason,
        "phase": phase.as_str(),
        "organizer": event.organizer,
        "host_team_name": event.host_team_name,
        "relation": relation.map(Relation::as_str),
        "teams": teams,
        "groups": groups,
        "placement": own.map(placement_json),
        "access_placements": own_accesses.iter().map(|(access, placement)| access.json(Some(*placement))).collect::<Vec<_>>(),
        "permissions": {
            "manage": manage,
            "end": manage && phase == EventPhase::Running,
            // Through the routes of the host team, or from the administration area.
            "cancel": open && (in_admin_area || (hosts && can(actor, Action::CancelEvent))),
            "answer": open && relation == Some(Relation::Invited) && can(actor, Action::AnswerEventInvitation),
            "leave": open && relation == Some(Relation::Accepted) && can(actor, Action::AnswerEventInvitation),
            // The whole composition (`…/placements`), through the routes the viewer looks from:
            // the host team's, or the administration area's. Also once the event is over.
            "composition": (hosts || in_admin_area) && can(actor, Action::ViewEventComposition),
            // The data packages sent to the groups from the event's page (`…/files`): for
            // whoever runs the event, also once it is over, to download and remove them.
            "files": runs,
        },
    })
}

/// Running and scheduled events first, in the order they start; then the finished ones,
/// the latest first.
fn sort_events(events: &mut [(EventRow, Option<Relation>)], now: OffsetDateTime) {
    events.sort_by_key(|(e, _)| {
        let closed_at = e.cancelled_at.unwrap_or(e.ends_at);
        if e.phase(now).is_open() {
            (0, e.starts_at.unix_timestamp_nanos())
        } else {
            (1, -closed_at.unix_timestamp_nanos())
        }
    });
}

async fn links_of(state: &SharedState, event_ids: &[Uuid]) -> ApiResult<BTreeMap<Uuid, Vec<TeamLink>>> {
    let rows: Vec<TeamLink> = sqlx::query_as(
        "SELECT p.event_id, p.team_id, t.name, p.status
           FROM event_teams p JOIN teams t ON t.id = p.team_id
          WHERE p.event_id = ANY($1)
          ORDER BY p.invited_at, t.name",
    )
    .bind(event_ids)
    .fetch_all(&state.db)
    .await?;
    let mut by_event: BTreeMap<Uuid, Vec<TeamLink>> = BTreeMap::new();
    for row in rows {
        by_event.entry(row.event_id).or_default().push(row);
    }
    Ok(by_event)
}

/// The events as one account sees them, from the team `team_id` or from the administration
/// area (`None`).
async fn views(
    state: &SharedState,
    events: &[(EventRow, Option<Relation>)],
    team_id: Option<Uuid>,
    account: &Account,
    actor: Actor,
    now: OffsetDateTime,
) -> ApiResult<Vec<Value>> {
    let ids: Vec<Uuid> = events.iter().map(|(e, _)| e.id).collect();
    let links = links_of(state, &ids).await?;
    let compositions = compositions(&state.db, &ids).await?;
    let nothing = Composition::default();
    Ok(events
        .iter()
        .map(|(event, relation)| {
            let of_event: Vec<&TeamLink> = links.get(&event.id).map(|l| l.iter().collect()).unwrap_or_default();
            let viewer = Viewer { relation: *relation, team_id, account_id: account.id, actor };
            event_view(event, &of_event, compositions.get(&event.id).unwrap_or(&nothing), viewer, now)
        })
        .collect())
}

/// `GET /api/teams/{id}/events`: the events the team takes part in, hosts, or is invited to.
pub async fn list_team_events(
    State(state): State<SharedState>,
    CurrentAccount(account): CurrentAccount,
    Path(team_id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let ctx = team_context(&state, team_id, &account).await?;
    ctx.require(Action::ViewEvents)?;
    let now = clock_now();
    let rows: Vec<EventForTeam> = sqlx::query_as(concat!(
        "SELECT p.status AS participation, ",
        event_columns!(),
        " FROM events e LEFT JOIN event_teams p ON p.event_id = e.id AND p.team_id = $1
          WHERE e.host_team_id = $1 OR p.status IN ('invited', 'accepted')"
    ))
    .bind(team_id)
    .fetch_all(&state.db)
    .await?;

    let sees_invitations = can(ctx.actor, Action::ViewEventInvitations);
    let mut events: Vec<(EventRow, Option<Relation>)> = rows
        .into_iter()
        .filter_map(|EventForTeam { participation, event }| {
            let relation = if event.host_team_id == Some(team_id) {
                Relation::Host
            } else {
                Relation::of_status(participation.as_deref()?)?
            };
            // An invitation concerns those who can answer it, and only while it can be answered.
            let shown = relation != Relation::Invited || (sees_invitations && event.phase(now).is_open());
            shown.then_some((event, Some(relation)))
        })
        .collect();
    sort_events(&mut events, now);
    let open = events.iter().filter(|(e, _)| e.phase(now).is_open()).count();
    events.truncate(open + SHOWN_PAST_EVENTS);

    Ok(Json(json!({
        "events": views(&state, &events, Some(team_id), &account, ctx.actor, now).await?,
        "permissions": {
            "create": ctx.team.require_active().is_ok() && can(ctx.actor, Action::CreateEvent),
        },
    })))
}

/// `GET /api/teams/{id}/events/{event_id}`: one event as the team sees it, the same view as in
/// its list: the event's own page. An invitation is there only while it can be answered.
pub async fn get_team_event(
    State(state): State<SharedState>,
    CurrentAccount(account): CurrentAccount,
    Path((team_id, event_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Value>> {
    let EventContext { ctx, relation, event } = event_context(&state, team_id, event_id, &account).await?;
    let now = clock_now();
    if relation == Relation::Invited && !event.phase(now).is_open() {
        return Err(ApiError::NotFound);
    }
    let mut view = views(&state, &[(event, Some(relation))], Some(team_id), &account, ctx.actor, now).await?;
    Ok(Json(view.remove(0)))
}

/// `GET /api/teams/{id}/invitable-teams`: the names of the other active teams, for a leader
/// to pick the ones to invite. Nothing else about them is given out. Virtual teams are not
/// among them: they have nobody to answer an invitation, and only take part in the events
/// the administrators organise.
pub async fn invitable_teams(
    State(state): State<SharedState>,
    CurrentAccount(account): CurrentAccount,
    Path(team_id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let ctx = team_context(&state, team_id, &account).await?;
    ctx.require(Action::ListInvitableTeams)?;
    ctx.team.require_active()?;
    let teams: Vec<(Uuid, String)> =
        sqlx::query_as("SELECT id, name FROM teams WHERE status = 'active' AND NOT is_virtual AND id <> $1 ORDER BY lower(name), id")
            .bind(team_id)
            .fetch_all(&state.db)
            .await?;
    let teams: Vec<Value> = teams.into_iter().map(|(id, name)| json!({ "id": id, "name": name })).collect();
    Ok(Json(json!({ "teams": teams })))
}

#[derive(Deserialize)]
pub struct CreateEventBody {
    name: String,
    /// Missing: the event starts now.
    #[serde(default, with = "time::serde::rfc3339::option")]
    starts_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339")]
    ends_at: OffsetDateTime,
    #[serde(flatten)]
    channel: ChannelChoice,
}

/// The channel of a new event as its organiser confirmed it in the form. The prefix and the
/// date are always there: only the name part between them can be chosen.
#[derive(Deserialize, Default)]
pub struct ChannelChoice {
    /// The name part: lowercase letters, digits and single dashes. Missing: the slug of the
    /// event's name.
    #[serde(default)]
    channel_name: Option<String>,
    /// The day the event starts where its organiser is, `YYYY-MM-DD`: the browser's local
    /// date. Missing: the day of the start in UTC.
    #[serde(default)]
    channel_date: Option<String>,
}

/// `POST /api/teams/{id}/events`: a leader creates an event hosted by their team. No
/// administrator is involved.
pub async fn create_event(
    State(state): State<SharedState>,
    CurrentAccount(account): CurrentAccount,
    Path(team_id): Path<Uuid>,
    Json(body): Json<CreateEventBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let ctx = team_context(&state, team_id, &account).await?;
    ctx.require(Action::CreateEvent)?;
    ctx.team.require_active()?;
    let now = clock_now();
    let (starts_at, ends_at) = new_event_dates(body.starts_at, body.ends_at, now)?;
    let NewEventNames { name, channel: group_name, taken } = event_names(&body.name, starts_at, &body.channel)?;

    let mut tx = state.db.begin().await?;
    let observer_channel = take_channels(&mut tx, &group_name, taken).await?;
    let (hosted,): (i64,) =
        sqlx::query_as("SELECT count(*) FROM events WHERE host_team_id = $1 AND cancelled_at IS NULL AND ends_at > $2")
            .bind(team_id)
            .bind(now)
            .fetch_one(&mut *tx)
            .await?;
    if hosted >= MAX_OPEN_EVENTS_PER_TEAM {
        return Err(ApiError::TooManyEvents);
    }
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO events (id, name, group_name, observer_channel, host_team_id, host_team_name, starts_at, ends_at, created_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(id)
    .bind(&name)
    .bind(&group_name)
    .bind(&observer_channel)
    .bind(team_id)
    .bind(&ctx.team.name)
    .bind(starts_at)
    .bind(ends_at)
    .bind(account.id)
    .execute(&mut *tx)
    .await?;
    insert_first_group(&mut tx, id, &name, &group_name).await?;
    tx.commit().await?;
    tracing::info!(event = %group_name, host = %ctx.team.slug, %starts_at, %ends_at, by = %account.email, "event created");
    let details = Details::new().time(Detail::StartsAt, starts_at).time(Detail::EndsAt, ends_at);
    audit::record(&state.db, audit::Actor::Account(&account), AuditAction::EventCreated, Target::in_team(&ctx.team, &name), details).await;
    // Live at once when it starts now; otherwise the pass only wakes the scheduler.
    let synced = apply_change(&state).await;
    Ok((StatusCode::CREATED, Json(created_view(id, &group_name, starts_at, ends_at, synced))))
}

fn created_view(id: Uuid, group_name: &str, starts_at: OffsetDateTime, ends_at: OffsetDateTime, synced: bool) -> Value {
    json!({
        "id": id,
        "group_name": group_name,
        "starts_at": rfc3339(starts_at),
        "ends_at": rfc3339(ends_at),
        "synced": synced,
    })
}

/// What a new event is called.
#[derive(Debug, PartialEq, Eq)]
struct NewEventNames {
    /// Its name, spaces tidied.
    name: String,
    /// Its channel: the TAK group of its first group.
    channel: String,
    /// What to answer when that channel was given before: the organiser must change the
    /// event's name, or the channel name they chose themselves.
    taken: ApiError,
}

/// The name of a new event and its channel, `evt-<name part>-<YYMMDD>`.
///
/// The form proposes the channel and its organiser confirms it: the name part comes as they
/// left it, and the date is their local day, which the server only checks against the start
/// it stores in UTC. Without them the name part is the slug of the event's name and the
/// date the day of the start in UTC.
fn event_names(raw: &str, starts_at: OffsetDateTime, choice: &ChannelChoice) -> ApiResult<NewEventNames> {
    let name = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if !(2..=60).contains(&name.chars().count()) || name.chars().any(char::is_control) {
        return Err(ApiError::InvalidInput);
    }
    let date = match choice.channel_date.as_deref() {
        Some(day) => parse_channel_date(day).filter(|d| channel_date_fits(*d, starts_at)).ok_or(ApiError::InvalidChannelDate)?,
        None => starts_at.to_offset(time::UtcOffset::UTC).date(),
    };
    let proposed = event_channel(&name, date);
    let (channel, taken) = match choice.channel_name.as_deref() {
        Some(part) => {
            let channel = event_channel_of_part(part, date).ok_or(ApiError::InvalidChannelName)?;
            // Left as proposed, it is the event's name that must change.
            let taken = if proposed.as_deref() == Some(&channel) { ApiError::EventNameTaken } else { ApiError::ChannelNameTaken };
            (channel, taken)
        }
        None => (proposed.ok_or(ApiError::InvalidEventName)?, ApiError::EventNameTaken),
    };
    Ok(NewEventNames { name, channel, taken })
}

/// Takes the channel of a new event for good, or refuses with `taken` a name that was given
/// before, to an event that is over as well: its missions and files would go to the new one.
/// Undone with the transaction if the event is not created after all.
async fn take_channel(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>, channel: &str, taken: ApiError) -> ApiResult<()> {
    if channels::register(tx, channel).await? {
        Ok(())
    } else {
        Err(taken)
    }
}

/// Takes the two channels of a new event for good: its own, which is its first group's, and
/// the one of its observers' files, which it returns. Both are refused with `taken` when
/// given before (see [`take_channel`]).
async fn take_channels(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>, channel: &str, taken: ApiError) -> ApiResult<String> {
    let observers = observer_channel(channel).ok_or(ApiError::InvalidChannelName)?;
    take_channel(tx, channel, taken).await?;
    take_channel(tx, &observers, taken).await?;
    Ok(observers)
}

/// Creates the first group of a new event: it bears the event's name and its channel is the
/// event's. A team nobody placed is in it.
async fn insert_first_group(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    event_id: Uuid,
    name: &str,
    channel: &str,
) -> ApiResult<()> {
    sqlx::query("INSERT INTO event_groups (id, event_id, name, channel, position) VALUES ($1, $2, $3, $4, 0)")
        .bind(Uuid::new_v4())
        .bind(event_id)
        .bind(name)
        .bind(channel)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// An event as seen from a team.
struct EventContext {
    ctx: TeamContext,
    relation: Relation,
    event: EventRow,
}

impl EventContext {
    /// Refuses unless the team hosts the event and the caller may do `action` in it.
    fn require_host(&self, action: Action) -> ApiResult<()> {
        // The event is visible to the caller, so "forbidden" tells them nothing new.
        if self.relation == Relation::Host {
            self.ctx.require(action)
        } else {
            Err(ApiError::Forbidden)
        }
    }
}

/// Loads an event for the team the caller acts for. An event the team is not concerned by,
/// or that the caller may not see, answers "not found".
async fn event_context(state: &SharedState, team_id: Uuid, event_id: Uuid, account: &Account) -> ApiResult<EventContext> {
    let ctx = team_context(state, team_id, account).await?;
    if !can(ctx.actor, Action::ViewEvents) {
        return Err(ApiError::NotFound);
    }
    let row: Option<EventForTeam> = sqlx::query_as(concat!(
        "SELECT p.status AS participation, ",
        event_columns!(),
        " FROM events e LEFT JOIN event_teams p ON p.event_id = e.id AND p.team_id = $2 WHERE e.id = $1"
    ))
    .bind(event_id)
    .bind(team_id)
    .fetch_optional(&state.db)
    .await?;
    let EventForTeam { participation, event } = row.ok_or(ApiError::NotFound)?;
    let relation = if event.host_team_id == Some(team_id) {
        Relation::Host
    } else {
        participation.as_deref().and_then(Relation::of_status).ok_or(ApiError::NotFound)?
    };
    if relation == Relation::Invited && !can(ctx.actor, Action::ViewEventInvitations) {
        return Err(ApiError::NotFound);
    }
    Ok(EventContext { ctx, relation, event })
}

/// Reads an event again inside a transaction, locked, so the checks that follow hold until
/// the commit.
async fn lock_event(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>, event_id: Uuid) -> ApiResult<EventRow> {
    let event: Option<EventRow> =
        sqlx::query_as(concat!("SELECT ", event_columns!(), " FROM events e WHERE e.id = $1 FOR UPDATE"))
            .bind(event_id)
            .fetch_optional(&mut **tx)
            .await?;
    event.ok_or(ApiError::NotFound)
}

async fn participation(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    event_id: Uuid,
    team_id: Uuid,
) -> ApiResult<Option<Participation>> {
    let status: Option<(String,)> = sqlx::query_as("SELECT status FROM event_teams WHERE event_id = $1 AND team_id = $2")
        .bind(event_id)
        .bind(team_id)
        .fetch_optional(&mut **tx)
        .await?;
    Ok(status.and_then(|(s,)| Participation::parse(&s)))
}

/// What a change of participation did.
struct ParticipationChanged {
    event: EventRow,
    /// The participation the team had.
    previous: Option<Participation>,
    /// The group the team was placed in, or that it observes, when the organisers chose it
    /// while inviting it.
    placed: Option<Placed>,
}

/// Applies one change to a team's participation, under the rule of
/// `events::next_participation`. `place` is where the organisers put a team they invite or
/// assign; a team that declines, leaves or is removed loses its placement and those of its
/// accesses, so nothing of them comes back if it is invited again.
async fn change_participation(
    state: &SharedState,
    event_id: Uuid,
    team_id: Uuid,
    change: ParticipationChange,
    place: Option<Placement>,
    by: &Account,
) -> ApiResult<ParticipationChanged> {
    let now = clock_now();
    let mut tx = state.db.begin().await?;
    let event = lock_event(&mut tx, event_id).await?;
    let current = participation(&mut tx, event_id, team_id).await?;
    let next = next_participation(event.phase(now), current, change)?;
    let mut placed = None;
    if matches!(change, ParticipationChange::Invite | ParticipationChange::Assign) {
        // A team an administrator puts in an event has nothing to answer: the administrator
        // stands as the one who invited it and as the one who said yes.
        let assigned = change == ParticipationChange::Assign;
        sqlx::query(
            "INSERT INTO event_teams (event_id, team_id, status, invited_by, invited_at, answered_by, answered_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7)
             ON CONFLICT (event_id, team_id) DO UPDATE
                SET status = EXCLUDED.status, invited_by = EXCLUDED.invited_by, invited_at = EXCLUDED.invited_at,
                    answered_by = EXCLUDED.answered_by, answered_at = EXCLUDED.answered_at",
        )
        .bind(event_id)
        .bind(team_id)
        .bind(next.as_str())
        .bind(by.id)
        .bind(now)
        .bind(assigned.then_some(by.id))
        .bind(assigned.then_some(now))
        .execute(&mut *tx)
        .await?;
        if let Some(placement) = place {
            placed = Some(store_team_placement(&mut tx, event_id, team_id, placement, by).await?);
        }
    } else {
        sqlx::query(
            "UPDATE event_teams SET status = $3, answered_by = $4, answered_at = $5 WHERE event_id = $1 AND team_id = $2",
        )
        .bind(event_id)
        .bind(team_id)
        .bind(next.as_str())
        .bind(by.id)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        if matches!(next, Participation::Declined | Participation::Left | Participation::Removed) {
            forget_placements(&mut tx, event_id, team_id).await?;
        }
    }
    tx.commit().await?;
    Ok(ParticipationChanged { event, previous: current, placed })
}

/// Deletes the placement of a team in an event and those of its accesses.
async fn forget_placements(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>, event_id: Uuid, team_id: Uuid) -> ApiResult<()> {
    sqlx::query(
        "DELETE FROM event_placements
          WHERE event_id = $1 AND (team_id = $2 OR access_id IN (SELECT id FROM tak_accesses WHERE team_id = $2))",
    )
    .bind(event_id)
    .bind(team_id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

#[derive(Deserialize)]
pub struct InviteTeamBody {
    team_id: Uuid,
    /// Where the organisers put the team. Missing: in the first group.
    #[serde(default)]
    placement: Option<PlacementBody>,
}

/// Where a team or an access is placed: `{"role": "player", "group_id": …}` for a group of
/// the event, `{"role": "observer"}` among the observers.
#[derive(Deserialize)]
pub struct PlacementBody {
    role: String,
    #[serde(default)]
    group_id: Option<Uuid>,
}

impl PlacementBody {
    fn placement(&self) -> ApiResult<Placement> {
        Placement::from_row(&self.role, self.group_id).ok_or(ApiError::InvalidInput)
    }
}

fn chosen_placement(body: &Option<PlacementBody>) -> ApiResult<Option<Placement>> {
    body.as_ref().map(PlacementBody::placement).transpose()
}

/// `POST /api/teams/{id}/events/{event_id}/teams`: a leader of the host invites a team.
pub async fn invite_team(
    State(state): State<SharedState>,
    CurrentAccount(account): CurrentAccount,
    Path((team_id, event_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<InviteTeamBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let ec = event_context(&state, team_id, event_id, &account).await?;
    ec.require_host(Action::ManageEvent)?;
    ec.ctx.team.require_active()?;
    if body.team_id == team_id {
        return Err(ApiError::TeamAlreadyInEvent);
    }
    // Only an active team can be invited, and not a virtual one, which nobody could answer
    // for; any other does not exist for the caller.
    let invited: Option<(String,)> = sqlx::query_as("SELECT name FROM teams WHERE id = $1 AND status = 'active' AND NOT is_virtual")
        .bind(body.team_id)
        .fetch_optional(&state.db)
        .await?;
    let (invited_name,) = invited.ok_or(ApiError::NotFound)?;
    let place = chosen_placement(&body.placement)?;
    let ParticipationChanged { event, placed, .. } =
        change_participation(&state, event_id, body.team_id, ParticipationChange::Invite, place, &account).await?;
    tracing::info!(event = %event.group_name, team = %invited_name, by = %account.email, "team invited to an event");
    let details = placement_details(Details::new().text(Detail::OtherTeam, &invited_name), placed.as_ref());
    audit::record(&state.db, audit::Actor::Account(&account), AuditAction::EventTeamInvited, event_target(&event), details).await;
    let to = Recipients::Teams(vec![body.team_id]);
    notify(&state, Notice::new(Template::EventInvitation, event, to).about(&invited_name));
    let placement = placed.map(|p| placement_json(p.placement));
    Ok((StatusCode::CREATED, Json(json!({ "team_id": body.team_id, "name": invited_name, "placement": placement }))))
}

/// `DELETE /api/teams/{id}/events/{event_id}/teams/{other_team_id}`: a leader of the host
/// withdraws an invitation or takes a participating team out. The team loses the event's
/// group at once.
pub async fn remove_team(
    State(state): State<SharedState>,
    CurrentAccount(account): CurrentAccount,
    Path((team_id, event_id, other_team_id)): Path<(Uuid, Uuid, Uuid)>,
) -> ApiResult<Json<Value>> {
    let ec = event_context(&state, team_id, event_id, &account).await?;
    ec.require_host(Action::ManageEvent)?;
    let other: Option<(String,)> =
        sqlx::query_as("SELECT name FROM teams WHERE id = $1").bind(other_team_id).fetch_optional(&state.db).await?;
    let (other_name,) = other.ok_or(ApiError::NotFound)?;
    let ParticipationChanged { event, previous, .. } =
        change_participation(&state, event_id, other_team_id, ParticipationChange::Remove, None, &account).await?;
    tracing::info!(event = %event.group_name, team = %other_name, by = %account.email, "team removed from an event");
    let details = Details::new().text(Detail::OtherTeam, &other_name);
    audit::record(&state.db, audit::Actor::Account(&account), AuditAction::EventTeamRemoved, event_target(&event), details).await;
    let synced = if previous == Some(Participation::Accepted) { apply_change(&state).await } else { true };
    let to = Recipients::Teams(vec![other_team_id]);
    notify(&state, Notice::new(Template::EventTeamRemoved, event, to).about(&other_name));
    Ok(Json(json!({ "synced": synced })))
}

#[derive(Deserialize)]
pub struct AnswerEventBody {
    accept: bool,
}

/// `POST /api/teams/{id}/events/{event_id}/answer`: a leader of an invited team accepts or
/// declines. On acceptance the team's accounts join the group at once if the event runs.
pub async fn answer_event(
    State(state): State<SharedState>,
    CurrentAccount(account): CurrentAccount,
    Path((team_id, event_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<AnswerEventBody>,
) -> ApiResult<Json<Value>> {
    let ec = event_context(&state, team_id, event_id, &account).await?;
    ec.ctx.require(Action::AnswerEventInvitation)?;
    if ec.relation == Relation::Host {
        return Err(ApiError::EventInvitationNotPending);
    }
    let change = if body.accept {
        // A team that is not active has no group to add the event's to.
        ec.ctx.team.require_active()?;
        ParticipationChange::Accept
    } else {
        ParticipationChange::Decline
    };
    let ParticipationChanged { event, .. } = change_participation(&state, event_id, team_id, change, None, &account).await?;
    tracing::info!(event = %event.group_name, team = %ec.ctx.team.slug, accept = body.accept, by = %account.email, "event invitation answered");
    // Recorded on the team that answers, which is the one the caller acted for.
    let action = if body.accept { AuditAction::EventInvitationAccepted } else { AuditAction::EventInvitationDeclined };
    audit::record(&state.db, audit::Actor::Account(&account), action, Target::in_team(&ec.ctx.team, &event.name), Details::new()).await;
    let synced = if body.accept { apply_change(&state).await } else { true };
    let template = if body.accept { Template::EventAccepted } else { Template::EventDeclined };
    let to = event.organizers();
    // The organisers are told where the team that answers stands, not where they stand.
    notify(&state, Notice::new(template, event, to).about(&ec.ctx.team.name).channel_of(team_id));
    Ok(Json(json!({ "accepted": body.accept, "synced": synced })))
}

/// `POST /api/teams/{id}/events/{event_id}/leave`: a leader makes their team leave an event
/// it had accepted. The team stops seeing the others, and being seen, at once.
pub async fn leave_event(
    State(state): State<SharedState>,
    CurrentAccount(account): CurrentAccount,
    Path((team_id, event_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Value>> {
    let ec = event_context(&state, team_id, event_id, &account).await?;
    ec.ctx.require(Action::AnswerEventInvitation)?;
    if ec.relation == Relation::Host {
        // The host cannot leave its own event: it ends or cancels it.
        return Err(ApiError::Forbidden);
    }
    let ParticipationChanged { event, .. } =
        change_participation(&state, event_id, team_id, ParticipationChange::Leave, None, &account).await?;
    tracing::info!(event = %event.group_name, team = %ec.ctx.team.slug, by = %account.email, "team left an event");
    audit::record(&state.db, audit::Actor::Account(&account), AuditAction::EventLeft, Target::in_team(&ec.ctx.team, &event.name), Details::new()).await;
    let synced = apply_change(&state).await;
    // The leaders of the host, or the administrators when they organise the event.
    let to = event.organizers();
    notify(&state, Notice::new(Template::EventLeft, event, to).about(&ec.ctx.team.name));
    Ok(Json(json!({ "synced": synced })))
}

#[derive(Deserialize)]
pub struct UpdateEventBody {
    #[serde(default, with = "time::serde::rfc3339::option")]
    starts_at: Option<OffsetDateTime>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    ends_at: Option<OffsetDateTime>,
}

/// `PATCH /api/teams/{id}/events/{event_id}`: a leader of the host changes the dates. Once
/// the event runs only its end can move.
pub async fn update_event(
    State(state): State<SharedState>,
    CurrentAccount(account): CurrentAccount,
    Path((team_id, event_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<UpdateEventBody>,
) -> ApiResult<Json<Value>> {
    let ec = event_context(&state, team_id, event_id, &account).await?;
    ec.require_host(Action::ManageEvent)?;
    reschedule(&state, event_id, body, &account).await.map(Json)
}

/// Changes the dates of an event and tells every team concerned but the caller's.
async fn reschedule(state: &SharedState, event_id: Uuid, body: UpdateEventBody, by: &Account) -> ApiResult<Value> {
    let now = clock_now();
    let mut tx = state.db.begin().await?;
    let mut event = lock_event(&mut tx, event_id).await?;
    let (starts_at, ends_at) =
        changed_event_dates((event.starts_at, event.ends_at), event.cancelled_at, body.starts_at, body.ends_at, now)?;
    let changed = (starts_at, ends_at) != (event.starts_at, event.ends_at);
    if changed {
        sqlx::query("UPDATE events SET starts_at = $2, ends_at = $3 WHERE id = $1")
            .bind(event_id)
            .bind(starts_at)
            .bind(ends_at)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    let mut synced = true;
    if changed {
        event.starts_at = starts_at;
        event.ends_at = ends_at;
        tracing::info!(event = %event.group_name, %starts_at, %ends_at, by = %by.email, "event dates changed");
        let details = Details::new().time(Detail::StartsAt, starts_at).time(Detail::EndsAt, ends_at);
        audit::record(&state.db, audit::Actor::Account(by), AuditAction::EventRescheduled, event_target(&event), details).await;
        // A start brought back to now takes effect in this pass; any other date wakes the scheduler.
        synced = apply_change(state).await;
        let to = concerned_teams(state, &event, &[Participation::Accepted, Participation::Invited]).await?;
        notify(state, Notice::new(Template::EventRescheduled, event, to).skip(by.id));
    }
    Ok(json!({ "starts_at": rfc3339(starts_at), "ends_at": rfc3339(ends_at), "synced": synced }))
}

/// `POST /api/teams/{id}/events/{event_id}/end`: a leader of the host ends a running event
/// now. The group disappears at once.
pub async fn end_event(
    State(state): State<SharedState>,
    CurrentAccount(account): CurrentAccount,
    Path((team_id, event_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Value>> {
    let ec = event_context(&state, team_id, event_id, &account).await?;
    ec.require_host(Action::ManageEvent)?;
    end_early(&state, event_id, &account).await.map(Json)
}

/// Ends a running event now and tells every team concerned but the caller's.
async fn end_early(state: &SharedState, event_id: Uuid, by: &Account) -> ApiResult<Value> {
    let now = clock_now();
    let mut tx = state.db.begin().await?;
    let mut event = lock_event(&mut tx, event_id).await?;
    let ends_at = end_now(event.starts_at, event.ends_at, event.cancelled_at, now)?;
    sqlx::query("UPDATE events SET ends_at = $2 WHERE id = $1").bind(event_id).bind(ends_at).execute(&mut *tx).await?;
    tx.commit().await?;
    event.ends_at = ends_at;
    tracing::info!(event = %event.group_name, by = %by.email, "event ended early");
    let details = Details::new().time(Detail::EndsAt, ends_at);
    audit::record(&state.db, audit::Actor::Account(by), AuditAction::EventEndedEarly, event_target(&event), details).await;
    let synced = apply_change(state).await;
    let to = concerned_teams(state, &event, &[Participation::Accepted, Participation::Invited]).await?;
    notify(state, Notice::new(Template::EventEndedEarly, event, to).skip(by.id));
    Ok(json!({ "ends_at": rfc3339(ends_at), "synced": synced }))
}

/// What an audit entry about an event points at: the event, in its host team.
pub(crate) fn event_target(event: &EventRow) -> Target {
    match event.host_team_id {
        Some(host) => Target::in_team_named(host, event.host_team_name.as_deref().unwrap_or_default(), &event.name),
        None => Target::object(&event.name),
    }
}

/// Who calls an event off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CancelReason {
    Host,
    Admin,
    HostDeleted,
}

impl CancelReason {
    fn as_str(self) -> &'static str {
        match self {
            CancelReason::Host => "host",
            CancelReason::Admin => "admin",
            CancelReason::HostDeleted => "host_deleted",
        }
    }
}

/// Cancels an event that is not over, tells the teams concerned, and removes its group.
async fn cancel(state: &SharedState, event_id: Uuid, reason: CancelReason, by: &Account) -> ApiResult<bool> {
    let now = clock_now();
    let mut tx = state.db.begin().await?;
    let mut event = lock_event(&mut tx, event_id).await?;
    if !event.phase(now).is_open() {
        return Err(ApiError::EventClosed);
    }
    sqlx::query("UPDATE events SET cancelled_at = $2, cancel_reason = $3 WHERE id = $1")
        .bind(event_id)
        .bind(now)
        .bind(reason.as_str())
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    event.cancelled_at = Some(now);
    tracing::info!(event = %event.group_name, reason = reason.as_str(), by = %by.email, "event cancelled");
    let details = Details::new().text(Detail::Reason, reason.as_str());
    audit::record(&state.db, audit::Actor::Account(by), AuditAction::EventCancelled, event_target(&event), details).await;
    let synced = apply_change(state).await;
    let to = concerned_teams(state, &event, &[Participation::Accepted, Participation::Invited]).await?;
    notify(state, Notice::new(Template::EventCancelled, event, to).skip(by.id));
    Ok(synced)
}

/// `POST /api/teams/{id}/events/{event_id}/cancel`: a leader of the host calls the event off.
pub async fn cancel_event(
    State(state): State<SharedState>,
    CurrentAccount(account): CurrentAccount,
    Path((team_id, event_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Value>> {
    let ec = event_context(&state, team_id, event_id, &account).await?;
    ec.require_host(Action::CancelEvent)?;
    // An administrator who is not a leader of the host acts as an administrator.
    let reason = if can(ec.ctx.actor, Action::ManageEvent) { CancelReason::Host } else { CancelReason::Admin };
    let synced = cancel(&state, event_id, reason, &account).await?;
    Ok(Json(json!({ "synced": synced })))
}

/// `GET /api/admin/events`: every event, with its whole invitation list.
pub async fn admin_list_events(State(state): State<SharedState>, AdminAccount(account): AdminAccount) -> ApiResult<Json<Value>> {
    let now = clock_now();
    let rows: Vec<EventRow> =
        sqlx::query_as(concat!("SELECT ", event_columns!(), " FROM events e ORDER BY e.created_at DESC LIMIT 500"))
            .fetch_all(&state.db)
            .await?;
    let mut events: Vec<(EventRow, Option<Relation>)> = rows.into_iter().map(|e| (e, None)).collect();
    sort_events(&mut events, now);
    let admin = Actor::on_platform(true);
    Ok(Json(json!({ "events": views(&state, &events, None, &account, admin, now).await? })))
}

/// `GET /api/admin/events/{id}`: one event, as the administration area lists it.
pub async fn admin_get_event(
    State(state): State<SharedState>,
    AdminAccount(account): AdminAccount,
    Path(event_id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let event = event_row(&state, event_id).await?;
    let admin = Actor::on_platform(true);
    let mut view = views(&state, &[(event, None)], None, &account, admin, clock_now()).await?;
    Ok(Json(view.remove(0)))
}

/// `POST /api/admin/events/{id}/cancel`: an administrator calls an event off, whoever
/// organises it. There is no approval of events.
pub async fn admin_cancel_event(
    State(state): State<SharedState>,
    AdminAccount(admin): AdminAccount,
    Path(event_id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let actor = Actor::on_platform(true);
    if !can(actor, Action::CancelEvent) {
        return Err(ApiError::Forbidden);
    }
    let synced = cancel(&state, event_id, CancelReason::Admin, &admin).await?;
    Ok(Json(json!({ "synced": synced })))
}

// ------------------------------------------------------------- events of the administrators

#[derive(Deserialize)]
pub struct AdminCreateEventBody {
    name: String,
    /// Missing: the event starts now.
    #[serde(default, with = "time::serde::rfc3339::option")]
    starts_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339")]
    ends_at: OffsetDateTime,
    /// Teams that take part from the start; more can be added later.
    #[serde(default)]
    team_ids: Vec<Uuid>,
    #[serde(flatten)]
    channel: ChannelChoice,
}

/// Refuses unless the caller may organise events.
fn require_organizer() -> ApiResult<()> {
    let actor = Actor::on_platform(true);
    if can(actor, Action::OrganizeEvent) {
        Ok(())
    } else {
        Err(ApiError::Forbidden)
    }
}

/// Loads an event the administrators organise. One hosted by a team is run by that team:
/// an administrator can only cancel it.
async fn organized_event(state: &SharedState, event_id: Uuid) -> ApiResult<EventRow> {
    let event: Option<EventRow> = sqlx::query_as(concat!("SELECT ", event_columns!(), " FROM events e WHERE e.id = $1"))
        .bind(event_id)
        .fetch_optional(&state.db)
        .await?;
    let event = event.ok_or(ApiError::NotFound)?;
    if event.organized_by_admin() {
        Ok(event)
    } else {
        Err(ApiError::Forbidden)
    }
}

/// The name of an active team; any other is not found.
async fn active_team_name(state: &SharedState, team_id: Uuid) -> ApiResult<String> {
    let team: Option<(String,)> = sqlx::query_as("SELECT name FROM teams WHERE id = $1 AND status = 'active'")
        .bind(team_id)
        .fetch_optional(&state.db)
        .await?;
    team.map(|(name,)| name).ok_or(ApiError::NotFound)
}

/// What is recorded and sent once a team is put in an event by an administrator, in the
/// group they chose when they chose one.
async fn after_assignment(
    state: &SharedState,
    event: &EventRow,
    team_id: Uuid,
    team_name: &str,
    placed: Option<&Placed>,
    by: &Account,
) {
    tracing::info!(event = %event.group_name, team = %team_name, by = %by.email, "team put in an event by an administrator");
    // Recorded on the team: it is the one whose accounts get the event's group.
    let target = Target::in_team_named(team_id, team_name, &event.name);
    let details = placement_details(Details::new(), placed);
    audit::record(&state.db, audit::Actor::Account(by), AuditAction::EventTeamAssigned, target, details).await;
    notify(state, Notice::new(Template::EventAssigned, event.clone(), Recipients::Teams(vec![team_id])).about(team_name));
}

/// `POST /api/admin/events`: an administrator organises an event and puts teams in it. No
/// team hosts it; the teams take part at once, without an invitation to answer.
pub async fn admin_create_event(
    State(state): State<SharedState>,
    AdminAccount(admin): AdminAccount,
    Json(body): Json<AdminCreateEventBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    require_organizer()?;
    let now = clock_now();
    let (starts_at, ends_at) = new_event_dates(body.starts_at, body.ends_at, now)?;
    let NewEventNames { name, channel: group_name, taken } = event_names(&body.name, starts_at, &body.channel)?;
    let mut team_ids = body.team_ids;
    team_ids.sort();
    team_ids.dedup();

    let mut tx = state.db.begin().await?;
    let observer_channel = take_channels(&mut tx, &group_name, taken).await?;
    // Every team named must be active, and stays so until the commit.
    let teams: Vec<(Uuid, String)> =
        sqlx::query_as("SELECT id, name FROM teams WHERE id = ANY($1) AND status = 'active' ORDER BY lower(name), id FOR SHARE")
            .bind(&team_ids)
            .fetch_all(&mut *tx)
            .await?;
    if teams.len() != team_ids.len() {
        return Err(ApiError::NotFound);
    }
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO events (id, name, group_name, observer_channel, organizer, starts_at, ends_at, created_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(id)
    .bind(&name)
    .bind(&group_name)
    .bind(&observer_channel)
    .bind(ORGANIZED_BY_ADMIN)
    .bind(starts_at)
    .bind(ends_at)
    .bind(admin.id)
    .execute(&mut *tx)
    .await?;
    insert_first_group(&mut tx, id, &name, &group_name).await?;
    sqlx::query(
        "INSERT INTO event_teams (event_id, team_id, status, invited_by, invited_at, answered_by, answered_at)
         SELECT $1, t, $3, $4, $5, $4, $5 FROM unnest($2::uuid[]) AS t",
    )
    .bind(id)
    .bind(&team_ids)
    .bind(Participation::Accepted.as_str())
    .bind(admin.id)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    let event: EventRow = sqlx::query_as(concat!("SELECT ", event_columns!(), " FROM events e WHERE e.id = $1"))
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;

    let count = teams.len();
    tracing::info!(event = %group_name, teams = count, %starts_at, %ends_at, by = %admin.email, "event organised by an admin");
    let details = Details::new().time(Detail::StartsAt, starts_at).time(Detail::EndsAt, ends_at);
    audit::record(&state.db, audit::Actor::Account(&admin), AuditAction::EventCreated, Target::object(&name), details).await;
    for (team_id, team_name) in &teams {
        after_assignment(&state, &event, *team_id, team_name, None, &admin).await;
    }
    // Live at once when it starts now; otherwise the pass only wakes the scheduler.
    let synced = apply_change(&state).await;
    Ok((StatusCode::CREATED, Json(created_view(id, &group_name, starts_at, ends_at, synced))))
}

/// `POST /api/admin/events/{id}/teams`: an administrator puts an active team in an event
/// they organise. It takes part at once: if the event runs, its accounts get the group now.
pub async fn admin_assign_team(
    State(state): State<SharedState>,
    AdminAccount(admin): AdminAccount,
    Path(event_id): Path<Uuid>,
    Json(body): Json<InviteTeamBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    require_organizer()?;
    organized_event(&state, event_id).await?;
    let team_name = active_team_name(&state, body.team_id).await?;
    let place = chosen_placement(&body.placement)?;
    let ParticipationChanged { event, placed, .. } =
        change_participation(&state, event_id, body.team_id, ParticipationChange::Assign, place, &admin).await?;
    after_assignment(&state, &event, body.team_id, &team_name, placed.as_ref(), &admin).await;
    let synced = apply_change(&state).await;
    let placement = placed.map(|p| placement_json(p.placement));
    Ok((
        StatusCode::CREATED,
        Json(json!({ "team_id": body.team_id, "name": team_name, "placement": placement, "synced": synced })),
    ))
}

/// `DELETE /api/admin/events/{id}/teams/{team_id}`: an administrator takes a team out of an
/// event they organise. The team loses the event's group at once.
pub async fn admin_remove_team(
    State(state): State<SharedState>,
    AdminAccount(admin): AdminAccount,
    Path((event_id, team_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Value>> {
    require_organizer()?;
    organized_event(&state, event_id).await?;
    let team: Option<(String,)> =
        sqlx::query_as("SELECT name FROM teams WHERE id = $1").bind(team_id).fetch_optional(&state.db).await?;
    let (team_name,) = team.ok_or(ApiError::NotFound)?;
    let ParticipationChanged { event, previous, .. } =
        change_participation(&state, event_id, team_id, ParticipationChange::Remove, None, &admin).await?;
    tracing::info!(event = %event.group_name, team = %team_name, by = %admin.email, "team taken out of an event by an admin");
    let target = Target::in_team_named(team_id, &team_name, &event.name);
    audit::record(&state.db, audit::Actor::Account(&admin), AuditAction::EventTeamRemoved, target, Details::new()).await;
    let synced = if previous == Some(Participation::Accepted) { apply_change(&state).await } else { true };
    let to = Recipients::Teams(vec![team_id]);
    notify(&state, Notice::new(Template::EventTeamRemoved, event, to).about(&team_name));
    Ok(Json(json!({ "synced": synced })))
}

/// `PATCH /api/admin/events/{id}`: an administrator changes the dates of an event they
/// organise. Once it runs only its end can move.
pub async fn admin_update_event(
    State(state): State<SharedState>,
    AdminAccount(admin): AdminAccount,
    Path(event_id): Path<Uuid>,
    Json(body): Json<UpdateEventBody>,
) -> ApiResult<Json<Value>> {
    require_organizer()?;
    organized_event(&state, event_id).await?;
    reschedule(&state, event_id, body, &admin).await.map(Json)
}

/// `POST /api/admin/events/{id}/end`: an administrator ends an event they organise now.
pub async fn admin_end_event(
    State(state): State<SharedState>,
    AdminAccount(admin): AdminAccount,
    Path(event_id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    require_organizer()?;
    organized_event(&state, event_id).await?;
    end_early(&state, event_id, &admin).await.map(Json)
}

// ------------------------------------------------------- groups and placements: changes

/// A placement as it was stored: the group it names, when it names one.
struct Placed {
    placement: Placement,
    group: Option<GroupRow>,
}

impl Placed {
    /// How an e-mail says it of a single access.
    fn said(&self) -> AccessPlace {
        match &self.group {
            Some(group) => AccessPlace::Group { name: group.name.clone(), channel: group.channel.clone() },
            None => AccessPlace::Observer,
        }
    }
}

/// What the audit log keeps of a placement: player or observer, and in which group.
fn placement_details(details: Details, placed: Option<&Placed>) -> Details {
    let Some(placed) = placed else { return details };
    let details = details.text(Detail::Placement, placed.placement.role());
    match &placed.group {
        Some(group) => details.text(Detail::Group, &group.name).text(Detail::Channel, &group.channel),
        None => details,
    }
}

/// Reads an event inside a transaction, locked, and refuses one that is over: groups and
/// placements change at any time while the event is open, before or during it. The lock
/// also puts the changes to one event in a row, so the checks on its groups hold.
async fn lock_open_event(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>, event_id: Uuid) -> ApiResult<(EventRow, EventPhase)> {
    let event = lock_event(tx, event_id).await?;
    let phase = event.phase(clock_now());
    if phase.is_open() {
        Ok((event, phase))
    } else {
        Err(ApiError::EventClosed)
    }
}

/// The groups of an event, the first one first.
async fn groups_of(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>, event_id: Uuid) -> ApiResult<Vec<GroupRow>> {
    let groups = sqlx::query_as(
        "SELECT id, event_id, name, channel, position FROM event_groups WHERE event_id = $1 ORDER BY position, created_at, id",
    )
    .bind(event_id)
    .fetch_all(&mut **tx)
    .await?;
    Ok(groups)
}

/// Checks a placement against the event: a group must be one of its own.
async fn checked_placement(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    event_id: Uuid,
    placement: Placement,
) -> ApiResult<Placed> {
    let group = match placement {
        Placement::Observer => None,
        Placement::Group(id) => {
            let group = groups_of(tx, event_id).await?.into_iter().find(|g| g.id == id);
            Some(group.ok_or(ApiError::NotFound)?)
        }
    };
    Ok(Placed { placement, group })
}

/// Writes where a team stands in an event, in place of where it stood.
async fn store_team_placement(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    event_id: Uuid,
    team_id: Uuid,
    placement: Placement,
    by: &Account,
) -> ApiResult<Placed> {
    let placed = checked_placement(tx, event_id, placement).await?;
    sqlx::query(
        "INSERT INTO event_placements (id, event_id, team_id, role, group_id, placed_by)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (event_id, team_id) WHERE team_id IS NOT NULL DO UPDATE
            SET role = EXCLUDED.role, group_id = EXCLUDED.group_id, placed_by = EXCLUDED.placed_by, placed_at = now()",
    )
    .bind(Uuid::new_v4())
    .bind(event_id)
    .bind(team_id)
    .bind(placement.role())
    .bind(placed.group.as_ref().map(|g| g.id))
    .bind(by.id)
    .execute(&mut **tx)
    .await?;
    Ok(placed)
}

#[derive(Deserialize)]
pub struct CreateGroupBody {
    /// The display name: 1 to 40 characters, unique within the event.
    name: String,
    /// The name part of the channel, after the event's channel: lowercase letters, digits
    /// and single dashes, 12 at most. Missing: the slug of the display name.
    #[serde(default)]
    channel_name: Option<String>,
}

/// Adds a group to an event that is not over. Its channel is taken for good.
async fn add_group(state: &SharedState, event_id: Uuid, body: CreateGroupBody, by: &Account) -> ApiResult<Value> {
    let name = group_display_name(&body.name).ok_or(ApiError::InvalidGroupName)?;
    let mut tx = state.db.begin().await?;
    let (event, _) = lock_open_event(&mut tx, event_id).await?;
    let groups = groups_of(&mut tx, event_id).await?;
    if groups.len() >= MAX_EVENT_GROUPS {
        return Err(ApiError::TooManyEventGroups);
    }
    if groups.iter().any(|g| same_group_name(&g.name, &name)) {
        return Err(ApiError::GroupNameTaken);
    }
    // The channel of the event is the one of its first group.
    let of_event = groups.first().map_or(event.group_name.as_str(), |g| g.channel.as_str());
    let channel = match body.channel_name.as_deref() {
        Some(part) => group_channel_of_part(of_event, part),
        None => group_channel(of_event, &name),
    };
    let channel = channel.ok_or(ApiError::InvalidChannelName)?;
    if !channels::register(&mut tx, &channel).await? {
        return Err(ApiError::ChannelNameTaken);
    }
    let id = Uuid::new_v4();
    let position = groups.last().map_or(0, |g| g.position + 1);
    sqlx::query("INSERT INTO event_groups (id, event_id, name, channel, position) VALUES ($1, $2, $3, $4, $5)")
        .bind(id)
        .bind(event_id)
        .bind(&name)
        .bind(&channel)
        .bind(position)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    tracing::info!(event = %event.group_name, group = %channel, by = %by.email, "group added to an event");
    let details = Details::new().text(Detail::Group, &name).text(Detail::Channel, &channel);
    audit::record(&state.db, audit::Actor::Account(by), AuditAction::EventGroupCreated, event_target(&event), details).await;
    // Nobody is in it yet, but the observers of a running event watch it from now on.
    let synced = apply_change(state).await;
    Ok(json!({ "id": id, "name": name, "channel": channel, "position": position, "synced": synced }))
}

#[derive(Deserialize)]
pub struct RenameGroupBody {
    name: String,
}

/// Changes the display name of a group. Its channel stays: missions, points and files may
/// already hang on it.
async fn rename_group(
    state: &SharedState,
    event_id: Uuid,
    group_id: Uuid,
    body: RenameGroupBody,
    by: &Account,
) -> ApiResult<Value> {
    let name = group_display_name(&body.name).ok_or(ApiError::InvalidGroupName)?;
    let mut tx = state.db.begin().await?;
    let (event, _) = lock_open_event(&mut tx, event_id).await?;
    let groups = groups_of(&mut tx, event_id).await?;
    let group = groups.iter().find(|g| g.id == group_id).ok_or(ApiError::NotFound)?;
    if groups.iter().any(|g| g.id != group_id && same_group_name(&g.name, &name)) {
        return Err(ApiError::GroupNameTaken);
    }
    let changed = group.name != name;
    if changed {
        sqlx::query("UPDATE event_groups SET name = $2 WHERE id = $1").bind(group_id).bind(&name).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    if changed {
        tracing::info!(event = %event.group_name, group = %group.channel, by = %by.email, "group of an event renamed");
        let details = Details::new().text(Detail::Group, &name).text(Detail::Channel, &group.channel);
        audit::record(&state.db, audit::Actor::Account(by), AuditAction::EventGroupRenamed, event_target(&event), details).await;
    }
    let synced = apply_change(state).await;
    Ok(json!({ "id": group_id, "name": name, "channel": group.channel, "synced": synced }))
}

/// Deletes a group, at any time while its event is open, never the first. The teams placed
/// in it are back in the first group, the accesses placed in it with their team, and the
/// leaders of the team of each such access are told, as for any access put back with its
/// team. Before the start its channel never existed in TAK Server and its name is free
/// again, unless the organisers already sent it a data package (`crate::event_files`); from
/// the start the name stays taken for good, with whatever hangs on it there.
async fn remove_group(state: &SharedState, event_id: Uuid, group_id: Uuid, by: &Account) -> ApiResult<Value> {
    let mut tx = state.db.begin().await?;
    let event = lock_event(&mut tx, event_id).await?;
    let phase = event.phase(clock_now());
    let groups = groups_of(&mut tx, event_id).await?;
    let index = groups.iter().position(|g| g.id == group_id).ok_or(ApiError::NotFound)?;
    group_deletion(phase, index == 0)?;
    let group = &groups[index];
    let put_back: Vec<PutBack> = sqlx::query_as(concat!(
        "SELECT ",
        access_line_columns!(),
        ", t.name AS team_name
           FROM event_placements p
           JOIN tak_accesses a ON a.id = p.access_id
           LEFT JOIN accounts o ON o.id = a.account_id
           JOIN teams t ON t.id = a.team_id
          WHERE p.group_id = $1
          ORDER BY a.created_at, a.id"
    ))
    .bind(group_id)
    .fetch_all(&mut *tx)
    .await?;
    // The placements in it go with it (`ON DELETE CASCADE`).
    sqlx::query("DELETE FROM event_groups WHERE id = $1").bind(group_id).execute(&mut *tx).await?;
    // A data package sent to it ahead of the start is in TAK Server under its name.
    if group_channel_released(phase) && !event_files::channel_holds_files(&mut tx, &group.channel).await? {
        channels::release(&mut tx, &group.channel).await?;
    }
    tx.commit().await?;
    tracing::info!(event = %event.group_name, group = %group.channel, by = %by.email, "group of an event deleted");
    let details = Details::new().text(Detail::Group, &group.name).text(Detail::Channel, &group.channel);
    audit::record(&state.db, audit::Actor::Account(by), AuditAction::EventGroupDeleted, event_target(&event), details).await;
    let synced = apply_change(state).await;
    for PutBack { access, team_name } in put_back {
        let to = Recipients::Teams(vec![access.team_id]);
        let notice = Notice::new(Template::EventAccessPlaced, event.clone(), to)
            .about(&team_name)
            .access(access.said(), AccessPlace::WithTeam)
            .skip(by.id);
        notify(state, notice);
    }
    Ok(json!({ "synced": synced }))
}

/// An access placed in a group that is being deleted, with the name of its team.
#[derive(sqlx::FromRow)]
struct PutBack {
    #[sqlx(flatten)]
    access: AccessLine,
    team_name: String,
}

#[derive(Deserialize)]
pub struct ObserverWritesBody {
    allowed: bool,
}

/// Lets the observers of an event that is not over write to its groups, or stops it. It is
/// what TeamTAK accepts from a team that observes (`crate::files`): nothing of it is written
/// to TAK Server, which stores what a device sends for every channel switched on there.
async fn change_observer_writes(state: &SharedState, event_id: Uuid, body: ObserverWritesBody, by: &Account) -> ApiResult<Value> {
    let ObserverWritesBody { allowed } = body;
    let mut tx = state.db.begin().await?;
    let (event, _) = lock_open_event(&mut tx, event_id).await?;
    let changed = event.observers_may_write != allowed;
    if changed {
        sqlx::query("UPDATE events SET observers_may_write = $2 WHERE id = $1").bind(event_id).bind(allowed).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    if changed {
        tracing::info!(event = %event.group_name, allowed, by = %by.email, "writes of the observers of an event changed");
        let action = if allowed { AuditAction::EventObserverWritesAllowed } else { AuditAction::EventObserverWritesStopped };
        audit::record(&state.db, audit::Actor::Account(by), action, event_target(&event), Details::new()).await;
    }
    Ok(json!({ "observers_may_write": allowed, "synced": true }))
}

/// Places a team that takes part in an event, or that is invited to it, in a group or
/// among the observers. The host is placed like any other team.
async fn place_team(state: &SharedState, event_id: Uuid, team_id: Uuid, body: PlacementBody, by: &Account) -> ApiResult<Value> {
    let placement = body.placement()?;
    let mut tx = state.db.begin().await?;
    let (event, _) = lock_open_event(&mut tx, event_id).await?;
    let concerned = event.host_team_id == Some(team_id)
        || matches!(participation(&mut tx, event_id, team_id).await?, Some(Participation::Invited | Participation::Accepted));
    if !concerned {
        // A team that declined, left, was removed or was never invited is not in the event.
        return Err(ApiError::NotFound);
    }
    let (team_name,): (String,) =
        sqlx::query_as("SELECT name FROM teams WHERE id = $1").bind(team_id).fetch_one(&mut *tx).await?;
    let placed = store_team_placement(&mut tx, event_id, team_id, placement, by).await?;
    tx.commit().await?;
    tracing::info!(event = %event.group_name, team = %team_name, role = placement.role(), by = %by.email, "team placed in an event");
    let details = placement_details(Details::new().text(Detail::OtherTeam, &team_name), Some(&placed));
    audit::record(&state.db, audit::Actor::Account(by), AuditAction::EventTeamPlaced, event_target(&event), details).await;
    let synced = apply_change(state).await;
    Ok(json!({ "team_id": team_id, "placement": placement_json(placement), "synced": synced }))
}

/// Places a single access apart from its team, in a group or among the observers, or puts
/// it back with its team (`place` is `None`). Only an individual or an external access of a
/// team that takes part: a shared access is its team. The leaders of its team are told.
async fn place_access(
    state: &SharedState,
    event_id: Uuid,
    access_id: Uuid,
    place: Option<Placement>,
    by: &Account,
) -> ApiResult<Value> {
    let mut tx = state.db.begin().await?;
    let (event, _) = lock_open_event(&mut tx, event_id).await?;
    let access: Option<AccessLine> = sqlx::query_as(concat!(
        "SELECT ",
        access_line_columns!(),
        " FROM tak_accesses a LEFT JOIN accounts o ON o.id = a.account_id WHERE a.id = $1"
    ))
    .bind(access_id)
    .fetch_optional(&mut *tx)
    .await?;
    let access = access.ok_or(ApiError::NotFound)?;
    // The accesses of a team that does not take part do not exist for the organisers.
    let takes_part = event.host_team_id == Some(access.team_id)
        || participation(&mut tx, event_id, access.team_id).await? == Some(Participation::Accepted);
    if !takes_part {
        return Err(ApiError::NotFound);
    }
    if access.kind() == AccessKind::Shared {
        return Err(ApiError::SharedAccessFollowsTeam);
    }
    let current: Option<(String, Option<Uuid>)> =
        sqlx::query_as("SELECT role, group_id FROM event_placements WHERE event_id = $1 AND access_id = $2")
            .bind(event_id)
            .bind(access_id)
            .fetch_optional(&mut *tx)
            .await?;
    let current = current.and_then(|(role, group_id)| Placement::from_row(&role, group_id));
    let placed = match place {
        Some(placement) => Some(checked_placement(&mut tx, event_id, placement).await?),
        None => None,
    };
    let changed = current != place;
    match &placed {
        Some(placed) if changed => {
            sqlx::query(
                "INSERT INTO event_placements (id, event_id, access_id, role, group_id, placed_by)
                 VALUES ($1, $2, $3, $4, $5, $6)
                 ON CONFLICT (event_id, access_id) WHERE access_id IS NOT NULL DO UPDATE
                    SET role = EXCLUDED.role, group_id = EXCLUDED.group_id, placed_by = EXCLUDED.placed_by, placed_at = now()",
            )
            .bind(Uuid::new_v4())
            .bind(event_id)
            .bind(access_id)
            .bind(placed.placement.role())
            .bind(placed.group.as_ref().map(|g| g.id))
            .bind(by.id)
            .execute(&mut *tx)
            .await?;
        }
        None if changed => {
            sqlx::query("DELETE FROM event_placements WHERE event_id = $1 AND access_id = $2")
                .bind(event_id)
                .bind(access_id)
                .execute(&mut *tx)
                .await?;
        }
        _ => {}
    }
    let (team_name,): (String,) =
        sqlx::query_as("SELECT name FROM teams WHERE id = $1").bind(access.team_id).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    if changed {
        let role = place.map_or("with_team", Placement::role);
        tracing::info!(event = %event.group_name, access = %access.username, role, by = %by.email, "access placed in an event");
        // Recorded on the team of the access: it is the one whose access changes place.
        let target = Target::in_team_named(access.team_id, &team_name, &access.username);
        let details = Details::new().text(Detail::Event, &event.name);
        let details = match &placed {
            Some(placed) => placement_details(details, Some(placed)),
            None => details.text(Detail::Placement, role),
        };
        audit::record(&state.db, audit::Actor::Account(by), AuditAction::EventAccessPlaced, target, details).await;
    }
    let synced = apply_change(state).await;
    if changed {
        let said = placed.as_ref().map_or(AccessPlace::WithTeam, Placed::said);
        let to = Recipients::Teams(vec![access.team_id]);
        notify(
            state,
            Notice::new(Template::EventAccessPlaced, event, to).about(&team_name).access(access.said(), said).skip(by.id),
        );
    }
    Ok(json!({ "access_id": access_id, "placement": place.map(placement_json), "synced": synced }))
}

/// The whole composition of an event, for its organisers and the administrators: every
/// group, every team that takes part or is invited with the group it is placed in, and the
/// individual and external accesses of the teams that take part, each with its placement
/// when it has one apart from its team. An access is given by what recognises it (kind,
/// label or member name, TAK username) and nothing else. With them, the video streams
/// declared for the event, each with the groups TAK Server lists it to.
async fn composition_view(state: &SharedState, event: &EventRow, manage: bool) -> ApiResult<Value> {
    let phase = event.phase(clock_now());
    let links = links_of(state, &[event.id]).await?.remove(&event.id).unwrap_or_default();
    let composition = compositions(&state.db, &[event.id]).await?.remove(&event.id).unwrap_or_default();
    let host = event.host_team_id.zip(event.host_team_name.clone()).map(|(id, name)| (id, name, "host".to_string()));
    let others =
        links.iter().filter(|l| Relation::of_status(&l.status).is_some()).map(|l| (l.team_id, l.name.clone(), l.status.clone()));
    let teams: Vec<(Uuid, String, String)> = host.into_iter().chain(others).collect();
    // An invited team has not said yes: its accesses are not the organisers' to see yet.
    let taking_part: Vec<Uuid> =
        teams.iter().filter(|(_, _, status)| status != Participation::Invited.as_str()).map(|(id, ..)| *id).collect();
    let accesses: Vec<AccessLine> = sqlx::query_as(concat!(
        "SELECT ",
        access_line_columns!(),
        " FROM tak_accesses a LEFT JOIN accounts o ON o.id = a.account_id
          WHERE a.team_id = ANY($1) AND a.kind <> 'shared'
          ORDER BY a.kind DESC, a.created_at, a.id"
    ))
    .bind(&taking_part)
    .fetch_all(&state.db)
    .await?;
    let standing = composition.standing(event, teams.iter().map(|(id, ..)| *id));
    let apart: BTreeSet<Uuid> = composition.placed.iter().map(|(access, _)| access.id).collect();
    let teams: Vec<Value> = teams
        .iter()
        .map(|(id, name, status)| {
            let of_team: Vec<Value> = accesses
                .iter()
                .filter(|access| access.team_id == *id)
                // `null` for an access that follows its team.
                .map(|access| {
                    access.json(apart.contains(&access.id).then(|| standing.access_placement(&access.rules())).flatten())
                })
                .collect();
            json!({
                "team_id": id,
                "name": name,
                "status": status,
                "placement": standing.team_placement(*id).map(placement_json),
                "accesses": of_team,
            })
        })
        .collect();
    let groups: Vec<Value> = composition
        .groups
        .iter()
        .enumerate()
        .map(|(index, group)| composition.group_json(group, manage && group_deletion(phase, index == 0).is_ok()))
        .collect();
    // The video streams the teams declared for the event: the organisers may show one to
    // every group. None while the video server is off.
    let streams =
        if state.video.is_some() { video::event_streams_view(&state.db, event.id, &standing).await? } else { Vec::new() };
    Ok(json!({
        "groups": groups,
        // The channel only the observers have, read-only: their own data packages are there.
        "observer_channel": event.observer_channel,
        "teams": teams,
        "streams": streams,
        "permissions": {
            "manage": manage,
            "add_group": manage && composition.groups.len() < MAX_EVENT_GROUPS,
        },
    }))
}

/// Loads an event, whoever organises it.
async fn event_row(state: &SharedState, event_id: Uuid) -> ApiResult<EventRow> {
    let event: Option<EventRow> = sqlx::query_as(concat!("SELECT ", event_columns!(), " FROM events e WHERE e.id = $1"))
        .bind(event_id)
        .fetch_optional(&state.db)
        .await?;
    event.ok_or(ApiError::NotFound)
}

/// Refuses unless the caller runs the event from the team that hosts it.
async fn require_host_leader(state: &SharedState, team_id: Uuid, event_id: Uuid, account: &Account) -> ApiResult<()> {
    event_context(state, team_id, event_id, account).await?.require_host(Action::ManageEvent)
}

/// Refuses unless the event is one the administrators organise.
async fn require_organized(state: &SharedState, event_id: Uuid) -> ApiResult<()> {
    require_organizer()?;
    organized_event(state, event_id).await.map(drop)
}

/// An event for a leader of the team that hosts it, who runs it: anyone else is refused.
/// `active` also asks that the team be active, for what sends something to TAK Server.
pub(crate) async fn hosted_event(
    state: &SharedState,
    team_id: Uuid,
    event_id: Uuid,
    account: &Account,
    active: bool,
) -> ApiResult<EventRow> {
    let ec = event_context(state, team_id, event_id, account).await?;
    if active {
        ec.ctx.team.require_active()?;
    }
    ec.require_host(Action::ManageEvent)?;
    Ok(ec.event)
}

/// An event the administrators organise, for one of them: they run it. One a team hosts is
/// refused.
pub(crate) async fn organised_event(state: &SharedState, event_id: Uuid) -> ApiResult<EventRow> {
    require_organizer()?;
    organized_event(state, event_id).await
}

/// `GET /api/teams/{id}/events/{event_id}/placements`: the whole composition of an event
/// the team hosts, for its leaders.
pub async fn event_placements(
    State(state): State<SharedState>,
    CurrentAccount(account): CurrentAccount,
    Path((team_id, event_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Value>> {
    let ec = event_context(&state, team_id, event_id, &account).await?;
    ec.require_host(Action::ViewEventComposition)?;
    let event = event_row(&state, event_id).await?;
    let manage = can(ec.ctx.actor, Action::ManageEvent) && event.phase(clock_now()).is_open();
    composition_view(&state, &event, manage).await.map(Json)
}

/// `POST /api/teams/{id}/events/{event_id}/groups`: a leader of the host adds a group.
pub async fn create_group(
    State(state): State<SharedState>,
    CurrentAccount(account): CurrentAccount,
    Path((team_id, event_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<CreateGroupBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    require_host_leader(&state, team_id, event_id, &account).await?;
    Ok((StatusCode::CREATED, Json(add_group(&state, event_id, body, &account).await?)))
}

/// `PATCH /api/teams/{id}/events/{event_id}/groups/{group_id}`: a leader of the host
/// renames a group. Its channel does not change.
pub async fn update_group(
    State(state): State<SharedState>,
    CurrentAccount(account): CurrentAccount,
    Path((team_id, event_id, group_id)): Path<(Uuid, Uuid, Uuid)>,
    Json(body): Json<RenameGroupBody>,
) -> ApiResult<Json<Value>> {
    require_host_leader(&state, team_id, event_id, &account).await?;
    rename_group(&state, event_id, group_id, body, &account).await.map(Json)
}

/// `DELETE /api/teams/{id}/events/{event_id}/groups/{group_id}`: a leader of the host
/// deletes a group, before the event starts and never the first one.
pub async fn delete_group(
    State(state): State<SharedState>,
    CurrentAccount(account): CurrentAccount,
    Path((team_id, event_id, group_id)): Path<(Uuid, Uuid, Uuid)>,
) -> ApiResult<Json<Value>> {
    require_host_leader(&state, team_id, event_id, &account).await?;
    remove_group(&state, event_id, group_id, &account).await.map(Json)
}

/// `PUT /api/teams/{id}/events/{event_id}/placements/teams/{other_team_id}`: a leader of
/// the host places a team, their own included, in a group or among the observers.
pub async fn set_team_placement(
    State(state): State<SharedState>,
    CurrentAccount(account): CurrentAccount,
    Path((team_id, event_id, other_team_id)): Path<(Uuid, Uuid, Uuid)>,
    Json(body): Json<PlacementBody>,
) -> ApiResult<Json<Value>> {
    require_host_leader(&state, team_id, event_id, &account).await?;
    place_team(&state, event_id, other_team_id, body, &account).await.map(Json)
}

/// `PUT /api/teams/{id}/events/{event_id}/placements/accesses/{access_id}`: a leader of the
/// host places a single access of a participating team apart from its team.
pub async fn set_access_placement(
    State(state): State<SharedState>,
    CurrentAccount(account): CurrentAccount,
    Path((team_id, event_id, access_id)): Path<(Uuid, Uuid, Uuid)>,
    Json(body): Json<PlacementBody>,
) -> ApiResult<Json<Value>> {
    require_host_leader(&state, team_id, event_id, &account).await?;
    place_access(&state, event_id, access_id, Some(body.placement()?), &account).await.map(Json)
}

/// `DELETE /api/teams/{id}/events/{event_id}/placements/accesses/{access_id}`: a leader of
/// the host puts an access back with its team.
pub async fn clear_access_placement(
    State(state): State<SharedState>,
    CurrentAccount(account): CurrentAccount,
    Path((team_id, event_id, access_id)): Path<(Uuid, Uuid, Uuid)>,
) -> ApiResult<Json<Value>> {
    require_host_leader(&state, team_id, event_id, &account).await?;
    place_access(&state, event_id, access_id, None, &account).await.map(Json)
}

/// `GET /api/admin/events/{id}/placements`: the whole composition of any event. An
/// administrator changes it only in the events they organise.
pub async fn admin_event_placements(
    State(state): State<SharedState>,
    AdminAccount(_admin): AdminAccount,
    Path(event_id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let actor = Actor::on_platform(true);
    if !can(actor, Action::ViewEventComposition) {
        return Err(ApiError::Forbidden);
    }
    let event = event_row(&state, event_id).await?;
    let manage = event.organized_by_admin() && can(actor, Action::OrganizeEvent) && event.phase(clock_now()).is_open();
    composition_view(&state, &event, manage).await.map(Json)
}

/// `POST /api/admin/events/{id}/groups`: an administrator adds a group to an event they
/// organise.
pub async fn admin_create_group(
    State(state): State<SharedState>,
    AdminAccount(admin): AdminAccount,
    Path(event_id): Path<Uuid>,
    Json(body): Json<CreateGroupBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    require_organized(&state, event_id).await?;
    Ok((StatusCode::CREATED, Json(add_group(&state, event_id, body, &admin).await?)))
}

/// `PATCH /api/admin/events/{id}/groups/{group_id}`: an administrator renames a group of an
/// event they organise.
pub async fn admin_update_group(
    State(state): State<SharedState>,
    AdminAccount(admin): AdminAccount,
    Path((event_id, group_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<RenameGroupBody>,
) -> ApiResult<Json<Value>> {
    require_organized(&state, event_id).await?;
    rename_group(&state, event_id, group_id, body, &admin).await.map(Json)
}

/// `DELETE /api/admin/events/{id}/groups/{group_id}`: an administrator deletes a group of
/// an event they organise, before it starts and never the first one.
pub async fn admin_delete_group(
    State(state): State<SharedState>,
    AdminAccount(admin): AdminAccount,
    Path((event_id, group_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Value>> {
    require_organized(&state, event_id).await?;
    remove_group(&state, event_id, group_id, &admin).await.map(Json)
}

/// `PUT /api/admin/events/{id}/placements/teams/{team_id}`: an administrator places a team
/// of an event they organise.
pub async fn admin_set_team_placement(
    State(state): State<SharedState>,
    AdminAccount(admin): AdminAccount,
    Path((event_id, team_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<PlacementBody>,
) -> ApiResult<Json<Value>> {
    require_organized(&state, event_id).await?;
    place_team(&state, event_id, team_id, body, &admin).await.map(Json)
}

/// `PUT /api/admin/events/{id}/placements/accesses/{access_id}`: an administrator places a
/// single access of a participating team apart from its team.
pub async fn admin_set_access_placement(
    State(state): State<SharedState>,
    AdminAccount(admin): AdminAccount,
    Path((event_id, access_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<PlacementBody>,
) -> ApiResult<Json<Value>> {
    require_organized(&state, event_id).await?;
    place_access(&state, event_id, access_id, Some(body.placement()?), &admin).await.map(Json)
}

/// `DELETE /api/admin/events/{id}/placements/accesses/{access_id}`: an administrator puts
/// an access back with its team.
pub async fn admin_clear_access_placement(
    State(state): State<SharedState>,
    AdminAccount(admin): AdminAccount,
    Path((event_id, access_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Value>> {
    require_organized(&state, event_id).await?;
    place_access(&state, event_id, access_id, None, &admin).await.map(Json)
}

// ------------------------------------------------------------------- video of an event

/// `PUT /api/teams/{id}/events/{event_id}/observer-writes`: a leader of the host lets the
/// observers write to the groups of the event, or stops it.
pub async fn set_observer_writes(
    State(state): State<SharedState>,
    CurrentAccount(account): CurrentAccount,
    Path((team_id, event_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<ObserverWritesBody>,
) -> ApiResult<Json<Value>> {
    require_host_leader(&state, team_id, event_id, &account).await?;
    change_observer_writes(&state, event_id, body, &account).await.map(Json)
}

/// `PUT /api/admin/events/{id}/observer-writes`: the same, by an administrator, in an event
/// they organise.
pub async fn admin_set_observer_writes(
    State(state): State<SharedState>,
    AdminAccount(admin): AdminAccount,
    Path(event_id): Path<Uuid>,
    Json(body): Json<ObserverWritesBody>,
) -> ApiResult<Json<Value>> {
    require_organized(&state, event_id).await?;
    change_observer_writes(&state, event_id, body, &admin).await.map(Json)
}

/// `PUT /api/teams/{id}/events/{event_id}/streams/{stream_id}`: a leader of the host shows a
/// video stream declared for the event to every group, or to the group of its team only.
pub async fn set_stream_audience(
    State(state): State<SharedState>,
    CurrentAccount(account): CurrentAccount,
    Path((team_id, event_id, stream_id)): Path<(Uuid, Uuid, Uuid)>,
    Json(body): Json<video::StreamAudienceBody>,
) -> ApiResult<Json<Value>> {
    require_host_leader(&state, team_id, event_id, &account).await?;
    let event = open_event(&state, event_id).await?;
    video::set_every_group(&state, event.id, &event.name, stream_id, body, &account).await.map(Json)
}

/// `PUT /api/admin/events/{id}/streams/{stream_id}`: the same, by an administrator, in an
/// event they organise.
pub async fn admin_set_stream_audience(
    State(state): State<SharedState>,
    AdminAccount(admin): AdminAccount,
    Path((event_id, stream_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<video::StreamAudienceBody>,
) -> ApiResult<Json<Value>> {
    require_organized(&state, event_id).await?;
    let event = open_event(&state, event_id).await?;
    video::set_every_group(&state, event.id, &event.name, stream_id, body, &admin).await.map(Json)
}

// ------------------------------------------------------------------- maps of an event

/// Loads an event whose maps may still change: one that is not over.
async fn open_event(state: &SharedState, event_id: Uuid) -> ApiResult<EventRow> {
    let event: Option<EventRow> = sqlx::query_as(concat!("SELECT ", event_columns!(), " FROM events e WHERE e.id = $1"))
        .bind(event_id)
        .fetch_optional(&state.db)
        .await?;
    let event = event.ok_or(ApiError::NotFound)?;
    if event.phase(clock_now()).is_open() {
        Ok(event)
    } else {
        Err(ApiError::EventClosed)
    }
}

/// Replaces the maps of an event and records it.
async fn change_event_maps(state: &SharedState, event: &EventRow, ids: &[Uuid], by: &Account) -> ApiResult<Value> {
    // A team's event may take the host's own sources; one the administrators organise, the catalogue's.
    let (names, synced) = maps::replace_maps(state, maps::Channel::Event(event.id), event.host_team_id, ids, by).await?;
    tracing::info!(event = %event.group_name, maps = names.len(), by = %by.email, "event maps changed");
    let details = maps::maps_details(&event.group_name, &names);
    audit::record(&state.db, audit::Actor::Account(by), AuditAction::EventMapsChanged, event_target(event), details).await;
    Ok(json!({ "synced": synced }))
}

/// `GET /api/teams/{id}/events/{event_id}/maps`: the maps of an event the team hosts, and
/// the catalogue to pick from, for its leaders.
pub async fn event_maps(
    State(state): State<SharedState>,
    CurrentAccount(account): CurrentAccount,
    Path((team_id, event_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Value>> {
    let ectx = event_context(&state, team_id, event_id, &account).await?;
    ectx.require_host(Action::ManageEvent)?;
    maps::event_maps_view(&state, event_id, Some(team_id)).await.map(Json)
}

/// `PUT /api/teams/{id}/events/{event_id}/maps`: a leader of the host team picks the maps of
/// the event's channel. Its devices get them while the event runs.
pub async fn set_event_maps(
    State(state): State<SharedState>,
    CurrentAccount(account): CurrentAccount,
    Path((team_id, event_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<maps::ChannelMapsBody>,
) -> ApiResult<Json<Value>> {
    let ectx = event_context(&state, team_id, event_id, &account).await?;
    ectx.ctx.team.require_active()?;
    ectx.require_host(Action::ManageEvent)?;
    let event = open_event(&state, event_id).await?;
    change_event_maps(&state, &event, &body.source_ids, &account).await.map(Json)
}

/// `GET /api/admin/events/{id}/maps`: the maps of an event the administrators organise.
pub async fn admin_event_maps(
    State(state): State<SharedState>,
    AdminAccount(_admin): AdminAccount,
    Path(event_id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    require_organizer()?;
    organized_event(&state, event_id).await?;
    maps::event_maps_view(&state, event_id, None).await.map(Json)
}

/// `PUT /api/admin/events/{id}/maps`: an administrator picks the maps of an event they
/// organise.
pub async fn admin_set_event_maps(
    State(state): State<SharedState>,
    AdminAccount(admin): AdminAccount,
    Path(event_id): Path<Uuid>,
    Json(body): Json<maps::ChannelMapsBody>,
) -> ApiResult<Json<Value>> {
    require_organizer()?;
    organized_event(&state, event_id).await?;
    let event = open_event(&state, event_id).await?;
    change_event_maps(&state, &event, &body.source_ids, &admin).await.map(Json)
}

// ------------------------------------------------------------------- deletion of a team

/// What the deletion of a team does to events, decided before the team's rows are gone.
pub struct TeamDeletion {
    /// Events the team hosted that were not over: cancelled.
    cancelled: Vec<EventRow>,
    /// Events of other teams it took part in: their hosts are told it is gone.
    left: Vec<EventRow>,
    team_name: String,
}

/// Cancels the events a team hosts and notes the ones it takes part in, inside the
/// transaction that deletes the team.
pub async fn before_team_deletion(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    team_id: Uuid,
    team_name: &str,
) -> ApiResult<TeamDeletion> {
    let now = clock_now();
    let cancelled: Vec<EventRow> = sqlx::query_as(concat!(
        "UPDATE events e SET cancelled_at = $2, cancel_reason = $3
          WHERE e.host_team_id = $1 AND e.cancelled_at IS NULL AND e.ends_at > $2 RETURNING ",
        event_columns!()
    ))
    .bind(team_id)
    .bind(now)
    .bind(CancelReason::HostDeleted.as_str())
    .fetch_all(&mut **tx)
    .await?;
    let left: Vec<EventRow> = sqlx::query_as(concat!(
        "SELECT ",
        event_columns!(),
        " FROM events e JOIN event_teams p ON p.event_id = e.id
          WHERE p.team_id = $1 AND p.status = 'accepted' AND e.cancelled_at IS NULL AND e.ends_at > $2"
    ))
    .bind(team_id)
    .bind(now)
    .fetch_all(&mut **tx)
    .await?;
    Ok(TeamDeletion { cancelled, left, team_name: team_name.to_string() })
}

/// Sends the e-mails that follow the deletion of a team, once it is committed.
pub async fn after_team_deletion(state: &SharedState, deletion: TeamDeletion, by: &Account) -> ApiResult<()> {
    for event in deletion.cancelled {
        tracing::info!(event = %event.group_name, by = %by.email, "event cancelled: its host team was deleted");
        // The host team is gone: the entry keeps its name with the event's.
        let host = event.host_team_name.as_deref().unwrap_or_default();
        let details = Details::new().text(Detail::Reason, CancelReason::HostDeleted.as_str()).text(Detail::OtherTeam, host);
        audit::record(&state.db, audit::Actor::Account(by), AuditAction::EventCancelled, Target::object(&event.name), details)
            .await;
        let to = concerned_teams(state, &event, &[Participation::Accepted, Participation::Invited]).await?;
        notify(state, Notice::new(Template::EventCancelled, event, to).skip(by.id));
    }
    for event in deletion.left {
        let to = event.organizers();
        notify(state, Notice::new(Template::EventLeft, event, to).about(&deletion.team_name).skip(by.id));
    }
    Ok(())
}

// ------------------------------------------------------------------------------ e-mails

/// The host team and the invited teams in one of `statuses`.
async fn concerned_teams(state: &SharedState, event: &EventRow, statuses: &[Participation]) -> ApiResult<Recipients> {
    let statuses: Vec<String> = statuses.iter().map(|s| s.as_str().to_string()).collect();
    let rows: Vec<(Uuid,)> = sqlx::query_as("SELECT team_id FROM event_teams WHERE event_id = $1 AND status = ANY($2)")
        .bind(event.id)
        .bind(&statuses)
        .fetch_all(&state.db)
        .await?;
    Ok(Recipients::Teams(event.host_team_id.into_iter().chain(rows.into_iter().map(|(id,)| id)).collect()))
}

/// Who receives an e-mail about an event.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Recipients {
    /// The leaders of these teams, each with a link to their team's page.
    Teams(Vec<Uuid>),
    /// Every administrator, with a link to the administration area: they organise the
    /// events that have no host team.
    Administrators,
}

/// An e-mail about an event, for the leaders of some teams or for the administrators.
struct Notice {
    template: Template,
    event: EventRow,
    /// The team the message is about (invited, answering, removed), when there is one.
    about_team: String,
    /// The team whose place in the event the message tells, when it is not the team it is
    /// written to: the organisers are told where the team that accepted stands.
    channel_of: Option<Uuid>,
    /// The access the message is about, as it is named, and where it was placed.
    access: Option<(String, AccessPlace)>,
    to: Recipients,
    /// The account that did it: it needs no e-mail about its own action.
    skip: Option<Uuid>,
}

impl Notice {
    fn new(template: Template, event: EventRow, to: Recipients) -> Self {
        Self { template, event, about_team: String::new(), channel_of: None, access: None, to, skip: None }
    }

    fn about(mut self, team: &str) -> Self {
        self.about_team = team.to_string();
        self
    }

    fn channel_of(mut self, team: Uuid) -> Self {
        self.channel_of = Some(team);
        self
    }

    fn access(mut self, named: String, place: AccessPlace) -> Self {
        self.access = Some((named, place));
        self
    }

    fn skip(mut self, account: Uuid) -> Self {
        self.skip = Some(account);
        self
    }
}

/// Someone a notice is sent to.
struct Recipient {
    /// The team they lead; `None` for an administrator.
    team: Option<Uuid>,
    email: String,
    language: String,
    /// The page where they see the event.
    url: String,
}

/// Sends a notice to the people it names, each in their saved language, with a link to the
/// page where they see the event. A message that names a channel names the one of the team
/// it is written to: the channel of its group, or every channel of the event for a team
/// that observes. It runs in the background: the request that caused it does not wait for
/// the mail server, and a failure is logged, never returned.
fn notify(state: &SharedState, notice: Notice) {
    let state = state.clone();
    tokio::spawn(async move {
        let recipients: sqlx::Result<Vec<Recipient>> = match &notice.to {
            Recipients::Teams(teams) => {
                let leaders: Result<Vec<(Uuid, String, String)>, sqlx::Error> = sqlx::query_as(
                    "SELECT m.team_id, a.email, a.language
                       FROM team_members m JOIN accounts a ON a.id = m.account_id
                      WHERE m.team_id = ANY($1) AND m.role = 'leader' AND ($2::uuid IS NULL OR a.id <> $2)
                      ORDER BY a.email",
                )
                .bind(teams)
                .bind(notice.skip)
                .fetch_all(&state.db)
                .await;
                // The team's page, on the tab its events are listed under.
                let page = |team_id: Uuid| format!("{}/teams/{team_id}?tab=events", state.config.public_url);
                leaders.map(|rows| {
                    rows.into_iter()
                        .map(|(team_id, email, language)| Recipient { team: Some(team_id), email, language, url: page(team_id) })
                        .collect()
                })
            }
            Recipients::Administrators => {
                let admins: Result<Vec<(String, String)>, sqlx::Error> = sqlx::query_as(
                    "SELECT email, language FROM accounts WHERE is_admin AND ($1::uuid IS NULL OR id <> $1) ORDER BY email",
                )
                .bind(notice.skip)
                .fetch_all(&state.db)
                .await;
                let page = format!("{}/admin", state.config.public_url);
                admins.map(|rows| {
                    rows.into_iter()
                        .map(|(email, language)| Recipient { team: None, email, language, url: page.clone() })
                        .collect()
                })
            }
        };
        let recipients = match recipients {
            Ok(recipients) => recipients,
            Err(e) => {
                tracing::error!(error = %e, template = notice.template.key(), "event e-mail: recipients not read");
                return;
            }
        };
        // Where each team stands. Without it the message names the event's own channel.
        let composition = match compositions(&state.db, &[notice.event.id]).await {
            Ok(mut read) => read.remove(&notice.event.id).unwrap_or_default(),
            Err(e) => {
                tracing::error!(error = %e, template = notice.template.key(), "event e-mail: groups not read");
                Composition::default()
            }
        };
        let teams = recipients.iter().filter_map(|recipient| recipient.team).chain(notice.channel_of);
        let standing = composition.standing(&notice.event, teams);
        let host = notice.event.host_team_name.as_deref().unwrap_or_default();
        let (access, place) = notice.access.clone().unzip();
        for Recipient { team, email, language, url } in recipients {
            let (observes, channel) = match notice.channel_of.or(team).and_then(|team| standing.team_placement(team)) {
                Some(placement) => (placement == Placement::Observer, composition.channels(Some(placement))),
                None => (false, notice.event.group_name.clone()),
            };
            let start = locale::format_datetime(&language, notice.event.starts_at);
            let end = locale::format_datetime(&language, notice.event.ends_at);
            let organizer = locale::event_organizer(&language, notice.event.host_team_name.as_deref());
            let visibility = locale::event_visibility(&language, observes, &channel);
            let standing_said = locale::event_standing(&language, observes, &channel);
            let placement = place.as_ref().map(|place| locale::event_access_placement(&language, place)).unwrap_or_default();
            let vars = [
                ("event", notice.event.name.as_str()),
                ("channel", channel.as_str()),
                ("visibility", visibility.as_str()),
                ("standing", standing_said.as_str()),
                ("host", host),
                ("organizer", organizer.as_str()),
                ("team", notice.about_team.as_str()),
                ("access", access.as_deref().unwrap_or_default()),
                ("placement", placement.as_str()),
                ("start", start.as_str()),
                ("end", end.as_str()),
                ("url", url.as_str()),
            ];
            state.mailer.send_best_effort(&email, &language, notice.template, &vars).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use teamtak_core::policy::TeamRole;
    use time::macros::datetime;

    const NOW: OffsetDateTime = datetime!(2026-11-20 10:00 UTC);
    const LEADER: Actor = Actor::in_team(false, Some(TeamRole::Leader));
    const MEMBER: Actor = Actor::in_team(false, Some(TeamRole::Member));
    const ADMIN: Actor = Actor::on_platform(true);

    fn event(start_hours: i64, end_hours: i64) -> EventRow {
        EventRow {
            id: Uuid::from_u128(1),
            name: "Exercise".into(),
            group_name: "evt-exercise".into(),
            observer_channel: Some("evt-exercise-observers".into()),
            organizer: "team".into(),
            host_team_id: Some(Uuid::from_u128(10)),
            host_team_name: Some("Alpha".into()),
            starts_at: NOW + time::Duration::hours(start_hours),
            ends_at: NOW + time::Duration::hours(end_hours),
            cancelled_at: None,
            cancel_reason: None,
            observers_may_write: false,
        }
    }

    fn links() -> Vec<TeamLink> {
        [(11, "Bravo", "accepted"), (12, "Charlie", "invited"), (13, "Delta", "declined")]
            .into_iter()
            .map(|(id, name, status)| TeamLink {
                event_id: Uuid::from_u128(1),
                team_id: Uuid::from_u128(id),
                name: name.into(),
                status: status.into(),
            })
            .collect()
    }

    const ALPHA: Uuid = Uuid::from_u128(10);
    const BRAVO: Uuid = Uuid::from_u128(11);
    const CHARLIE: Uuid = Uuid::from_u128(12);
    /// The account that looks at the event in these tests.
    const ME: Uuid = Uuid::from_u128(500);

    /// The team a relation is looked at from: the host, the team that accepted, the one
    /// that is invited.
    fn team_of(relation: Option<Relation>) -> Option<Uuid> {
        relation.map(|r| match r {
            Relation::Host => ALPHA,
            Relation::Accepted => BRAVO,
            Relation::Invited => CHARLIE,
        })
    }

    fn group(id: u128, name: &str, channel: &str, position: i32) -> GroupRow {
        GroupRow { id: Uuid::from_u128(id), event_id: Uuid::from_u128(1), name: name.into(), channel: channel.into(), position }
    }

    const BLUE: Uuid = Uuid::from_u128(100);
    const RED: Uuid = Uuid::from_u128(101);

    /// An event as it is created: one group, named after it, nobody placed.
    fn one_group() -> Composition {
        Composition { groups: vec![group(100, "Exercise", "evt-exercise", 0)], ..Composition::default() }
    }

    /// Two groups: the first one, where a team nobody placed is, and "Red".
    fn two_groups() -> Composition {
        Composition {
            groups: vec![group(100, "Blue", "evt-exercise", 0), group(101, "Red", "evt-exercise-red", 1)],
            ..Composition::default()
        }
    }

    fn access(id: u128, team: Uuid, kind: &str, username: &str, name: &str, owner: Option<Uuid>) -> AccessLine {
        AccessLine {
            id: Uuid::from_u128(id),
            team_id: team,
            kind: kind.into(),
            username: username.into(),
            account_id: owner,
            name: name.into(),
        }
    }

    fn view_of(event: &EventRow, composition: &Composition, relation: Option<Relation>, actor: Actor) -> Value {
        let links = links();
        let viewer = Viewer { relation, team_id: team_of(relation), account_id: ME, actor };
        event_view(event, &links.iter().collect::<Vec<_>>(), composition, viewer, NOW)
    }

    fn view(event: &EventRow, relation: Option<Relation>, actor: Actor) -> Value {
        view_of(event, &one_group(), relation, actor)
    }

    /// `name:channel` of the groups a view shows.
    fn groups(view: &Value) -> Vec<String> {
        view["groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| format!("{}:{}", g["name"].as_str().unwrap(), g["channel"].as_str().unwrap()))
            .collect()
    }

    fn player(group: Uuid) -> Value {
        json!({ "role": "player", "group_id": group })
    }

    fn observer() -> Value {
        json!({ "role": "observer", "group_id": null })
    }

    fn names(view: &Value) -> Vec<String> {
        view["teams"].as_array().unwrap().iter().map(|t| format!("{}:{}", t["name"].as_str().unwrap(), t["status"].as_str().unwrap())).collect()
    }

    fn allowed(view: &Value) -> Vec<&str> {
        ["manage", "end", "cancel", "answer", "leave"].into_iter().filter(|p| view["permissions"][p] == true).collect()
    }

    #[test]
    fn a_leader_of_the_host_sees_the_whole_list_and_runs_the_event() {
        let v = view(&event(-1, 2), Some(Relation::Host), LEADER);
        assert_eq!(v["phase"], "running");
        assert_eq!(names(&v), ["Alpha:host", "Bravo:accepted", "Charlie:invited", "Delta:declined"]);
        assert!(v["teams"][1]["team_id"].is_string(), "needed to remove a team");
        assert_eq!(allowed(&v), ["manage", "end", "cancel"]);
        // Before the start there is nothing to end.
        assert_eq!(allowed(&view(&event(1, 2), Some(Relation::Host), LEADER)), ["manage", "cancel"]);
    }

    #[test]
    fn a_member_sees_who_takes_part_and_nothing_else() {
        for relation in [Relation::Host, Relation::Accepted] {
            let v = view(&event(-1, 2), Some(relation), MEMBER);
            assert_eq!(names(&v), ["Alpha:host", "Bravo:accepted"], "no pending or declined invitation");
            assert!(v["teams"].as_array().unwrap().iter().all(|t| t["team_id"].is_null()), "no team identifier");
            assert!(allowed(&v).is_empty());
            assert_eq!((v["name"].as_str(), v["group_name"].as_str()), (Some("Exercise"), Some("evt-exercise")));
        }
    }

    #[test]
    fn a_leader_of_an_invited_team_answers_and_one_of_a_participating_team_can_leave() {
        let invited = view(&event(1, 2), Some(Relation::Invited), LEADER);
        assert_eq!(allowed(&invited), ["answer"]);
        assert_eq!(names(&invited), ["Alpha:host", "Bravo:accepted"], "they see who they would join");
        assert_eq!(allowed(&view(&event(-1, 2), Some(Relation::Accepted), LEADER)), ["leave"]);
    }

    #[test]
    fn an_administrator_sees_everything_and_can_only_cancel() {
        let v = view(&event(-1, 2), None, ADMIN);
        assert_eq!(names(&v).len(), 4);
        assert_eq!(allowed(&v), ["cancel"]);
    }

    #[test]
    fn the_whole_composition_is_offered_where_its_route_answers() {
        // The leaders of the host and the administrators in their area, the event over too.
        for (relation, actor) in [(Some(Relation::Host), LEADER), (None, ADMIN)] {
            assert_eq!(view(&event(-1, 2), relation, actor)["permissions"]["composition"], true, "{relation:?}");
            assert_eq!(view(&event(-3, -2), relation, actor)["permissions"]["composition"], true, "{relation:?}: ended");
        }
        // A member of the host, a participating or invited team, and an administrator looking
        // from a team that only takes part: the composition route of that team refuses them.
        for (relation, actor) in [
            (Some(Relation::Host), MEMBER),
            (Some(Relation::Accepted), LEADER),
            (Some(Relation::Invited), LEADER),
            (Some(Relation::Accepted), ADMIN),
        ] {
            assert_eq!(view(&event(-1, 2), relation, actor)["permissions"]["composition"], false, "{relation:?}");
        }
    }

    /// The same event, organised by the administrators: no host.
    fn organized(start_hours: i64, end_hours: i64) -> EventRow {
        let organizer = ORGANIZED_BY_ADMIN.into();
        EventRow { organizer, host_team_id: None, host_team_name: None, ..event(start_hours, end_hours) }
    }

    #[test]
    fn an_administrator_runs_the_events_they_organise_from_the_administration_area() {
        let running = view(&organized(-1, 2), None, ADMIN);
        assert_eq!(running["organizer"], "admin");
        assert!(running["host_team_name"].is_null());
        assert_eq!(names(&running), ["Bravo:accepted", "Charlie:invited", "Delta:declined"], "no host in the list");
        assert!(running["teams"].as_array().unwrap().iter().all(|t| t["team_id"].is_string()), "needed to take a team out");
        assert_eq!(allowed(&running), ["manage", "end", "cancel"]);
        assert_eq!(allowed(&view(&organized(1, 2), None, ADMIN)), ["manage", "cancel"], "nothing to end before the start");
        // A team's event stays the team's to run.
        assert_eq!(view(&event(-1, 2), None, ADMIN)["organizer"], "team");
    }

    #[test]
    fn a_team_put_in_an_event_by_an_administrator_sees_it_and_can_leave() {
        let v = view(&organized(-1, 2), Some(Relation::Accepted), LEADER);
        assert_eq!(names(&v), ["Bravo:accepted"], "who takes part, no host");
        assert!(v["teams"][0]["team_id"].is_null());
        assert_eq!(allowed(&v), ["leave"]);
        assert!(allowed(&view(&organized(-1, 2), Some(Relation::Accepted), MEMBER)).is_empty());
        // An administrator looking at the team's page runs nothing from there.
        assert!(allowed(&view(&organized(-1, 2), Some(Relation::Accepted), ADMIN)).is_empty());
    }

    #[test]
    fn an_event_with_one_group_shows_it_to_everyone_who_sees_the_event() {
        for (relation, actor) in
            [(Some(Relation::Host), LEADER), (Some(Relation::Accepted), MEMBER), (Some(Relation::Invited), LEADER)]
        {
            let v = view(&event(1, 2), relation, actor);
            assert_eq!(groups(&v), ["Exercise:evt-exercise"], "{relation:?}");
            assert_eq!(v["placement"], player(BLUE), "{relation:?}: a team nobody placed is in the first group");
            assert_eq!(v["access_placements"], json!([]));
        }
        let admin = view(&event(1, 2), None, ADMIN);
        assert_eq!(groups(&admin), ["Exercise:evt-exercise"]);
        assert!(admin["placement"].is_null(), "the administration area is no team");
    }

    #[test]
    fn the_organisers_and_the_administrators_see_the_whole_composition() {
        let mut composition = two_groups();
        composition.team_placements.insert(BRAVO, Placement::Group(RED));
        composition.team_placements.insert(CHARLIE, Placement::Observer);
        for (relation, actor) in [(Some(Relation::Host), LEADER), (None, ADMIN), (Some(Relation::Host), ADMIN)] {
            let v = view_of(&event(1, 2), &composition, relation, actor);
            assert_eq!(groups(&v), ["Blue:evt-exercise", "Red:evt-exercise-red"], "{relation:?}");
            assert_eq!(names(&v), ["Alpha:host", "Bravo:accepted", "Charlie:invited", "Delta:declined"]);
            let placements: Vec<&Value> = v["teams"].as_array().unwrap().iter().map(|t| &t["placement"]).collect();
            assert_eq!(
                placements,
                [&player(BLUE), &player(RED), &observer(), &Value::Null],
                "a team that declined stands nowhere"
            );
        }
        // Only those who run the event delete a group, while it is open, and never the first.
        let deletable =
            |v: &Value| -> Vec<bool> { v["groups"].as_array().unwrap().iter().map(|g| g["deletable"] == true).collect() };
        assert_eq!(deletable(&view_of(&event(1, 2), &composition, Some(Relation::Host), LEADER)), [false, true]);
        assert_eq!(
            deletable(&view_of(&event(-1, 2), &composition, Some(Relation::Host), LEADER)),
            [false, true],
            "it has started"
        );
        assert_eq!(deletable(&view_of(&event(-2, -1), &composition, Some(Relation::Host), LEADER)), [false, false], "it is over");
        assert_eq!(
            deletable(&view_of(&event(1, 2), &composition, None, ADMIN)),
            [false, false],
            "a team's event is the team's to run"
        );
        assert_eq!(deletable(&view_of(&organized(1, 2), &composition, None, ADMIN)), [false, true]);
    }

    #[test]
    fn a_participating_team_sees_its_own_group_and_nothing_of_the_others() {
        let mut composition = two_groups();
        composition.team_placements.insert(BRAVO, Placement::Group(RED));
        // An administrator on the page of a team that takes part reads that team's page: one
        // who plays in the event, as a leader or a member of the team, too.
        let admin_who_plays = Actor::in_team(true, Some(TeamRole::Leader));
        for actor in [LEADER, MEMBER, ADMIN, admin_who_plays] {
            // Bravo, alone in the second group: not the host, which plays in the first.
            let red = view_of(&event(-1, 2), &composition, Some(Relation::Accepted), actor);
            assert_eq!(groups(&red), ["Red:evt-exercise-red"], "its own group, by name and channel");
            assert_eq!(red["placement"], player(RED));
            assert_eq!(names(&red), ["Bravo:accepted"], "nothing about the teams of the other group");
            assert_eq!(red["host_team_name"], "Alpha", "who organises the event is no secret");
            assert!(red["observer_channel"].is_null(), "a player is not told the channel of the observers' files");
            assert!(red["observers_may_write"].is_null(), "nor what the observers may do");
            assert!(red["teams"][0]["team_id"].is_null());
            assert!(red["groups"].as_array().unwrap().iter().all(|g| g["deletable"] == false));
        }
        // A member of the host team is a participant like any other: the first group only.
        let blue = view_of(&event(-1, 2), &composition, Some(Relation::Host), MEMBER);
        assert_eq!(groups(&blue), ["Blue:evt-exercise"]);
        assert_eq!(names(&blue), ["Alpha:host"]);
        // An invited team is told where it would be, and who is there already.
        let invited = view_of(&event(1, 2), &composition, Some(Relation::Invited), LEADER);
        assert_eq!((groups(&invited), names(&invited)), (vec!["Blue:evt-exercise".to_string()], vec!["Alpha:host".to_string()]));
        composition.team_placements.insert(CHARLIE, Placement::Group(RED));
        let invited = view_of(&event(1, 2), &composition, Some(Relation::Invited), LEADER);
        assert_eq!(
            (groups(&invited), names(&invited)),
            (vec!["Red:evt-exercise-red".to_string()], vec!["Bravo:accepted".to_string()])
        );
    }

    #[test]
    fn a_team_that_observes_is_shown_to_nobody_and_shown_nobody() {
        let mut composition = two_groups();
        composition.team_placements.insert(BRAVO, Placement::Observer);
        let observing = view_of(&event(-1, 2), &composition, Some(Relation::Accepted), LEADER);
        assert_eq!(observing["placement"], observer());
        assert_eq!(names(&observing), ["Bravo:accepted"], "the web UI tells an observer nothing of who plays where");
        assert!(groups(&observing).is_empty());
        assert_eq!(observing["observer_channel"], "evt-exercise-observers", "where the observers' own files are");
        // Those who see everything are told it, with or without observers.
        for (relation, actor) in [(Some(Relation::Host), LEADER), (None, ADMIN)] {
            assert_eq!(view_of(&event(-1, 2), &two_groups(), relation, actor)["observer_channel"], "evt-exercise-observers");
        }
        // Both are told whether the observers may write to the groups.
        for allowed in [false, true] {
            let event = EventRow { observers_may_write: allowed, ..event(-1, 2) };
            for (relation, actor) in [(Some(Relation::Accepted), LEADER), (Some(Relation::Host), LEADER), (None, ADMIN)] {
                assert_eq!(view_of(&event, &composition, relation, actor)["observers_may_write"], allowed);
            }
        }
        // An event that was over before observers had a channel has none to name.
        let old = EventRow { observer_channel: None, ..event(-3, -1) };
        assert!(view_of(&old, &composition, Some(Relation::Accepted), LEADER)["observer_channel"].is_null());
        // The players do not learn that a team observes them.
        let playing = view_of(&event(-1, 2), &composition, Some(Relation::Host), MEMBER);
        assert_eq!(names(&playing), ["Alpha:host"]);
        // A group that is gone means the first group, as for the reconciliation.
        composition.team_placements.insert(BRAVO, Placement::Group(Uuid::from_u128(999)));
        let back = view_of(&event(-1, 2), &composition, Some(Relation::Accepted), LEADER);
        assert_eq!(
            (back["placement"].clone(), names(&back)),
            (player(BLUE), vec!["Alpha:host".to_string(), "Bravo:accepted".to_string()])
        );
    }

    #[test]
    fn a_team_sees_where_its_own_accesses_were_placed() {
        let mut composition = two_groups();
        composition.team_placements.insert(BRAVO, Placement::Group(RED));
        composition.placed = vec![
            (access(1, BRAVO, "external", "bravo-x-supervisor", "Supervisor", None), Placement::Observer),
            (access(2, BRAVO, "individual", "bravo-me", "Me", Some(ME)), Placement::Group(BLUE)),
            (access(3, BRAVO, "individual", "bravo-ann", "Ann", Some(Uuid::from_u128(501))), Placement::Group(BLUE)),
            (access(4, ALPHA, "external", "alpha-x-referee", "Referee", None), Placement::Observer),
        ];
        let usernames = |v: &Value| -> Vec<String> {
            v["access_placements"].as_array().unwrap().iter().map(|a| a["username"].as_str().unwrap().to_string()).collect()
        };
        // A leader of the team sees every access of it that was placed apart, and the group
        // one of them plays in, though it is not the team's own.
        let leader = view_of(&event(-1, 2), &composition, Some(Relation::Accepted), LEADER);
        assert_eq!(usernames(&leader), ["bravo-x-supervisor", "bravo-me", "bravo-ann"], "none of another team's");
        assert_eq!(leader["access_placements"][0]["placement"], observer());
        assert_eq!(
            leader["access_placements"][1],
            json!({ "id": Uuid::from_u128(2), "kind": "individual", "name": "Me", "username": "bravo-me", "placement": player(BLUE) })
        );
        assert_eq!(groups(&leader), ["Blue:evt-exercise", "Red:evt-exercise-red"]);
        assert_eq!(names(&leader), ["Bravo:accepted"], "the group of an access shows no team of it");
        // A member, the accesses they may use: their own.
        let member = view_of(&event(-1, 2), &composition, Some(Relation::Accepted), MEMBER);
        assert_eq!(usernames(&member), ["bravo-me"]);
        // An administrator on the team's page, the same accesses as its leaders, and no more
        // of the event than they see.
        let admin = view_of(&event(-1, 2), &composition, Some(Relation::Accepted), ADMIN);
        assert_eq!(usernames(&admin), usernames(&leader));
        assert_eq!((groups(&admin), names(&admin)), (groups(&leader), names(&leader)));
        // The organisers see the accesses of their own team here, the others in the composition.
        let host = view_of(&event(-1, 2), &composition, Some(Relation::Host), LEADER);
        assert_eq!(usernames(&host), ["alpha-x-referee"]);
        assert!(usernames(&view_of(&event(-1, 2), &composition, None, ADMIN)).is_empty(), "the administration area is no team");
    }

    #[test]
    fn a_new_event_takes_the_channel_its_organiser_confirmed() {
        let starts_at = datetime!(2026-12-05 23:30 UTC);
        let choice = |name: Option<&str>, date: Option<&str>| ChannelChoice {
            channel_name: name.map(str::to_string),
            channel_date: date.map(str::to_string),
        };
        let channel = |name: &str, choice: &ChannelChoice| event_names(name, starts_at, choice).map(|n| (n.channel, n.taken));
        // Without a choice: the slug of the name and the day of the start in UTC.
        assert_eq!(
            channel("Exercice  d'Été", &choice(None, None)),
            Ok(("evt-exercice-d-ete-261205".into(), ApiError::EventNameTaken))
        );
        assert_eq!(event_names(" Exercice  d'Été ", starts_at, &choice(None, None)).unwrap().name, "Exercice d'Été");
        // The browser's day: the 6th east of Greenwich, never two days away.
        assert_eq!(channel("Drill", &choice(None, Some("2026-12-06"))).unwrap().0, "evt-drill-261206");
        assert_eq!(channel("Drill", &choice(None, Some("2026-12-04"))).unwrap().0, "evt-drill-261204");
        for bad in ["2026-12-07", "2026-12-03", "06/12/2026", ""] {
            assert_eq!(channel("Drill", &choice(None, Some(bad))), Err(ApiError::InvalidChannelDate), "{bad:?}");
        }
        // The name part as the organiser left it: the prefix and the date are always there.
        assert_eq!(
            channel("Exercice d'Été", &choice(Some("ete"), Some("2026-12-06"))),
            Ok(("evt-ete-261206".into(), ApiError::ChannelNameTaken))
        );
        assert_eq!(
            channel("Drill", &choice(Some("drill"), None)),
            Ok(("evt-drill-261205".into(), ApiError::EventNameTaken)),
            "left as proposed: it is the event's name that must change"
        );
        assert_eq!(
            channel("日本語", &choice(Some("nihongo"), None)).unwrap().0,
            "evt-nihongo-261205",
            "a name no channel can be made of"
        );
        assert_eq!(channel("日本語", &choice(None, None)), Err(ApiError::InvalidEventName));
        for bad in ["", "x", "Été", "evt-drill", "a b", "a--b", "drill-", &"x".repeat(25)] {
            let refused = if bad == "evt-drill" { None } else { Some(ApiError::InvalidChannelName) };
            assert_eq!(channel("Drill", &choice(Some(bad), None)).err(), refused, "{bad:?}");
        }
        assert_eq!(channel("X", &choice(Some("drill"), None)), Err(ApiError::InvalidInput), "the event's name is still checked");
    }

    #[test]
    fn a_placement_is_a_group_of_the_event_or_the_observers() {
        let body = |role: &str, group_id: Option<Uuid>| PlacementBody { role: role.into(), group_id };
        assert_eq!(body("player", Some(RED)).placement(), Ok(Placement::Group(RED)));
        assert_eq!(body("observer", None).placement(), Ok(Placement::Observer));
        for bad in [body("player", None), body("observer", Some(RED)), body("beacon", None), body("", Some(RED))] {
            assert_eq!(bad.placement(), Err(ApiError::InvalidInput));
        }
        assert_eq!(placement_json(Placement::Group(RED)), player(RED));
        assert_eq!(placement_json(Placement::Observer), observer());
    }

    #[test]
    fn an_email_names_the_channel_of_the_team_it_is_written_to() {
        let mut composition = two_groups();
        composition.team_placements.insert(BRAVO, Placement::Group(RED));
        composition.team_placements.insert(CHARLIE, Placement::Observer);
        let standing = composition.standing(&event(1, 2), [ALPHA, BRAVO, CHARLIE]);
        let channel = |team: Uuid| composition.channels(standing.team_placement(team));
        assert_eq!(channel(ALPHA), "evt-exercise", "a team nobody placed: the first group");
        assert_eq!(channel(BRAVO), "evt-exercise-red");
        assert_eq!(channel(CHARLIE), "evt-exercise, evt-exercise-red", "an observer has every channel of the event");
        assert_eq!(composition.channels(None), "");
        // What the audit log keeps of each.
        let red = Placed { placement: Placement::Group(RED), group: composition.group(RED).cloned() };
        assert_eq!(
            placement_details(Details::new(), Some(&red)).to_json(),
            json!({ "placement": "player", "group": "Red", "channel": "evt-exercise-red" })
        );
        let watching = Placed { placement: Placement::Observer, group: None };
        assert_eq!(placement_details(Details::new(), Some(&watching)).to_json(), json!({ "placement": "observer" }));
        assert_eq!(placement_details(Details::new(), None).to_json(), json!({}));
        assert_eq!(red.said(), AccessPlace::Group { name: "Red".into(), channel: "evt-exercise-red".into() });
        assert_eq!(watching.said(), AccessPlace::Observer);
        assert_eq!(
            access(1, BRAVO, "external", "bravo-x-supervisor", "Supervisor", None).said(),
            "bravo-x-supervisor (Supervisor)"
        );
        assert_eq!(access(2, BRAVO, "individual", "bravo-ann", "", None).said(), "bravo-ann", "a member who gave no name");
    }

    #[test]
    fn those_told_when_a_team_leaves_are_the_organizers() {
        assert_eq!(event(1, 2).organizers(), Recipients::Teams(vec![Uuid::from_u128(10)]));
        assert_eq!(organized(1, 2).organizers(), Recipients::Administrators);
        let orphan = EventRow { host_team_id: None, ..event(1, 2) };
        assert_eq!(orphan.organizers(), Recipients::Teams(vec![]), "a deleted host has nobody left to tell");
    }

    #[test]
    fn nothing_can_be_done_to_an_event_that_is_over() {
        let ended = event(-3, -1);
        let mut cancelled = event(1, 2);
        cancelled.cancelled_at = Some(NOW);
        let organized_ended = organized(-3, -1);
        for (e, phase) in [(&ended, "ended"), (&cancelled, "cancelled"), (&organized_ended, "ended")] {
            for (relation, actor) in [(Some(Relation::Host), LEADER), (Some(Relation::Accepted), LEADER), (None, ADMIN)] {
                let v = view(e, relation, actor);
                assert_eq!(v["phase"], phase);
                assert!(allowed(&v).is_empty(), "{phase} {relation:?}");
            }
        }
    }

    #[test]
    fn a_team_that_declined_left_or_was_removed_is_no_longer_concerned() {
        assert_eq!(Relation::of_status("invited"), Some(Relation::Invited));
        assert_eq!(Relation::of_status("accepted"), Some(Relation::Accepted));
        for status in ["declined", "left", "removed", "host", ""] {
            assert_eq!(Relation::of_status(status), None, "{status}");
        }
    }

    #[test]
    fn events_are_listed_open_first_then_latest_finished() {
        let mut list = vec![(event(-9, -5), None), (event(5, 6), None), (event(-1, 2), None), (event(-4, -3), None)];
        sort_events(&mut list, NOW);
        let starts: Vec<i64> = list.iter().map(|(e, _)| (e.starts_at - NOW).whole_hours()).collect();
        assert_eq!(starts, [-1, 5, -4, -9], "running, upcoming, then the finished ones from the latest");
    }
}
