//! Integration tests of cross-team events (phase 2), against the real stack: the platform,
//! PostgreSQL, OpenLDAP and TAK Server 5.8.
//!
//! Like `e2e.rs` they are black-box and ignored by a plain `cargo test`:
//!
//! ```bash
//! ./install.sh --local
//! scripts/test-integration.sh event
//! ```
//!
//! "Seeing" a team means receiving its positions through TAK Server on a connection that
//! was opened before the change and never reopened: the scripted client does not reconnect.

mod common;

use std::time::{Duration, Instant};

use common::*;
use serde_json::{json, Value};

/// Longest wait for a position that must arrive.
const SEES: Duration = Duration::from_secs(12);
/// Long enough for many positions to have been relayed if they were going to be.
const SILENCE: Duration = Duration::from_secs(6);
/// Period of the positions sent by the clients of these tests: what bounds the delays measured.
const BEAT: Duration = Duration::from_millis(250);
/// The plan allows a scheduled change up to one reconciliation period late; the aim is a
/// few seconds. The tests fail above this.
const ON_TIME: Duration = Duration::from_secs(10);

async fn connect(identity: &Identity, label: &str) -> TakClient {
    TakClient::connect_every(identity, label, BEAT).await.unwrap_or_else(|e| panic!("{label} does not connect: {e}"))
}

/// A team in shared mode with its shared access, and one device connected with it.
async fn team_with_device(admin: &Session, label: &str) -> (TeamFixture, Identity, TakClient) {
    let team = approved_team(admin, "shared", 5).await;
    let identity = access_identity(&team.leader, &team.id, json!({ "kind": "shared" })).await;
    let device = connect(&identity, label).await;
    (team, identity, device)
}

/// Watches for `window`, then lists every position that crossed between the two sides.
async fn crossings(side_a: &[(&str, &TakClient)], side_b: &[(&str, &TakClient)], window: Duration) -> Vec<String> {
    let since = Instant::now();
    tokio::time::sleep(window).await;
    let mut crossed = Vec::new();
    for (name_a, a) in side_a {
        for (name_b, b) in side_b {
            if a.saw_since(b, since) {
                crossed.push(format!("{name_a} received {name_b}"));
            }
            if b.saw_since(a, since) {
                crossed.push(format!("{name_b} received {name_a}"));
            }
        }
    }
    crossed
}

async fn sleep_until(at: Instant) {
    tokio::time::sleep(at.saturating_duration_since(Instant::now())).await;
}

/// Waits until a group has no member left in OpenLDAP; returns when that was seen.
async fn group_gone(group: &str, timeout: Duration) -> Option<Instant> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if ldap_group_members(group).is_empty() {
            return Some(Instant::now());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    None
}

/// The teams an event lists, as `name:status`, whatever their order.
fn teams<const N: usize>(expected: [String; N]) -> Vec<String> {
    let mut expected = expected.to_vec();
    expected.sort();
    expected
}

fn open_connections(devices: &[(&str, &TakClient)]) {
    for (name, device) in devices {
        assert!(!device.is_closed(), "{name} was disconnected: the change must reach an open connection");
    }
}

// ------------------------------------------------------------------------------ the schedule

/// The whole life of an event with nobody clicking at the start or at the end: five teams,
/// one hosts, one accepts, one is never invited, one declines, one joins late and leaves.
#[tokio::test]
#[ignore = "needs the running stack"]
async fn an_event_starts_and_ends_at_the_scheduled_time() {
    let admin = Session::admin().await;

    // The host: shared identity on two devices, plus an external access (a guest of the team).
    let (alpha, alpha_identity, a1) = team_with_device(&admin, "alpha").await;
    let a1_bis = connect(&alpha_identity, "alpha-second-device").await;
    let guest_identity = access_identity(&alpha.leader, &alpha.id, json!({ "kind": "external", "label": "Liaison" })).await;
    let guest = connect(&guest_identity, "alpha-guest").await;
    // The team that accepts: individual accounts.
    let bravo = approved_team(&admin, "individual", 5).await;
    let bravo_identity = access_identity(&bravo.leader, &bravo.id, json!({ "kind": "individual" })).await;
    let b1 = connect(&bravo_identity, "bravo").await;
    let bravo_username = ldap_group_members(&bravo.slug).remove(0);
    // Never invited; declines; accepts late then leaves.
    let (_charlie, _, c1) = team_with_device(&admin, "charlie").await;
    let (delta, _, d1) = team_with_device(&admin, "delta").await;
    let (echo, _, e1) = team_with_device(&admin, "echo").await;

    // The event is planned to start in a little while and, for now, to last ten minutes.
    let event = create_event(&alpha, Some(22), 600).await;
    assert!(event.group.starts_with("evt-exercise-"), "{}", event.group);
    for team in [&bravo, &delta, &echo] {
        invite_to_event(&alpha, &event, team).await;
    }
    answer_event(&bravo, &event, true).await;
    answer_event(&delta, &event, false).await;
    assert_eq!(event_seen_by(&alpha.leader, &alpha.id, &event.id).await["phase"], "scheduled");

    // Before the start: nothing exists in the directory and nobody sees another team.
    let event_side = [("alpha", &a1), ("alpha-guest", &guest)];
    let crossed = crossings(&event_side, &[("bravo", &b1), ("charlie", &c1), ("delta", &d1), ("echo", &e1)], SILENCE).await;
    assert!(crossed.is_empty(), "teams see each other before the start: {crossed:?}");
    assert!(ldap_group_members(&event.group).is_empty(), "the group must not exist before the start");
    assert_eq!(ldap_member_of(&bravo_username), vec![bravo.slug.clone()]);
    let start = instant_of(event.starts_at);
    assert!(Instant::now() + Duration::from_secs(1) < start, "this test ran too slowly to observe the start");

    // The start, with nobody doing anything.
    let first = a1.wait_first_seen(&b1, start - Duration::from_secs(2), Duration::from_secs(70)).await;
    let first = first.expect("alpha never received bravo after the scheduled start");
    assert!(first >= start, "alpha received bravo {:?} before the scheduled start", start - first);
    let start_delay = first - start;
    println!("MEASURE start: first position of the other team received {start_delay:.2?} after the scheduled start");
    assert!(start_delay < ON_TIME, "the event started {start_delay:?} late");
    assert!(b1.sees(&a1, SEES).await, "bravo receives alpha");
    assert!(guest.sees(&b1, SEES).await && b1.sees(&guest, SEES).await, "the external access of alpha is in the event too");
    assert!(
        a1_bis.sees(&b1, SEES).await && b1.sees(&a1_bis, SEES).await,
        "a shared identity is one account: every device of it is in"
    );
    open_connections(&[("alpha", &a1), ("alpha-second-device", &a1_bis), ("alpha-guest", &guest), ("bravo", &b1)]);

    // The directory holds the group with every account of the two teams, and nobody else.
    let mut expected = vec![format!("{}-shared", alpha.slug), format!("{}-x-liaison", alpha.slug), bravo_username.clone()];
    expected.sort();
    assert_eq!(ldap_group_members(&event.group), expected);
    let mut both = vec![bravo.slug.clone(), event.group.clone()];
    both.sort();
    assert_eq!(ldap_member_of(&bravo_username), both, "bravo keeps its own group and gains the event's");
    let shown = event_seen_by(&bravo.leader, &bravo.id, &event.id).await;
    assert_eq!(shown["phase"], "running");
    assert_eq!(event_teams(&shown), teams([format!("{}:accepted", bravo.name), format!("{}:host", alpha.name)]));

    // The team that was not invited, the one that declined and the one that has not
    // answered see nothing of the event and are not seen.
    let inside = [("alpha", &a1), ("alpha-guest", &guest), ("bravo", &b1)];
    let outside = [("charlie", &c1), ("delta", &d1), ("echo", &e1)];
    let crossed = crossings(&inside, &outside, SILENCE).await;
    assert!(crossed.is_empty(), "a team outside the event crossed into it: {crossed:?}");

    // An access created during the event gets the group at once.
    let newcomer = add_member(&bravo).await;
    let newcomer_identity = access_identity(&newcomer, &bravo.id, json!({ "kind": "individual" })).await;
    let b2 = connect(&newcomer_identity, "bravo-newcomer").await;
    assert!(b2.sees(&a1, SEES).await && a1.sees(&b2, SEES).await, "an access created during the event joins it");
    assert_eq!(ldap_group_members(&event.group).len(), 4);

    // A team that accepts while the event runs joins at once, without reconnecting.
    let accepted = Instant::now();
    answer_event(&echo, &event, true).await;
    let joined = e1.wait_first_seen(&a1, accepted, SEES).await.expect("echo joins the running event");
    println!("MEASURE late acceptance: echo received alpha {:.2?} after its leader clicked", joined - accepted);
    assert!(a1.sees(&e1, SEES).await && b1.sees(&e1, SEES).await);
    open_connections(&[("echo", &e1), ("alpha", &a1), ("bravo", &b1)]);

    // A team that leaves stops seeing and being seen at once, and stays connected.
    let left = echo.leader.post(&format!("/teams/{}/events/{}/leave", echo.id, event.id), json!({})).await.ok();
    assert_eq!(left["synced"], true);
    tokio::time::sleep(Duration::from_secs(1)).await;
    let crossed = crossings(&inside, &[("echo", &e1)], SILENCE).await;
    assert!(crossed.is_empty(), "echo left the event but: {crossed:?}");
    open_connections(&[("echo", &e1)]);
    assert!(!ldap_group_members(&event.group).contains(&format!("{}-shared", echo.slug)));
    assert_eq!(event_seen_by(&echo.leader, &echo.id, &event.id).await, Value::Null, "the event no longer concerns echo");

    // The host brings the end forward to a few seconds from now (an event lasts at least a
    // minute). From here on nobody touches anything.
    let new_end = (event.starts_at + time::Duration::seconds(61)).max(utc_in(8));
    let changed =
        alpha.leader.patch(&format!("/teams/{}/events/{}", alpha.id, event.id), json!({ "ends_at": iso(new_end) })).await.ok();
    let end = instant_of(parse_time(&changed["ends_at"]));
    assert!(a1.sees(&b1, Duration::from_secs(3)).await, "still running until the new end");
    assert!(Instant::now() < end, "this test ran too slowly to observe the end");

    sleep_until(end).await;
    let gone = group_gone(&event.group, Duration::from_secs(70)).await.expect("the group is still in OpenLDAP");
    println!("MEASURE end: group gone from OpenLDAP {:.2?} after the scheduled end (polled every 0.1 s)", gone - end);
    tokio::time::sleep(Duration::from_secs(1)).await;
    let alpha_side = [("alpha", &a1), ("alpha-second-device", &a1_bis), ("alpha-guest", &guest)];
    let crossed = crossings(&alpha_side, &[("bravo", &b1), ("bravo-newcomer", &b2)], SILENCE).await;
    assert!(crossed.is_empty(), "after the end: {crossed:?}");
    // The last position that crossed. Positions come every 0.25 s, so it may well have
    // arrived just before the end: the figure says how late the cut was at most, not at least.
    let last = a1.last_seen(&b1).expect("alpha did receive bravo during the event");
    let end_delay = last.saturating_duration_since(end);
    if last >= end {
        println!("MEASURE end: last position of the other team received {end_delay:.2?} after the scheduled end");
    } else {
        println!("MEASURE end: last position of the other team received {:.2?} before the scheduled end, none after", end - last);
    }
    assert!(end_delay < ON_TIME, "the event ended {end_delay:?} late");

    // Nothing is left behind, nobody was disconnected, and each team still sees itself.
    assert!(ldap_group_members(&event.group).is_empty());
    assert!(ldap_search("ou=Group", &format!("(cn={})", event.group), &["cn"]).trim().is_empty(), "no empty group entry either");
    assert_eq!(ldap_member_of(&bravo_username), vec![bravo.slug.clone()]);
    open_connections(&alpha_side);
    open_connections(&[("bravo", &b1), ("bravo-newcomer", &b2), ("charlie", &c1), ("delta", &d1), ("echo", &e1)]);
    assert!(a1.sees(&guest, SEES).await && b1.sees(&b2, SEES).await, "each team still sees its own members");
    assert_eq!(event_seen_by(&alpha.leader, &alpha.id, &event.id).await["phase"], "ended");

    // The journal: the start and the end were applied by passes run for the schedule, at
    // the scheduled time, and none of it is reported as drift.
    let journal = journal_of_group(&admin, &event.group).await;
    assert!(journal.iter().all(|e| e["is_drift"] == false), "an event at work is not drift: {journal:?}");
    let by_schedule =
        |kind: &str| -> Vec<&Value> { journal.iter().filter(|e| e["kind"] == kind && e["trigger"] == "schedule").collect() };
    let (added, removed) = (by_schedule("member_added"), by_schedule("member_removed"));
    assert_eq!(added.len(), 3, "the three accounts present at the start: {journal:?}");
    assert_eq!(removed.len(), 4, "the four accounts present at the end: {journal:?}");
    let server_start = parse_time(&added[0]["occurred_at"]) - event.starts_at;
    let server_end = parse_time(&removed[0]["occurred_at"]) - parse_time(&changed["ends_at"]);
    println!("MEASURE journal: start applied {server_start} after the scheduled time, end applied {server_end} after");
    assert!(server_start >= time::Duration::ZERO && server_end >= time::Duration::ZERO, "nothing happens early");
}

// ------------------------------------------------------------------------------ restarts

/// The platform is stopped across the start, then across the end. Nothing can happen while
/// it is down; everything must be right as soon as it is back.
#[tokio::test]
#[ignore = "needs the running stack"]
async fn an_event_is_applied_after_the_platform_was_stopped_across_its_start_and_its_end() {
    let admin = Session::admin().await;
    let (alpha, _, a1) = team_with_device(&admin, "alpha").await;
    let (bravo, _, b1) = team_with_device(&admin, "bravo").await;
    let event = create_event(&alpha, Some(14), 600).await;
    invite_to_event(&alpha, &event, &bravo).await;
    answer_event(&bravo, &event, true).await;
    let start = instant_of(event.starts_at);

    // Down before the start, and still down after it.
    stop_platform();
    assert!(Instant::now() < start, "this test ran too slowly: the platform was still up at the start");
    sleep_until(start + Duration::from_secs(3)).await;
    let crossed = crossings(&[("alpha", &a1)], &[("bravo", &b1)], Duration::from_secs(4)).await;
    assert!(crossed.is_empty(), "nothing can start while the platform is down: {crossed:?}");
    assert!(ldap_group_members(&event.group).is_empty());

    // Back up: the event is running, so the group must appear without anyone asking.
    let restarted = Instant::now();
    start_platform().await;
    let first =
        a1.wait_first_seen(&b1, restarted, Duration::from_secs(60)).await.expect("the event did not start after the restart");
    println!("MEASURE restart across the start: teams see each other {:.2?} after `docker compose start`", first - restarted);
    assert!(b1.sees(&a1, SEES).await);
    open_connections(&[("alpha", &a1), ("bravo", &b1)]);
    assert_eq!(ldap_group_members(&event.group).len(), 2);

    // Same thing across the end.
    let new_end = (event.starts_at + time::Duration::seconds(61)).max(utc_in(10));
    let changed =
        alpha.leader.patch(&format!("/teams/{}/events/{}", alpha.id, event.id), json!({ "ends_at": iso(new_end) })).await.ok();
    let end = instant_of(parse_time(&changed["ends_at"]));
    stop_platform();
    assert!(Instant::now() < end, "this test ran too slowly: the platform was still up at the end");
    sleep_until(end + Duration::from_secs(3)).await;
    // Known limit: with the platform down nothing removes the group, so the two teams keep
    // seeing each other until it is back.
    assert!(a1.sees(&b1, Duration::from_secs(4)).await, "TAK Server keeps the group while the platform is down");
    assert_eq!(ldap_group_members(&event.group).len(), 2);

    let restarted = Instant::now();
    start_platform().await;
    let gone = group_gone(&event.group, Duration::from_secs(60)).await.expect("the group is still there after the restart");
    println!("MEASURE restart across the end: group gone {:.2?} after `docker compose start`", gone - restarted);
    tokio::time::sleep(Duration::from_secs(1)).await;
    let crossed = crossings(&[("alpha", &a1)], &[("bravo", &b1)], SILENCE).await;
    assert!(crossed.is_empty(), "after the end and the restart: {crossed:?}");
    open_connections(&[("alpha", &a1), ("bravo", &b1)]);
    assert_eq!(event_seen_by(&alpha.leader, &alpha.id, &event.id).await["phase"], "ended");

    // Applied by the passes run at startup, and not mistaken for drift.
    let journal = journal_of_group(&admin, &event.group).await;
    let kinds: Vec<(&str, &str)> =
        journal.iter().map(|e| (e["kind"].as_str().unwrap(), e["trigger"].as_str().unwrap())).collect();
    assert_eq!(
        kinds,
        [("member_added", "startup"), ("member_added", "startup"), ("member_removed", "startup"), ("member_removed", "startup")],
        "{journal:?}"
    );
    assert!(journal.iter().all(|e| e["is_drift"] == false), "{journal:?}");
}

// ------------------------------------------------------------------------------ teams

/// What happens to an event when its teams change: a team removed by the host, a
/// participant suspended then reactivated, the event ended early, cancelled by an
/// administrator, and cancelled because its host team is deleted.
#[tokio::test]
#[ignore = "needs the running stack"]
async fn an_event_follows_what_happens_to_its_teams() {
    let admin = Session::admin().await;
    let (alpha, _, a1) = team_with_device(&admin, "alpha").await;
    let (bravo, bravo_identity, b1) = team_with_device(&admin, "bravo").await;
    let (charlie, _, c1) = team_with_device(&admin, "charlie").await;
    let alpha_member = add_member(&alpha).await;
    let bravo_member = add_member(&bravo).await;
    let outsider = Session::new_account("outsider").await;
    let (alpha_user, bravo_user, charlie_user) =
        (format!("{}-shared", alpha.slug), format!("{}-shared", bravo.slug), format!("{}-shared", charlie.slug));

    // An event that starts at once: no group until someone else accepts... the host alone
    // is in it from the first second.
    let event = create_event(&alpha, None, 3600).await;
    assert_eq!(ldap_group_members(&event.group), vec![alpha_user.clone()], "the host is in its event from the start");
    invite_to_event(&alpha, &event, &bravo).await;
    invite_to_event(&alpha, &event, &charlie).await;
    let crossed = crossings(&[("alpha", &a1)], &[("bravo", &b1), ("charlie", &c1)], Duration::from_secs(3)).await;
    assert!(crossed.is_empty(), "an invitation alone opens nothing: {crossed:?}");
    let accepted = Instant::now();
    answer_event(&bravo, &event, true).await;
    answer_event(&charlie, &event, true).await;
    let first = a1.wait_first_seen(&b1, accepted, SEES).await.expect("alpha receives bravo");
    println!("MEASURE acceptance of a running event: alpha received bravo {:.2?} after the click", first - accepted);
    assert!(b1.sees(&c1, SEES).await && c1.sees(&a1, SEES).await, "the three teams see each other");
    open_connections(&[("alpha", &a1), ("bravo", &b1), ("charlie", &c1)]);

    // Who may do what. Only a leader of the host runs the event; a leader of a participating
    // team can only leave; members see it and touch nothing; anyone else does not see it.
    let on = |team: &TeamFixture, action: &str| format!("/teams/{}/events/{}{action}", team.id, event.id);
    let later = json!({ "ends_at": iso(utc_in(7200)) });
    for intruder in [&bravo.leader, &bravo_member] {
        intruder.patch(&on(&bravo, ""), later.clone()).await.expect_error(403, "forbidden");
        intruder.post(&on(&bravo, "/end"), json!({})).await.expect_error(403, "forbidden");
        intruder.post(&on(&bravo, "/cancel"), json!({})).await.expect_error(403, "forbidden");
        intruder.post(&on(&bravo, "/teams"), json!({ "team_id": charlie.id })).await.expect_error(403, "forbidden");
        intruder.delete(&on(&bravo, &format!("/teams/{}", charlie.id))).await.expect_error(403, "forbidden");
        // And not by naming the host team either: it does not exist for them.
        intruder.post(&on(&alpha, "/cancel"), json!({})).await.expect_error(404, "not_found");
    }
    for member in [&alpha_member, &bravo_member] {
        let team = if std::ptr::eq(member, &alpha_member) { &alpha } else { &bravo };
        let seen = event_seen_by(member, &team.id, &event.id).await;
        assert_eq!((seen["name"].as_str(), seen["phase"].as_str()), (Some(event.name.as_str()), Some("running")));
        assert_eq!(event_teams(&seen).len(), 3, "a member sees the participating teams: {seen}");
        assert!(seen["permissions"].as_object().unwrap().values().all(|v| v == false), "and manages nothing: {seen}");
        member.post(&on(team, "/leave"), json!({})).await.expect_error(403, "forbidden");
        member.post(&on(team, "/end"), json!({})).await.expect_error(403, "forbidden");
        member
            .post(&format!("/teams/{}/events", team.id), json!({ "name": "Mine", "ends_at": iso(utc_in(3600)) }))
            .await
            .expect_error(403, "forbidden");
    }
    outsider.get(&format!("/teams/{}/events", alpha.id)).await.expect_error(404, "not_found");
    outsider.post(&on(&alpha, "/cancel"), json!({})).await.expect_error(404, "not_found");
    outsider.get("/admin/events").await.expect_error(403, "forbidden");
    alpha.leader.post(&format!("/admin/events/{}/cancel", event.id), json!({})).await.expect_error(403, "forbidden");
    alpha.leader.post(&on(&alpha, "/leave"), json!({})).await.expect_error(403, "forbidden");
    assert!(a1.sees(&b1, SEES).await, "none of these attempts changed anything");

    // The host removes a participating team: cut off at once, still connected.
    let removed = alpha.leader.delete(&on(&alpha, &format!("/teams/{}", charlie.id))).await.ok();
    assert_eq!(removed["synced"], true);
    tokio::time::sleep(Duration::from_secs(1)).await;
    let crossed = crossings(&[("alpha", &a1), ("bravo", &b1)], &[("charlie", &c1)], SILENCE).await;
    assert!(crossed.is_empty(), "charlie was removed but: {crossed:?}");
    open_connections(&[("charlie", &c1), ("alpha", &a1), ("bravo", &b1)]);
    assert!(!ldap_group_members(&event.group).contains(&charlie_user));
    assert_eq!(ldap_member_of(&charlie_user), vec![charlie.slug.clone()]);
    assert_eq!(event_seen_by(&charlie.leader, &charlie.id, &event.id).await, Value::Null);
    assert!(mail_about(&charlie.leader.email, "no longer part of the event").await.text.contains(&event.name));

    // A suspended participant loses the event's group with its own: its devices are cut.
    let suspended = admin.patch(&format!("/admin/teams/{}", bravo.id), json!({ "suspended": true })).await.ok();
    assert_eq!(suspended["synced"], true);
    assert!(b1.closed_within(Duration::from_secs(10)).await.is_some(), "the suspended team's device is disconnected");
    assert_eq!(ldap_group_members(&event.group), vec![alpha_user.clone()], "only the host is left in the event");
    assert!(ldap_member_of(&bravo_user).is_empty());
    let lonely = connect(&bravo_identity, "bravo-suspended").await;
    let crossed = crossings(&[("alpha", &a1)], &[("bravo-suspended", &lonely)], SILENCE).await;
    assert!(crossed.is_empty(), "a suspended team is cut off from the event: {crossed:?}");
    open_connections(&[("alpha", &a1)]);
    // Still accepted, so the event comes back with the team.
    let resumed = admin.patch(&format!("/admin/teams/{}", bravo.id), json!({ "suspended": false })).await.ok();
    assert_eq!(resumed["synced"], true);
    assert!(lonely.closed_within(Duration::from_secs(10)).await.is_some(), "the group-less session is cut so it reconnects");
    let b2 = connect(&bravo_identity, "bravo-back").await;
    assert!(b2.sees(&a1, SEES).await && a1.sees(&b2, SEES).await, "reactivated during the event: back in it");
    let mut both = vec![bravo.slug.clone(), event.group.clone()];
    both.sort();
    assert_eq!(ldap_member_of(&bravo_user), both);

    // The host ends the event early: the group disappears at once.
    alpha_member.post(&on(&alpha, "/end"), json!({})).await.expect_error(403, "forbidden");
    let ended = Instant::now();
    assert_eq!(alpha.leader.post(&on(&alpha, "/end"), json!({})).await.ok()["synced"], true);
    println!("MEASURE end now: the request returned, group removed, after {:.2?}", ended.elapsed());
    assert!(ldap_group_members(&event.group).is_empty(), "no group and no member left when the call returns");
    tokio::time::sleep(Duration::from_secs(1)).await;
    let crossed = crossings(&[("alpha", &a1)], &[("bravo", &b2)], SILENCE).await;
    assert!(crossed.is_empty(), "the event was ended but: {crossed:?}");
    open_connections(&[("alpha", &a1), ("bravo", &b2)]);
    assert_eq!(event_seen_by(&bravo.leader, &bravo.id, &event.id).await["phase"], "ended");
    assert!(mail_about(&bravo.leader.email, "has ended").await.text.contains(&alpha.name));
    // An event that is over cannot be changed any more.
    alpha.leader.patch(&on(&alpha, ""), later.clone()).await.expect_error(409, "event_closed");
    alpha.leader.post(&on(&alpha, "/end"), json!({})).await.expect_error(409, "event_closed");
    alpha.leader.post(&on(&alpha, "/cancel"), json!({})).await.expect_error(409, "event_closed");
    alpha.leader.post(&on(&alpha, "/teams"), json!({ "team_id": charlie.id })).await.expect_error(409, "event_closed");
    bravo.leader.post(&on(&bravo, "/leave"), json!({})).await.expect_error(409, "event_closed");

    // A second event; an administrator cancels it while it runs.
    let second = create_event(&alpha, None, 3600).await;
    invite_to_event(&alpha, &second, &bravo).await;
    answer_event(&bravo, &second, true).await;
    assert!(a1.sees(&b2, SEES).await && b2.sees(&a1, SEES).await, "the second event is live");
    let listed = admin.get("/admin/events").await.ok();
    let row = listed["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == second.id.as_str())
        .expect("listed for the administrator")
        .clone();
    assert_eq!(event_teams(&row), teams([format!("{}:accepted", bravo.name), format!("{}:host", alpha.name)]));
    assert_eq!(
        (row["phase"].as_str(), row["permissions"]["cancel"].as_bool(), row["permissions"]["manage"].as_bool()),
        (Some("running"), Some(true), Some(false))
    );
    assert_eq!(admin.post(&format!("/admin/events/{}/cancel", second.id), json!({})).await.ok()["synced"], true);
    assert!(ldap_group_members(&second.group).is_empty(), "a cancelled event leaves no group behind");
    tokio::time::sleep(Duration::from_secs(1)).await;
    let crossed = crossings(&[("alpha", &a1)], &[("bravo", &b2)], SILENCE).await;
    assert!(crossed.is_empty(), "the event was cancelled but: {crossed:?}");
    open_connections(&[("alpha", &a1), ("bravo", &b2)]);
    let cancelled = event_seen_by(&alpha.leader, &alpha.id, &second.id).await;
    assert_eq!((cancelled["phase"].as_str(), cancelled["cancel_reason"].as_str()), (Some("cancelled"), Some("admin")));
    for leader in [&alpha.leader, &bravo.leader] {
        assert!(mail_about(&leader.email, "is cancelled").await.subject.contains(&second.name), "both teams are told");
    }
    admin.post(&format!("/admin/events/{}/cancel", second.id), json!({})).await.expect_error(409, "event_closed");

    // A third event; its host team is deleted: the event is cancelled with it.
    let third = create_event(&alpha, None, 3600).await;
    invite_to_event(&alpha, &third, &bravo).await;
    answer_event(&bravo, &third, true).await;
    assert!(b2.sees(&a1, SEES).await);
    assert_eq!(alpha.leader.delete(&format!("/teams/{}", alpha.id)).await.ok()["synced"], true);
    assert!(a1.closed_within(Duration::from_secs(10)).await.is_some(), "the deleted team's access is revoked");
    assert!(ldap_group_members(&third.group).is_empty(), "the event's group went with its host");
    assert_eq!(ldap_member_of(&bravo_user), vec![bravo.slug.clone()]);
    open_connections(&[("bravo", &b2)]);
    let orphan = event_seen_by(&bravo.leader, &bravo.id, &third.id).await;
    assert_eq!((orphan["phase"].as_str(), orphan["cancel_reason"].as_str()), (Some("cancelled"), Some("host_deleted")));
    assert_eq!(orphan["host_team_name"], alpha.name.as_str(), "the other team still sees who hosted it");
    assert!(mail_about(&bravo.leader.email, &format!("{} is cancelled", third.name)).await.text.contains(&alpha.name));

    // None of this was drift.
    for group in [&event.group, &second.group, &third.group] {
        let journal = journal_of_group(&admin, group).await;
        assert!(!journal.is_empty() && journal.iter().all(|e| e["is_drift"] == false), "{group}: {journal:?}");
    }
}

// ------------------------------------------------------------------------------ rules

/// The rules that need no TAK client: names, dates, invitations and their answers, who sees
/// what, and the e-mails, each in its recipient's language.
#[tokio::test]
#[ignore = "needs the running stack"]
async fn event_rules_invitations_and_emails() {
    let admin = Session::admin().await;
    let alpha = approved_team(&admin, "shared", 5).await;
    let alpha_member = add_member(&alpha).await;
    // Bravo's leader reads French.
    let chef = Session::login(&email("chef"), "fr").await;
    let bravo_name = unique("Équipe Bravo ");
    let bravo_id =
        chef.post("/teams", json!({ "name": bravo_name, "mode": "shared" })).await.ok()["id"].as_str().unwrap().to_string();
    admin.post(&format!("/admin/teams/{bravo_id}/decision"), json!({ "approve": true })).await.ok();
    let bravo = TeamFixture { id: bravo_id, slug: String::new(), name: bravo_name, leader: chef };
    let bravo_member = add_member(&bravo).await;
    let pending = Session::new_account("pending").await;
    let pending_team = pending.post("/teams", json!({ "name": unique("Waiting "), "mode": "shared" })).await.ok();
    let pending_id = pending_team["id"].as_str().unwrap();
    let outsider = Session::new_account("outsider").await;
    let events_of = |team: &TeamFixture| format!("/teams/{}/events", team.id);

    // Creating: a leader of an active team, a name that gives a group name, dates that hold.
    let in_an_hour = iso(with_nanoseconds(utc_in(3600)));
    let in_two_hours = iso(with_nanoseconds(utc_in(7200)));
    let body = |name: &str| json!({ "name": name, "starts_at": in_an_hour, "ends_at": in_two_hours });
    alpha_member.post(&events_of(&alpha), body("By a member")).await.expect_error(403, "forbidden");
    outsider.post(&events_of(&alpha), body("By a stranger")).await.expect_error(404, "not_found");
    admin.post(&events_of(&alpha), body("By an administrator")).await.expect_error(403, "forbidden");
    pending.post(&format!("/teams/{pending_id}/events"), body("Too early")).await.expect_error(409, "team_not_active");
    alpha.leader.post(&events_of(&alpha), body("X")).await.expect_error(400, "invalid_input");
    alpha.leader.post(&events_of(&alpha), body("日本語")).await.expect_error(400, "invalid_event_name");
    for (starts_at, ends_at) in [
        (Some(utc_in(7200)), utc_in(3600)),               // ends before it starts
        (None, utc_in(-60)),                              // already over
        (None, utc_in(20)),                               // shorter than a minute
        (None, utc_in(400 * 86400)),                      // longer than a year
        (Some(utc_in(800 * 86400)), utc_in(801 * 86400)), // too far ahead
    ] {
        alpha
            .leader
            .post(&events_of(&alpha), json!({ "name": "Bad dates", "starts_at": starts_at.map(iso), "ends_at": iso(ends_at) }))
            .await
            .expect_error(400, "invalid_event_dates");
    }
    let name = unique("Exercice d'Été ");
    let created = alpha.leader.post(&events_of(&alpha), body(&name)).await.ok();
    let (event_id, group) = (created["id"].as_str().unwrap().to_string(), created["group_name"].as_str().unwrap().to_string());
    assert!(group.starts_with("evt-exercice-d-ete-"), "accents folded, prefix added: {group}");
    let day = time::macros::format_description!("[year repr:last_two][month][day]");
    let dated = format!("-{}", parse_time(&created["starts_at"]).format(&day).unwrap());
    assert!(group.ends_with(&dated) && group.len() <= 48, "the channel carries the day the event starts: {group}");
    let event = EventFixture {
        id: event_id,
        name: name.clone(),
        group: group.clone(),
        starts_at: parse_time(&created["starts_at"]),
        ends_at: parse_time(&created["ends_at"]),
    };
    let on = |team: &TeamFixture, action: &str| format!("/teams/{}/events/{}{action}", team.id, event.id);
    // The group name is taken while the event is not over, for every team.
    alpha.leader.post(&events_of(&alpha), body(&name)).await.expect_error(409, "event_name_taken");
    bravo.leader.post(&events_of(&bravo), body(&name.to_uppercase())).await.expect_error(409, "event_name_taken");
    // A team cannot take a name of that form (phase 1 kept the prefix).
    alpha.leader.post("/teams", json!({ "name": "Evt Exercise", "mode": "shared" })).await.expect_error(400, "invalid_team_name");

    // Finding a team to invite: the names of the other active teams, for leaders only.
    let listed = alpha.leader.get(&format!("/teams/{}/invitable-teams", alpha.id)).await.ok();
    let others = listed["teams"].as_array().unwrap();
    let found = others.iter().find(|t| t["id"] == bravo.id.as_str()).expect("bravo can be invited");
    assert_eq!(found, &json!({ "id": bravo.id, "name": bravo.name }), "a name and nothing else");
    assert!(!others.iter().any(|t| t["id"] == alpha.id.as_str()), "not one's own team");
    assert!(!others.iter().any(|t| t["id"] == pending_id), "nor a team that is not active");
    alpha_member.get(&format!("/teams/{}/invitable-teams", alpha.id)).await.expect_error(403, "forbidden");
    admin.get(&format!("/teams/{}/invitable-teams", alpha.id)).await.expect_error(403, "forbidden");
    outsider.get(&format!("/teams/{}/invitable-teams", alpha.id)).await.expect_error(404, "not_found");
    // Knowing a team's name opens nothing else about it.
    alpha.leader.get(&format!("/teams/{}", bravo.id)).await.expect_error(404, "not_found");
    alpha.leader.get(&events_of(&bravo)).await.expect_error(404, "not_found");

    // Inviting.
    alpha.leader.post(&on(&alpha, "/teams"), json!({ "team_id": alpha.id })).await.expect_error(409, "team_already_in_event");
    alpha.leader.post(&on(&alpha, "/teams"), json!({ "team_id": pending_id })).await.expect_error(404, "not_found");
    alpha
        .leader
        .post(&on(&alpha, "/teams"), json!({ "team_id": "00000000-0000-4000-8000-000000000000" }))
        .await
        .expect_error(404, "not_found");
    invite_to_event(&alpha, &event, &bravo).await;
    alpha.leader.post(&on(&alpha, "/teams"), json!({ "team_id": bravo.id })).await.expect_error(409, "team_already_in_event");
    // The invitation reaches the leaders of the invited team, in their language, with the
    // dates written their way and in UTC.
    let mail = mail_about(&bravo.leader.email, "invite votre équipe").await;
    assert!(mail.subject.contains(&alpha.name) && mail.subject.contains(&name), "{}", mail.subject);
    let fr_date = |at: time::OffsetDateTime| {
        let format = time::macros::format_description!("[day]/[month]/[year] à [hour]:[minute] UTC");
        at.format(&format).unwrap()
    };
    assert!(mail.text.contains(&format!("Début : {}", fr_date(event.starts_at))), "{}", mail.text);
    assert!(mail.text.contains(&format!("Fin :   {}", fr_date(event.ends_at))), "{}", mail.text);
    assert!(mail.text.contains(&group) && mail.text.contains(&format!("/teams/{}", bravo.id)), "{}", mail.text);
    assert!(!mail_subjects(&bravo_member.email).await.iter().any(|s| s.contains(&name)), "members are not written to");

    // Who sees the invitation: the leaders of the invited team, not its members.
    let invited = event_seen_by(&bravo.leader, &bravo.id, &event.id).await;
    assert_eq!((invited["relation"].as_str(), invited["phase"].as_str()), (Some("invited"), Some("scheduled")));
    assert_eq!((&invited["starts_at"], &invited["ends_at"]), (&created["starts_at"], &created["ends_at"]));
    assert_eq!(
        invited["permissions"],
        json!({ "manage": false, "end": false, "cancel": false, "answer": true, "leave": false, "composition": false, "files": false })
    );
    assert_eq!(
        event_teams(&invited),
        teams([format!("{}:host", alpha.name)]),
        "an invited team sees who takes part, not who else is invited"
    );
    assert!(invited["teams"][0]["team_id"].is_null(), "and no team identifier");
    assert_eq!(event_seen_by(&bravo_member, &bravo.id, &event.id).await, Value::Null);
    // An invitation the caller may not see does not exist for them.
    bravo_member.post(&on(&bravo, "/answer"), json!({ "accept": true })).await.expect_error(404, "not_found");
    let invitations = |me: &Value| {
        me["teams"].as_array().unwrap().iter().find(|t| t["id"] == bravo.id.as_str()).unwrap()["event_invitations"].clone()
    };
    assert_eq!(invitations(&bravo.leader.get("/me").await.ok()), 1, "shown on the leader's home page");
    assert_eq!(invitations(&bravo_member.get("/me").await.ok()), 0);
    // The host's leaders see the whole invitation list; its members only who takes part.
    let hosted = event_seen_by(&alpha.leader, &alpha.id, &event.id).await;
    assert_eq!(event_teams(&hosted), teams([format!("{}:host", alpha.name), format!("{}:invited", bravo.name)]));
    assert_eq!(
        hosted["permissions"],
        json!({ "manage": true, "end": false, "cancel": true, "answer": false, "leave": false, "composition": true, "files": true })
    );
    assert_eq!(event_teams(&event_seen_by(&alpha_member, &alpha.id, &event.id).await), teams([format!("{}:host", alpha.name)]));

    // Declining, being invited again, accepting, leaving; the host is told each time.
    alpha.leader.post(&on(&alpha, "/answer"), json!({ "accept": true })).await.expect_error(409, "event_invitation_not_pending");
    answer_event(&bravo, &event, false).await;
    assert!(mail_about(&alpha.leader.email, "declined your event").await.subject.contains(&bravo.name));
    assert_eq!(
        event_seen_by(&bravo.leader, &bravo.id, &event.id).await,
        Value::Null,
        "a declined event no longer concerns the team"
    );
    bravo.leader.post(&on(&bravo, "/answer"), json!({ "accept": true })).await.expect_error(404, "not_found");
    assert!(event_teams(&event_seen_by(&alpha.leader, &alpha.id, &event.id).await).contains(&format!("{}:declined", bravo.name)));
    invite_to_event(&alpha, &event, &bravo).await;
    answer_event(&bravo, &event, true).await;
    assert!(mail_about(&alpha.leader.email, "joins your event").await.subject.contains(&bravo.name));
    bravo.leader.post(&on(&bravo, "/answer"), json!({ "accept": true })).await.expect_error(409, "event_invitation_not_pending");
    let joined = event_seen_by(&bravo_member, &bravo.id, &event.id).await;
    assert_eq!(
        event_teams(&joined),
        teams([format!("{}:accepted", bravo.name), format!("{}:host", alpha.name)]),
        "now its members see it"
    );
    bravo.leader.post(&on(&bravo, "/leave"), json!({})).await.ok();
    assert!(mail_about(&alpha.leader.email, "left your event").await.subject.contains(&bravo.name));
    bravo.leader.post(&on(&bravo, "/leave"), json!({})).await.expect_error(404, "not_found");
    invite_to_event(&alpha, &event, &bravo).await;
    answer_event(&bravo, &event, true).await;

    // Changing the dates: both move while the event has not started; every team is told.
    alpha
        .leader
        .patch(&on(&alpha, ""), json!({ "starts_at": in_two_hours, "ends_at": in_an_hour }))
        .await
        .expect_error(400, "invalid_event_dates");
    alpha.leader.patch(&on(&alpha, ""), json!({ "ends_at": iso(utc_in(-5)) })).await.expect_error(400, "invalid_event_dates");
    alpha.leader.post(&on(&alpha, "/end"), json!({})).await.expect_error(409, "event_not_running");
    // The answer gives the dates as they are stored, not as they were sent: a client that
    // compares it with what it reads later finds the same dates.
    let (new_start, new_end) = (with_nanoseconds(utc_in(86400)), with_nanoseconds(utc_in(2 * 86400)));
    let moved =
        alpha.leader.patch(&on(&alpha, ""), json!({ "starts_at": iso(new_start), "ends_at": iso(new_end) })).await.ok();
    assert_eq!(parse_time(&moved["starts_at"]), to_the_microsecond(new_start));
    assert_eq!(parse_time(&moved["ends_at"]), to_the_microsecond(new_end));
    let mail = mail_about(&bravo.leader.email, "Nouvelles dates").await;
    assert!(
        mail.text.contains(&fr_date(parse_time(&moved["starts_at"])))
            && mail.text.contains(&fr_date(parse_time(&moved["ends_at"]))),
        "{}",
        mail.text
    );
    assert!(!mail_subjects(&alpha.leader.email).await.iter().any(|s| s.contains("New dates")), "not to the one who changed them");
    let seen = event_seen_by(&bravo.leader, &bravo.id, &event.id).await;
    assert_eq!((&seen["starts_at"], &seen["ends_at"]), (&moved["starts_at"], &moved["ends_at"]));

    // The event never started: nothing was ever written to the directory for it.
    assert!(ldap_group_members(&group).is_empty());
    assert!(journal_of_group(&admin, &group).await.is_empty());

    // Cancelling; then nothing moves. The channel was given: the same name, the same day,
    // is refused for good, so that no other event gets what was left on that channel.
    alpha_member.post(&on(&alpha, "/cancel"), json!({})).await.expect_error(403, "forbidden");
    alpha.leader.post(&on(&alpha, "/cancel"), json!({})).await.ok();
    assert!(mail_about(&bravo.leader.email, "est annulé").await.subject.contains(&name));
    let cancelled = event_seen_by(&bravo_member, &bravo.id, &event.id).await;
    assert_eq!((cancelled["phase"].as_str(), cancelled["cancel_reason"].as_str()), (Some("cancelled"), Some("host")));
    alpha.leader.patch(&on(&alpha, ""), json!({ "ends_at": iso(utc_in(3 * 86400)) })).await.expect_error(409, "event_closed");
    alpha.leader.post(&on(&alpha, "/teams"), json!({ "team_id": bravo.id })).await.expect_error(409, "event_closed");
    bravo.leader.post(&on(&bravo, "/leave"), json!({})).await.expect_error(409, "event_closed");
    bravo.leader.post(&events_of(&bravo), body(&name)).await.expect_error(409, "event_name_taken");
    alpha.leader.post(&events_of(&alpha), body(&name)).await.expect_error(409, "event_name_taken");

    // The administrator sees every event, with the whole invitation list.
    let all = admin.get("/admin/events").await.ok();
    let row = all["events"].as_array().unwrap().iter().find(|e| e["id"] == event.id.as_str()).expect("listed").clone();
    assert_eq!(event_teams(&row), teams([format!("{}:accepted", bravo.name), format!("{}:host", alpha.name)]));
    assert_eq!(row["phase"], "cancelled");
    alpha.leader.get("/admin/events").await.expect_error(403, "forbidden");
}

// ------------------------------------------------------------------- groups and observers

/// A player of a group, as the placement routes take it.
fn player_of(group_id: &str) -> Value {
    json!({ "role": "player", "group_id": group_id })
}

/// The entries of the audit log that a filter keeps, newest first.
async fn audit_entries(admin: &Session, query: &str) -> Vec<Value> {
    admin.get(&format!("/admin/audit?page_size=200&{query}")).await.ok()["entries"].as_array().unwrap().clone()
}

/// The next e-mail `to` receives once it holds more than the `known` ones: for a message
/// whose subject an earlier one already had.
async fn next_mail(to: &str, known: u64) -> Mail {
    let deadline = Instant::now() + Duration::from_secs(15);
    while mail_count(to).await <= known {
        assert!(Instant::now() < deadline, "no new e-mail received by {to}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    latest_mail(to).await
}

/// An organiser adds a group to an event through `groups` (the route of the host team, or
/// the administration area's); returns its identifier and its channel.
async fn add_group(organiser: &Session, groups: &str, name: &str, channel_name: Option<&str>) -> (String, String) {
    let added = organiser.post(groups, json!({ "name": name, "channel_name": channel_name })).await.ok();
    assert_eq!((added["name"].as_str(), added["synced"].as_bool()), (Some(name), Some(true)), "{added}");
    (added["id"].as_str().unwrap().to_string(), added["channel"].as_str().unwrap().to_string())
}

/// An event with two groups and an observer, on connections opened before it starts and
/// never reopened: the teams of a group see each other and not the other group; the
/// observer sees everyone and no team of the event sees it, while its own team still does,
/// on the team's channel, until the person switches that channel off on the device; all of
/// it comes with the scheduled start and goes with the end, and none of it is reported as
/// drift.
#[tokio::test]
#[ignore = "needs the running stack"]
async fn the_groups_of_an_event_keep_teams_apart_and_an_observer_sees_them_all() {
    let admin = Session::admin().await;
    let (alpha, _, a1) = team_with_device(&admin, "alpha").await;
    let supervisor_access = create_access(&alpha.leader, &alpha.id, json!({ "kind": "external", "label": "Supervisor" })).await;
    let supervisor_identity = Package::open(&alpha.leader.package(&supervisor_access, "certificate").await).identity();
    let supervisor = connect(&supervisor_identity, "supervisor").await;
    let supervisor_username = format!("{}-x-supervisor", alpha.slug);
    let (bravo, _, b1) = team_with_device(&admin, "bravo").await;
    let (charlie, _, c1) = team_with_device(&admin, "charlie").await;
    assert!(
        a1.sees(&supervisor, SEES).await && supervisor.sees(&a1, SEES).await,
        "an ordinary access of its team before the event"
    );

    let event = create_event(&alpha, Some(25), 600).await;
    for team in [&bravo, &charlie] {
        invite_to_event(&alpha, &event, team).await;
        answer_event(team, &event, true).await;
    }
    // A second group, bravo placed in it, and the supervisor among the observers. Alpha and
    // charlie, which nobody placed, are in the first group.
    let on = |path: &str| format!("/teams/{}/events/{}{path}", alpha.id, event.id);
    let (red_id, red) = add_group(&alpha.leader, &on("/groups"), "Red", None).await;
    let blue = event.group.clone();
    assert_eq!(red, format!("{blue}-red"), "the channel of the event, then the group's name");
    assert!(red.len() <= 48, "{red}");
    let placed = alpha.leader.put(&on(&format!("/placements/teams/{}", bravo.id)), player_of(&red_id)).await.ok();
    assert_eq!(placed["synced"], true);
    let supervisor_place = on(&format!("/placements/accesses/{supervisor_access}"));
    assert_eq!(alpha.leader.put(&supervisor_place, json!({ "role": "observer" })).await.ok()["synced"], true);
    let (read_blue, read_red, read_alpha) = (format!("{blue}_READ"), format!("{red}_READ"), format!("{}_READ", alpha.slug));
    // The channel of the observers' own files is named after the event, and held read-only.
    let observers = format!("{blue}-observers");
    let read_observers = format!("{observers}_READ");
    let in_alpha = {
        let mut members = vec![format!("{}-shared", alpha.slug), supervisor_username.clone()];
        members.sort();
        members
    };
    let start = instant_of(event.starts_at);
    assert!(Instant::now() + Duration::from_secs(1) < start, "this test ran too slowly to observe the start");
    assert!(ldap_group_members(&blue).is_empty() && ldap_group_members(&read_blue).is_empty(), "nothing exists before the start");
    assert!(ldap_group_members(&read_observers).is_empty(), "nor the observers' channel");

    // The start, with nobody doing anything.
    let first = a1.wait_first_seen(&c1, start - Duration::from_secs(2), Duration::from_secs(70)).await;
    assert!(first.expect("alpha never received charlie after the scheduled start") >= start, "nothing happens early");
    assert!(c1.sees(&a1, SEES).await, "the teams of the first group see each other");
    // The directory: each team in the channel of its group, the observer in the read-only
    // form of every channel of the event and of the observers' own, and still in the group
    // of its own team.
    let shared = |team: &TeamFixture| format!("{}-shared", team.slug);
    let mut in_blue = vec![shared(&alpha), shared(&charlie)];
    in_blue.sort();
    assert_eq!(ldap_group_members(&blue), in_blue);
    assert_eq!(ldap_group_members(&red), vec![shared(&bravo)]);
    let mut observer_groups = vec![alpha.slug.clone(), read_observers.clone(), read_blue.clone(), read_red.clone()];
    observer_groups.sort();
    assert_eq!(ldap_member_of(&supervisor_username), observer_groups, "never a channel and its read-only form at once");
    assert_eq!(ldap_group_members(&read_observers), vec![supervisor_username.clone()], "the observers, and no player");
    assert!(
        ldap_search("ou=Group", &format!("(cn={observers})"), &["cn"]).trim().is_empty(),
        "nobody holds the observers' channel both ways: nobody is seen through it"
    );
    // Its name is told to those who run the event and to those who observe, not to a team
    // that plays.
    assert_eq!(event_seen_by(&alpha.leader, &alpha.id, &event.id).await["observer_channel"], observers.as_str());
    assert!(event_seen_by(&charlie.leader, &charlie.id, &event.id).await["observer_channel"].is_null(), "a team that plays");
    assert_eq!(alpha.leader.get(&on("/placements")).await.ok()["observer_channel"], observers.as_str());
    assert_eq!(ldap_group_members(&alpha.slug), in_alpha, "an observer stays in its team's own group");
    assert!(
        ldap_search("ou=Group", &format!("(cn={read_alpha})"), &["cn"]).trim().is_empty(),
        "the server made it read-only in its team"
    );

    // The two groups do not see each other; the observer sees both, and its own team, which
    // still sees it on the team's channel. No team of the event receives it there: charlie,
    // in the same group as its team, and bravo, in the other.
    for (name, device) in [("alpha", &a1), ("bravo", &b1), ("charlie", &c1)] {
        assert!(supervisor.sees(device, SEES).await, "the observer does not receive {name}");
    }
    let crossed = crossings(&[("alpha", &a1), ("charlie", &c1)], &[("bravo", &b1)], SILENCE).await;
    assert!(crossed.is_empty(), "the two groups see each other: {crossed:?}");
    let watching = [("alpha", &a1), ("bravo", &b1), ("charlie", &c1)];
    // Who of the event's other teams receives the observer: nobody must.
    let unseen = |since: Instant| -> Vec<&str> {
        [("bravo", &b1), ("charlie", &c1)]
            .iter()
            .filter(|(_, device)| device.saw_since(&supervisor, since))
            .map(|(name, _)| *name)
            .collect()
    };
    let since = Instant::now();
    tokio::time::sleep(SILENCE).await;
    assert!(unseen(since).is_empty(), "the observer is received by {:?}", unseen(since));
    assert!(a1.saw_since(&supervisor, since), "its own team no longer receives the observer: the server must not hide it");
    let everyone = [("alpha", &a1), ("bravo", &b1), ("charlie", &c1), ("supervisor", &supervisor)];
    open_connections(&everyone);

    // What the start did was the schedule at work: no drift. Nothing was written about the
    // observer in its team's own group.
    for group in [&blue, &red, &read_blue, &read_red, &alpha.slug] {
        let journal = journal_of_group(&admin, group).await;
        assert!(!journal.is_empty() && journal.iter().all(|e| e["is_drift"] == false), "{group}: {journal:?}");
    }
    assert!(journal_of_group(&admin, &read_alpha).await.is_empty(), "nothing exists under the read-only form of its team");
    let by_schedule = journal_of_group(&admin, &read_blue).await;
    assert_eq!((by_schedule[0]["kind"].as_str(), by_schedule[0]["trigger"].as_str()), (Some("member_added"), Some("schedule")));

    // Made a player of the second group while the event runs, on the same connection: seen
    // by bravo and by its own team again, and no longer seeing the first group. The route
    // runs the pass that applies it: it is done when the call returns.
    let event_dates = format!("/teams/{}/events/{}", alpha.id, event.id);
    assert_eq!(alpha.leader.put(&supervisor_place, player_of(&red_id)).await.ok()["synced"], true);
    let mut player_groups = vec![alpha.slug.clone(), red.clone()];
    player_groups.sort();
    assert_eq!(ldap_member_of(&supervisor_username), player_groups, "written when the call returns");
    assert!(
        b1.sees(&supervisor, SEES).await && a1.sees(&supervisor, SEES).await,
        "a player again: seen in its group and by its team"
    );
    tokio::time::sleep(Duration::from_secs(1)).await;
    let crossed = crossings(&[("supervisor", &supervisor)], &[("charlie", &c1)], SILENCE).await;
    assert!(crossed.is_empty(), "placed apart from its team, in the second group: {crossed:?}");

    // And an observer again: the same group names, one direction less. No team of the event
    // receives it any more, it still receives everyone, and it was not disconnected.
    assert_eq!(alpha.leader.put(&supervisor_place, json!({ "role": "observer" })).await.ok()["synced"], true);
    assert_eq!(ldap_member_of(&supervisor_username), observer_groups);
    tokio::time::sleep(Duration::from_secs(2)).await;
    let since = Instant::now();
    tokio::time::sleep(SILENCE).await;
    assert!(unseen(since).is_empty(), "made an observer on an open session, yet received by {:?}", unseen(since));
    for (name, device) in watching {
        assert!(supervisor.sees(device, SEES).await, "the observer no longer receives {name}");
    }
    open_connections(&everyone);
    // The sessions hold what the directory gives: a pass finds nothing to refresh.
    let newest = admin.get("/admin/reconciliation").await.ok()["events"][0]["id"].as_i64().unwrap();
    let clean = admin.post("/admin/reconciliation/run", json!({})).await.ok();
    assert_eq!(clean["errors"], json!([]));
    let about_it: Vec<&Value> = clean["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["id"].as_i64().unwrap() > newest && e["subject"] == supervisor_username.as_str())
        .collect();
    assert!(about_it.is_empty(), "{about_it:?}");

    // The person hides from its own team too: it switches the team's channel off on the
    // device, as ATAK's Channels tool does. TAK Server applies it to the open connection:
    // its team no longer receives it, it still receives the event, and nobody is cut.
    let channels = device_channels(&supervisor_identity).await.unwrap();
    assert!(channels.iter().all(|c| c["active"] == true), "every channel is on until the person acts: {channels:?}");
    assert_eq!(device_switch_channel(&supervisor_identity, &supervisor.uid, &alpha.slug, false).await, 200);
    tokio::time::sleep(Duration::from_secs(2)).await;
    let since = Instant::now();
    tokio::time::sleep(SILENCE).await;
    assert!(!a1.saw_since(&supervisor, since), "its team still receives an observer that switched the team's channel off");
    assert!(unseen(since).is_empty(), "received by {:?}", unseen(since));
    for (name, device) in [("bravo", &b1), ("charlie", &c1)] {
        assert!(supervisor.sees(device, SEES).await, "with its team's channel off, the observer no longer receives {name}");
    }
    open_connections(&everyone);
    // That choice is the person's: the platform neither undoes it nor reports it. A pass
    // finds a session that misses a group, asks TAK Server, and leaves it alone.
    let newest = admin.get("/admin/reconciliation").await.ok()["events"][0]["id"].as_i64().unwrap();
    for _ in 0..2 {
        let pass = admin.post("/admin/reconciliation/run", json!({})).await.ok();
        assert_eq!(pass["errors"], json!([]));
        let about_it: Vec<&Value> = pass["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["id"].as_i64().unwrap() > newest && e["subject"] == supervisor_username.as_str())
            .collect();
        assert!(about_it.is_empty(), "a channel switched off on the device is not the platform's to put right: {about_it:?}");
    }
    let since = Instant::now();
    tokio::time::sleep(SILENCE).await;
    assert!(!a1.saw_since(&supervisor, since), "a pass switched the channel back on");
    // Switched back on: its team sees it again, on the same connection.
    assert_eq!(device_switch_channel(&supervisor_identity, &supervisor.uid, &alpha.slug, true).await, 200);
    assert!(a1.sees(&supervisor, SEES).await && supervisor.sees(&a1, SEES).await, "its team's channel is back on");
    open_connections(&everyone);

    // A group added while the event runs: the observer watches it at once, and a team moved
    // into it leaves its former group, all on the same connections.
    let (staff_id, staff) = add_group(&alpha.leader, &on("/groups"), "Staff", Some("hq")).await;
    assert_eq!(staff, format!("{blue}-hq"), "the name part its organiser chose");
    let mut watched = observer_groups.clone();
    watched.push(format!("{staff}_READ"));
    watched.sort();
    assert_eq!(ldap_member_of(&supervisor_username), watched, "an observer watches every group, a new one included");
    assert_eq!(
        alpha.leader.put(&on(&format!("/placements/teams/{}", charlie.id)), player_of(&staff_id)).await.ok()["synced"],
        true
    );
    assert_eq!(ldap_group_members(&staff), vec![shared(&charlie)]);
    assert_eq!(ldap_group_members(&blue), vec![shared(&alpha)], "charlie left the first group");
    assert!(supervisor.sees(&c1, SEES).await, "the observer still receives the team that moved");
    tokio::time::sleep(Duration::from_secs(1)).await;
    let crossed = crossings(&[("alpha", &a1)], &[("charlie", &c1)], SILENCE).await;
    assert!(crossed.is_empty(), "charlie plays in another group now: {crossed:?}");
    open_connections(&everyone);

    // Deleted while the event runs: the team placed in it is back in the first group, and the
    // observer no longer watches it, still on the same connections. Its channel leaves the
    // directory and is never given again. The first group cannot be deleted.
    let first_id = event_seen_by(&alpha.leader, &alpha.id, &event.id).await["groups"][0]["id"].as_str().unwrap().to_string();
    alpha.leader.delete(&on(&format!("/groups/{first_id}"))).await.expect_error(409, "first_event_group");
    assert_eq!(alpha.leader.delete(&on(&format!("/groups/{staff_id}"))).await.ok()["synced"], true);
    assert_eq!(ldap_group_members(&blue), in_blue, "charlie is back in the first group");
    for group in [staff.clone(), format!("{staff}_READ")] {
        assert!(ldap_search("ou=Group", &format!("(cn={group})"), &["cn"]).trim().is_empty(), "{group} is left in the directory");
    }
    assert_eq!(ldap_member_of(&supervisor_username), observer_groups, "the observer no longer watches it");
    assert!(a1.sees(&c1, SEES).await && c1.sees(&a1, SEES).await, "charlie plays with alpha again");
    assert!(supervisor.sees(&c1, SEES).await, "the observer still receives charlie");
    open_connections(&everyone);
    alpha
        .leader
        .post(&on("/groups"), json!({ "name": "Staff again", "channel_name": "hq" }))
        .await
        .expect_error(409, "channel_name_taken");

    // The end, with nobody doing anything: the channels go, the observer is an ordinary
    // access of its team again, and the groups that were apart stay apart from each other.
    let new_end = (event.starts_at + time::Duration::seconds(61)).max(utc_in(8));
    let changed = alpha.leader.patch(&event_dates, json!({ "ends_at": iso(new_end) })).await.ok();
    let end = instant_of(parse_time(&changed["ends_at"]));
    assert!(Instant::now() < end, "this test ran too slowly to observe the end");
    sleep_until(end).await;
    group_gone(&read_blue, Duration::from_secs(70)).await.expect("the observer still watches the first group");
    assert!(
        a1.sees(&supervisor, SEES).await && supervisor.sees(&a1, SEES).await,
        "seen by its team after the event, as during it"
    );
    assert_eq!(ldap_member_of(&supervisor_username), vec![alpha.slug.clone()]);
    let read_staff = format!("{staff}_READ");
    for group in [&blue, &red, &staff, &read_blue, &read_red, &read_staff, &read_alpha, &read_observers] {
        assert!(ldap_search("ou=Group", &format!("(cn={group})"), &["cn"]).trim().is_empty(), "{group} is left in the directory");
    }
    tokio::time::sleep(Duration::from_secs(1)).await;
    let crossed = crossings(&[("alpha", &a1), ("supervisor", &supervisor)], &[("bravo", &b1), ("charlie", &c1)], SILENCE).await;
    assert!(crossed.is_empty(), "after the end: {crossed:?}");
    open_connections(&everyone);
    for group in [&blue, &red, &staff, &read_blue, &read_red, &read_staff, &read_alpha, &read_observers, &alpha.slug] {
        let journal = journal_of_group(&admin, group).await;
        assert!(journal.iter().all(|e| e["is_drift"] == false), "{group}: {journal:?}");
    }
    let last = journal_of_group(&admin, &read_blue).await.pop().unwrap();
    assert_eq!((last["kind"].as_str(), last["trigger"].as_str()), (Some("member_removed"), Some("schedule")));
}

/// The rules of groups and placements that need no TAK client: the channel an organiser
/// confirms, the names of groups, who may change what, what each viewer is shown, the
/// refusals, the audit log and the e-mails.
#[tokio::test]
#[ignore = "needs the running stack"]
async fn groups_and_placements_follow_their_rules() {
    let admin = Session::admin().await;
    // The host: shared identity, a member, and an external access. Bravo: individual
    // accounts, its leader's own access and an external one. Charlie: shared identity.
    // Delta takes part in nothing.
    let alpha = approved_team(&admin, "shared", 5).await;
    let alpha_member = add_member(&alpha).await;
    let alpha_shared = create_access(&alpha.leader, &alpha.id, json!({ "kind": "shared" })).await;
    let referee = create_access(&alpha.leader, &alpha.id, json!({ "kind": "external", "label": "Referee" })).await;
    let bravo = approved_team(&admin, "individual", 5).await;
    let bravo_member = add_member(&bravo).await;
    let bravo_own = create_access(&bravo.leader, &bravo.id, json!({ "kind": "individual" })).await;
    let supervisor = create_access(&bravo.leader, &bravo.id, json!({ "kind": "external", "label": "Supervisor" })).await;
    let supervisor_username = format!("{}-x-supervisor", bravo.slug);
    let charlie = approved_team(&admin, "shared", 5).await;
    let charlie_shared = create_access(&charlie.leader, &charlie.id, json!({ "kind": "shared" })).await;
    let delta = approved_team(&admin, "shared", 5).await;
    let delta_guest = create_access(&delta.leader, &delta.id, json!({ "kind": "external", "label": "Guest" })).await;
    let outsider = Session::new_account("outsider").await;

    // ---- The channel of a new event, as the form sends it: the name part the organiser
    // left, and the day the event starts where they are. The prefix and the date stay.
    let events_of = |team: &TeamFixture| format!("/teams/{}/events", team.id);
    let name = unique("Winter Games ");
    let part = unique("wg-").to_lowercase();
    let starts_at = utc_in(3600);
    let day = time::macros::format_description!("[year]-[month]-[day]");
    let short_day = time::macros::format_description!("[year repr:last_two][month][day]");
    let body = |channel_name: Value, channel_date: Value| json!({ "name": name, "starts_at": iso(starts_at), "ends_at": iso(utc_in(7200)), "channel_name": channel_name, "channel_date": channel_date });
    let today = json!(starts_at.date().format(&day).unwrap());
    for bad in ["Winter", "winter games", "w", "wg--x", "wg_READ", "a-name-part-that-is-too-long"] {
        alpha.leader.post(&events_of(&alpha), body(json!(bad), today.clone())).await.expect_error(400, "invalid_channel_name");
    }
    let far = json!((starts_at + time::Duration::days(3)).date().format(&day).unwrap());
    for bad in [far, json!("yesterday"), json!("")] {
        alpha.leader.post(&events_of(&alpha), body(json!(part), bad)).await.expect_error(400, "invalid_channel_date");
    }
    // The day after, as a browser east of the server would send it late in the evening.
    let local_day = (starts_at + time::Duration::days(1)).date();
    let created = alpha.leader.post(&events_of(&alpha), body(json!(part), json!(local_day.format(&day).unwrap()))).await.ok();
    let channel = created["group_name"].as_str().unwrap().to_string();
    assert_eq!(
        channel,
        format!("evt-{part}-{}", local_day.format(&short_day).unwrap()),
        "the name part and the day as they were sent"
    );
    let event_id = created["id"].as_str().unwrap().to_string();
    // A channel is never given twice: the organiser chose this one, so it is the channel
    // that must change, not the event's name.
    let again = body(json!(part), json!(local_day.format(&day).unwrap()));
    bravo.leader.post(&events_of(&bravo), again).await.expect_error(409, "channel_name_taken");

    let on = |path: &str| format!("/teams/{}/events/{event_id}{path}", alpha.id);
    let group_names = |view: &Value| -> Vec<String> {
        view["groups"].as_array().unwrap().iter().map(|g| g["name"].as_str().unwrap().to_string()).collect()
    };

    // ---- Groups. An event is created with one, named after it, on the event's channel.
    let first = event_seen_by(&alpha.leader, &alpha.id, &event_id).await["groups"][0].clone();
    assert_eq!(
        (first["name"].as_str(), first["channel"].as_str(), first["deletable"].as_bool()),
        (Some(name.as_str()), Some(channel.as_str()), Some(false))
    );
    let first_id = first["id"].as_str().unwrap().to_string();
    // Only those who run the event add a group.
    let red_body = json!({ "name": "Red force" });
    alpha_member.post(&on("/groups"), red_body.clone()).await.expect_error(403, "forbidden");
    outsider.post(&on("/groups"), red_body.clone()).await.expect_error(404, "not_found");
    bravo.leader.post(&on("/groups"), red_body.clone()).await.expect_error(404, "not_found");
    admin.post(&on("/groups"), red_body.clone()).await.expect_error(403, "forbidden");
    admin.post(&format!("/admin/events/{event_id}/groups"), red_body.clone()).await.expect_error(403, "forbidden");
    // The channel is proposed from the group's name, or takes the name part chosen.
    let (red_id, red) = add_group(&alpha.leader, &on("/groups"), "Red force", None).await;
    assert_eq!(red, format!("{channel}-red-force"));
    let (staff_id, staff) = add_group(&alpha.leader, &on("/groups"), "État-major", Some("hq")).await;
    assert_eq!(staff, format!("{channel}-hq"));
    for (bad, code) in [
        (json!({ "name": "" }), "invalid_group_name"),
        (json!({ "name": "   " }), "invalid_group_name"),
        (json!({ "name": "x".repeat(41) }), "invalid_group_name"),
        (json!({ "name": "red  FORCE" }), "group_name_taken"),
        (json!({ "name": name }), "group_name_taken"),
        (json!({ "name": "日本" }), "invalid_channel_name"),
        (json!({ "name": "Green", "channel_name": "Green" }), "invalid_channel_name"),
        (json!({ "name": "Green", "channel_name": "" }), "invalid_channel_name"),
        (json!({ "name": "Green", "channel_name": "thirteen-chars" }), "invalid_channel_name"),
        // A registered channel: the one of another group of this event.
        (json!({ "name": "Green", "channel_name": "hq" }), "channel_name_taken"),
        (json!({ "name": "Green", "channel_name": "red-force" }), "channel_name_taken"),
    ] {
        let status = if code.ends_with("_taken") { 409 } else { 400 };
        alpha.leader.post(&on("/groups"), bad.clone()).await.expect_error(status, code);
    }
    let (jp_id, _) = add_group(&alpha.leader, &on("/groups"), "日本", Some("jp")).await;
    // Renaming changes the display name only, and of the first group too.
    let renamed = alpha.leader.patch(&on(&format!("/groups/{red_id}")), json!({ "name": " Opposing  force " })).await.ok();
    assert_eq!(
        (renamed["name"].as_str(), renamed["channel"].as_str()),
        (Some("Opposing force"), Some(red.as_str())),
        "the channel never changes"
    );
    alpha.leader.patch(&on(&format!("/groups/{first_id}")), json!({ "name": "Blue force" })).await.ok();
    alpha
        .leader
        .patch(&on(&format!("/groups/{red_id}")), json!({ "name": "blue FORCE" }))
        .await
        .expect_error(409, "group_name_taken");
    alpha.leader.patch(&on(&format!("/groups/{red_id}")), json!({ "name": "" })).await.expect_error(400, "invalid_group_name");
    alpha.leader.patch(&on(&format!("/groups/{}", bravo.id)), json!({ "name": "Nobody" })).await.expect_error(404, "not_found");
    alpha_member.patch(&on(&format!("/groups/{red_id}")), json!({ "name": "Mine" })).await.expect_error(403, "forbidden");
    // Ten groups at most.
    let mut extra = Vec::new();
    for n in 5..=10 {
        extra.push(add_group(&alpha.leader, &on("/groups"), &format!("Group {n}"), None).await);
    }
    alpha.leader.post(&on("/groups"), json!({ "name": "One too many" })).await.expect_error(409, "too_many_event_groups");
    assert_eq!(event_seen_by(&alpha.leader, &alpha.id, &event_id).await["groups"].as_array().unwrap().len(), 10);
    // Deleting: before the start only, and never the first. The channel of a group that
    // never existed in TAK Server is free again.
    alpha.leader.delete(&on(&format!("/groups/{first_id}"))).await.expect_error(409, "first_event_group");
    alpha_member.delete(&on(&format!("/groups/{jp_id}"))).await.expect_error(403, "forbidden");
    alpha.leader.delete(&on(&format!("/groups/{}", bravo.id))).await.expect_error(404, "not_found");
    for (id, _) in &extra {
        assert_eq!(alpha.leader.delete(&on(&format!("/groups/{id}"))).await.ok()["synced"], true);
    }
    assert_eq!(alpha.leader.delete(&on(&format!("/groups/{jp_id}"))).await.ok()["synced"], true);
    let (_, again) = add_group(&alpha.leader, &on("/groups"), "Japan", Some("jp")).await;
    assert_eq!(again, format!("{channel}-jp"));
    let shown = event_seen_by(&alpha.leader, &alpha.id, &event_id).await;
    assert_eq!(group_names(&shown), ["Blue force", "Opposing force", "État-major", "Japan"], "in the order they were added");
    let deletable: Vec<bool> = shown["groups"].as_array().unwrap().iter().map(|g| g["deletable"] == true).collect();
    assert_eq!(deletable, [false, true, true, true]);

    // ---- The group is chosen when a team is invited. The invitation names the channel of
    // that group; a team invited to observe is told so, with every channel of the event.
    let invite = |team: &TeamFixture, placement: Value| json!({ "team_id": team.id, "placement": placement });
    alpha.leader.post(&on("/teams"), invite(&bravo, json!({ "role": "beacon" }))).await.expect_error(400, "invalid_input");
    alpha.leader.post(&on("/teams"), invite(&bravo, json!({ "role": "player" }))).await.expect_error(400, "invalid_input");
    alpha.leader.post(&on("/teams"), invite(&bravo, player_of(&delta.id))).await.expect_error(404, "not_found");
    assert_eq!(event_seen_by(&bravo.leader, &bravo.id, &event_id).await, Value::Null, "a refused invitation invited nobody");
    let invited = alpha.leader.post(&on("/teams"), invite(&bravo, player_of(&red_id))).await.ok();
    assert_eq!(invited["placement"], player_of(&red_id));
    let mail = mail_about(&bravo.leader.email, &name).await;
    assert!(
        mail.subject.contains("invites your team") && mail.text.contains(&format!("The channel is named {red}:")),
        "{}",
        mail.text
    );
    alpha.leader.post(&on("/teams"), invite(&charlie, json!({ "role": "observer" }))).await.ok();
    let mail = mail_about(&charlie.leader.email, &name).await;
    assert!(
        mail.text.contains("your team is an observer") && mail.text.contains("no team of the event sees them"),
        "{}",
        mail.text
    );
    assert!(mail.text.contains(&format!("{channel}, {red}, {staff}, {again}")), "every channel of the event: {}", mail.text);
    // An invited team is told where it would stand, and no more.
    let waiting = event_seen_by(&bravo.leader, &bravo.id, &event_id).await;
    assert_eq!((group_names(&waiting), waiting["placement"].clone()), (vec!["Opposing force".to_string()], player_of(&red_id)));
    assert!(event_teams(&waiting).is_empty(), "nobody plays in its group yet: {waiting}");
    answer_event(
        &bravo,
        &EventFixture { id: event_id.clone(), name: name.clone(), group: channel.clone(), starts_at, ends_at: starts_at },
        true,
    )
    .await;
    let mail = mail_about(&alpha.leader.email, "joins your event").await;
    assert!(mail.text.contains(&format!("on the channel {red} ")), "the host is told where the team stands: {}", mail.text);
    charlie.leader.post(&format!("/teams/{}/events/{event_id}/answer", charlie.id), json!({ "accept": true })).await.ok();

    // ---- What each viewer is shown.
    // The organisers: every group, every team with its placement.
    let hosted = event_seen_by(&alpha.leader, &alpha.id, &event_id).await;
    assert_eq!(group_names(&hosted).len(), 4);
    let placement_of = |view: &Value, team: &TeamFixture| -> Value {
        view["teams"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == team.name.as_str())
            .map(|t| t["placement"].clone())
            .unwrap_or(json!("absent"))
    };
    assert_eq!(placement_of(&hosted, &alpha), player_of(&first_id), "a team nobody placed is in the first group");
    assert_eq!(placement_of(&hosted, &bravo), player_of(&red_id));
    assert_eq!(placement_of(&hosted, &charlie), json!({ "role": "observer", "group_id": null }));
    let listed = admin.get("/admin/events").await.ok();
    let row = listed["events"].as_array().unwrap().iter().find(|e| e["id"] == event_id.as_str()).expect("listed").clone();
    assert_eq!((group_names(&row).len(), placement_of(&row, &bravo)), (4, player_of(&red_id)), "an administrator sees it whole");
    assert_eq!(admin.get(&format!("/admin/events/{event_id}")).await.ok(), row, "on its page too");
    assert_eq!(row["permissions"]["composition"], true, "and its composition");
    outsider.get(&format!("/admin/events/{event_id}")).await.expect_error(403, "forbidden");
    assert!(row["groups"].as_array().unwrap().iter().all(|g| g["deletable"] == false), "and changes nothing in a team's event");
    // A participating team: its own group, and nothing about the teams of the others or
    // about who observes.
    for viewer in [&bravo.leader, &bravo_member] {
        let seen = event_seen_by(viewer, &bravo.id, &event_id).await;
        assert_eq!(group_names(&seen), ["Opposing force"], "{seen}");
        assert_eq!(seen["groups"][0]["channel"], red.as_str());
        assert_eq!(seen["placement"], player_of(&red_id));
        assert_eq!(event_teams(&seen), teams([format!("{}:accepted", bravo.name)]), "{seen}");
        assert!(
            !seen.to_string().contains(&charlie.name) && !seen.to_string().contains(&staff),
            "nothing of the other groups: {seen}"
        );
    }
    let member_view = event_seen_by(&alpha_member, &alpha.id, &event_id).await;
    assert_eq!(
        (group_names(&member_view), event_teams(&member_view)),
        (vec!["Blue force".to_string()], teams([format!("{}:host", alpha.name)]))
    );
    let observing = event_seen_by(&charlie.leader, &charlie.id, &event_id).await;
    assert_eq!(observing["placement"], json!({ "role": "observer", "group_id": null }));
    assert_eq!(event_teams(&observing), teams([format!("{}:accepted", charlie.name)]));
    assert!(group_names(&observing).is_empty(), "{observing}");

    // ---- The composition, for the organisers: the individual and external accesses of the
    // teams that take part, by what recognises them and nothing else.
    alpha_member.get(&on("/placements")).await.expect_error(403, "forbidden");
    bravo.leader.get(&format!("/teams/{}/events/{event_id}/placements", bravo.id)).await.expect_error(403, "forbidden");
    bravo.leader.get(&on("/placements")).await.expect_error(404, "not_found");
    outsider.get(&format!("/admin/events/{event_id}/placements")).await.expect_error(403, "forbidden");
    let composition = alpha.leader.get(&on("/placements")).await.ok();
    assert_eq!(composition["permissions"], json!({ "manage": true, "add_group": true }));
    assert_eq!(composition["groups"].as_array().unwrap().len(), 4);
    let team_in = |composition: &Value, team: &TeamFixture| -> Value {
        composition["teams"].as_array().unwrap().iter().find(|t| t["team_id"] == team.id.as_str()).cloned().unwrap_or(Value::Null)
    };
    let of_bravo = team_in(&composition, &bravo);
    assert_eq!((of_bravo["status"].as_str(), of_bravo["placement"].clone()), (Some("accepted"), player_of(&red_id)));
    let mut bravo_accesses = of_bravo["accesses"].as_array().unwrap().clone();
    bravo_accesses.sort_by_key(|a| a["kind"].as_str().unwrap().to_string());
    assert_eq!(
        bravo_accesses[0],
        json!({ "id": supervisor, "kind": "external", "name": "Supervisor", "username": supervisor_username, "placement": null })
    );
    assert_eq!(
        (bravo_accesses[1]["id"].as_str(), bravo_accesses[1]["kind"].as_str()),
        (Some(bravo_own.as_str()), Some("individual"))
    );
    assert_eq!(bravo_accesses.len(), 2);
    assert!(!composition.to_string().contains('@'), "no e-mail address in it: {composition}");
    assert_eq!(
        team_in(&composition, &alpha)["accesses"].as_array().unwrap().len(),
        1,
        "the host's external access; a shared access is its team"
    );
    assert_eq!(team_in(&composition, &charlie)["accesses"], json!([]));
    assert_eq!(team_in(&composition, &delta), Value::Null);
    let by_admin = admin.get(&format!("/admin/events/{event_id}/placements")).await.ok();
    assert_eq!(
        (by_admin["teams"].clone(), by_admin["permissions"].clone()),
        (composition["teams"].clone(), json!({ "manage": false, "add_group": false }))
    );

    // ---- Placing a team, the host included.
    let team_place = |team: &TeamFixture| on(&format!("/placements/teams/{}", team.id));
    alpha_member.put(&team_place(&alpha), player_of(&red_id)).await.expect_error(403, "forbidden");
    bravo
        .leader
        .put(&format!("/teams/{}/events/{event_id}/placements/teams/{}", bravo.id, bravo.id), player_of(&first_id))
        .await
        .expect_error(403, "forbidden");
    admin
        .put(&format!("/admin/events/{event_id}/placements/teams/{}", bravo.id), player_of(&first_id))
        .await
        .expect_error(403, "forbidden");
    // A team that does not take part cannot be placed; nor anyone in a group of another event.
    alpha.leader.put(&team_place(&delta), player_of(&red_id)).await.expect_error(404, "not_found");
    alpha.leader.put(&team_place(&bravo), player_of(&alpha.id)).await.expect_error(404, "not_found");
    alpha
        .leader
        .put(&team_place(&bravo), json!({ "role": "observer", "group_id": red_id }))
        .await
        .expect_error(400, "invalid_input");
    let moved = alpha.leader.put(&team_place(&alpha), player_of(&red_id)).await.ok();
    assert_eq!((moved["placement"].clone(), moved["synced"].as_bool()), (player_of(&red_id), Some(true)));
    let beside = event_seen_by(&bravo_member, &bravo.id, &event_id).await;
    assert_eq!(
        event_teams(&beside),
        teams([format!("{}:accepted", bravo.name), format!("{}:host", alpha.name)]),
        "the host plays in its group now"
    );
    alpha.leader.put(&team_place(&alpha), player_of(&first_id)).await.ok();

    // ---- Placing a single access apart from its team.
    let access_place = |access: &str| on(&format!("/placements/accesses/{access}"));
    for shared in [&alpha_shared, &charlie_shared] {
        alpha
            .leader
            .put(&access_place(shared), json!({ "role": "observer" }))
            .await
            .expect_error(409, "shared_access_follows_team");
    }
    alpha.leader.put(&access_place(&delta_guest), json!({ "role": "observer" })).await.expect_error(404, "not_found");
    alpha.leader.put(&access_place(&bravo.id), json!({ "role": "observer" })).await.expect_error(404, "not_found");
    alpha.leader.put(&access_place(&supervisor), player_of(&delta.id)).await.expect_error(404, "not_found");
    alpha.leader.put(&access_place(&supervisor), json!({ "role": "referee" })).await.expect_error(400, "invalid_input");
    bravo
        .leader
        .put(&format!("/teams/{}/events/{event_id}/placements/accesses/{supervisor}", bravo.id), json!({ "role": "observer" }))
        .await
        .expect_error(403, "forbidden");
    alpha_member.delete(&access_place(&supervisor)).await.expect_error(403, "forbidden");
    // The organisers make an access of another team an observer: its leaders are told.
    let observes = alpha.leader.put(&access_place(&supervisor), json!({ "role": "observer" })).await.ok();
    assert_eq!((observes["placement"]["role"].as_str(), observes["synced"].as_bool()), (Some("observer"), Some(true)));
    let mail = mail_about(&bravo.leader.email, "the assignment of").await;
    assert!(mail.subject.contains(&name) && mail.subject.contains(&supervisor_username), "{}", mail.subject);
    assert!(
        mail.text.contains("It is now an observer") && mail.text.contains(&format!("{supervisor_username} (Supervisor)")),
        "{}",
        mail.text
    );
    assert!(
        mail.text.contains(&format!("the team \"{}\"", alpha.name)) && mail.text.contains(&format!("/teams/{}", bravo.id)),
        "{}",
        mail.text
    );
    assert!(!mail_subjects(&bravo_member.email).await.iter().any(|s| s.contains("the assignment of")), "members are not written to");
    // Its team sees it on its page: the leader, not a member who may not use that access.
    let own = event_seen_by(&bravo.leader, &bravo.id, &event_id).await["access_placements"].clone();
    assert_eq!(
        own,
        json!([{ "id": supervisor, "kind": "external", "name": "Supervisor", "username": supervisor_username, "placement": { "role": "observer", "group_id": null } }])
    );
    assert_eq!(event_seen_by(&bravo_member, &bravo.id, &event_id).await["access_placements"], json!([]));
    assert_eq!(
        event_seen_by(&alpha.leader, &alpha.id, &event_id).await["access_placements"],
        json!([]),
        "the organisers find it in the composition"
    );
    let composition = alpha.leader.get(&on("/placements")).await.ok();
    let placed = team_in(&composition, &bravo)["accesses"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == supervisor.as_str())
        .cloned()
        .unwrap();
    assert_eq!(placed["placement"], json!({ "role": "observer", "group_id": null }));
    // Moved to a group that is not its team's: the team is shown that group too.
    alpha.leader.put(&access_place(&bravo_own), player_of(&first_id)).await.ok();
    let leader_view = event_seen_by(&bravo.leader, &bravo.id, &event_id).await;
    assert_eq!(group_names(&leader_view), ["Blue force", "Opposing force"]);
    assert_eq!(leader_view["access_placements"].as_array().unwrap().len(), 2);
    assert_eq!(event_teams(&leader_view), teams([format!("{}:accepted", bravo.name)]), "but none of that group's teams");
    assert!(mail_about(&bravo.leader.email, &format!("{}-leader", bravo.slug))
        .await
        .text
        .contains(&format!("to the group \"Blue force\" (channel {channel})")));
    // The same placement again changes nothing and tells nobody; back with its team.
    let mails = mail_count(&bravo.leader.email).await;
    alpha.leader.put(&access_place(&supervisor), json!({ "role": "observer" })).await.ok();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(mail_count(&bravo.leader.email).await, mails, "nothing changed: no e-mail");
    let back = alpha.leader.delete(&access_place(&supervisor)).await.ok();
    assert_eq!((back["placement"].clone(), back["synced"].as_bool()), (Value::Null, Some(true)));
    let mail = next_mail(&bravo.leader.email, mails).await;
    assert!(mail.subject.contains(&supervisor_username) && mail.text.contains("It follows your team again"), "{}", mail.text);
    alpha.leader.put(&access_place(&supervisor), json!({ "role": "observer" })).await.ok();
    // The host places one of its own accesses: the leader who did it gets no e-mail.
    alpha.leader.put(&access_place(&referee), json!({ "role": "observer" })).await.ok();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(!mail_subjects(&alpha.leader.email).await.iter().any(|s| s.contains("the assignment of")));

    // ---- A team that moves takes along the accesses that follow it, and leaves the ones placed
    // apart where the organisers put them: among the observers, or in a group.
    let places_of_bravo = |composition: &Value| -> (Value, Value, Value) {
        let team = team_in(composition, &bravo);
        let of = |access: &str| {
            let found = team["accesses"].as_array().unwrap().iter().find(|a| a["id"] == access).cloned();
            found.unwrap_or_else(|| panic!("access {access} of the team: {team}"))["placement"].clone()
        };
        (team["placement"].clone(), of(&supervisor), of(&bravo_own))
    };
    for place in [json!({ "role": "observer" }), player_of(&first_id), player_of(&red_id)] {
        let moved = alpha.leader.put(&team_place(&bravo), place.clone()).await.ok();
        let (team, of_supervisor, of_own) = places_of_bravo(&alpha.leader.get(&on("/placements")).await.ok());
        assert_eq!(team, moved["placement"], "the team is where it was put");
        assert_eq!(of_supervisor, json!({ "role": "observer", "group_id": null }), "after the team went to {place}");
        assert_eq!(of_own, player_of(&first_id), "after the team went to {place}");
    }

    // ---- A team that leaves, or is removed, loses its placement and those of its accesses:
    // invited again, it is in the first group and its accesses follow it.
    bravo.leader.post(&format!("/teams/{}/events/{event_id}/leave", bravo.id), json!({})).await.ok();
    assert_eq!(team_in(&alpha.leader.get(&on("/placements")).await.ok(), &bravo), Value::Null);
    alpha.leader.put(&team_place(&bravo), player_of(&red_id)).await.expect_error(404, "not_found");
    alpha.leader.put(&access_place(&supervisor), json!({ "role": "observer" })).await.expect_error(404, "not_found");
    alpha.leader.post(&on("/teams"), json!({ "team_id": bravo.id })).await.ok();
    let composition = alpha.leader.get(&on("/placements")).await.ok();
    let invited = team_in(&composition, &bravo);
    assert_eq!((invited["status"].as_str(), invited["placement"].clone()), (Some("invited"), player_of(&first_id)));
    assert_eq!(invited["accesses"], json!([]), "the accesses of a team that has not said yes are not shown");
    // An invited team can be placed, not one of its accesses.
    alpha.leader.put(&team_place(&bravo), player_of(&staff_id)).await.ok();
    alpha.leader.put(&access_place(&supervisor), json!({ "role": "observer" })).await.expect_error(404, "not_found");
    bravo.leader.post(&format!("/teams/{}/events/{event_id}/answer", bravo.id), json!({ "accept": true })).await.ok();
    let composition = alpha.leader.get(&on("/placements")).await.ok();
    let returned = team_in(&composition, &bravo);
    assert_eq!(returned["placement"], player_of(&staff_id));
    assert!(returned["accesses"].as_array().unwrap().iter().all(|a| a["placement"].is_null()), "{returned}");
    assert_eq!(event_seen_by(&bravo.leader, &bravo.id, &event_id).await["access_placements"], json!([]));
    alpha.leader.delete(&on(&format!("/teams/{}", charlie.id))).await.ok();
    alpha.leader.post(&on("/teams"), json!({ "team_id": charlie.id })).await.ok();
    assert_eq!(
        team_in(&alpha.leader.get(&on("/placements")).await.ok(), &charlie)["placement"],
        player_of(&first_id),
        "no longer an observer"
    );
    // Deleting a group puts what was in it back where it would be without it: its teams in
    // the first group, its accesses with their team, whose leaders are told.
    let mails = mail_count(&bravo.leader.email).await;
    alpha.leader.put(&access_place(&bravo_own), player_of(&staff_id)).await.ok();
    assert!(next_mail(&bravo.leader.email, mails).await.text.contains(&format!("(channel {staff})")));
    let mails = mail_count(&bravo.leader.email).await;
    assert_eq!(alpha.leader.delete(&on(&format!("/groups/{staff_id}"))).await.ok()["synced"], true);
    let returned = team_in(&alpha.leader.get(&on("/placements")).await.ok(), &bravo);
    assert_eq!(returned["placement"], player_of(&first_id));
    assert!(returned["accesses"].as_array().unwrap().iter().all(|a| a["placement"].is_null()), "{returned}");
    let mail = next_mail(&bravo.leader.email, mails).await;
    assert!(
        mail.subject.contains(&format!("{}-leader", bravo.slug)) && mail.text.contains("It follows your team again"),
        "{}",
        mail.text
    );

    // ---- The audit log.
    let of_host = audit_entries(&admin, &format!("team_id={}", alpha.id)).await;
    let about = |action: &str| -> Vec<Value> {
        of_host.iter().filter(|e| e["action"] == action && e["object"] == name.as_str()).cloned().collect()
    };
    assert_eq!(about("event_group_created").len(), 3 + 6 + 1, "{of_host:?}");
    assert!(about("event_group_created").iter().any(|e| e["details"] == json!({ "group": "Red force", "channel": red })));
    assert_eq!(about("event_group_renamed").len(), 2);
    assert!(about("event_group_renamed").iter().any(|e| e["details"] == json!({ "group": "Opposing force", "channel": red })));
    assert_eq!(about("event_group_deleted").len(), 6 + 1 + 1);
    let placed_teams = about("event_team_placed");
    // The host twice, Bravo once more further down, and Bravo three times around its accesses
    // placed apart.
    assert_eq!(placed_teams.len(), 3 + 3, "{placed_teams:?}");
    assert!(placed_teams
        .iter()
        .any(|e| e["details"]
            == json!({ "other_team": alpha.name, "placement": "player", "group": "Opposing force", "channel": red })));
    let invited_in = about("event_team_invited");
    assert!(
        invited_in.iter().any(|e| e["details"] == json!({ "other_team": charlie.name, "placement": "observer" })),
        "{invited_in:?}"
    );
    // A placed access is recorded on its own team, by its TAK username.
    let of_bravo = audit_entries(&admin, &format!("team_id={}&action=event_access_placed", bravo.id)).await;
    let details: Vec<Value> =
        of_bravo.iter().filter(|e| e["object"] == supervisor_username.as_str()).map(|e| e["details"].clone()).collect();
    assert_eq!(
        details,
        [
            json!({ "event": name, "placement": "observer" }),
            json!({ "event": name, "placement": "with_team" }),
            json!({ "event": name, "placement": "observer" }),
        ],
        "newest first; the placement repeated unchanged is not recorded, nor the one that went with the team"
    );
    assert!(of_bravo.iter().all(|e| e["actor_email"] == alpha.leader.email.as_str()), "{of_bravo:?}");
    assert!(of_bravo
        .iter()
        .any(|e| e["details"] == json!({ "event": name, "placement": "player", "group": "Blue force", "channel": channel })));

    // ---- Once the event is over nothing moves.
    alpha.leader.post(&on("/cancel"), json!({})).await.ok();
    alpha.leader.post(&on("/groups"), json!({ "name": "Late" })).await.expect_error(409, "event_closed");
    alpha.leader.patch(&on(&format!("/groups/{red_id}")), json!({ "name": "Late" })).await.expect_error(409, "event_closed");
    alpha.leader.delete(&on(&format!("/groups/{red_id}"))).await.expect_error(409, "event_closed");
    alpha.leader.put(&team_place(&bravo), player_of(&red_id)).await.expect_error(409, "event_closed");
    alpha.leader.put(&access_place(&supervisor), json!({ "role": "observer" })).await.expect_error(409, "event_closed");
    alpha.leader.delete(&access_place(&referee)).await.expect_error(409, "event_closed");
    let closed = alpha.leader.get(&on("/placements")).await.ok();
    assert_eq!(closed["permissions"], json!({ "manage": false, "add_group": false }), "still shown, no longer changed");
    let mail = mail_about(&bravo.leader.email, "is cancelled").await;
    assert!(mail.text.contains(&format!("(channel: {channel})")), "the channel of the team's group: {}", mail.text);

    // ---- An event the administrators organise: the same routes in the administration
    // area, for them alone.
    let gathering = unique("Gathering ");
    let organised = admin
        .post(
            "/admin/events",
            json!({ "name": gathering, "starts_at": iso(utc_in(3600)), "ends_at": iso(utc_in(7200)), "team_ids": [alpha.id] }),
        )
        .await
        .ok();
    let (gathering_id, gathering_channel) =
        (organised["id"].as_str().unwrap().to_string(), organised["group_name"].as_str().unwrap().to_string());
    let path = |action: &str| format!("/admin/events/{gathering_id}{action}");
    alpha.leader.post(&path("/groups"), json!({ "name": "North" })).await.expect_error(403, "forbidden");
    alpha
        .leader
        .post(&format!("/teams/{}/events/{gathering_id}/groups", alpha.id), json!({ "name": "North" }))
        .await
        .expect_error(403, "forbidden");
    alpha.leader.get(&format!("/teams/{}/events/{gathering_id}/placements", alpha.id)).await.expect_error(403, "forbidden");
    let (north_id, north) = add_group(&admin, &path("/groups"), "North", None).await;
    assert_eq!(north, format!("{gathering_channel}-north"));
    admin.patch(&path(&format!("/groups/{north_id}")), json!({ "name": "North sector" })).await.ok();
    // A team put in the event in a group: its leaders are told the channel of that group.
    let assigned = admin.post(&path("/teams"), json!({ "team_id": bravo.id, "placement": player_of(&north_id) })).await.ok();
    assert_eq!((assigned["placement"].clone(), assigned["synced"].as_bool()), (player_of(&north_id), Some(true)));
    let mail = mail_about(&bravo.leader.email, &gathering).await;
    assert!(
        mail.subject.contains("takes part in the event") && mail.text.contains(&format!("The channel is named {north}:")),
        "{}",
        mail.text
    );
    admin.put(&path(&format!("/placements/teams/{}", alpha.id)), json!({ "role": "observer" })).await.ok();
    admin
        .put(&path(&format!("/placements/teams/{}", delta.id)), json!({ "role": "observer" }))
        .await
        .expect_error(404, "not_found");
    admin
        .put(&path(&format!("/placements/accesses/{alpha_shared}")), json!({ "role": "observer" }))
        .await
        .expect_error(409, "shared_access_follows_team");
    // The administrators let the observers of their event write to its groups, not a team that
    // takes part in it; the audit log keeps each change, once.
    let writes = |allowed: bool| json!({ "allowed": allowed });
    alpha.leader.put(&path("/observer-writes"), writes(true)).await.expect_error(403, "forbidden");
    let by_team = format!("/teams/{}/events/{gathering_id}/observer-writes", alpha.id);
    alpha.leader.put(&by_team, writes(true)).await.expect_error(403, "forbidden");
    assert_eq!(event_seen_by(&alpha.leader, &alpha.id, &gathering_id).await["observers_may_write"], false, "off until chosen");
    for allowed in [true, true, false] {
        assert_eq!(admin.put(&path("/observer-writes"), writes(allowed)).await.ok()["observers_may_write"], allowed);
        assert_eq!(event_seen_by(&alpha.leader, &alpha.id, &gathering_id).await["observers_may_write"], allowed);
        assert_eq!(admin.get(&path("")).await.ok()["observers_may_write"], allowed);
    }
    for action in ["event_observer_writes_allowed", "event_observer_writes_stopped"] {
        let entries = audit_entries(&admin, &format!("action={action}")).await;
        assert_eq!(entries.iter().filter(|e| e["object"] == gathering.as_str()).count(), 1, "{action}: {entries:?}");
    }
    // An administrator places an access: the leaders of its team are told who did.
    admin.put(&path(&format!("/placements/accesses/{supervisor}")), json!({ "role": "observer" })).await.ok();
    let mail = mail_about(&bravo.leader.email, &format!("{gathering}: the assignment of")).await;
    assert!(mail.text.contains("the platform administration changed the assignment"), "{}", mail.text);
    let composition = admin.get(&path("/placements")).await.ok();
    assert_eq!(composition["permissions"], json!({ "manage": true, "add_group": true }));
    assert_eq!(team_in(&composition, &alpha)["placement"], json!({ "role": "observer", "group_id": null }));
    assert_eq!(group_names(&composition), [gathering.as_str(), "North sector"]);
    let from_bravo = event_seen_by(&bravo.leader, &bravo.id, &gathering_id).await;
    assert_eq!(
        (group_names(&from_bravo), event_teams(&from_bravo)),
        (vec!["North sector".to_string()], teams([format!("{}:accepted", bravo.name)]))
    );
    assert_eq!(from_bravo["access_placements"][0]["username"], supervisor_username.as_str());
    admin.delete(&path(&format!("/placements/accesses/{supervisor}"))).await.ok();
    admin.delete(&path(&format!("/groups/{north_id}"))).await.ok();
    assert_eq!(team_in(&admin.get(&path("/placements")).await.ok(), &bravo)["placement"]["role"], "player");
    admin.post(&path("/cancel"), json!({})).await.ok();
}

// ------------------------------------------------------------- events of the administrators

/// An administrator organises an event and puts teams in it: no host team, no invitation to
/// answer. The teams see each other at once, an administrator runs the event from the
/// administration area, and a team can still leave it.
#[tokio::test]
#[ignore = "needs the running stack"]
async fn an_administrator_organises_an_event_and_puts_teams_in_it() {
    let admin = Session::admin().await;
    let (alpha, _, a1) = team_with_device(&admin, "alpha").await;
    let (bravo, _, b1) = team_with_device(&admin, "bravo").await;
    let (charlie, _, c1) = team_with_device(&admin, "charlie").await;
    let alpha_member = add_member(&alpha).await;
    let pending = Session::new_account("pending").await;
    let pending_id = pending.post("/teams", json!({ "name": unique("Waiting "), "mode": "shared" })).await.ok()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let name = unique("Rassemblement ");
    let in_an_hour = iso(utc_in(3600));
    let body = |teams: Vec<&str>| json!({ "name": name, "ends_at": in_an_hour, "team_ids": teams });

    // Only an administrator organises, only active teams can be put in.
    alpha.leader.post("/admin/events", body(vec![&alpha.id])).await.expect_error(403, "forbidden");
    admin.post("/admin/events", body(vec![&alpha.id, &pending_id])).await.expect_error(404, "not_found");
    admin
        .post("/admin/events", json!({ "name": name, "ends_at": iso(utc_in(-60)), "team_ids": [alpha.id] }))
        .await
        .expect_error(400, "invalid_event_dates");

    // Created to start now, with two teams: they see each other when the call returns.
    let created = admin.post("/admin/events", body(vec![&alpha.id, &bravo.id, &alpha.id])).await.ok();
    assert_eq!(created["synced"], true);
    let event_id = created["id"].as_str().unwrap().to_string();
    let group = created["group_name"].as_str().unwrap().to_string();
    assert!(group.starts_with("evt-rassemblement-"), "{group}");
    assert!(a1.sees(&b1, SEES).await && b1.sees(&a1, SEES).await, "the teams put in take part at once");
    let crossed = crossings(&[("alpha", &a1), ("bravo", &b1)], &[("charlie", &c1)], SILENCE).await;
    assert!(crossed.is_empty(), "a team left out crossed into the event: {crossed:?}");
    let mut expected = vec![format!("{}-shared", alpha.slug), format!("{}-shared", bravo.slug)];
    expected.sort();
    assert_eq!(ldap_group_members(&group), expected);
    // The name is taken, for the teams too.
    admin.post("/admin/events", body(vec![])).await.expect_error(409, "event_name_taken");
    alpha.leader.post(&format!("/teams/{}/events", alpha.id), body(vec![])).await.expect_error(409, "event_name_taken");

    // The leaders of each team are told; their members are not.
    let mail = mail_about(&alpha.leader.email, "takes part in the event").await;
    assert!(mail.subject.contains(&name) && mail.text.contains(&group), "{}", mail.text);
    assert!(mail.text.contains(&format!("/teams/{}", alpha.id)), "{}", mail.text);
    assert!(!mail_subjects(&alpha_member.email).await.iter().any(|s| s.contains(&name)));

    // Seen from a team: who takes part, no host, and leaving is all a leader can do.
    let seen = event_seen_by(&alpha.leader, &alpha.id, &event_id).await;
    assert_eq!((seen["organizer"].as_str(), seen["relation"].as_str()), (Some("admin"), Some("accepted")));
    assert!(seen["host_team_name"].is_null());
    assert_eq!(event_teams(&seen), teams([format!("{}:accepted", alpha.name), format!("{}:accepted", bravo.name)]));
    assert_eq!(
        seen["permissions"],
        json!({ "manage": false, "end": false, "cancel": false, "answer": false, "leave": true, "composition": false, "files": false })
    );
    assert_eq!(event_seen_by(&alpha_member, &alpha.id, &event_id).await["permissions"]["leave"], false);
    let on = |team: &TeamFixture, action: &str| format!("/teams/{}/events/{event_id}{action}", team.id);
    alpha.leader.post(&on(&alpha, "/teams"), json!({ "team_id": charlie.id })).await.expect_error(403, "forbidden");
    alpha.leader.post(&on(&alpha, "/cancel"), json!({})).await.expect_error(403, "forbidden");
    alpha.leader.post(&on(&alpha, "/end"), json!({})).await.expect_error(403, "forbidden");

    // Seen from the administration area: the administrator runs it.
    let admin_row =
        |list: &Value| list["events"].as_array().unwrap().iter().find(|e| e["id"] == event_id.as_str()).cloned().unwrap();
    let row = admin_row(&admin.get("/admin/events").await.ok());
    assert_eq!(
        row["permissions"],
        json!({ "manage": true, "end": true, "cancel": true, "answer": false, "leave": false, "composition": true, "files": true })
    );
    assert_eq!(admin.get(&format!("/admin/events/{event_id}")).await.ok(), row, "its page shows what the list does");
    assert!(row["teams"].as_array().unwrap().iter().all(|t| t["team_id"].is_string()));
    let path = |action: &str| format!("/admin/events/{event_id}{action}");

    // A team added while the event runs joins at once; twice is refused.
    let added = admin.post(&path("/teams"), json!({ "team_id": charlie.id })).await.ok();
    assert_eq!((added["name"].as_str(), added["synced"].as_bool()), (Some(charlie.name.as_str()), Some(true)));
    assert!(c1.sees(&a1, SEES).await && a1.sees(&c1, SEES).await, "charlie joins without reconnecting");
    admin.post(&path("/teams"), json!({ "team_id": charlie.id })).await.expect_error(409, "team_already_in_event");
    admin.post(&path("/teams"), json!({ "team_id": pending_id })).await.expect_error(404, "not_found");
    alpha.leader.post(&path("/teams"), json!({ "team_id": charlie.id })).await.expect_error(403, "forbidden");

    // A team leaves: the administrators are told, and can put it back.
    bravo.leader.post(&on(&bravo, "/leave"), json!({})).await.ok();
    tokio::time::sleep(Duration::from_secs(1)).await;
    let crossed = crossings(&[("alpha", &a1), ("charlie", &c1)], &[("bravo", &b1)], SILENCE).await;
    assert!(crossed.is_empty(), "bravo left the event but: {crossed:?}");
    let left = mail_about(&admin.email, "left your event").await;
    assert!(left.subject.contains(&bravo.name) && left.text.contains("/admin"), "{}", left.text);
    admin.post(&path("/teams"), json!({ "team_id": bravo.id })).await.ok();
    assert!(b1.sees(&a1, SEES).await, "put back in by the administrator");

    // Taking a team out: it stops seeing the others at once, and its leaders are told.
    assert_eq!(admin.delete(&path(&format!("/teams/{}", charlie.id))).await.ok()["synced"], true);
    tokio::time::sleep(Duration::from_secs(1)).await;
    let crossed = crossings(&[("alpha", &a1), ("bravo", &b1)], &[("charlie", &c1)], SILENCE).await;
    assert!(crossed.is_empty(), "charlie was taken out but: {crossed:?}");
    let removed = mail_about(&charlie.leader.email, "no longer part of the event").await;
    assert!(removed.text.contains("platform administration"), "{}", removed.text);
    open_connections(&[("alpha", &a1), ("bravo", &b1), ("charlie", &c1)]);

    // New dates: every team is told who changed them.
    admin.patch(&path(""), json!({ "ends_at": iso(utc_in(7200)) })).await.ok();
    let moved = mail_about(&alpha.leader.email, "New dates").await;
    assert!(moved.text.contains("platform administration"), "{}", moved.text);

    // An event hosted by a team stays the team's: the administrator only cancels it.
    let hosted = create_event(&alpha, Some(3600), 3600).await;
    let hosted_path = |action: &str| format!("/admin/events/{}{action}", hosted.id);
    admin.post(&hosted_path("/teams"), json!({ "team_id": charlie.id })).await.expect_error(403, "forbidden");
    admin.patch(&hosted_path(""), json!({ "ends_at": iso(utc_in(9000)) })).await.expect_error(403, "forbidden");
    admin.post(&hosted_path("/cancel"), json!({})).await.ok();

    // Ending it now: the group is gone when the call returns; then nothing moves.
    assert_eq!(admin.post(&path("/end"), json!({})).await.ok()["synced"], true);
    assert!(ldap_group_members(&group).is_empty(), "no group left once the event is over");
    assert!(mail_about(&bravo.leader.email, "has ended").await.text.contains("platform administration"));
    assert_eq!(admin_row(&admin.get("/admin/events").await.ok())["phase"], "ended");
    admin.post(&path("/teams"), json!({ "team_id": charlie.id })).await.expect_error(409, "event_closed");
    admin.post(&path("/end"), json!({})).await.expect_error(409, "event_closed");

    // None of this was drift.
    let journal = journal_of_group(&admin, &group).await;
    assert!(!journal.is_empty() && journal.iter().all(|e| e["is_drift"] == false), "{journal:?}");
}

/// What `POST /admin/teams` created: a virtual team and its one access.
struct VirtualTeam {
    id: String,
    slug: String,
    name: String,
    access: String,
}

async fn virtual_team(admin: &Session, label: &str) -> VirtualTeam {
    let name = unique(label);
    let created = admin.post("/admin/teams", json!({ "name": name })).await.ok();
    assert_eq!(created["synced"], true, "the access must be live in the directory when the call returns");
    let team = &created["team"];
    assert_eq!(
        (team["is_virtual"].as_bool(), team["status"].as_str(), team["mode"].as_str()),
        (Some(true), Some("active"), Some("shared")),
        "{team}"
    );
    VirtualTeam {
        id: team["id"].as_str().unwrap().to_string(),
        slug: team["slug"].as_str().unwrap().to_string(),
        name,
        access: created["access_id"].as_str().unwrap().to_string(),
    }
}

#[tokio::test]
#[ignore = "needs the running stack"]
async fn an_administrator_alone_runs_an_event_between_virtual_teams() {
    let admin = Session::admin().await;
    // An ordinary team, to tell what a virtual one is not.
    let ordinary = approved_team(&admin, "shared", 5).await;

    // Only an administrator creates a virtual team; its name is a TAK group like any other.
    ordinary.leader.post("/admin/teams", json!({ "name": unique("Guests ") })).await.expect_error(403, "forbidden");
    admin.post("/admin/teams", json!({ "name": "x" })).await.expect_error(400, "invalid_input");
    let blue = virtual_team(&admin, "Guests Blue ").await;
    let red = virtual_team(&admin, "Guests Red ").await;
    admin.post("/admin/teams", json!({ "name": blue.name })).await.expect_error(409, "team_name_taken");
    admin.post("/admin/teams", json!({ "name": ordinary.name })).await.expect_error(409, "team_name_taken");

    // It holds one thing, a shared access, which the administrator holds in turn.
    let username = format!("{}-shared", blue.slug);
    let page = admin.get(&format!("/teams/{}", blue.id)).await.ok();
    assert!(page["my_role"].is_null() && page["members"].as_array().unwrap().is_empty(), "{page}");
    let accesses = page["accesses"].as_array().unwrap();
    assert_eq!(accesses.len(), 1, "{page}");
    assert_eq!(
        (accesses[0]["id"].as_str(), accesses[0]["kind"].as_str(), accesses[0]["username"].as_str(), accesses[0]["can_manage"].as_bool()),
        (Some(blue.access.as_str()), Some("shared"), Some(username.as_str()), Some(true))
    );
    let may = &page["permissions"];
    assert_eq!(
        (may["create_shared_access"].as_bool(), may["manage_team"].as_bool(), may["view_devices"].as_bool()),
        (Some(true), Some(true), Some(true)),
        "{may}"
    );
    for nothing in ["manage_members", "create_external_access", "create_own_access", "create_member_access"] {
        assert_eq!(may[nothing], false, "{nothing}");
    }
    let shown = admin.get(&format!("/accesses/{}", blue.access)).await.ok();
    assert_eq!(shown["username"], username.as_str());
    assert!(shown["password"].as_str().is_some_and(|p| !p.is_empty()) && shown["qr"]["atak"].is_string(), "{shown}");
    assert_eq!(ldap_group_members(&blue.slug), vec![username.clone()]);
    let listed = admin.get("/admin/teams").await.ok();
    let row = listed["teams"].as_array().unwrap().iter().find(|t| t["id"] == blue.id.as_str()).cloned().unwrap();
    assert_eq!((row["is_virtual"].as_bool(), row["members"].as_i64(), row["accesses"].as_i64()), (Some(true), Some(0), Some(1)));

    // And nothing else: no second access, no guest, no member, no other mode, no event of its own.
    let on = |path: &str| format!("/teams/{}{path}", blue.id);
    admin.post(&on("/accesses"), json!({ "kind": "shared" })).await.expect_error(409, "access_exists");
    admin.post(&on("/accesses"), json!({ "kind": "external", "label": "guest" })).await.expect_error(409, "access_kind_not_allowed");
    admin.post(&on("/accesses"), json!({ "kind": "individual" })).await.expect_error(409, "access_kind_not_allowed");
    admin.post(&on("/invitations"), json!({ "email": email("guest") })).await.expect_error(403, "forbidden");
    admin.patch(&on(""), json!({ "mode": "individual" })).await.expect_error(403, "forbidden");
    admin.post(&on("/events"), json!({ "name": unique("Own "), "ends_at": iso(utc_in(3600)) })).await.expect_error(403, "forbidden");
    admin.post(&on("/video"), json!({ "label": "drone" })).await.expect_error(403, "forbidden");
    admin.get(&on("/files")).await.expect_error(403, "forbidden");
    admin.patch(&format!("/admin/teams/{}", blue.id), json!({ "member_cap": 5 })).await.expect_error(400, "invalid_input");

    // Whoever is not an administrator does not know it exists, and no team invites it: it
    // has nobody to answer.
    ordinary.leader.get(&on("")).await.expect_error(404, "not_found");
    ordinary.leader.get(&format!("/accesses/{}", blue.access)).await.expect_error(404, "not_found");
    let hosted = create_event(&ordinary, Some(3600), 3600).await;
    let invitable = ordinary.leader.get(&format!("/teams/{}/invitable-teams", ordinary.id)).await.ok();
    let invitable = invitable["teams"].as_array().unwrap();
    assert!(invitable.iter().all(|t| t["id"] != blue.id.as_str() && t["id"] != red.id.as_str()), "a virtual team is not among the teams to invite");
    ordinary
        .leader
        .post(&format!("/teams/{}/events/{}/teams", ordinary.id, hosted.id), json!({ "team_id": blue.id }))
        .await
        .expect_error(404, "not_found");

    // People without an account connect with the zips the administrator hands out.
    let blue_identity = Package::open(&admin.package(&blue.access, "certificate").await).identity();
    let red_identity = Package::open(&admin.package(&red.access, "certificate").await).identity();
    let b1 = connect(&blue_identity, "blue").await;
    let r1 = connect(&red_identity, "red").await;
    let crossed = crossings(&[("blue", &b1)], &[("red", &r1)], SILENCE).await;
    assert!(crossed.is_empty(), "two virtual teams saw each other outside any event: {crossed:?}");

    // The administrator organises an event and puts them in it: they see each other at once.
    let name = unique("Solo ");
    let created = admin
        .post("/admin/events", json!({ "name": name, "ends_at": iso(utc_in(3600)), "team_ids": [blue.id, red.id] }))
        .await
        .ok();
    assert_eq!(created["synced"], true);
    let event_id = created["id"].as_str().unwrap().to_string();
    let group = created["group_name"].as_str().unwrap().to_string();
    assert!(b1.sees(&r1, SEES).await && r1.sees(&b1, SEES).await, "the virtual teams put in take part at once");
    let mut expected = vec![format!("{}-shared", blue.slug), format!("{}-shared", red.slug)];
    expected.sort();
    assert_eq!(ldap_group_members(&group), expected);
    // Its page shows the event; nobody can make it leave but the administrator who organises.
    let seen = admin.get(&on(&format!("/events/{event_id}"))).await.ok();
    assert_eq!((seen["relation"].as_str(), seen["permissions"]["leave"].as_bool()), (Some("accepted"), Some(false)), "{seen}");

    // An ordinary team joins the same event beside them.
    let ordinary_identity = access_identity(&ordinary.leader, &ordinary.id, json!({ "kind": "shared" })).await;
    let o1 = connect(&ordinary_identity, "ordinary").await;
    admin.post(&format!("/admin/events/{event_id}/teams"), json!({ "team_id": ordinary.id })).await.ok();
    assert!(o1.sees(&b1, SEES).await && b1.sees(&o1, SEES).await, "ordinary and virtual teams meet in the event");

    // Regenerating is the administrator's too: the old zip is dead, the new one connects.
    admin.post(&format!("/accesses/{}/regenerate", red.access), json!({})).await.ok();
    assert!(r1.closed_within(Duration::from_secs(10)).await.is_some(), "the regenerated access is cut");
    assert!(is_rejected(&red_identity).await);
    let red_again = Package::open(&admin.package(&red.access, "certificate").await).identity();
    let r2 = connect(&red_again, "red again").await;
    assert!(r2.sees(&b1, SEES).await, "back in the event with the new zip");

    // Deleting the team removes what it had in TAK Server, and takes it out of the event.
    assert_eq!(admin.delete(&on("")).await.ok()["synced"], true);
    assert!(b1.closed_within(Duration::from_secs(10)).await.is_some(), "the devices of a deleted virtual team are cut");
    assert!(!ldap_user_exists(&username) && ldap_group_members(&blue.slug).is_empty());
    let mut expected = vec![format!("{}-shared", ordinary.slug), format!("{}-shared", red.slug)];
    expected.sort();
    assert_eq!(ldap_group_members(&group), expected, "and it is out of the event");
    // Its name is not given again, to a virtual team or to another.
    admin.post("/admin/teams", json!({ "name": blue.name })).await.expect_error(409, "team_name_taken");

    admin.post(&format!("/admin/events/{event_id}/end"), json!({})).await.ok();
    admin.delete(&format!("/teams/{}", red.id)).await.ok();
    // None of this was drift.
    let journal = journal_of_group(&admin, &group).await;
    assert!(!journal.is_empty() && journal.iter().all(|e| e["is_drift"] == false), "{journal:?}");
}
