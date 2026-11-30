//! The registry of TAK group names (`channel_names`): the channel of every group of every
//! event, and the slug of every team that is or was active.
//!
//! A name in it is never given again, even once its event is over or its team deleted:
//! Data Sync missions, points and files hang on a TAK group name, and whoever got it next
//! would be handed what the previous holder left. Usernames follow the same rule
//! (`retired_usernames`).
//!
//! One name comes back: the channel of a group deleted before its event started
//! ([`release`]). Nothing ever existed in TAK Server under it, and its organiser must be able
//! to give it again, to the same group created anew with the right name.

use sqlx::PgConnection;

/// Takes a name for good. `false` when it was already given: the caller refuses it. Run it
/// in the transaction that creates what bears the name, so a refusal further on gives the
/// name back. Two requests for the same name cannot both get it: the second waits for the
/// first transaction to end.
pub async fn register(conn: &mut PgConnection, name: &str) -> sqlx::Result<bool> {
    let done =
        sqlx::query("INSERT INTO channel_names (name) VALUES ($1) ON CONFLICT DO NOTHING").bind(name).execute(conn).await?;
    Ok(done.rows_affected() == 1)
}

/// True for a name that was given before.
pub async fn is_registered(conn: &mut PgConnection, name: &str) -> sqlx::Result<bool> {
    let (taken,): (bool,) =
        sqlx::query_as("SELECT EXISTS (SELECT 1 FROM channel_names WHERE name = $1)").bind(name).fetch_one(conn).await?;
    Ok(taken)
}

/// Gives back the name of a group that was deleted before its event started, unless a group
/// still bears it (events that ended before the registry existed may share a channel). Run
/// it in the transaction that deletes the group, after the deletion.
pub async fn release(conn: &mut PgConnection, name: &str) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM channel_names WHERE name = $1 AND NOT EXISTS (SELECT 1 FROM event_groups WHERE channel = $1)")
        .bind(name)
        .execute(conn)
        .await?;
    Ok(())
}
