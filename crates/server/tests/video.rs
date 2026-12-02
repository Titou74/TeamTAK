//! Integration tests of the video server (MediaMTX), against the real stack with `VIDEO=on`:
//! the platform, TAK Server and the video server.
//!
//! Like the other integration tests they are black-box and ignored by a plain `cargo test`:
//!
//! ```bash
//! ./install.sh --local                 (VIDEO=on is the default)
//! scripts/test-integration.sh video
//! ```
//!
//! The scripted devices are ffmpeg containers (MediaMTX's own image, with ffmpeg) started on
//! the video server's network: they publish a test picture, or watch for two seconds, the way
//! a drone, a phone or a player does.

mod common;

use std::time::{Duration, Instant};

use common::*;
use serde_json::{json, Value};

/// Longest wait for something the platform does right after a request.
const SOON: Duration = Duration::from_secs(15);

fn require_video() {
    install_crypto();
    let video = env().get("VIDEO").map(String::as_str).unwrap_or("off");
    assert_eq!(video, "on", "these tests need the video server: VIDEO=on in deploy/.env, then ./install.sh");
}

fn port(name: &str, default: u16) -> u16 {
    env().get(name).and_then(|p| p.parse().ok()).unwrap_or(default)
}

/// A declared stream and its keys.
struct Stream {
    id: String,
    path: String,
    publish_key: String,
    view_key: String,
}

// The addresses inside the video network: the video server by its service name, on the
// ports inside its container.
fn rtsp(path: &str, user: &str, key: &str) -> String {
    format!("rtsp://{user}:{key}@mediamtx:8554/{path}")
}
fn rtmp(path: &str, user: &str, key: &str) -> String {
    format!("rtmp://mediamtx:1935/{path}?user={user}&pass={key}")
}
fn srt(action: &str, path: &str, user: &str, key: &str) -> String {
    format!("srt://mediamtx:8890?streamid={action}:{path}:{user}:{key}")
}
/// The relay path of a stream, without credentials, as ATAK asks for it (`?tcp`).
fn relay(path: &str, key: &str) -> String {
    format!("rtsp://mediamtx:8554/{path}/{key}?tcp")
}

async fn detail(session: &Session, stream_id: &str) -> Value {
    session.get(&format!("/video-streams/{stream_id}")).await.ok()
}

async fn declare(session: &Session, team_id: &str, label: &str, event_id: Option<&str>) -> Stream {
    let mut body = json!({ "label": label });
    if let Some(event) = event_id {
        body["event_id"] = json!(event);
    }
    let created = session.post(&format!("/teams/{team_id}/video"), body).await.ok();
    assert_eq!(created["synced"], true, "TAK Server must be told when the call returns");
    let id = created["id"].as_str().unwrap().to_string();
    let shown = detail(session, &id).await;
    Stream {
        path: created["path"].as_str().unwrap().to_string(),
        publish_key: shown["publish"]["key"].as_str().unwrap().to_string(),
        view_key: shown["view"]["key"].as_str().unwrap().to_string(),
        id,
    }
}

/// A stream as the team page lists it, from the team `team_id`; `Null` when it is not listed.
async fn listed(session: &Session, team_id: &str, stream_id: &str) -> Value {
    let video = session.get(&format!("/teams/{team_id}/video")).await.ok();
    for channel in video["channels"].as_array().unwrap() {
        if let Some(stream) = channel["streams"].as_array().unwrap().iter().find(|s| s["id"] == stream_id) {
            return stream.clone();
        }
    }
    Value::Null
}

async fn wait_live(session: &Session, team_id: &str, stream_id: &str) {
    let deadline = Instant::now() + SOON;
    loop {
        let stream = listed(session, team_id, stream_id).await;
        if stream["live"]["ready"] == true {
            return;
        }
        assert!(Instant::now() < deadline, "the stream never showed live: {stream}");
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

/// The feed of a stream as TAK Server lists it to a device; `None` when it is not listed.
async fn feed_seen_by(identity: &Identity, stream_id: &str) -> Option<Value> {
    let uid = format!("teamtak-video-{stream_id}");
    device_video_feeds(identity).await.unwrap_or_else(|e| panic!("video feeds: {e}")).into_iter().find(|c| c["uuid"] == uid.as_str())
}

async fn wait_feed(identity: &Identity, stream_id: &str, present: bool, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if feed_seen_by(identity, stream_id).await.is_some() == present {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

#[tokio::test]
#[ignore]
async fn a_stream_takes_its_own_keys_and_nothing_else() {
    require_video();
    let admin = Session::admin().await;
    let team = approved_team(&admin, "shared", 5).await;
    let stream = declare(&team.leader, &team.id, "Drone 1", None).await;
    assert_eq!(stream.path, format!("{}/drone-1", team.slug), "the name comes from the label");
    assert_ne!(stream.publish_key, stream.view_key);

    // The addresses handed out name the public host and the published ports.
    let shown = detail(&team.leader, &stream.id).await;
    let host = setting("PUBLIC_HOST");
    let (rtsp_port, rtmp_port, srt_port) = (port("VIDEO_RTSP_PORT", 8554), port("VIDEO_RTMP_PORT", 1935), port("VIDEO_SRT_PORT", 8890));
    let (p, v) = (&stream.publish_key, &stream.view_key);
    assert_eq!(shown["publish"]["urls"]["rtsp"], format!("rtsp://publish:{p}@{host}:{rtsp_port}/{}", stream.path));
    assert_eq!(shown["publish"]["urls"]["rtmp"], format!("rtmp://{host}:{rtmp_port}/{}?user=publish&pass={p}", stream.path));
    assert_eq!(shown["publish"]["urls"]["srt"], format!("srt://{host}:{srt_port}?streamid=publish:{}:publish:{p}", stream.path));
    assert_eq!(shown["view"]["urls"]["rtsp"], format!("rtsp://view:{v}@{host}:{rtsp_port}/{}", stream.path));
    assert_eq!(shown["valid"], true);
    // Devices reach the published ports.
    assert!(tokio::net::TcpStream::connect(("127.0.0.1", rtsp_port)).await.is_ok(), "RTSP port {rtsp_port} not published");
    assert!(tokio::net::TcpStream::connect(("127.0.0.1", rtmp_port)).await.is_ok(), "RTMP port {rtmp_port} not published");

    // Refused: a wrong key, the view key, a path nobody declared, no credentials.
    assert!(!publish_for(2, "rtsp", &rtsp(&stream.path, "publish", "wrong")).0, "a wrong key published");
    assert!(!publish_for(2, "rtsp", &rtsp(&stream.path, "view", v)).0, "the view key published");
    assert!(!publish_for(2, "rtsp", &rtsp(&stream.path, "publish", v)).0, "the view key with the publish user");
    let undeclared = format!("{}/undeclared", team.slug);
    assert!(!publish_for(2, "rtsp", &rtsp(&undeclared, "publish", p)).0, "a path nobody declared");
    assert!(!publish_for(2, "rtsp", &format!("rtsp://mediamtx:8554/{}", stream.path)).0, "no credentials");

    // Accepted: the publish key. The stream shows live; the view key watches, the wrong one
    // does not.
    let publisher = Publisher::start("rtsp", &rtsp(&stream.path, "publish", p), 90);
    wait_live(&team.leader, &team.id, &stream.id).await;
    let (ok, out) = watch(&rtsp(&stream.path, "view", v));
    assert!(ok, "watching with the view key: {out}");
    let (ok, out) = watch(&srt("read", &stream.path, "view", v));
    assert!(ok, "watching over SRT: {out}");
    assert!(!watch(&rtsp(&stream.path, "view", "wrong")).0, "a wrong view key watched");
    assert!(!watch(&format!("rtsp://mediamtx:8554/{}", stream.path)).0, "watched without credentials");
    // The relay path, as TAK Server hands it to ATAK: the view key in the path, no credentials.
    let (ok, out) = watch(&relay(&stream.path, v));
    assert!(ok, "watching through the relay path: {out}");
    assert!(!watch(&relay(&stream.path, p)).0, "the publish key in a relay path");
    assert!(!watch(&relay(&stream.path, &"a".repeat(24))).0, "a wrong key in a relay path");
    assert!(
        !publish_for(2, "rtsp", &format!("rtsp://publish:{p}@mediamtx:8554/{}/{v}", stream.path)).0,
        "published to a relay path"
    );
    let live = listed(&team.leader, &team.id, &stream.id).await;
    assert_eq!(live["live"]["protocol"], "rtsp");

    // RTMP and SRT publish too.
    let phone = declare(&team.leader, &team.id, "Phone", None).await;
    let (ok, out) = publish_for(2, "flv", &rtmp(&phone.path, "publish", &phone.publish_key));
    assert!(ok, "publishing over RTMP: {out}");
    let (ok, out) = publish_for(2, "mpegts", &srt("publish", &phone.path, "publish", &phone.publish_key));
    assert!(ok, "publishing over SRT: {out}");
    assert!(!publish_for(2, "flv", &rtmp(&phone.path, "view", &phone.view_key)).0, "the view key published over RTMP");

    // New keys: the device publishing is cut at once, the old keys stop working.
    team.leader.post(&format!("/video-streams/{}/regenerate", stream.id), json!({})).await.ok();
    assert!(publisher.stopped_within(SOON).await, "the publisher was not cut");
    let fresh = detail(&team.leader, &stream.id).await;
    let new_key = fresh["publish"]["key"].as_str().unwrap().to_string();
    assert_ne!(new_key, *p);
    assert_ne!(fresh["view"]["key"].as_str().unwrap(), v.as_str());
    assert!(!publish_for(2, "rtsp", &rtsp(&stream.path, "publish", p)).0, "the old publish key still works");
    let (ok, out) = publish_for(2, "rtsp", &rtsp(&stream.path, "publish", &new_key));
    assert!(ok, "the new publish key: {out}");
    let publisher = Publisher::start("rtsp", &rtsp(&stream.path, "publish", &new_key), 60);
    wait_live(&team.leader, &team.id, &stream.id).await;
    assert!(!watch(&relay(&stream.path, v)).0, "the old view key still works through the relay");
    let (ok, out) = watch(&relay(&stream.path, fresh["view"]["key"].as_str().unwrap()));
    assert!(ok, "the new view key through the relay: {out}");
    drop(publisher);

    // Deleted: its keys are refused for good.
    team.leader.delete(&format!("/video-streams/{}", stream.id)).await.ok();
    assert!(!publish_for(2, "rtsp", &rtsp(&stream.path, "publish", &new_key)).0, "a deleted stream took its key");
    team.leader.get(&format!("/video-streams/{}", stream.id)).await.expect_error(404, "not_found");
}

#[tokio::test]
#[ignore]
async fn the_keys_belong_to_the_team() {
    require_video();
    let admin = Session::admin().await;
    let team = approved_team(&admin, "shared", 5).await;
    let member = add_member(&team).await;
    let other = approved_team(&admin, "shared", 5).await;

    let leaders = declare(&team.leader, &team.id, "Drone 1", None).await;
    // A member declares a stream of their own, and sees the keys of every stream of the team.
    let members = declare(&member, &team.id, "My phone", None).await;
    assert_eq!(detail(&member, &leaders.id).await["publish"]["key"], leaders.publish_key.as_str());
    assert_eq!(listed(&member, &team.id, &members.id).await["can_manage"], true);
    assert_eq!(listed(&member, &team.id, &leaders.id).await["can_manage"], false);
    assert_eq!(detail(&member, &leaders.id).await["can_manage"], false);
    // They manage theirs, not the leader's; the leader manages both.
    member.delete(&format!("/video-streams/{}", leaders.id)).await.expect_error(403, "forbidden");
    member.post(&format!("/video-streams/{}/regenerate", leaders.id), json!({})).await.expect_error(403, "forbidden");
    member.post(&format!("/video-streams/{}/regenerate", members.id), json!({})).await.ok();
    assert_eq!(detail(&team.leader, &members.id).await["can_manage"], true);

    // Another team does not even see them; an administrator sees the list, not the keys.
    other.leader.get(&format!("/video-streams/{}", leaders.id)).await.expect_error(404, "not_found");
    other.leader.delete(&format!("/video-streams/{}", leaders.id)).await.expect_error(404, "not_found");
    other.leader.post(&format!("/teams/{}/video", team.id), json!({ "label": "Intruder" })).await.expect_error(404, "not_found");
    admin.get(&format!("/video-streams/{}", leaders.id)).await.expect_error(404, "not_found");
    let seen = listed(&admin, &team.id, &leaders.id).await;
    assert_eq!((seen["can_use"].clone(), seen["can_manage"].clone()), (json!(false), json!(false)));
    admin.post(&format!("/teams/{}/video", team.id), json!({ "label": "Admin's" })).await.expect_error(403, "forbidden");

    // Names.
    team.leader.post(&format!("/teams/{}/video", team.id), json!({ "label": "drone 1" })).await.expect_error(409, "stream_name_taken");
    team.leader.post(&format!("/teams/{}/video", team.id), json!({ "label": "!!!" })).await.expect_error(400, "invalid_stream_name");
    team.leader.post(&format!("/teams/{}/video", team.id), json!({ "label": "  " })).await.expect_error(400, "invalid_input");
    // The same name in another team is another path.
    let same_name = declare(&other.leader, &other.id, "Drone 1", None).await;
    assert_eq!(same_name.path, format!("{}/drone-1", other.slug));

    // Who saw the keys is in the audit log, never the keys.
    let audit = admin.get(&format!("/admin/audit?team_id={}&action=video_stream_keys_viewed", team.id)).await.ok();
    assert!(audit["total"].as_i64().unwrap() >= 2, "{audit}");
    assert!(!audit.to_string().contains(&leaders.publish_key), "a key in the audit log");
}

#[tokio::test]
#[ignore]
async fn atak_lists_a_stream_to_its_channel_only() {
    require_video();
    let admin = Session::admin().await;
    let team = approved_team(&admin, "shared", 5).await;
    let device = access_identity(&team.leader, &team.id, json!({ "kind": "shared" })).await;
    let other = approved_team(&admin, "shared", 5).await;
    let other_device = access_identity(&other.leader, &other.id, json!({ "kind": "shared" })).await;

    let stream = declare(&team.leader, &team.id, "Drone 1", None).await;
    let feed = feed_seen_by(&device, &stream.id).await.expect("the team's device lists the stream");
    let (host, rtsp_port) = (setting("PUBLIC_HOST"), port("VIDEO_RTSP_PORT", 8554));
    let address = format!("rtsp://{host}:{rtsp_port}/{}/{}", stream.path, stream.view_key);
    assert_eq!(feed["feeds"][0]["url"], address.as_str(), "the relay path with the view key, never the publish key");
    assert_eq!(feed["alias"], format!("Drone 1 · {}", team.name));
    assert!(feed_seen_by(&other_device, &stream.id).await.is_none(), "another team's device lists the stream");
    // ATAK reads the legacy list, where TAK Server keeps only the host, the port and the path
    // of an address: the key must be in the path, and the address must play as it stands.
    let uid = format!("teamtak-video-{}", stream.id);
    let atak = atak_video_address(&device, &uid).await.unwrap();
    assert_eq!(atak.as_deref(), Some(address.as_str()), "the address ATAK gets");
    let publisher = Publisher::start("rtsp", &rtsp(&stream.path, "publish", &stream.publish_key), 60);
    wait_live(&team.leader, &team.id, &stream.id).await;
    let inside = atak.unwrap().replace(&format!("{host}:{rtsp_port}"), "mediamtx:8554");
    let (ok, out) = watch(&format!("{inside}?tcp"));
    assert!(ok, "the address ATAK gets does not play: {out}");
    assert_eq!(listed(&team.leader, &team.id, &stream.id).await["live"]["readers"], 0, "the relay counted as a viewer");
    drop(publisher);

    // New keys: the device gets the new address.
    team.leader.post(&format!("/video-streams/{}/regenerate", stream.id), json!({})).await.ok();
    let fresh = detail(&team.leader, &stream.id).await;
    let feed = feed_seen_by(&device, &stream.id).await.unwrap();
    let new_view = fresh["view"]["key"].as_str().unwrap();
    assert_eq!(feed["feeds"][0]["url"], format!("rtsp://{host}:{rtsp_port}/{}/{new_view}", stream.path));

    // A suspended team's streams leave ATAK and the video server; back with the team.
    admin.patch(&format!("/admin/teams/{}", team.id), json!({ "suspended": true })).await.ok();
    let key = fresh["publish"]["key"].as_str().unwrap();
    assert!(!publish_for(2, "rtsp", &rtsp(&stream.path, "publish", key)).0, "a suspended team published");
    admin.patch(&format!("/admin/teams/{}", team.id), json!({ "suspended": false })).await.ok();
    assert!(wait_feed(&device, &stream.id, true, SOON).await, "the stream did not come back");

    team.leader.delete(&format!("/video-streams/{}", stream.id)).await.ok();
    assert!(feed_seen_by(&device, &stream.id).await.is_none(), "a deleted stream stays in ATAK");
}

#[tokio::test]
#[ignore]
async fn an_event_stream_works_while_the_event_runs() {
    require_video();
    let admin = Session::admin().await;
    let host = approved_team(&admin, "shared", 5).await;
    let host_device = access_identity(&host.leader, &host.id, json!({ "kind": "shared" })).await;
    let guest = approved_team(&admin, "shared", 5).await;
    let guest_device = access_identity(&guest.leader, &guest.id, json!({ "kind": "shared" })).await;
    let outsider = approved_team(&admin, "shared", 5).await;
    let outsider_device = access_identity(&outsider.leader, &outsider.id, json!({ "kind": "shared" })).await;

    let event = create_event(&host, Some(20), 60).await;
    invite_to_event(&host, &event, &guest).await;
    answer_event(&guest, &event, true).await;
    // The guest team declares a stream for the event's channel before it starts.
    let stream = declare(&guest.leader, &guest.id, "Drone", Some(&event.id)).await;
    assert_eq!(stream.path, format!("{}/drone", event.group));
    assert_eq!(listed(&guest.leader, &guest.id, &stream.id).await["valid"], false);
    assert!(feed_seen_by(&guest_device, &stream.id).await.is_none(), "listed before the event");
    assert!(!publish_for(2, "rtsp", &rtsp(&stream.path, "publish", &stream.publish_key)).0, "published before the event");
    // Another team of the event sees it once it works, as in ATAK, and never its keys.
    assert_eq!(listed(&host.leader, &host.id, &stream.id).await, Value::Null, "shown to the host before the event");
    host.leader.get(&format!("/video-streams/{}", stream.id)).await.expect_error(404, "not_found");

    // From the start: listed to both teams, and to them only; the publish key works.
    tokio::time::sleep_until(instant_of(event.starts_at).into()).await;
    assert!(wait_feed(&guest_device, &stream.id, true, Duration::from_secs(10)).await, "not listed at the start");
    assert!(wait_feed(&host_device, &stream.id, true, Duration::from_secs(5)).await, "the host team does not list it");
    assert!(feed_seen_by(&outsider_device, &stream.id).await.is_none(), "a team outside the event lists it");
    let seen = listed(&host.leader, &host.id, &stream.id).await;
    assert_eq!((seen["own"].clone(), seen["can_use"].clone(), seen["valid"].clone()), (json!(false), json!(false), json!(true)), "{seen}");
    host.leader.get(&format!("/video-streams/{}", stream.id)).await.expect_error(404, "not_found");
    let publisher = Publisher::start("rtsp", &rtsp(&stream.path, "publish", &stream.publish_key), 120);
    wait_live(&guest.leader, &guest.id, &stream.id).await;
    let (ok, out) = watch(&rtsp(&stream.path, "view", &stream.view_key));
    assert!(ok, "watching during the event: {out}");

    // At the end: gone from ATAK, and the device publishing is cut.
    tokio::time::sleep_until(instant_of(event.ends_at).into()).await;
    assert!(publisher.stopped_within(Duration::from_secs(10)).await, "still publishing after the end");
    assert!(wait_feed(&guest_device, &stream.id, false, Duration::from_secs(5)).await, "still listed after the end");
    assert!(!publish_for(2, "rtsp", &rtsp(&stream.path, "publish", &stream.publish_key)).0, "published after the event");

    // The journal tells the schedule at work from drift.
    let journal = journal_of_group(&admin, &event.group).await;
    for kind in ["video_feed_added", "video_feed_removed", "video_stopped"] {
        let entry = journal.iter().find(|e| e["kind"] == kind).unwrap_or_else(|| panic!("no {kind} in {journal:?}"));
        assert_eq!(entry["is_drift"], false, "{entry}");
        assert_eq!(entry["subject"], stream.path.as_str());
    }
}

/// The stream a team declares for an event that has several groups: TAK Server lists it to
/// the group its team plays in and to whoever observes, follows the team to another group
/// without its path or its addresses changing, and lists it to every group when the
/// organisers say so.
#[tokio::test]
#[ignore]
async fn an_event_stream_is_listed_to_the_group_of_its_team() {
    require_video();
    let admin = Session::admin().await;
    let device_of = |team: &TeamFixture| {
        let (leader, id) = (team.leader.clone(), team.id.clone());
        async move { access_identity(&leader, &id, json!({ "kind": "shared" })).await }
    };
    let host = approved_team(&admin, "shared", 5).await;
    let blue = approved_team(&admin, "shared", 5).await;
    let red = approved_team(&admin, "shared", 5).await;
    let watchers = approved_team(&admin, "shared", 5).await;
    let (host_device, blue_device, red_device, watcher_device) =
        (device_of(&host).await, device_of(&blue).await, device_of(&red).await, device_of(&watchers).await);

    // Running at once. The host and blue play in the first group, red in a second one, and
    // the watchers observe.
    let event = create_event(&host, None, 900).await;
    let (red_id, red_channel) = add_event_group(&host, &event, "Red").await;
    for team in [&blue, &red, &watchers] {
        invite_to_event(&host, &event, team).await;
        answer_event(team, &event, true).await;
    }
    place_in_event(&host, &event, &red, Some(&red_id)).await;
    place_in_event(&host, &event, &watchers, None).await;
    let on = |path: &str| format!("/teams/{}/events/{}{path}", host.id, event.id);

    // What the pages say of the event's channel: the one of the team's own group.
    let channel_of = |video: &Value| {
        video["channels"].as_array().unwrap().iter().find(|c| c["event_id"] == event.id.as_str()).cloned().unwrap()
    };
    let seen = channel_of(&red.leader.get(&format!("/teams/{}/video", red.id)).await.ok());
    assert_eq!((seen["group"].as_str(), seen["observes"].as_bool()), (Some(red_channel.as_str()), Some(false)), "{seen}");
    let seen = channel_of(&watchers.leader.get(&format!("/teams/{}/video", watchers.id)).await.ok());
    assert_eq!(seen["observes"], true, "{seen}");
    assert_eq!(seen["groups"], json!([event.group, red_channel]), "a team that observes has every channel");

    // The host declares a stream: its path is the event's, whatever the group.
    let stream = declare(&host.leader, &host.id, "Drone", Some(&event.id)).await;
    assert_eq!(stream.path, format!("{}/drone", event.group));
    assert!(wait_feed(&host_device, &stream.id, true, SOON).await, "its own team does not list it");
    let first = feed_seen_by(&host_device, &stream.id).await.unwrap();
    assert!(feed_seen_by(&blue_device, &stream.id).await.is_some(), "a team of the same group does not list it");
    assert!(feed_seen_by(&red_device, &stream.id).await.is_none(), "a team of another group lists it");
    assert!(feed_seen_by(&watcher_device, &stream.id).await.is_some(), "a device that observes does not list it");
    // The team pages follow: listed where the devices have it.
    assert_eq!(listed(&blue.leader, &blue.id, &stream.id).await["own"], false);
    assert_eq!(listed(&red.leader, &red.id, &stream.id).await, Value::Null, "shown to a team of another group");
    assert_eq!(listed(&watchers.leader, &watchers.id, &stream.id).await["every_group"], false);
    let shown = detail(&host.leader, &stream.id).await;
    assert_eq!(
        (shown["channel"]["group"].as_str(), shown["every_group"].as_bool()),
        (Some(event.group.as_str()), Some(false)),
        "{shown}"
    );

    // The host is moved to the red group: the group it left stops listing the stream, the
    // one it joins lists it, and nothing of its address changed.
    place_in_event(&host, &event, &host, Some(&red_id)).await;
    assert!(wait_feed(&red_device, &stream.id, true, SOON).await, "not listed to the group its team joined");
    assert!(wait_feed(&blue_device, &stream.id, false, SOON).await, "still listed to the group its team left");
    assert!(feed_seen_by(&watcher_device, &stream.id).await.is_some(), "the observers lost it");
    let moved = feed_seen_by(&host_device, &stream.id).await.expect("its own team lost it");
    assert_eq!(moved["feeds"][0]["url"], first["feeds"][0]["url"], "the address moved with the team");
    let after = detail(&host.leader, &stream.id).await;
    assert_eq!(
        (after["path"].as_str(), after["publish"]["key"].as_str()),
        (Some(stream.path.as_str()), Some(stream.publish_key.as_str()))
    );
    assert_eq!(after["channel"]["group"], red_channel.as_str(), "the team is told the channel of its new group");
    let (ok, out) = publish_for(2, "rtsp", &rtsp(&stream.path, "publish", &stream.publish_key));
    assert!(ok, "the drone publishes to the same address after the move: {out}");
    assert_eq!(listed(&blue.leader, &blue.id, &stream.id).await, Value::Null);
    assert_eq!(listed(&red.leader, &red.id, &stream.id).await["own"], false);
    let journal = journal_of_group(&admin, &red_channel).await;
    let relisted =
        journal.iter().find(|e| e["kind"] == "video_feed_relisted").unwrap_or_else(|| panic!("no relisting in {journal:?}"));
    assert_eq!(
        (relisted["subject"].as_str(), relisted["is_drift"].as_bool()),
        (Some(stream.path.as_str()), Some(false)),
        "{relisted}"
    );

    // Only the organisers show a stream to every group, and only a stream of their event.
    let every = json!({ "every_group": true });
    let audience = on(&format!("/streams/{}", stream.id));
    red.leader
        .put(&format!("/teams/{}/events/{}/streams/{}", red.id, event.id, stream.id), every.clone())
        .await
        .expect_error(403, "forbidden");
    admin.put(&format!("/admin/events/{}/streams/{}", event.id, stream.id), every.clone()).await.expect_error(403, "forbidden");
    let own = declare(&host.leader, &host.id, "Camera", None).await;
    host.leader.put(&on(&format!("/streams/{}", own.id)), every.clone()).await.expect_error(404, "not_found");
    let composition = host.leader.get(&on("/placements")).await.ok();
    let of_event = composition["streams"].as_array().unwrap();
    assert_eq!(of_event.len(), 1, "the streams of the event, not those of the team's own channel: {composition}");
    assert_eq!((of_event[0]["every_group"].as_bool(), &of_event[0]["group_ids"]), (Some(false), &json!([red_id])));
    assert!(of_event[0].get("publish").is_none() && of_event[0].get("view").is_none(), "no key for the organisers");

    let answer = host.leader.put(&audience, every.clone()).await.ok();
    assert_eq!((answer["every_group"].as_bool(), answer["synced"].as_bool()), (Some(true), Some(true)));
    assert!(wait_feed(&blue_device, &stream.id, true, SOON).await, "not listed to every group");
    for (who, device) in [("host", &host_device), ("red", &red_device), ("watchers", &watcher_device)] {
        assert!(feed_seen_by(device, &stream.id).await.is_some(), "{who} lost a stream shown to every group");
    }
    assert_eq!(listed(&blue.leader, &blue.id, &stream.id).await["every_group"], true);
    let composition = host.leader.get(&on("/placements")).await.ok();
    assert_eq!(composition["streams"][0]["group_ids"].as_array().unwrap().len(), 2, "{composition}");
    let mine = detail(&host.leader, &stream.id).await;
    assert_eq!(
        (mine["every_group"].as_bool(), mine["channel"]["groups"].clone()),
        (Some(true), json!([red_channel])),
        "only its own channel is named"
    );
    // A group added while the event runs is among "every group" at once.
    let (staff_id, _staff_channel) = add_event_group(&host, &event, "Staff").await;
    place_in_event(&host, &event, &blue, Some(&staff_id)).await;
    assert!(wait_feed(&blue_device, &stream.id, true, SOON).await, "a group added during the event does not list it");

    // Back to its team's group only.
    let answer = host.leader.put(&audience, json!({ "every_group": false })).await.ok();
    assert_eq!(answer["synced"], true);
    assert!(wait_feed(&blue_device, &stream.id, false, SOON).await, "still listed to every group");
    assert!(feed_seen_by(&red_device, &stream.id).await.is_some());

    // The stream of a team that observes is listed to every group.
    let overview = declare(&watchers.leader, &watchers.id, "Overview", Some(&event.id)).await;
    for (who, device) in [("host", &host_device), ("blue", &blue_device), ("red", &red_device), ("watchers", &watcher_device)] {
        assert!(wait_feed(device, &overview.id, true, SOON).await, "{who} does not list the observers' stream");
    }
    let composition = host.leader.get(&on("/placements")).await.ok();
    let theirs = composition["streams"].as_array().unwrap().iter().find(|s| s["id"] == overview.id.as_str()).cloned().unwrap();
    assert_eq!((theirs["team_observes"].as_bool(), theirs["group_ids"].as_array().unwrap().len()), (Some(true), 3), "{theirs}");

    // The audit log says who showed what, on the team of the stream.
    let entries = admin.get("/admin/audit?page_size=50&action=video_stream_shown_to_every_group").await.ok();
    let entry = entries["entries"].as_array().unwrap().iter().find(|e| e["object"] == stream.path.as_str()).cloned();
    let entry = entry.unwrap_or_else(|| panic!("no audit entry in {entries}"));
    assert_eq!(entry["team_name"], host.name.as_str(), "{entry}");

    host.leader.post(&on("/cancel"), json!({})).await.ok();
    assert!(wait_feed(&host_device, &stream.id, false, SOON).await, "still listed once the event is cancelled");
    host.leader.delete(&format!("/video-streams/{}", own.id)).await.ok();
}

#[tokio::test]
#[ignore]
async fn the_video_servers_questions_are_not_answered_from_outside() {
    require_video();
    // What the video server asks the platform goes to its internal port; through the web
    // port the path does not exist.
    let http = reqwest::Client::new();
    let response = http.post(format!("{}/internal/video/auth", base_url())).json(&json!({ "user": "publish" })).send().await.unwrap();
    assert!(!response.status().is_success(), "the hook answered through the web port: {}", response.status());
}
