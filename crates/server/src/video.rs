//! Video streams: declared by teams, carried by the video server (MediaMTX), listed by TAK
//! Server to the members of their groups.
//!
//! A team declares a stream for its own channel or for an event it takes part in; the rules
//! (paths, keys, who may publish or watch, the groups a stream is listed to) are in
//! `teamtak_core::video`. A stream of an event is listed to the channel of the group its team
//! plays in, to every channel of the event when the team observes or when the organisers
//! show it to every group ([`set_every_group`]); its path and its addresses never change.
//! Here:
//!
//! - the API of the team page: list, declare, show the addresses, regenerate, delete;
//! - [`authorize`], which the video server asks about every device that connects, on the
//!   platform's internal port (nothing outside the stack reaches it);
//! - what the reconciliation needs: the feeds TAK Server must list ([`desired_feeds`]), and
//!   the devices to disconnect from streams that are no longer valid ([`stop_invalid`]);
//! - [`VideoServer`], the client of the video server's control API.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::PgPool;
use teamtak_core::events::{clock_now, phase, EventPhase, ScheduledEvent};
use teamtak_core::policy::{can, Action, VideoStreamRef};
use teamtak_core::reconcile::Change;
use teamtak_core::tak::VideoFeed;
use teamtak_core::video::{
    clean_label, event_feed_groups, feed_uid, may, may_relay, relay_path, shown_path, split_path, split_relay_path, stream_name,
    stream_path, DesiredFeed, StreamKeys, VideoAction, VideoEndpoints, FEED_UID_PREFIX,
};
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::audit::{self, AuditAction, Detail, Details, Target};
use crate::auth::{Account, CurrentAccount};
use crate::config::VideoConfig;
use crate::error::{is_unique_violation, ApiError, ApiResult};
use crate::events::{self, TeamEvent};
use crate::state::SharedState;
use crate::teams::{apply_change, team_context, TeamContext};

/// Streams a team may have in one channel.
const MAX_STREAMS_PER_CHANNEL: i64 = 20;

fn rfc3339(t: OffsetDateTime) -> String {
    t.format(&Rfc3339).unwrap_or_default()
}

// ------------------------------------------------------------------------------- the video server

/// A client or a device connected to the video server, as its control API names it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Peer {
    #[serde(rename = "type")]
    pub kind: String,
    pub id: String,
}

impl Peer {
    /// The protocol, as the UI shows it.
    pub fn protocol(&self) -> &'static str {
        match self.kind.as_str() {
            "rtspSession" => "rtsp",
            "rtspsSession" => "rtsps",
            "rtmpConn" => "rtmp",
            "rtmpsConn" => "rtmps",
            "srtConn" => "srt",
            "webRTCSession" => "webrtc",
            _ => "other",
        }
    }

    /// The part of the control API that disconnects it.
    fn kick_route(&self) -> Option<&'static str> {
        Some(match self.kind.as_str() {
            "rtspSession" => "rtspsessions",
            "rtspsSession" => "rtspssessions",
            "rtmpConn" => "rtmpconns",
            "rtmpsConn" => "rtmpsconns",
            "srtConn" => "srtconns",
            "webRTCSession" => "webrtcsessions",
            _ => return None,
        })
    }
}

/// A path of the video server that someone publishes to or watches.
#[derive(Debug, Clone, Deserialize)]
pub struct LivePath {
    pub name: String,
    /// True while a device publishes to it.
    #[serde(default)]
    pub ready: bool,
    #[serde(default, rename = "readyTime")]
    pub ready_time: Option<String>,
    #[serde(default)]
    pub source: Option<Peer>,
    #[serde(default)]
    pub readers: Vec<Peer>,
    #[serde(default)]
    pub tracks: Vec<String>,
    /// Devices that watch it through its relay paths ([`fold_relays`]).
    #[serde(skip)]
    pub relayed: usize,
    /// The video server's own connections that feed those relay paths, among its readers.
    #[serde(skip)]
    pub relays: usize,
}

impl LivePath {
    /// How many devices watch it: on its path, or through a relay path (ATAK).
    pub fn viewers(&self) -> usize {
        self.readers.len().saturating_sub(self.relays) + self.relayed
    }

    /// What the team page shows of a stream being published.
    fn view(&self) -> Value {
        json!({
            "ready": self.ready,
            "since": self.ready_time,
            "readers": self.viewers(),
            "tracks": self.tracks,
            "protocol": self.source.as_ref().map(Peer::protocol),
        })
    }
}

#[derive(Deserialize)]
struct PathList {
    #[serde(default)]
    items: Vec<LivePath>,
}

/// The paths in use as they are shown: each relay path ([`relay_path`]) is folded into its
/// stream's, whose viewers then count those watching through it. The name of a relay path
/// holds the view key: it is shown to nobody, administrators included. A relay path whose
/// stream is not in use is left out.
pub fn fold_relays(paths: Vec<LivePath>) -> Vec<LivePath> {
    let (relays, mut streams): (Vec<LivePath>, Vec<LivePath>) =
        paths.into_iter().partition(|p| split_relay_path(&p.name).is_some());
    for relay in relays {
        let Some((stream, _)) = split_relay_path(&relay.name) else { continue };
        if let Some(own) = streams.iter_mut().find(|p| p.name == stream) {
            own.relayed += relay.readers.len();
            // Once ready, a relay reads the stream's path as a device does.
            if relay.ready {
                own.relays += 1;
            }
        }
    }
    streams
}

/// The video server's control API (`/v3/…` of MediaMTX), on the Docker network.
pub struct VideoServer {
    http: reqwest::Client,
    api_url: String,
    pub endpoints: VideoEndpoints,
}

impl VideoServer {
    pub fn new(config: &VideoConfig) -> anyhow::Result<Self> {
        // Plain HTTP on the Docker network; the helper also sets up TLS, which reqwest wants.
        let http = teamtak_core::public_http_client(Duration::from_secs(5)).map_err(anyhow::Error::msg)?;
        Ok(Self { http, api_url: config.api_url.clone(), endpoints: config.endpoints.clone() })
    }

    /// Every path someone publishes to or watches, relay paths included: their names hold a
    /// key. For showing, [`VideoServer::streams_in_use`].
    async fn live_paths(&self) -> Result<Vec<LivePath>, String> {
        let url = format!("{}/v3/paths/list?itemsPerPage=1000", self.api_url);
        let response = self.http.get(&url).send().await.map_err(|e| format!("the video server does not answer: {e}"))?;
        if !response.status().is_success() {
            return Err(format!("the video server answered {} to GET /v3/paths/list", response.status()));
        }
        let list: PathList = response.json().await.map_err(|e| format!("unexpected answer from the video server: {e}"))?;
        Ok(list.items)
    }

    /// The streams in use, as the team page and the monitoring show them ([`fold_relays`]).
    pub async fn streams_in_use(&self) -> Result<Vec<LivePath>, String> {
        self.live_paths().await.map(fold_relays)
    }

    /// Disconnects whoever publishes to or watches a path. Returns how many were. The
    /// source of a relay path is the video server itself, which no route disconnects.
    pub async fn stop(&self, path: &LivePath) -> usize {
        let shown = shown_path(&path.name);
        let mut stopped = 0;
        for peer in path.source.iter().chain(&path.readers) {
            let Some(route) = peer.kick_route() else { continue };
            let url = format!("{}/v3/{route}/kick/{}", self.api_url, peer.id);
            match self.http.post(&url).send().await {
                Ok(r) if r.status().is_success() => stopped += 1,
                // Gone in the meantime.
                Ok(r) if r.status() == reqwest::StatusCode::NOT_FOUND => {}
                Ok(r) => tracing::warn!(path = shown, peer = %peer.id, status = %r.status(), "video: disconnection refused"),
                Err(e) => tracing::warn!(path = shown, peer = %peer.id, error = %e, "video: disconnection failed"),
            }
        }
        stopped
    }

    /// Disconnects whoever uses a stream, on its path or through a relay path of it.
    async fn stop_stream(&self, stream: &str) {
        match self.live_paths().await {
            Ok(paths) => {
                for path in paths.iter().filter(|p| shown_path(&p.name) == stream) {
                    self.stop(path).await;
                }
            }
            Err(e) => tracing::warn!(path = stream, error = %e, "video: devices of the stream not disconnected"),
        }
    }
}

// ------------------------------------------------------------------------------- streams

/// A stream, with what decides whether it is valid: its team and, for an event's stream, the
/// event and whether the team takes part.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct StreamRow {
    pub id: Uuid,
    pub team_id: Uuid,
    pub team_name: String,
    pub team_status: String,
    pub event_id: Option<Uuid>,
    pub group_name: String,
    pub name: String,
    pub label: String,
    pub generation: i32,
    pub created_by: Option<Uuid>,
    pub created_at: OffsetDateTime,
    pub regenerated_at: Option<OffsetDateTime>,
    pub event_name: Option<String>,
    pub starts_at: Option<OffsetDateTime>,
    pub ends_at: Option<OffsetDateTime>,
    pub cancelled_at: Option<OffsetDateTime>,
    /// The team hosts the event or accepted to take part.
    pub takes_part: bool,
    /// The organisers of the event show it to every group, not only to its team's.
    pub every_group: bool,
    /// The TAK groups its feed was last registered for; `None` when nothing is remembered.
    pub listed_groups: Option<Vec<String>>,
}

/// Columns of [`StreamRow`]. A macro, because sqlx only accepts SQL known at compile time.
macro_rules! stream_select {
    () => {
        "SELECT s.id, s.team_id, t.name AS team_name, t.status AS team_status, s.event_id, s.group_name, s.name, s.label,
                s.generation, s.created_by, s.created_at, s.regenerated_at,
                e.name AS event_name, e.starts_at, e.ends_at, e.cancelled_at,
                COALESCE(e.host_team_id = s.team_id OR EXISTS (
                    SELECT 1 FROM event_teams p WHERE p.event_id = s.event_id AND p.team_id = s.team_id AND p.status = 'accepted'
                ), false) AS takes_part,
                s.every_group, s.listed_groups
           FROM video_streams s JOIN teams t ON t.id = s.team_id LEFT JOIN events e ON e.id = s.event_id"
    };
}

impl StreamRow {
    pub fn path(&self) -> String {
        stream_path(&self.group_name, &self.name)
    }

    fn event_phase(&self, now: OffsetDateTime) -> Option<EventPhase> {
        Some(phase(self.starts_at?, self.ends_at?, self.cancelled_at, now))
    }

    /// The stream's group exists for its team at `now`: the team is active and, for an
    /// event's stream, the event runs and the team takes part. The same rule as the TAK
    /// groups of the team's accounts (`teamtak_core::events::team_groups`).
    pub fn is_valid(&self, now: OffsetDateTime) -> bool {
        self.team_status == "active"
            && match self.event_id {
                None => true,
                Some(_) => self.takes_part && self.event_phase(now) == Some(EventPhase::Running),
            }
    }

    /// The TAK groups TAK Server must list it to: its team's for a stream of the team's
    /// channel; for a stream of an event, the channels its team has in the event, or every
    /// channel when the organisers show it to every group. None for an event the caller
    /// does not know.
    pub fn feed_groups(&self, events: &BTreeMap<Uuid, ScheduledEvent>) -> BTreeSet<String> {
        match self.event_id {
            None => BTreeSet::from([self.group_name.clone()]),
            Some(event_id) => {
                events.get(&event_id).map(|e| event_feed_groups(e, self.team_id, self.every_group)).unwrap_or_default()
            }
        }
    }

    pub fn keys(&self, mac_key: &[u8]) -> StreamKeys {
        StreamKeys::derive(mac_key, self.id, self.generation)
    }

    /// The name devices show: the stream's, then its team's, so that the streams of an
    /// event tell their teams apart.
    pub fn alias(&self) -> String {
        format!("{} · {}", self.label, self.team_name)
    }

    fn as_ref_for(&self, account: &Account) -> VideoStreamRef {
        VideoStreamRef { declared_by_actor: self.created_by == Some(account.id) }
    }
}

/// Every stream whose group exists at `now`.
pub async fn valid_streams(db: &PgPool, now: OffsetDateTime) -> sqlx::Result<Vec<StreamRow>> {
    let rows: Vec<StreamRow> =
        sqlx::query_as(concat!(stream_select!(), " WHERE t.status = 'active' ORDER BY s.created_at")).fetch_all(db).await?;
    Ok(rows.into_iter().filter(|s| s.is_valid(now)).collect())
}

/// The feeds TAK Server must list: one per valid stream, for its groups, with the address to
/// watch it from. `events` holds the events that may be running, by identifier: a stream
/// of an event that is not among them is listed to nobody.
pub fn desired_feeds(
    streams: &[StreamRow],
    events: &BTreeMap<Uuid, ScheduledEvent>,
    endpoints: &VideoEndpoints,
    mac_key: &[u8],
) -> Vec<DesiredFeed> {
    streams
        .iter()
        .filter_map(|s| {
            let groups = s.feed_groups(events);
            if groups.is_empty() {
                tracing::warn!(stream = %s.id, "video: a valid stream has no group to be listed to");
                return None;
            }
            let path = s.path();
            let url = endpoints.feed_url(&path, &s.keys(mac_key).view);
            let registered_for = s.listed_groups.as_ref().map(|g| g.iter().cloned().collect());
            Some(DesiredFeed { feed: VideoFeed { uid: feed_uid(s.id), alias: s.alias(), url }, groups, path, registered_for })
        })
        .collect()
}

/// Remembers the groups a pass registered feeds for: TAK Server will not say. A feed whose
/// groups could not be written is registered again by the next pass.
pub async fn remember_registered(db: &PgPool, registered: &[(String, BTreeSet<String>)]) {
    for (uid, groups) in registered {
        let Some(id) = uid.strip_prefix(FEED_UID_PREFIX).and_then(|id| Uuid::parse_str(id).ok()) else { continue };
        let groups: Vec<&str> = groups.iter().map(String::as_str).collect();
        if let Err(e) =
            sqlx::query("UPDATE video_streams SET listed_groups = $2 WHERE id = $1").bind(id).bind(&groups).execute(db).await
        {
            tracing::warn!(stream = %id, error = %e, "video: the groups of a feed were not recorded");
        }
    }
}

/// The paths in use that belong to no valid stream: a stream deleted, an event over, a team
/// suspended; a relay path that names an old view key.
fn invalid_paths<'a>(paths: &'a [LivePath], valid: &[StreamRow], mac_key: &[u8]) -> Vec<&'a LivePath> {
    let valid: BTreeSet<String> = valid.iter().flat_map(|s| [s.path(), relay_path(&s.path(), &s.keys(mac_key).view)]).collect();
    paths.iter().filter(|p| !valid.contains(&p.name)).collect()
}

/// Disconnects the devices that publish to or watch a path of no valid stream
/// ([`invalid_paths`]). The video server only checks keys when a device connects; this is what
/// cuts those already connected. Returns what was done, for the reconciliation's journal,
/// which names the stream's path, never a key.
pub async fn stop_invalid(video: &VideoServer, valid: &[StreamRow], mac_key: &[u8]) -> Vec<Change> {
    let paths = match video.live_paths().await {
        Ok(paths) => paths,
        Err(e) => {
            tracing::warn!(error = %e, "video: the streams in use could not be checked");
            return Vec::new();
        }
    };
    let mut changes = Vec::new();
    for path in invalid_paths(&paths, valid, mac_key) {
        if video.stop(path).await > 0 {
            let shown = shown_path(&path.name);
            let group = split_path(shown).map(|(g, _)| g.to_string()).unwrap_or_default();
            changes.push(Change::VideoStopped { path: shown.to_string(), group });
        }
    }
    changes
}

// ------------------------------------------------------------------------------- the team's API

fn video_of(state: &SharedState) -> ApiResult<&VideoServer> {
    state.video.as_deref().ok_or(ApiError::VideoOff)
}

/// A stream in a list: no key in it.
fn stream_view(
    stream: &StreamRow,
    ctx: &TeamContext,
    account: &Account,
    live: &BTreeMap<String, LivePath>,
    now: OffsetDateTime,
) -> Value {
    let own = stream.team_id == ctx.team.id;
    let r = stream.as_ref_for(account);
    let path = stream.path();
    json!({
        "id": stream.id,
        "label": stream.label,
        "name": stream.name,
        "path": path,
        "team_name": stream.team_name,
        "own": own,
        "declared_by_me": r.declared_by_actor,
        "created_at": rfc3339(stream.created_at),
        "regenerated_at": stream.regenerated_at.map(rfc3339),
        "valid": stream.is_valid(now),
        // Shown to every group of its event by the organisers.
        "every_group": stream.event_id.is_some() && stream.every_group,
        "live": live.get(&path).map(LivePath::view),
        // The keys of a stream are its team's: the other teams of an event watch it in ATAK.
        "can_use": own && can(ctx.actor, Action::UseVideoStream),
        "can_manage": own && can(ctx.actor, Action::ManageVideoStream(r)),
    })
}

/// `GET /api/teams/{id}/video`: the streams of the team's channel and of the events it takes
/// part in that are not over, with what the video server says of them. Of the other teams of
/// an event, the team sees the streams TAK Server lists to its own devices: those of the
/// teams of its group, and those the organisers show to every group.
pub async fn team_video(
    State(state): State<SharedState>,
    CurrentAccount(account): CurrentAccount,
    Path(team_id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let ctx = team_context(&state, team_id, &account).await?;
    let Some(video) = state.video.as_deref() else {
        return Ok(Json(json!({ "enabled": false })));
    };
    let now = clock_now();
    let events = events::open_events_of(&state.db, team_id, now).await?;
    let event_ids: Vec<Uuid> = events.iter().map(|e| e.id).collect();
    let streams: Vec<StreamRow> = sqlx::query_as(concat!(
        stream_select!(),
        " WHERE (s.team_id = $1 AND s.event_id IS NULL) OR s.event_id = ANY($2) ORDER BY s.created_at"
    ))
    .bind(team_id)
    .bind(&event_ids)
    .fetch_all(&state.db)
    .await?;
    let (live, reachable) = match video.streams_in_use().await {
        Ok(paths) => (paths.into_iter().map(|p| (p.name.clone(), p)).collect(), true),
        Err(e) => {
            tracing::warn!(error = %e, "video: live streams not read");
            (BTreeMap::new(), false)
        }
    };
    let active = ctx.team.require_active().is_ok();
    let views = |event: Option<&TeamEvent>| -> Vec<Value> {
        streams
            .iter()
            .filter(|s| s.event_id == event.map(|e| e.id))
            // Another team's stream is shown while it is valid and listed to a channel this
            // team has: it is then in ATAK too.
            .filter(|s| {
                s.team_id == team_id
                    || event.is_some_and(|e| {
                        s.is_valid(now)
                            && event_feed_groups(&e.standing, s.team_id, s.every_group).iter().any(|g| e.channels.contains(g))
                    })
            })
            .map(|s| stream_view(s, &ctx, &account, &live, now))
            .collect()
    };
    let mut channels = vec![json!({
        "group": ctx.team.slug,
        "groups": [ctx.team.slug],
        "observes": false,
        "kind": "team",
        "name": ctx.team.name,
        "event_id": null,
        "phase": null,
        "streams": views(None),
    })];
    for event in &events {
        let mut channel = event.channel_json();
        channel.insert("streams".into(), json!(views(Some(event))));
        channels.push(Value::Object(channel));
    }
    let endpoints = &video.endpoints;
    Ok(Json(json!({
        "enabled": true,
        "reachable": reachable,
        "server": { "host": endpoints.host, "rtsp_port": endpoints.rtsp_port, "rtmp_port": endpoints.rtmp_port, "srt_port": endpoints.srt_port },
        "channels": channels,
        "permissions": { "create": active && can(ctx.actor, Action::CreateVideoStream) },
    })))
}

#[derive(Deserialize)]
pub struct CreateStreamBody {
    label: String,
    /// The event whose channel the stream is for; none for the team's own channel.
    #[serde(default)]
    event_id: Option<Uuid>,
}

#[derive(Serialize)]
pub struct Created {
    id: Uuid,
    path: String,
    /// False when TAK Server could not be told yet: the periodic pass will.
    synced: bool,
}

/// `POST /api/teams/{id}/video`: declares a stream. Its name comes from its label; its path
/// starts with the team's channel, or with the event's own when one is given, which must not
/// be over and must count the team among its participants. The path says nothing of the
/// group the team plays in, and stays when the team is moved to another.
pub async fn create_stream(
    State(state): State<SharedState>,
    CurrentAccount(account): CurrentAccount,
    Path(team_id): Path<Uuid>,
    Json(body): Json<CreateStreamBody>,
) -> ApiResult<(StatusCode, Json<Created>)> {
    video_of(&state)?;
    let ctx = team_context(&state, team_id, &account).await?;
    ctx.team.require_active()?;
    ctx.require(Action::CreateVideoStream)?;
    let label = clean_label(&body.label).ok_or(ApiError::InvalidInput)?;
    let name = stream_name(&label).ok_or(ApiError::InvalidStreamName)?;
    let group = match body.event_id {
        None => ctx.team.slug.clone(),
        Some(event_id) => {
            let now = clock_now();
            let event = events::open_events_of(&state.db, team_id, now).await?.into_iter().find(|e| e.id == event_id);
            match event {
                Some(event) => event.channel,
                // Over, or the team does not take part: tell which without saying more.
                None => {
                    let (exists,): (bool,) = sqlx::query_as(
                        "SELECT EXISTS (SELECT 1 FROM events e LEFT JOIN event_teams p ON p.event_id = e.id AND p.team_id = $2
                                         WHERE e.id = $1 AND (e.host_team_id = $2 OR p.status = 'accepted'))",
                    )
                    .bind(event_id)
                    .bind(team_id)
                    .fetch_one(&state.db)
                    .await?;
                    return Err(if exists { ApiError::EventClosed } else { ApiError::NotFound });
                }
            }
        }
    };

    let mut tx = state.db.begin().await?;
    let (count,): (i64,) =
        sqlx::query_as("SELECT count(*) FROM video_streams WHERE team_id = $1 AND event_id IS NOT DISTINCT FROM $2")
            .bind(team_id)
            .bind(body.event_id)
            .fetch_one(&mut *tx)
            .await?;
    if count >= MAX_STREAMS_PER_CHANNEL {
        return Err(ApiError::TooManyVideoStreams);
    }
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO video_streams (id, team_id, event_id, group_name, name, label, created_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(id)
    .bind(team_id)
    .bind(body.event_id)
    .bind(&group)
    .bind(&name)
    .bind(&label)
    .bind(account.id)
    .execute(&mut *tx)
    .await
    .map_err(|e| {
        if is_unique_violation(&e, "video_streams_team_path_idx") || is_unique_violation(&e, "video_streams_event_path_idx") {
            ApiError::StreamNameTaken
        } else {
            e.into()
        }
    })?;
    tx.commit().await?;
    let path = stream_path(&group, &name);
    tracing::info!(team = %ctx.team.slug, path, by = %account.email, "video stream declared");
    let details = Details::new().text(Detail::Channel, &group);
    audit::record(
        &state.db,
        audit::Actor::Account(&account),
        AuditAction::VideoStreamCreated,
        Target::in_team(&ctx.team, &path),
        details,
    )
    .await;
    let synced = apply_change(&state).await;
    Ok((StatusCode::CREATED, Json(Created { id, path, synced })))
}

/// Loads a stream and the caller's rights on it. Only its team's members may see its keys:
/// to anyone else, it does not exist.
async fn stream_context(state: &SharedState, stream_id: Uuid, account: &Account) -> ApiResult<(StreamRow, TeamContext)> {
    let stream: Option<StreamRow> =
        sqlx::query_as(concat!(stream_select!(), " WHERE s.id = $1")).bind(stream_id).fetch_optional(&state.db).await?;
    let stream = stream.ok_or(ApiError::NotFound)?;
    let ctx = team_context(state, stream.team_id, account).await?;
    if !can(ctx.actor, Action::UseVideoStream) {
        return Err(ApiError::NotFound);
    }
    Ok((stream, ctx))
}

/// `GET /api/video-streams/{id}`: the addresses to publish to and to watch from, keys
/// included.
pub async fn stream_detail(
    State(state): State<SharedState>,
    CurrentAccount(account): CurrentAccount,
    Path(stream_id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let video = video_of(&state)?;
    let (stream, ctx) = stream_context(&state, stream_id, &account).await?;
    let now = clock_now();
    let keys = stream.keys(state.secrets.mac_key());
    let path = stream.path();
    // The keys are shown: who saw them is recorded, the keys never are.
    let details = Details::new().text(Detail::Channel, &stream.group_name);
    audit::record(
        &state.db,
        audit::Actor::Account(&account),
        AuditAction::VideoStreamKeysViewed,
        Target::in_team(&ctx.team, &path),
        details,
    )
    .await;
    let endpoints = &video.endpoints;
    let live = match video.streams_in_use().await {
        Ok(paths) => paths.iter().find(|p| p.name == path).map(LivePath::view),
        Err(_) => None,
    };
    // Of the groups it is listed to, the team is told its own: a stream shown to every
    // group says so without naming the channels of the others.
    let (listed_to, observes) = match stream.event_id {
        None => (vec![stream.group_name.clone()], false),
        Some(event_id) => match events::standings(&state.db, &[event_id]).await?.remove(&event_id) {
            Some(standing) => (standing.team_channels(stream.team_id), standing.team_is_observer(stream.team_id)),
            None => (Vec::new(), false),
        },
    };
    Ok(Json(json!({
        "id": stream.id,
        "label": stream.label,
        "name": stream.name,
        "path": path,
        "channel": {
            // The channel TAK Server lists it to among those its team has: the team's, or in
            // an event the one of its group (every channel for a team that observes).
            "group": listed_to.first().unwrap_or(&stream.group_name),
            "groups": listed_to,
            "observes": observes,
            "kind": if stream.event_id.is_some() { "event" } else { "team" },
            "name": stream.event_name.clone().unwrap_or_else(|| ctx.team.name.clone()),
            "phase": stream.event_phase(now).map(EventPhase::as_str),
        },
        "every_group": stream.event_id.is_some() && stream.every_group,
        "valid": stream.is_valid(now),
        "live": live,
        "server": { "host": endpoints.host, "rtsp_port": endpoints.rtsp_port, "rtmp_port": endpoints.rtmp_port, "srt_port": endpoints.srt_port },
        "publish": { "user": teamtak_core::video::PUBLISH_USER, "key": keys.publish, "urls": endpoints.publish_urls(&path, &keys.publish) },
        "view": { "user": teamtak_core::video::VIEW_USER, "key": keys.view, "urls": endpoints.view_urls(&path, &keys.view) },
        "created_at": rfc3339(stream.created_at),
        "regenerated_at": stream.regenerated_at.map(rfc3339),
        "can_manage": can(ctx.actor, Action::ManageVideoStream(stream.as_ref_for(&account))),
    })))
}

/// `POST /api/video-streams/{id}/regenerate`: new keys. The devices that use the stream are
/// disconnected and must be given the new addresses; ATAK gets its own from TAK Server.
pub async fn regenerate_stream(
    State(state): State<SharedState>,
    CurrentAccount(account): CurrentAccount,
    Path(stream_id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let video = video_of(&state)?;
    let (stream, ctx) = stream_context(&state, stream_id, &account).await?;
    ctx.require(Action::ManageVideoStream(stream.as_ref_for(&account)))?;
    sqlx::query("UPDATE video_streams SET generation = generation + 1, regenerated_at = now() WHERE id = $1")
        .bind(stream.id)
        .execute(&state.db)
        .await?;
    let path = stream.path();
    video.stop_stream(&path).await;
    tracing::info!(path, by = %account.email, "video stream keys regenerated");
    let details = Details::new().text(Detail::Channel, &stream.group_name);
    audit::record(
        &state.db,
        audit::Actor::Account(&account),
        AuditAction::VideoStreamRegenerated,
        Target::in_team(&ctx.team, &path),
        details,
    )
    .await;
    let synced = apply_change(&state).await;
    Ok(Json(json!({ "synced": synced })))
}

/// `DELETE /api/video-streams/{id}`: the stream is gone from TAK Server and from the video
/// server, and whoever used it is disconnected.
pub async fn delete_stream(
    State(state): State<SharedState>,
    CurrentAccount(account): CurrentAccount,
    Path(stream_id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let video = video_of(&state)?;
    let (stream, ctx) = stream_context(&state, stream_id, &account).await?;
    ctx.require(Action::ManageVideoStream(stream.as_ref_for(&account)))?;
    sqlx::query("DELETE FROM video_streams WHERE id = $1").bind(stream.id).execute(&state.db).await?;
    let path = stream.path();
    video.stop_stream(&path).await;
    tracing::info!(path, by = %account.email, "video stream removed");
    let details = Details::new().text(Detail::Channel, &stream.group_name);
    audit::record(
        &state.db,
        audit::Actor::Account(&account),
        AuditAction::VideoStreamRemoved,
        Target::in_team(&ctx.team, &path),
        details,
    )
    .await;
    let synced = apply_change(&state).await;
    Ok(Json(json!({ "synced": synced })))
}

// ------------------------------------------------------------------------------- the organisers of an event

/// The streams declared for an event by the teams that take part in it, for its organisers:
/// which team each is from and the groups TAK Server lists it to. No key, no address.
pub async fn event_streams_view(db: &PgPool, event_id: Uuid, standing: &ScheduledEvent) -> sqlx::Result<Vec<Value>> {
    let streams: Vec<StreamRow> =
        sqlx::query_as(concat!(stream_select!(), " WHERE s.event_id = $1 ORDER BY t.name, s.created_at"))
            .bind(event_id)
            .fetch_all(db)
            .await?;
    Ok(streams
        .iter()
        .filter(|s| s.takes_part)
        .map(|s| {
            let listed_to = event_feed_groups(standing, s.team_id, s.every_group);
            let groups: Vec<Uuid> = standing.groups.iter().filter(|g| listed_to.contains(&g.channel)).map(|g| g.id).collect();
            json!({
                "id": s.id,
                "label": s.label,
                "path": s.path(),
                "team_id": s.team_id,
                "team_name": s.team_name,
                "every_group": s.every_group,
                // The team observes: its stream is listed to every group whatever is chosen.
                "team_observes": standing.team_is_observer(s.team_id),
                "group_ids": groups,
            })
        })
        .collect())
}

#[derive(Deserialize)]
pub struct StreamAudienceBody {
    /// True: TAK Server lists the stream to every group of the event; false: to the group of
    /// its team only.
    every_group: bool,
}

/// Shows a stream declared for an event to every group of the event, or to the group of its
/// team only again. For the organisers of the event, which must not be over (the caller
/// checked both). The stream keeps its path, its keys and its addresses.
pub async fn set_every_group(
    state: &SharedState,
    event_id: Uuid,
    event_name: &str,
    stream_id: Uuid,
    body: StreamAudienceBody,
    by: &Account,
) -> ApiResult<Value> {
    video_of(state)?;
    let stream: Option<StreamRow> = sqlx::query_as(concat!(stream_select!(), " WHERE s.id = $1 AND s.event_id = $2"))
        .bind(stream_id)
        .bind(event_id)
        .fetch_optional(&state.db)
        .await?;
    // A stream of another event, or of the team's own channel, is not this event's to show.
    let stream = stream.filter(|s| s.takes_part).ok_or(ApiError::NotFound)?;
    let changed = stream.every_group != body.every_group;
    if changed {
        sqlx::query("UPDATE video_streams SET every_group = $2 WHERE id = $1")
            .bind(stream.id)
            .bind(body.every_group)
            .execute(&state.db)
            .await?;
        let path = stream.path();
        tracing::info!(path, every_group = body.every_group, by = %by.email, "video stream of an event shown to other groups");
        let action =
            if body.every_group { AuditAction::VideoStreamShownToEveryGroup } else { AuditAction::VideoStreamShownToItsGroup };
        // Recorded on the team of the stream: it is the one whose stream is shown.
        let target = Target::in_team_named(stream.team_id, &stream.team_name, &path);
        audit::record(&state.db, audit::Actor::Account(by), action, target, Details::new().text(Detail::Event, event_name)).await;
    }
    let synced = apply_change(state).await;
    Ok(json!({ "id": stream.id, "every_group": body.every_group, "synced": synced }))
}

// ------------------------------------------------------------------------------- the video server's questions

/// What the video server sends about a device that wants to publish or watch (MediaMTX's
/// HTTP authentication). The fields it adds besides these are ignored.
#[derive(Debug, Deserialize)]
pub struct AuthRequest {
    #[serde(default)]
    user: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    action: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    protocol: String,
    #[serde(default)]
    ip: String,
}

/// `POST /internal/video/auth`, on the internal port: 200 lets the device in, anything else
/// keeps it out. Without credentials the answer is 401, on which the video server asks the
/// device for them (RTSP does so before sending any); a relay path needs none, it names the
/// view key itself ([`relay_path`]). The key in a relay path is never logged.
pub async fn authorize(State(state): State<SharedState>, Json(request): Json<AuthRequest>) -> StatusCode {
    if state.video.is_none() {
        return StatusCode::FORBIDDEN;
    }
    let relay_key = split_relay_path(&request.path).map(|(_, key)| key);
    if relay_key.is_none() && request.user.is_empty() && request.password.is_empty() {
        return StatusCode::UNAUTHORIZED;
    }
    let action = VideoAction::parse(&request.action);
    let shown = shown_path(&request.path);
    let allowed = match split_path(shown) {
        None => false,
        Some((group, name)) => {
            let candidates: Result<Vec<StreamRow>, _> =
                sqlx::query_as(concat!(stream_select!(), " WHERE s.group_name = $1 AND s.name = $2"))
                    .bind(group)
                    .bind(name)
                    .fetch_all(&state.db)
                    .await;
            match candidates {
                Ok(rows) => {
                    let now = clock_now();
                    // Several events can have had the same group, one at a time: at most one
                    // of their streams is valid now.
                    rows.iter().find(|s| s.is_valid(now)).is_some_and(|s| {
                        let keys = s.keys(state.secrets.mac_key());
                        match relay_key {
                            Some(key) => may_relay(action, key, &keys),
                            None => may(action, &request.user, &request.password, &keys),
                        }
                    })
                }
                Err(e) => {
                    tracing::error!(error = %e, "video: authentication not checked");
                    return StatusCode::SERVICE_UNAVAILABLE;
                }
            }
        }
    };
    let relayed = relay_key.is_some();
    if allowed {
        tracing::debug!(path = shown, relayed, action = %request.action, protocol = %request.protocol, "video: allowed");
        StatusCode::OK
    } else {
        tracing::info!(path = shown, relayed, action = %request.action, protocol = %request.protocol, ip = %request.ip, "video: refused");
        StatusCode::FORBIDDEN
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    fn stream(
        team_status: &str,
        event: Option<(OffsetDateTime, OffsetDateTime, Option<OffsetDateTime>)>,
        takes_part: bool,
    ) -> StreamRow {
        StreamRow {
            id: Uuid::new_v4(),
            team_id: Uuid::new_v4(),
            team_name: "Alpha".into(),
            team_status: team_status.into(),
            event_id: event.map(|_| Uuid::new_v4()),
            group_name: if event.is_some() { "evt-exercise".into() } else { "alpha".into() },
            name: "drone-1".into(),
            label: "Drone 1".into(),
            generation: 1,
            created_by: None,
            created_at: datetime!(2026-11-21 08:00 UTC),
            regenerated_at: None,
            event_name: event.map(|_| "Exercise".into()),
            starts_at: event.map(|e| e.0),
            ends_at: event.map(|e| e.1),
            cancelled_at: event.and_then(|e| e.2),
            takes_part,
            every_group: false,
            listed_groups: None,
        }
    }

    #[test]
    fn a_stream_is_valid_while_its_group_exists() {
        let now = datetime!(2026-11-21 10:00 UTC);
        let (before, after) = (datetime!(2026-11-21 09:00 UTC), datetime!(2026-11-21 11:00 UTC));
        assert!(stream("active", None, false).is_valid(now), "the team's own channel");
        for status in ["pending", "suspended", "rejected"] {
            assert!(!stream(status, None, false).is_valid(now), "{status}");
        }
        assert!(stream("active", Some((before, after, None)), true).is_valid(now), "a running event the team takes part in");
        assert!(!stream("active", Some((before, after, None)), false).is_valid(now), "the team left the event");
        assert!(!stream("active", Some((after, after, None)), true).is_valid(now), "not started yet");
        assert!(!stream("active", Some((before, now, None)), true).is_valid(now), "the end is exclusive");
        assert!(!stream("active", Some((before, after, Some(before))), true).is_valid(now), "cancelled");
        assert!(!stream("suspended", Some((before, after, None)), true).is_valid(now));
    }

    #[test]
    fn feeds_carry_the_view_address_and_the_team() {
        let mut s = stream("active", None, false);
        let endpoints = VideoEndpoints { host: "tak.example.org".into(), rtsp_port: 8554, rtmp_port: 1935, srt_port: 8890 };
        let feeds = desired_feeds(std::slice::from_ref(&s), &BTreeMap::new(), &endpoints, b"key");
        assert_eq!(feeds.len(), 1);
        let feed = &feeds[0];
        assert_eq!(feed.groups, BTreeSet::from(["alpha".to_string()]));
        assert_eq!(feed.path, "alpha/drone-1");
        assert_eq!(feed.registered_for, None, "nothing remembered of a stream never registered");
        assert_eq!(feed.feed.alias, "Drone 1 · Alpha");
        assert_eq!(feed.feed.uid, feed_uid(s.id));
        let view = s.keys(b"key").view;
        // TAK Server hands ATAK the host, the port and the path of the address, never a user
        // or a password: the view key goes in the path.
        assert_eq!(feed.feed.url, format!("rtsp://tak.example.org:8554/alpha/drone-1/{view}"));
        assert!(!feed.feed.url.contains(&s.keys(b"key").publish), "the publish key never goes to TAK Server");
        s.listed_groups = Some(vec!["alpha".into()]);
        let feeds = desired_feeds(std::slice::from_ref(&s), &BTreeMap::new(), &endpoints, b"key");
        assert_eq!(feeds[0].registered_for, Some(feeds[0].groups.clone()));
    }

    #[test]
    fn the_feed_of_an_event_stream_follows_its_team_and_keeps_its_address() {
        use teamtak_core::events::{GroupChannel, Placement};
        let now = datetime!(2026-11-21 10:00 UTC);
        let (before, after) = (datetime!(2026-11-21 09:00 UTC), datetime!(2026-11-21 11:00 UTC));
        let mut s = stream("active", Some((before, after, None)), true);
        let event_id = s.event_id.unwrap();
        let (blue, red) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let mut event = ScheduledEvent {
            id: event_id,
            starts_at: before,
            ends_at: after,
            cancelled_at: None,
            groups: vec![
                GroupChannel { id: blue, channel: "evt-exercise".into() },
                GroupChannel { id: red, channel: "evt-exercise-red".into() },
            ],
            observer_channel: Some("evt-exercise-observers".into()),
            teams: [s.team_id].into(),
            team_placements: Default::default(),
            access_placements: Default::default(),
        };
        let endpoints = VideoEndpoints { host: "tak.example.org".into(), rtsp_port: 8554, rtmp_port: 1935, srt_port: 8890 };
        let feed_of = |s: &StreamRow, event: &ScheduledEvent| {
            let events = BTreeMap::from([(event.id, event.clone())]);
            desired_feeds(std::slice::from_ref(s), &events, &endpoints, b"key").remove(0)
        };
        let groups = |names: &[&str]| -> BTreeSet<String> { names.iter().map(|g| g.to_string()).collect() };
        assert!(s.is_valid(now));
        let first = feed_of(&s, &event);
        assert_eq!(first.groups, groups(&["evt-exercise"]), "a team nobody placed: the first group");
        assert_eq!(first.path, "evt-exercise/drone-1");

        event.team_placements.insert(s.team_id, Placement::Group(red));
        let moved = feed_of(&s, &event);
        assert_eq!(moved.groups, groups(&["evt-exercise-red"]), "listed to the group its team was moved to");
        assert_eq!((moved.path.as_str(), &moved.feed), (first.path.as_str(), &first.feed), "same path, same name, same address");

        s.every_group = true;
        assert_eq!(feed_of(&s, &event).groups, groups(&["evt-exercise", "evt-exercise-red"]), "shown to every group");
        s.every_group = false;
        event.team_placements.insert(s.team_id, Placement::Observer);
        assert_eq!(feed_of(&s, &event).groups, groups(&["evt-exercise", "evt-exercise-red"]), "a team that observes");

        // An event the pass does not know: listed to nobody rather than to the wrong group.
        assert!(desired_feeds(std::slice::from_ref(&s), &BTreeMap::new(), &endpoints, b"key").is_empty());
    }

    fn live(name: &str, ready: bool, source: &str, readers: usize) -> LivePath {
        LivePath {
            name: name.into(),
            ready,
            ready_time: None,
            source: Some(Peer { kind: source.into(), id: String::new() }),
            readers: (0..readers).map(|i| Peer { kind: "rtspSession".into(), id: format!("{name}-{i}") }).collect(),
            tracks: vec![],
            relayed: 0,
            relays: 0,
        }
    }

    #[test]
    fn a_relay_path_is_shown_as_its_stream() {
        let key = "abcdefghijkmnpqrstuvwxyz";
        let old = "zyxwvutsrqpnmkjihgfedcba";
        // As MediaMTX 1.21.4 lists them: the stream read by one device directly and by the
        // relay; the relay read by two ATAK; a relay of a stream nobody publishes to.
        let paths = vec![
            live("alpha/drone-1", true, "rtspSession", 2),
            live(&format!("alpha/drone-1/{key}"), true, "rtspSource", 2),
            live(&format!("alpha/drone-1/{old}"), false, "rtspSource", 0),
            live(&format!("alpha/phone/{key}"), false, "rtspSource", 1),
        ];
        let shown = fold_relays(paths);
        assert_eq!(shown.len(), 1, "no relay path shown: {:?}", shown.iter().map(|p| &p.name).collect::<Vec<_>>());
        assert_eq!(shown[0].name, "alpha/drone-1");
        assert_eq!(shown[0].viewers(), 3, "one directly, two through the relay");
        assert_eq!(shown[0].view()["readers"], 3);
        assert!(!serde_json::to_string(&shown[0].view()).unwrap().contains(key));
    }

    #[test]
    fn a_relay_path_with_an_old_key_is_cut() {
        let s = stream("active", None, false);
        let view = s.keys(b"key").view;
        let paths = vec![
            live("alpha/drone-1", true, "rtspSession", 1),
            live(&format!("alpha/drone-1/{view}"), true, "rtspSource", 1),
            live("alpha/drone-1/zyxwvutsrqpnmkjihgfedcba", true, "rtspSource", 1),
            live("bravo/drone-1", true, "rtspSession", 0),
        ];
        let cut: Vec<&str> = invalid_paths(&paths, std::slice::from_ref(&s), b"key").iter().map(|p| p.name.as_str()).collect();
        assert_eq!(cut, ["alpha/drone-1/zyxwvutsrqpnmkjihgfedcba", "bravo/drone-1"]);
        assert_eq!(invalid_paths(&paths, &[], b"key").len(), 4, "no valid stream: everything is cut");
    }

    #[test]
    fn the_client_of_the_video_server_builds() {
        let endpoints = VideoEndpoints { host: "localhost".into(), rtsp_port: 8554, rtmp_port: 1935, srt_port: 8890 };
        let config = VideoConfig { api_url: "http://mediamtx:9997".into(), endpoints };
        assert!(VideoServer::new(&config).is_ok(), "no global TLS provider is installed in this test");
    }

    #[test]
    fn the_video_server_is_read_as_it_answers() {
        // Shape observed on MediaMTX 1.21.4.
        let body = json!({"itemCount": 1, "pageCount": 1, "items": [{"name": "alpha/drone-1", "confName": "all_others", "ready": true,
            "readyTime": "2026-11-21T12:36:21.753872475Z", "available": true, "online": true,
            "source": {"type": "rtspSession", "id": "a02e4539"}, "tracks": ["H264"],
            "readers": [{"type": "srtConn", "id": "51184c1c"}], "inboundBytes": 100687, "bytesReceived": 100687}]});
        let list: PathList = serde_json::from_value(body).unwrap();
        let path = &list.items[0];
        assert!(path.ready);
        assert_eq!(path.view()["protocol"], "rtsp");
        assert_eq!(path.view()["readers"], 1);
        assert_eq!(path.source.as_ref().unwrap().kick_route(), Some("rtspsessions"));
        assert_eq!(path.readers[0].kick_route(), Some("srtconns"));
        assert_eq!(Peer { kind: "hlsMuxer".into(), id: "x".into() }.kick_route(), None);
        let empty: PathList = serde_json::from_value(json!({"itemCount": 0, "pageCount": 0, "items": []})).unwrap();
        assert!(empty.items.is_empty());
    }
}
