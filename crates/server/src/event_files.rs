//! The data packages of an event: each of its groups has its own, and its observers theirs,
//! managed from the event's page by those who run it.
//!
//! A team sends a file to the channel of the group it plays in (`crate::files`), so giving a
//! group its package meant going through a team of that group. The organisers of an event
//! (the leaders of the team that hosts it, or the administrators for an event they
//! organise) send a data package to a group from the event's page: it is stored in TAK
//! Server's Enterprise Sync for the channel of that group, and every team that plays in it
//! finds it in ATAK. A package belongs to one group: what two groups must have is sent to
//! each (`teamtak_core::files::event_file_channel`).
//!
//! The observers are not a group and hold the channel of every group read-only: they get
//! the packages of every group. What is meant for them alone is stored for the observers'
//! channel of the event (`events.observer_channel`), which they hold read-only and no group
//! has.
//!
//! A package can be sent before the event starts: TAK Server keeps it for channels it does
//! not know yet (checked on 5.8: it creates the groups), and the devices list it from the
//! start, when their accounts get the channels. A channel a package was sent to is therefore
//! never given back, even when its group is deleted before the start ([`channel_holds_files`]).
//!
//! The organisers are shown the packages sent from the event's page, not what the teams or
//! their devices store for the event's channels: that is each group's own, and whoever
//! organises sees no more of it than its own team does. The packages stay in TAK Server once
//! the event is over; the organisers can still download and remove them. Version 1.8.0 sent
//! one package to several groups at once: such a package is listed under each group that has
//! it, and removing it removes it from all of them.

use std::collections::{BTreeMap, BTreeSet};

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::response::Response;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::PgConnection;
use teamtak_core::events::{clock_now, GroupChannel};
use teamtak_core::files::{clean_file_name, event_file_channel, EnterpriseFile, EventFileTarget, DATA_PACKAGE_KEYWORD};
use teamtak_core::tak::FileUpload;
use uuid::Uuid;

use crate::audit::{self, AuditAction, Detail, Details};
use crate::auth::{Account, AdminAccount, CurrentAccount};
use crate::error::{ApiError, ApiResult};
use crate::events::{self, EventRow};
use crate::files::{as_data_package, attachment, check_size, primary_key_of, rfc3339, tak_error};
use crate::settings;
use crate::state::SharedState;

/// A group of the event, as the packages name it.
#[derive(Debug, Clone, sqlx::FromRow)]
struct Group {
    id: Uuid,
    name: String,
    channel: String,
}

async fn groups_of(state: &SharedState, event_id: Uuid) -> ApiResult<Vec<Group>> {
    Ok(sqlx::query_as("SELECT id, name, channel FROM event_groups WHERE event_id = $1 ORDER BY position, id")
        .bind(event_id)
        .fetch_all(&state.db)
        .await?)
}

/// A package sent from the event's page.
#[derive(Debug, Clone, sqlx::FromRow)]
struct Record {
    id: Uuid,
    hash: String,
    primary_key: Option<i64>,
    name: String,
    sender: Option<String>,
}

/// The device name TAK Server shows for what the platform sends for an event.
fn creator_uid(event: &EventRow) -> String {
    format!("teamtak-{}", event.group_name)
}

/// The packages of the event that TAK Server still has, each with its upload there. One a
/// device removed from the server is left out. A record whose upload the listing did not
/// show when it was made is matched now, by what the platform sent.
async fn listed(state: &SharedState, event: &EventRow) -> ApiResult<Vec<(Record, EnterpriseFile)>> {
    let records: Vec<Record> = sqlx::query_as(
        "SELECT f.id, f.hash, f.primary_key, f.name, COALESCE(NULLIF(a.display_name, ''), a.email) AS sender
           FROM event_files f LEFT JOIN accounts a ON a.id = f.account_id
          WHERE f.event_id = $1
          ORDER BY f.uploaded_at DESC, f.id",
    )
    .bind(event.id)
    .fetch_all(&state.db)
    .await?;
    if records.is_empty() {
        return Ok(Vec::new());
    }
    let files = state.tak_files.enterprise_files().await.map_err(tak_error)?;
    let creator = creator_uid(event);
    let mut taken: BTreeSet<i64> = records.iter().filter_map(|r| r.primary_key).collect();
    let mut packages = Vec::new();
    for mut record in records {
        let file = match record.primary_key {
            Some(key) => files.iter().find(|f| f.primary_key == key),
            None => {
                let found = files
                    .iter()
                    .filter(|f| f.hash == record.hash && f.name == record.name && f.creator_uid == creator)
                    .filter(|f| !taken.contains(&f.primary_key))
                    .max_by_key(|f| f.primary_key);
                if let Some(file) = found {
                    taken.insert(file.primary_key);
                    record.primary_key = Some(file.primary_key);
                    sqlx::query("UPDATE event_files SET primary_key = $2 WHERE id = $1")
                        .bind(record.id)
                        .bind(file.primary_key)
                        .execute(&state.db)
                        .await?;
                }
                found
            }
        };
        if let Some(file) = file.filter(|f| f.has_keyword(DATA_PACKAGE_KEYWORD)) {
            packages.push((record, file.clone()));
        }
    }
    Ok(packages)
}

/// A package as the event's page lists it under one of its channels. `shared`: stored for
/// another channel of the event as well (what 1.8.0 sent to several groups at once), so
/// removing it here removes it there.
fn package_json(record: &Record, file: &EnterpriseFile, channel: &str, channels: &[&str]) -> Option<Value> {
    Some(json!({
        "key": record.primary_key?,
        "name": file.name,
        "size": file.size,
        "submitted_at": rfc3339(file.submitted_at),
        "sender": record.sender,
        "shared": channels.iter().any(|other| *other != channel && file.groups.contains(*other)),
    }))
}

/// The packages the organisers sent, group by group, then those of the observers, and
/// whether one can be sent.
async fn view(state: &SharedState, event: &EventRow) -> ApiResult<Value> {
    let groups = groups_of(state, event.id).await?;
    let mut packages = listed(state, event).await?;
    packages.sort_by_key(|(_, file)| std::cmp::Reverse(file.submitted_at));
    let observers = event.observer_channel.as_deref();
    let channels: Vec<&str> = groups.iter().map(|g| g.channel.as_str()).chain(observers).collect();
    let stored_for = |channel: &str| -> Vec<Value> {
        packages
            .iter()
            .filter(|(_, file)| file.groups.contains(channel))
            .filter_map(|(record, file)| package_json(record, file, channel, &channels))
            .collect()
    };
    let by_group: Vec<Value> = groups
        .iter()
        .map(|g| json!({ "id": g.id, "name": g.name, "channel": g.channel, "packages": stored_for(&g.channel) }))
        .collect();
    // Sent to groups that were all deleted since: no device of the event gets them any
    // more, and they are still the organisers' to remove.
    let orphaned: Vec<Value> = packages
        .iter()
        .filter(|(_, file)| !channels.iter().any(|channel| file.groups.contains(*channel)))
        .filter_map(|(record, file)| package_json(record, file, "", &[]))
        .collect();
    let max_mb = settings::load(&state.db).await?.values.file_upload_max_mb;
    Ok(json!({
        "groups": by_group,
        // `null` for an event that was over before its observers had a channel.
        "observers": observers.map(|channel| json!({ "channel": channel, "packages": stored_for(channel) })),
        "orphaned": orphaned,
        // Until the event is over; before its start too, for the devices to find them at the start.
        "can_send": event.phase(clock_now()).is_open(),
        "max_bytes": u64::from(max_mb) * 1_000_000,
        "max_mb": max_mb,
    }))
}

/// What names the observers in the `group` parameter, where a group has its identifier.
const OBSERVERS: &str = "observers";

#[derive(Deserialize)]
pub struct SendQuery {
    /// The file's name, as picked.
    name: String,
    /// Who it is for: the identifier of a group of the event, or `observers`.
    #[serde(default)]
    group: Option<String>,
}

impl SendQuery {
    /// A package is for one group or for the observers: never for nobody named, which
    /// would be everyone.
    fn target(&self) -> ApiResult<EventFileTarget> {
        match self.group.as_deref().map(str::trim) {
            Some(OBSERVERS) => Ok(EventFileTarget::Observers),
            Some(id) => Uuid::parse_str(id).map(EventFileTarget::Group).map_err(|_| ApiError::InvalidInput),
            None => Err(ApiError::InvalidInput),
        }
    }
}

/// Sends a file to a group of the event, or to its observers: a data package goes as it is,
/// any other file wrapped in one, as from a team's page. It is stored for that group's
/// channel, or for the observers', and nothing else.
async fn send(state: &SharedState, event: &EventRow, query: &SendQuery, body: Bytes, by: &Account) -> ApiResult<Value> {
    if !event.phase(clock_now()).is_open() {
        return Err(ApiError::EventClosed);
    }
    check_size(state, &body).await?;
    let picked_name = clean_file_name(&query.name).ok_or(ApiError::InvalidInput)?;
    let target = query.target()?;
    let groups = groups_of(state, event.id).await?;
    let of_groups: Vec<GroupChannel> = groups.iter().map(|g| GroupChannel { id: g.id, channel: g.channel.clone() }).collect();
    // A group that is not the event's, or that was deleted since the page was loaded.
    let channel = event_file_channel(&of_groups, event.observer_channel.as_deref(), target).ok_or(ApiError::InvalidInput)?;
    let (name, data) = as_data_package(&picked_name, &body).await?;
    let size = data.len() as i64;
    let creator = creator_uid(event);
    let channels = vec![channel.clone()];
    let upload = FileUpload {
        name: &name,
        mime_type: "application/x-zip-compressed",
        keyword: DATA_PACKAGE_KEYWORD,
        creator_uid: &creator,
        groups: &channels,
        data,
    };
    let hash = state.tak_files.upload_file(upload).await.map_err(tak_error)?;
    let key = primary_key_of(state, &hash, &name, &creator).await;
    sqlx::query(
        "INSERT INTO event_files (id, event_id, account_id, hash, primary_key, name, size, channels)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(Uuid::new_v4())
    .bind(event.id)
    .bind(by.id)
    .bind(&hash)
    .bind(key)
    .bind(&name)
    .bind(size)
    .bind(&channels)
    .execute(&state.db)
    .await?;
    tracing::info!(event = %event.group_name, channel = %channel, name, size, by = %by.email, "data package sent to a group of an event");
    let details = Details::new().text(Detail::File, &name).text(Detail::Channel, &channel).number(Detail::SizeBytes, size);
    audit::record(&state.db, audit::Actor::Account(by), AuditAction::FileUploaded, events::event_target(event), details).await;
    Ok(json!({
        "key": key,
        "name": name,
        "hash": hash,
        "wrapped": name != picked_name,
        "channel": channel,
    }))
}

/// Hands a package of the event back to one of its organisers.
async fn content(state: &SharedState, event: &EventRow, key: i64, by: &Account) -> ApiResult<Response> {
    let packages = listed(state, event).await?;
    let (_, file) = packages.into_iter().find(|(record, _)| record.primary_key == Some(key)).ok_or(ApiError::NotFound)?;
    let content = state.tak_files.file_content(&file.hash).await.map_err(tak_error)?;
    let details = Details::new().text(Detail::File, &file.name).number(Detail::SizeBytes, file.size);
    audit::record(&state.db, audit::Actor::Account(by), AuditAction::FileDownloaded, events::event_target(event), details).await;
    Ok(attachment(&file.name, content))
}

/// Removes a package of the event from TAK Server. Also once the event is over: what it
/// left there is the organisers' to clear.
async fn remove(state: &SharedState, event: &EventRow, key: i64, by: &Account) -> ApiResult<Value> {
    let record: Option<(Uuid, String, i64)> =
        sqlx::query_as("SELECT id, name, size FROM event_files WHERE event_id = $1 AND primary_key = $2")
            .bind(event.id)
            .bind(key)
            .fetch_optional(&state.db)
            .await?;
    let (id, name, size) = record.ok_or(ApiError::NotFound)?;
    // A device of one of its channels may have removed it already: only the record is left.
    let files = state.tak_files.enterprise_files().await.map_err(tak_error)?;
    if files.iter().any(|f| f.primary_key == key) {
        state.tak_files.delete_file(key).await.map_err(tak_error)?;
    }
    sqlx::query("DELETE FROM event_files WHERE id = $1").bind(id).execute(&state.db).await?;
    tracing::info!(event = %event.group_name, name, by = %by.email, "data package of an event removed from TAK Server");
    let details = Details::new().text(Detail::File, &name).number(Detail::SizeBytes, size);
    audit::record(&state.db, audit::Actor::Account(by), AuditAction::FileDeleted, events::event_target(event), details).await;
    Ok(json!({ "deleted": true }))
}

/// The packages the organisers of events sent, by their Enterprise Sync key, each with the
/// name of its event: a team's page says who such a package comes from.
pub async fn sent_by_organisers(state: &SharedState) -> ApiResult<BTreeMap<i64, String>> {
    let rows: Vec<(i64, String)> = sqlx::query_as(
        "SELECT f.primary_key, e.name FROM event_files f JOIN events e ON e.id = f.event_id WHERE f.primary_key IS NOT NULL",
    )
    .fetch_all(&state.db)
    .await?;
    Ok(rows.into_iter().collect())
}

/// True for a channel a package of an event was sent to and that may still hold it: its name
/// is not given back when its group is deleted, even before the event starts.
pub async fn channel_holds_files(conn: &mut PgConnection, channel: &str) -> sqlx::Result<bool> {
    let (held,): (bool,) = sqlx::query_as("SELECT EXISTS (SELECT 1 FROM event_files WHERE channels @> ARRAY[$1])")
        .bind(channel)
        .fetch_one(conn)
        .await?;
    Ok(held)
}

// ------------------------------------------------------------------------------- routes

/// `GET /api/teams/{id}/events/{event_id}/files`: the packages of each group of an event
/// the team hosts, and of its observers, for its leaders.
pub async fn event_files(
    State(state): State<SharedState>,
    CurrentAccount(account): CurrentAccount,
    Path((team_id, event_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Value>> {
    let event = events::hosted_event(&state, team_id, event_id, &account, false).await?;
    view(&state, &event).await.map(Json)
}

/// `POST /api/teams/{id}/events/{event_id}/files?name=&group=`: a leader of the host sends
/// a file to a group of the event (its identifier), or to its observers (`observers`).
pub async fn send_event_file(
    State(state): State<SharedState>,
    CurrentAccount(account): CurrentAccount,
    Path((team_id, event_id)): Path<(Uuid, Uuid)>,
    Query(query): Query<SendQuery>,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    let event = events::hosted_event(&state, team_id, event_id, &account, true).await?;
    send(&state, &event, &query, body, &account).await.map(Json)
}

/// `GET /api/teams/{id}/events/{event_id}/files/{key}/content`: downloads one of them.
pub async fn event_file_content(
    State(state): State<SharedState>,
    CurrentAccount(account): CurrentAccount,
    Path((team_id, event_id, key)): Path<(Uuid, Uuid, i64)>,
) -> ApiResult<Response> {
    let event = events::hosted_event(&state, team_id, event_id, &account, false).await?;
    content(&state, &event, key, &account).await
}

/// `DELETE /api/teams/{id}/events/{event_id}/files/{key}`: a leader of the host removes one
/// from TAK Server.
pub async fn delete_event_file(
    State(state): State<SharedState>,
    CurrentAccount(account): CurrentAccount,
    Path((team_id, event_id, key)): Path<(Uuid, Uuid, i64)>,
) -> ApiResult<Json<Value>> {
    let event = events::hosted_event(&state, team_id, event_id, &account, false).await?;
    remove(&state, &event, key, &account).await.map(Json)
}

/// `GET /api/admin/events/{id}/files`: the packages of an event the administrators organise.
pub async fn admin_event_files(
    State(state): State<SharedState>,
    AdminAccount(_admin): AdminAccount,
    Path(event_id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let event = events::organised_event(&state, event_id).await?;
    view(&state, &event).await.map(Json)
}

/// `POST /api/admin/events/{id}/files?name=&group=`: an administrator sends a file to a
/// group of an event they organise, or to its observers.
pub async fn admin_send_event_file(
    State(state): State<SharedState>,
    AdminAccount(admin): AdminAccount,
    Path(event_id): Path<Uuid>,
    Query(query): Query<SendQuery>,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    let event = events::organised_event(&state, event_id).await?;
    send(&state, &event, &query, body, &admin).await.map(Json)
}

/// `GET /api/admin/events/{id}/files/{key}/content`: downloads one of them.
pub async fn admin_event_file_content(
    State(state): State<SharedState>,
    AdminAccount(admin): AdminAccount,
    Path((event_id, key)): Path<(Uuid, i64)>,
) -> ApiResult<Response> {
    let event = events::organised_event(&state, event_id).await?;
    content(&state, &event, key, &admin).await
}

/// `DELETE /api/admin/events/{id}/files/{key}`: an administrator removes one from TAK Server.
pub async fn admin_delete_event_file(
    State(state): State<SharedState>,
    AdminAccount(admin): AdminAccount,
    Path((event_id, key)): Path<(Uuid, i64)>,
) -> ApiResult<Json<Value>> {
    let event = events::organised_event(&state, event_id).await?;
    remove(&state, &event, key, &admin).await.map(Json)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_package_names_the_group_it_is_for() {
        let query = |group: Option<&str>| SendQuery { name: "plan.pdf".into(), group: group.map(str::to_string) };
        let red = Uuid::from_u128(2);
        assert_eq!(query(Some(&red.to_string())).target().unwrap(), EventFileTarget::Group(red));
        assert_eq!(query(Some("observers")).target().unwrap(), EventFileTarget::Observers);
        for refused in [None, Some(""), Some("red"), Some("Observers,")] {
            assert!(matches!(query(refused).target(), Err(ApiError::InvalidInput)), "{refused:?}: one group, by its identifier");
        }
    }
}
