//! Integration tests of the team files, against the real stack: the platform and TAK Server
//! 5.8's Enterprise Sync and Data Sync missions.
//!
//! Like the other integration tests they are black-box and ignored by a plain `cargo test`:
//!
//! ```bash
//! ./install.sh --local
//! scripts/test-integration.sh files
//! ```
//!
//! Scripted devices send data packages and create missions with their own certificates, as
//! ATAK does; what TAK Server lists to a device is read with that device's certificate.

mod common;

use std::io::Write;

use common::*;
use serde_json::{json, Value};
use teamtak_core::files::data_package_files;

/// A data package as ATAK sends one: a manifest and a file.
fn data_package(file: &str, content: &str) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("MANIFEST/manifest.xml", options).unwrap();
    let manifest = format!(
        "<MissionPackageManifest version=\"2\"><Configuration><Parameter name=\"uid\" value=\"{}\"/></Configuration>\
         <Contents><Content ignore=\"false\" zipEntry=\"{file}\"/></Contents></MissionPackageManifest>",
        unique("dp-")
    );
    zip.write_all(manifest.as_bytes()).unwrap();
    zip.start_file(file, options).unwrap();
    zip.write_all(content.as_bytes()).unwrap();
    zip.finish().unwrap().into_inner()
}

/// The data packages TAK Server lists to a device, by name, as ATAK reads the server's list.
async fn listed_to(identity: &Identity) -> Vec<String> {
    let (status, body) = device_request(identity, "GET", "/Marti/sync/search?keywords=missionpackage", None).await;
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    let body: Value = serde_json::from_slice(&body).unwrap();
    body["results"].as_array().unwrap().iter().map(|r| r["Name"].as_str().unwrap_or_default().to_string()).collect()
}

/// The data packages and the missions a member sees on the team page.
async fn files_of(session: &Session, team_id: &str) -> Value {
    session.get(&format!("/teams/{team_id}/files")).await.ok()
}

fn package<'a>(files: &'a Value, name: &str) -> Option<&'a Value> {
    files["data_packages"].as_array().unwrap().iter().find(|p| p["name"] == name)
}

fn mission<'a>(files: &'a Value, name: &str) -> Option<&'a Value> {
    files["missions"].as_array().unwrap().iter().find(|m| m["name"] == name)
}

/// A team in shared mode, a device connected with its access, and a member.
async fn team(admin: &Session, label: &str) -> (TeamFixture, Identity, TakClient, Session) {
    let team = approved_team(admin, "shared", 5).await;
    let identity = access_identity(&team.leader, &team.id, json!({ "kind": "shared" })).await;
    let device = TakClient::connect(&identity, label).await.unwrap_or_else(|e| panic!("{label}: {e}"));
    let member = add_member(&team).await;
    (team, identity, device, member)
}

#[tokio::test]
#[ignore = "needs the stack: ./install.sh --local"]
async fn data_packages_are_the_teams_and_removed_by_whoever_may() {
    install_crypto();
    let admin = Session::admin().await;
    let (alpha, alpha_identity, alpha_device, member) = team(&admin, "files-alpha").await;
    let (bravo, bravo_identity, _bravo_device, _bravo_member) = team(&admin, "files-bravo").await;
    let tag = unique("e2e-");

    // A device of alpha sends a data package to the server, as ATAK does: for its own groups.
    let from_device = format!("{tag}-device.zip");
    let path = format!("/Marti/sync/missionupload?filename={from_device}&creatorUid={}", alpha_device.uid);
    let (status, body) = device_request(&alpha_identity, "POST", &path, Some((&from_device, data_package("note.txt", "from the field")))).await;
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));

    // The team's member and leader see it; bravo does not, nor an administrator outside the team.
    let seen = files_of(&member, &alpha.id).await;
    let listed = package(&seen, &from_device).unwrap_or_else(|| panic!("{seen}"));
    assert_eq!(listed["sender"]["kind"], "access", "sent with the team's access");
    assert_eq!(listed["channels"], json!([alpha.slug]));
    assert_eq!(listed["can_delete"], false, "a member removes only what they sent");
    let led = files_of(&alpha.leader, &alpha.id).await;
    assert_eq!(package(&led, &from_device).unwrap()["can_delete"], true, "a leader removes what the team sent");
    assert!(package(&files_of(&bravo.leader, &bravo.id).await, &from_device).is_none());
    admin.get(&format!("/teams/{}/files", alpha.id)).await.expect_error(403, "forbidden");

    // A member sends a plain file: it is wrapped in a data package, stored for alpha's group only.
    let note = format!("{tag}-brief.txt");
    let sent = member.send_file(&format!("/teams/{}/files?name={note}", alpha.id), b"meet at the bridge".to_vec()).await.ok();
    assert_eq!(sent["wrapped"], true);
    let wrapped = sent["name"].as_str().unwrap().to_string();
    assert_eq!(wrapped, format!("{tag}-brief.zip"));
    assert!(listed_to(&alpha_identity).await.contains(&wrapped), "alpha's devices list it");
    assert!(!listed_to(&bravo_identity).await.contains(&wrapped), "bravo's do not");
    // Not to another team's channel.
    member
        .send_file(&format!("/teams/{}/files?name=x.txt&channel={}", alpha.id, bravo.slug), b"x".to_vec())
        .await
        .expect_error(400, "invalid_input");

    // Downloaded through the platform, it is what ATAK imports.
    let seen = files_of(&member, &alpha.id).await;
    let mine = package(&seen, &wrapped).unwrap_or_else(|| panic!("{seen}"));
    assert_eq!((mine["sender"]["kind"].as_str(), mine["can_delete"].as_bool()), (Some("teamtak"), Some(true)));
    let key = mine["key"].as_i64().unwrap();
    let (status, bytes) = member.download(&format!("/teams/{}/files/{key}/content", alpha.id)).await;
    assert_eq!(status, 200);
    assert_eq!(data_package_files(&bytes).unwrap()[&note], b"meet at the bridge");
    // Bravo cannot reach it by its key.
    let (status, _) = bravo.leader.download(&format!("/teams/{}/files/{key}/content", bravo.id)).await;
    assert_eq!(status, 404);

    // Removals: the member may not remove the device's package; the leader may; the member
    // removes their own.
    let device_key = listed["key"].as_i64().unwrap();
    member.delete(&format!("/teams/{}/files/{device_key}", alpha.id)).await.expect_error(403, "forbidden");
    alpha.leader.delete(&format!("/teams/{}/files/{device_key}", alpha.id)).await.ok();
    assert!(!listed_to(&alpha_identity).await.contains(&from_device), "gone from TAK Server");
    member.delete(&format!("/teams/{}/files/{key}", alpha.id)).await.ok();
    assert!(!listed_to(&alpha_identity).await.contains(&wrapped));

    // The administrators' limit applies, and the refusal reaches the sender through Caddy
    // however far past the limit the file is (not a 502 for a connection cut mid-upload).
    let before = admin.get("/admin/settings").await.ok()["settings"]["file_upload_max_mb"].clone();
    admin.patch("/admin/settings", json!({ "settings": { "file_upload_max_mb": 1 } })).await.ok();
    let mut answers = Vec::new();
    for size in [1_200_000, 8_000_000, 8_000_000, 30_000_000] {
        let answer = member.send_file(&format!("/teams/{}/files?name=big.bin", alpha.id), vec![7u8; size]).await;
        answers.push((size, answer.status, answer.error().to_string()));
    }
    admin.patch("/admin/settings", json!({ "settings": { "file_upload_max_mb": before } })).await.ok();
    for (size, status, error) in answers {
        assert_eq!((status, error.as_str()), (413, "file_too_large"), "{size} bytes");
    }
}

#[tokio::test]
#[ignore = "needs the stack: ./install.sh --local"]
async fn missions_show_their_files_unless_protected() {
    install_crypto();
    let admin = Session::admin().await;
    let (alpha, alpha_identity, alpha_device, member) = team(&admin, "missions-alpha").await;
    let (bravo, _, _, _) = team(&admin, "missions-bravo").await;
    let tag = unique("e2e-");
    let (open, locked, read_only) = (format!("{tag}-open"), format!("{tag}-locked"), format!("{tag}-ro"));

    // A device of alpha creates three missions in ATAK's Data Sync, for alpha's group.
    let create = |name: &str, extra: &str| format!("/Marti/api/missions/{name}?group={}&creatorUid={}{extra}", alpha.slug, alpha_device.uid);
    for (name, extra) in [(&open, ""), (&locked, "&password=s3cret-pass"), (&read_only, "&defaultRole=MISSION_READONLY_SUBSCRIBER")] {
        let (status, body) = device_request(&alpha_identity, "PUT", &create(name, extra), None).await;
        assert!(status == 200 || status == 201, "{name}: {status} {}", String::from_utf8_lossy(&body));
    }

    let seen = files_of(&member, &alpha.id).await;
    let listed = mission(&seen, &open).unwrap_or_else(|| panic!("{seen}"));
    assert_eq!((listed["locked"].as_bool(), listed["writable"].as_bool()), (Some(false), Some(true)));
    assert_eq!(listed["files"], json!([]));
    let protected = mission(&seen, &locked).unwrap();
    assert_eq!((protected["locked"].as_bool(), &protected["files"]), (Some(true), &Value::Null), "nothing of a protected mission");
    assert_eq!(mission(&seen, &read_only).unwrap()["writable"], false);
    assert!(mission(&files_of(&bravo.leader, &bravo.id).await, &open).is_none(), "another team's missions are not listed");

    // A member adds a file to the open mission: the devices of the mission see it.
    let brief = format!("{tag}-brief.pdf");
    // Content of its own: TAK Server names a mission's file after the first upload of the same
    // content, whatever mission it was for.
    let content = format!("%PDF-1.7 brief {tag}");
    let added = member.send_file(&format!("/teams/{}/missions/{open}/files?name={brief}", alpha.id), content.clone().into_bytes()).await.ok();
    let hash = added["hash"].as_str().unwrap().to_string();
    let (status, body) = device_request(&alpha_identity, "GET", &format!("/Marti/api/missions/{open}"), None).await;
    assert_eq!(status, 200);
    let body: Value = serde_json::from_slice(&body).unwrap();
    let names: Vec<&str> = body["data"][0]["contents"].as_array().unwrap().iter().filter_map(|c| c["data"]["name"].as_str()).collect();
    assert!(names.contains(&brief.as_str()), "{names:?}");
    let (status, bytes) = member.download(&format!("/teams/{}/missions/{open}/files/{hash}/content", alpha.id)).await;
    assert_eq!((status, bytes.as_slice()), (200, content.as_bytes()));

    // Nothing goes into a protected or read-only mission, and nothing comes out of a protected one.
    member
        .send_file(&format!("/teams/{}/missions/{locked}/files?name=x.pdf", alpha.id), b"x".to_vec())
        .await
        .expect_error(403, "mission_locked");
    member
        .send_file(&format!("/teams/{}/missions/{read_only}/files?name=x.pdf", alpha.id), b"x".to_vec())
        .await
        .expect_error(409, "mission_read_only");
    let (status, _) = member.download(&format!("/teams/{}/missions/{locked}/files/{hash}/content", alpha.id)).await;
    assert_eq!(status, 403);
    // Bravo cannot reach alpha's mission.
    let (status, _) = bravo.leader.download(&format!("/teams/{}/missions/{open}/files/{hash}/content", bravo.id)).await;
    assert_eq!(status, 404);

    // The member takes their file out again.
    let seen = files_of(&member, &alpha.id).await;
    assert_eq!(mission(&seen, &open).unwrap()["files"][0]["can_remove"], true);
    member.delete(&format!("/teams/{}/missions/{open}/files/{hash}", alpha.id)).await.ok();
    let (_, body) = device_request(&alpha_identity, "GET", &format!("/Marti/api/missions/{open}"), None).await;
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["data"][0]["contents"], json!([]));
}

/// The files of an event that has several groups: a file sent from TeamTAK goes to the
/// channel of the sender's group and no further; a team that observes sees the files of
/// every group and sends none to the event; what a device that observes sends is stored
/// for every channel it watches, and each team is shown the channels it has of it.
#[tokio::test]
#[ignore = "needs the stack: ./install.sh --local"]
async fn the_files_of_an_event_follow_its_groups() {
    install_crypto();
    let admin = Session::admin().await;
    let (host, host_identity, _host_device, host_member) = team(&admin, "files-host").await;
    let (red, red_identity, red_device, red_member) = team(&admin, "files-red").await;
    let (watchers, watcher_identity, watcher_device, watcher_member) = team(&admin, "files-watchers").await;
    let tag = unique("e2e-");

    // Running at once: the host in the first group, red in a second one, the watchers observing.
    let event = create_event(&host, None, 900).await;
    let (red_id, red_channel) = add_event_group(&host, &event, "Red").await;
    for team in [&red, &watchers] {
        invite_to_event(&host, &event, team).await;
        answer_event(team, &event, true).await;
    }
    place_in_event(&host, &event, &red, Some(&red_id)).await;
    place_in_event(&host, &event, &watchers, None).await;
    let blue_channel = event.group.clone();
    let event_channel = |files: &Value| {
        files["channels"].as_array().unwrap().iter().find(|c| c["event_id"] == event.id.as_str()).cloned().unwrap()
    };

    // Each team is told the channel of its own group, and whether it sends to it.
    let seen = files_of(&red_member, &red.id).await;
    let channel = event_channel(&seen);
    assert_eq!((channel["group"].as_str(), channel["can_send"].as_bool()), (Some(red_channel.as_str()), Some(true)), "{channel}");
    assert_eq!((channel["groups"].clone(), seen["observing"].clone()), (json!([red_channel]), json!(false)));
    let seen = files_of(&watcher_member, &watchers.id).await;
    let channel = event_channel(&seen);
    assert_eq!((channel["observes"].as_bool(), channel["can_send"].as_bool()), (Some(true), Some(false)), "{channel}");
    assert_eq!(channel["groups"], json!([blue_channel, red_channel]), "a team that observes has every channel");
    assert_eq!(seen["observing"], true, "the reminder to send nothing from the device");

    // A member of the host sends a file for the event: to the first group's channel only.
    let to = |team: &TeamFixture, name: &str, channel: &str| format!("/teams/{}/files?name={name}&channel={channel}", team.id);
    let blue_note = format!("{tag}-blue.txt");
    let sent = host_member.send_file(&to(&host, &blue_note, &blue_channel), b"blue plan".to_vec()).await.ok();
    let blue_package = sent["name"].as_str().unwrap().to_string();
    assert!(listed_to(&host_identity).await.contains(&blue_package), "the devices of its group list it");
    assert!(!listed_to(&red_identity).await.contains(&blue_package), "the devices of another group list it");
    assert!(listed_to(&watcher_identity).await.contains(&blue_package), "a device that observes does not list it");
    // Red sends to its own group; not to the channel of another group of the event.
    let red_note = format!("{tag}-red.txt");
    let sent = red_member.send_file(&to(&red, &red_note, &red_channel), b"red plan".to_vec()).await.ok();
    let red_package = sent["name"].as_str().unwrap().to_string();
    assert!(listed_to(&red_identity).await.contains(&red_package));
    assert!(!listed_to(&host_identity).await.contains(&red_package), "the first group lists the file of the red group");
    red_member.send_file(&to(&red, "x.txt", &blue_channel), b"x".to_vec()).await.expect_error(400, "invalid_input");

    // The pages: each team sees the files of its group; the watchers see both.
    let of_host = files_of(&host_member, &host.id).await;
    assert_eq!(package(&of_host, &blue_package).unwrap()["channels"], json!([blue_channel]));
    assert!(package(&of_host, &red_package).is_none(), "the host is shown a file of the red group");
    let of_red = files_of(&red_member, &red.id).await;
    assert!(package(&of_red, &blue_package).is_none() && package(&of_red, &red_package).is_some());
    let of_watchers = files_of(&watcher_member, &watchers.id).await;
    for (name, channel) in [(&blue_package, &blue_channel), (&red_package, &red_channel)] {
        let listed = package(&of_watchers, name).unwrap_or_else(|| panic!("{name} not shown to the observers: {of_watchers}"));
        assert_eq!(
            (listed["channels"].clone(), listed["elsewhere"].clone(), listed["can_delete"].clone()),
            (json!([channel]), json!(false), json!(false))
        );
    }
    // A team that observes reads through the platform what it sees, and sends nothing to the event.
    let key = package(&of_watchers, &red_package).unwrap()["key"].as_i64().unwrap();
    let (status, bytes) = watcher_member.download(&format!("/teams/{}/files/{key}/content", watchers.id)).await;
    assert_eq!(status, 200);
    assert_eq!(data_package_files(&bytes).unwrap()[&red_note], b"red plan");
    for channel in [&blue_channel, &red_channel] {
        watcher_member
            .send_file(&to(&watchers, "seen.txt", channel), b"x".to_vec())
            .await
            .expect_error(409, "observers_send_nothing");
    }
    // To its own channel, as before: nobody but the team has it.
    let own_note = format!("{tag}-watchers.txt");
    let sent = watcher_member.send_file(&format!("/teams/{}/files?name={own_note}", watchers.id), b"ours".to_vec()).await.ok();
    let own_package = sent["name"].as_str().unwrap().to_string();
    assert!(!listed_to(&host_identity).await.contains(&own_package) && !listed_to(&red_identity).await.contains(&own_package));

    // A device that observes sends a data package as ATAK does, without naming a group: TAK
    // Server stores it for every group it watches. Each team is shown the channel it has,
    // and that there are others; only the team that sent it may remove it.
    let from_device = format!("{tag}-observer.zip");
    let path = format!("/Marti/sync/missionupload?filename={from_device}&creatorUid={}", watcher_device.uid);
    let (status, body) =
        device_request(&watcher_identity, "POST", &path, Some((&from_device, data_package("seen.txt", "from above")))).await;
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    let of_watchers = files_of(&watchers.leader, &watchers.id).await;
    let theirs = package(&of_watchers, &from_device).unwrap_or_else(|| panic!("{of_watchers}"));
    let mut everywhere = vec![blue_channel.clone(), red_channel.clone(), watchers.slug.clone()];
    everywhere.sort();
    assert_eq!(theirs["channels"], json!(everywhere), "stored for every channel the device watches");
    assert_eq!(
        (theirs["elsewhere"].as_bool(), theirs["sender"]["kind"].as_str(), theirs["can_delete"].as_bool()),
        (Some(false), Some("access"), Some(true))
    );
    for (session, team, channel) in [(&host.leader, &host, &blue_channel), (&red.leader, &red, &red_channel)] {
        let seen = files_of(session, &team.id).await;
        let listed = package(&seen, &from_device).unwrap_or_else(|| panic!("{seen}"));
        assert_eq!(listed["channels"], json!([channel]), "a team is shown the channel it has");
        assert_eq!((listed["elsewhere"].as_bool(), listed["can_delete"].as_bool()), (Some(true), Some(false)), "{listed}");
        let key = listed["key"].as_i64().unwrap();
        session.delete(&format!("/teams/{}/files/{key}", team.id)).await.expect_error(403, "forbidden");
    }
    let key = theirs["key"].as_i64().unwrap();
    watchers.leader.delete(&format!("/teams/{}/files/{key}", watchers.id)).await.ok();
    assert!(!listed_to(&host_identity).await.contains(&from_device), "gone for every group at once");

    // A mission of a group the team only watches: listed, and nothing added from TeamTAK.
    let mission_name = format!("{tag}-red-ops");
    let create = format!("/Marti/api/missions/{mission_name}?group={red_channel}&creatorUid={}", red_device.uid);
    let (status, body) = device_request(&red_identity, "PUT", &create, None).await;
    assert!(status == 200 || status == 201, "{status} {}", String::from_utf8_lossy(&body));
    let of_watchers = files_of(&watcher_member, &watchers.id).await;
    let watched = mission(&of_watchers, &mission_name).unwrap_or_else(|| panic!("{of_watchers}"));
    assert_eq!((watched["writable"].as_bool(), watched["can_add"].as_bool()), (Some(true), Some(false)), "{watched}");
    watcher_member
        .send_file(&format!("/teams/{}/missions/{mission_name}/files?name=x.pdf", watchers.id), b"x".to_vec())
        .await
        .expect_error(409, "observers_send_nothing");
    assert_eq!(mission(&files_of(&red_member, &red.id).await, &mission_name).unwrap()["can_add"], true);
    assert!(
        mission(&files_of(&host_member, &host.id).await, &mission_name).is_none(),
        "the first group is shown a mission of the red group"
    );

    // A team moved to another group sees the files of its new group, and no longer those of the one it left.
    place_in_event(&host, &event, &host, Some(&red_id)).await;
    let of_host = files_of(&host_member, &host.id).await;
    assert!(package(&of_host, &red_package).is_some() && package(&of_host, &blue_package).is_none(), "{of_host}");
    assert_eq!(event_channel(&of_host)["group"], red_channel.as_str());

    // Once the event is over, the watchers are an ordinary team again: their own files only.
    host.leader.post(&format!("/teams/{}/events/{}/cancel", host.id, event.id), json!({})).await.ok();
    let after = files_of(&watcher_member, &watchers.id).await;
    assert!(package(&after, &red_package).is_none() && package(&after, &own_package).is_some(), "{after}");
    assert_eq!(after["observing"], false);
    let _ = device_request(
        &red_identity,
        "DELETE",
        &format!("/Marti/api/missions/{mission_name}?creatorUid={}", red_device.uid),
        None,
    )
    .await;
}

/// The data packages of an event's page, as its organisers see them.
fn event_package<'a>(files: &'a Value, name: &str) -> Option<&'a Value> {
    files["packages"].as_array().unwrap().iter().find(|p| p["name"] == name)
}

/// How many times TAK Server lists a data package to a device.
async fn times_listed(identity: &Identity, name: &str) -> usize {
    listed_to(identity).await.iter().filter(|listed| *listed == name).count()
}

/// The organisers of an event send one data package to several of its groups at once, from
/// the event's page: to every group, or to those they pick. Each team of those groups gets
/// it and is told it comes from the organisers, who alone remove it, for every group at
/// once, also once the event is over.
#[tokio::test]
#[ignore = "needs the stack: ./install.sh --local"]
async fn the_organisers_of_an_event_send_one_package_to_several_groups() {
    install_crypto();
    let admin = Session::admin().await;
    let (host, host_identity, _host_device, host_member) = team(&admin, "pkg-host").await;
    let (red, red_identity, _red_device, red_member) = team(&admin, "pkg-red").await;
    let (green, green_identity, _green_device, _green_member) = team(&admin, "pkg-green").await;
    let tag = unique("e2e-");

    // Running at once: the host in the first group, red and green each in a group of its own.
    let event = create_event(&host, None, 900).await;
    let (red_id, red_channel) = add_event_group(&host, &event, "Red").await;
    let (green_id, _green_channel) = add_event_group(&host, &event, "Green").await;
    for (team, group) in [(&red, &red_id), (&green, &green_id)] {
        invite_to_event(&host, &event, team).await;
        answer_event(team, &event, true).await;
        place_in_event(&host, &event, team, Some(group)).await;
    }
    let files = format!("/teams/{}/events/{}/files", host.id, event.id);
    let from_red = format!("/teams/{}/events/{}/files", red.id, event.id);

    // Those who run the event, nobody else: not a member of the host, not a team that takes part.
    assert_eq!(event_seen_by(&host.leader, &host.id, &event.id).await["permissions"]["files"], true);
    assert_eq!(event_seen_by(&host_member, &host.id, &event.id).await["permissions"]["files"], false);
    assert_eq!(event_seen_by(&red.leader, &red.id, &event.id).await["permissions"]["files"], false);
    host_member.get(&files).await.expect_error(403, "forbidden");
    red.leader.get(&from_red).await.expect_error(403, "forbidden");
    let seen = host.leader.get(&files).await.ok();
    assert_eq!((seen["can_send"].as_bool(), seen["groups"].as_array().unwrap().len()), (Some(true), 3), "{seen}");
    assert_eq!(seen["packages"], json!([]));

    // To every group: a plain file, wrapped as from a team's page. One upload: each device lists it once.
    let note = format!("{tag}-orders.txt");
    let sent = host.leader.send_file(&format!("{files}?name={note}"), b"orders for all".to_vec()).await.ok();
    let for_all = sent["name"].as_str().unwrap().to_string();
    assert_eq!((sent["wrapped"].as_bool(), sent["every_group"].as_bool()), (Some(true), Some(true)), "{sent}");
    for (who, identity) in [("host", &host_identity), ("red", &red_identity), ("green", &green_identity)] {
        assert_eq!(times_listed(identity, &for_all).await, 1, "the device of {who}");
    }

    // To two groups of the three: a data package, as it is. The first group has nothing of it.
    let for_two = format!("{tag}-red-green.zip");
    let to_two = format!("{files}?name={for_two}&groups={red_id},{green_id}");
    let sent = host.leader.send_file(&to_two, data_package("plan.txt", "red and green")).await.ok();
    assert_eq!((sent["name"].as_str(), sent["wrapped"].as_bool(), sent["every_group"].as_bool()), (Some(for_two.as_str()), Some(false), Some(false)));
    assert_eq!(sent["group_ids"], json!([red_id, green_id]));
    assert_eq!((times_listed(&red_identity, &for_two).await, times_listed(&green_identity, &for_two).await), (1, 1));
    assert_eq!(times_listed(&host_identity, &for_two).await, 0, "a group that was not picked lists it");

    // Refused: a group that is not the event's, and whoever does not run the event.
    let elsewhere = format!("{files}?name=x.txt&groups={},{red_id}", uuid::Uuid::new_v4());
    host.leader.send_file(&elsewhere, b"x".to_vec()).await.expect_error(400, "invalid_input");
    host.leader.send_file(&format!("{files}?name=x.txt&groups=red"), b"x".to_vec()).await.expect_error(400, "invalid_input");
    host_member.send_file(&format!("{files}?name=x.txt"), b"x".to_vec()).await.expect_error(403, "forbidden");
    red.leader.send_file(&format!("{from_red}?name=x.txt"), b"x".to_vec()).await.expect_error(403, "forbidden");

    // The event's page lists both, each with the groups it went to; not what a team sent to its group.
    let own = red_member.send_file(&format!("/teams/{}/files?name={tag}-red-own.txt&channel={red_channel}", red.id), b"ours".to_vec()).await.ok();
    let seen = host.leader.get(&files).await.ok();
    let all = event_package(&seen, &for_all).unwrap_or_else(|| panic!("{seen}"));
    let two = event_package(&seen, &for_two).unwrap_or_else(|| panic!("{seen}"));
    assert_eq!((all["every_group"].as_bool(), all["group_ids"].as_array().unwrap().len()), (Some(true), 3));
    assert_eq!((two["every_group"].as_bool(), two["group_ids"].clone()), (Some(false), json!([red_id, green_id])));
    assert!(event_package(&seen, own["name"].as_str().unwrap()).is_none(), "the organisers are shown a file of the red team");
    assert_eq!(seen["packages"].as_array().unwrap().len(), 2);

    // A team is told it comes from the organisers, sees the channel it has and nothing of the
    // other groups, and does not remove it: neither red's leader, nor the host's from the team page.
    for (team, name) in [(&red, &for_two), (&red, &for_all), (&host, &for_all)] {
        let page = files_of(&team.leader, &team.id).await;
        let listed = package(&page, name).unwrap_or_else(|| panic!("{name} not on a team's page: {page}"));
        assert_eq!((listed["sender"]["kind"].as_str(), listed["sender"]["name"].as_str()), (Some("event"), Some(event.name.as_str())));
        assert_eq!((listed["elsewhere"].as_bool(), listed["can_delete"].as_bool()), (Some(false), Some(false)), "{listed}");
        assert_eq!(listed["channels"].as_array().unwrap().len(), 1, "a team is shown the channel it has: {listed}");
        let key = listed["key"].as_i64().unwrap();
        team.leader.delete(&format!("/teams/{}/files/{key}", team.id)).await.expect_error(403, "forbidden");
    }
    assert!(package(&files_of(&host.leader, &host.id).await, &for_two).is_none(), "the first group is shown a package of the others");

    // The organisers download it again, and remove it for every group at once.
    let all_key = all["key"].as_i64().unwrap();
    let two_key = two["key"].as_i64().unwrap();
    let (status, bytes) = host.leader.download(&format!("{files}/{all_key}/content")).await;
    assert_eq!(status, 200);
    assert_eq!(data_package_files(&bytes).unwrap()[&note], b"orders for all");
    red.leader.delete(&format!("{from_red}/{two_key}")).await.expect_error(403, "forbidden");
    host_member.delete(&format!("{files}/{two_key}")).await.expect_error(403, "forbidden");
    host.leader.delete(&format!("{files}/{two_key}")).await.ok();
    assert_eq!((times_listed(&red_identity, &for_two).await, times_listed(&green_identity, &for_two).await), (0, 0));
    host.leader.delete(&format!("{files}/{two_key}")).await.expect_error(404, "not_found");

    // The red team's own file is still its own to remove, from its page.
    let own_key = package(&files_of(&red_member, &red.id).await, own["name"].as_str().unwrap()).unwrap()["key"].as_i64().unwrap();
    red_member.delete(&format!("/teams/{}/files/{own_key}", red.id)).await.ok();

    // Once the event is over nothing more is sent; what was sent is still theirs to remove.
    host.leader.post(&format!("/teams/{}/events/{}/cancel", host.id, event.id), json!({})).await.ok();
    assert_eq!(event_seen_by(&host.leader, &host.id, &event.id).await["permissions"]["files"], true);
    let seen = host.leader.get(&files).await.ok();
    assert_eq!((seen["can_send"].as_bool(), seen["packages"].as_array().unwrap().len()), (Some(false), 1), "{seen}");
    host.leader.send_file(&format!("{files}?name=late.txt"), b"x".to_vec()).await.expect_error(409, "event_closed");
    host.leader.delete(&format!("{files}/{all_key}")).await.ok();
    assert_eq!(host.leader.get(&files).await.ok()["packages"], json!([]));
}

/// An administrator who organises an event sends its packages ahead of the start: the
/// devices list them from the start on. A channel a package went to is never given again,
/// even when its group is deleted before the start.
#[tokio::test]
#[ignore = "needs the stack: ./install.sh --local"]
async fn packages_sent_ahead_wait_for_the_start_and_keep_their_channel() {
    install_crypto();
    let admin = Session::admin().await;
    let (alpha, alpha_identity, _alpha_device, _) = team(&admin, "ahead-alpha").await;
    let (bravo, bravo_identity, _bravo_device, _) = team(&admin, "ahead-bravo").await;
    let tag = unique("e2e-");
    let starts_at = utc_in(60);
    let created = admin
        .post(
            "/admin/events",
            json!({ "name": unique("Ahead "), "starts_at": iso(starts_at), "ends_at": iso(utc_in(3600)), "team_ids": [alpha.id, bravo.id] }),
        )
        .await
        .ok();
    let event_id = created["id"].as_str().unwrap().to_string();
    let event = format!("/admin/events/{event_id}");
    let files = format!("{event}/files");
    let group = |name: &str| json!({ "name": name });
    let add = |answer: Value| (answer["id"].as_str().unwrap().to_string(), answer["channel"].as_str().unwrap().to_string());
    let (red_id, _red_channel) = add(admin.post(&format!("{event}/groups"), group("Red")).await.ok());
    let (spare_id, spare_channel) = add(admin.post(&format!("{event}/groups"), group("Spare")).await.ok());
    admin.put(&format!("{event}/placements/teams/{}", bravo.id), json!({ "role": "player", "group_id": red_id })).await.ok();

    // The administrators run it from their area; the leader of a team put in it does not.
    assert_eq!(admin.get(&event).await.ok()["permissions"]["files"], true);
    alpha.leader.get(&files).await.expect_error(403, "forbidden");
    alpha.leader.get(&format!("/teams/{}/events/{event_id}/files", alpha.id)).await.expect_error(403, "forbidden");

    // Sent before the start, to every group, then to the red group only.
    let sent = admin.send_file(&format!("{files}?name={tag}-brief.txt"), b"brief".to_vec()).await.ok();
    let brief = sent["name"].as_str().unwrap().to_string();
    assert_eq!(sent["every_group"], true, "{sent}");
    let sent = admin.send_file(&format!("{files}?name={tag}-red.txt&groups={red_id}"), b"red".to_vec()).await.ok();
    let for_red = sent["name"].as_str().unwrap().to_string();
    assert_eq!(sent["group_ids"], json!([red_id]), "{sent}");
    assert_eq!(times_listed(&alpha_identity, &brief).await, 0, "listed before the start");
    assert!(std::time::Instant::now() < instant_of(starts_at), "this test ran too slowly to look before the start");

    // The spare group had the brief: deleted before the start, its channel is kept all the
    // same, and no group comes back under it.
    admin.delete(&format!("{event}/groups/{spare_id}")).await.ok();
    let seen = admin.get(&files).await.ok();
    let listed = event_package(&seen, &brief).unwrap_or_else(|| panic!("{seen}"));
    assert_eq!(listed["every_group"], true, "the groups that are left all have it: {listed}");
    admin.post(&format!("{event}/groups"), group("Spare")).await.expect_error(409, "channel_name_taken");
    // A group nothing was sent to gives its channel back, as before.
    let (empty_id, empty_channel) = add(admin.post(&format!("{event}/groups"), group("Empty")).await.ok());
    assert_ne!(empty_channel, spare_channel);
    admin.delete(&format!("{event}/groups/{empty_id}")).await.ok();
    let (again_id, again_channel) = add(admin.post(&format!("{event}/groups"), group("Empty")).await.ok());
    assert_eq!(again_channel, empty_channel, "a channel nothing was sent to is free again");
    // Added after the brief was sent: it has none of it.
    let seen = admin.get(&files).await.ok();
    let listed = event_package(&seen, &brief).unwrap();
    assert_eq!((listed["every_group"].as_bool(), listed["group_ids"].as_array().unwrap().len()), (Some(false), 2), "{listed}");
    admin.delete(&format!("{event}/groups/{again_id}")).await.ok();

    // Deleting the red group puts bravo back in the first one; the package sent to red alone reaches no group any more.
    admin.delete(&format!("{event}/groups/{red_id}")).await.ok();
    admin.post(&format!("{event}/groups"), group("Red")).await.expect_error(409, "channel_name_taken");
    let seen = admin.get(&files).await.ok();
    assert_eq!(event_package(&seen, &for_red).unwrap()["group_ids"], json!([]), "{seen}");
    assert!(std::time::Instant::now() < instant_of(starts_at), "this test ran too slowly to change the groups before the start");

    // From the start, the devices of both teams list the brief, and nothing of the red group's.
    tokio::time::sleep_until(instant_of(starts_at).into()).await;
    for (who, identity) in [("alpha", &alpha_identity), ("bravo", &bravo_identity)] {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(45);
        while times_listed(identity, &brief).await == 0 {
            assert!(std::time::Instant::now() < deadline, "the device of {who} does not list the brief after the start");
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        assert_eq!(times_listed(identity, &for_red).await, 0, "the device of {who} lists a package of the deleted group");
    }

    for name in [&brief, &for_red] {
        let key = event_package(&seen, name).unwrap()["key"].as_i64().unwrap();
        admin.delete(&format!("{files}/{key}")).await.ok();
    }
    admin.post(&format!("{event}/cancel"), json!({})).await.ok();
}
