//! Integration tests of the channels as the devices switch them, against the real stack: the
//! platform, PostgreSQL, OpenLDAP and TAK Server 5.8.
//!
//! Like `e2e.rs` they are black-box and ignored by a plain `cargo test`:
//!
//! ```bash
//! ./install.sh --local
//! scripts/test-integration.sh channel
//! ```
//!
//! The scripted devices switch their channels with the two calls the TAK clients make:
//! ATAK's (`PUT /Marti/api/groups/active`, every channel with its flag) and TAK Aware's
//! (`PUT /Marti/api/groups/activebits`, the bit positions of the channels left on). "Seeing"
//! a device means receiving its positions through TAK Server.

mod common;

use std::time::{Duration, Instant};

use common::*;
use serde_json::{json, Value};

/// Longest wait for a position that must arrive.
const SEES: Duration = Duration::from_secs(12);
/// Long enough for many positions to have been relayed if they were going to be.
const SILENCE: Duration = Duration::from_secs(6);
/// Period of the positions sent by the clients of these tests.
const BEAT: Duration = Duration::from_millis(250);

async fn connect(identity: &Identity, label: &str) -> TakClient {
    TakClient::connect_every(identity, label, BEAT).await.unwrap_or_else(|e| panic!("{label} does not connect: {e}"))
}

/// Whether `watcher` receives `device` during a window that starts now.
async fn still_sees(watcher: &TakClient, device: &TakClient) -> bool {
    let since = Instant::now();
    tokio::time::sleep(SILENCE).await;
    watcher.saw_since(device, since)
}

fn states(team: &str, team_on: bool, event: &str, event_on: bool) -> Vec<String> {
    let on = |on: bool| if on { "on" } else { "off" };
    let mut all = vec![
        format!("{team}:IN:{}", on(team_on)),
        format!("{team}:OUT:{}", on(team_on)),
        format!("{event}:IN:{}", on(event_on)),
        format!("{event}:OUT:{}", on(event_on)),
    ];
    all.sort();
    all
}

/// What a manual pass did about an account, among the events newer than `newest`.
async fn pass_about(admin: &Session, username: &str) -> Vec<Value> {
    let newest = admin.get("/admin/reconciliation").await.ok()["events"][0]["id"].as_i64().unwrap();
    let pass = admin.post("/admin/reconciliation/run", json!({})).await.ok();
    assert_eq!(pass["errors"], json!([]));
    pass["events"].as_array().unwrap().iter().filter(|e| e["id"].as_i64().unwrap() > newest && e["subject"] == username).cloned().collect()
}

/// A channel the platform gives while an account already has others (an event's, at its
/// start) is on for every device, connected or not at that moment; a channel a person
/// switches off stays off, with ATAK's call and with TAK Aware's, through a pass and a
/// reconnection; and a device with every channel off is left connected.
#[tokio::test]
#[ignore = "needs the running stack"]
async fn a_channel_is_on_when_given_and_stays_off_once_switched_off() {
    let admin = Session::admin().await;
    let alpha = approved_team(&admin, "shared", 5).await;
    let bravo = approved_team(&admin, "shared", 5).await;
    let a_identity = access_identity(&alpha.leader, &alpha.id, json!({ "kind": "shared" })).await;
    let phone_identity = access_identity(&alpha.leader, &alpha.id, json!({ "kind": "external", "label": "Phone" })).await;
    let away_identity = access_identity(&alpha.leader, &alpha.id, json!({ "kind": "external", "label": "Away" })).await;
    let b_identity = access_identity(&bravo.leader, &bravo.id, json!({ "kind": "shared" })).await;
    let phone_username = format!("{}-x-phone", alpha.slug);
    let a1 = connect(&a_identity, "alpha").await;
    let b1 = connect(&b_identity, "bravo").await;
    let mut phone = connect(&phone_identity, "phone").await;
    // A device that connected once and is away when the event starts.
    let away = connect(&away_identity, "away").await;
    assert!(a1.sees(&away, SEES).await && a1.sees(&phone, SEES).await);
    away.close();

    // The event starts: its channel is on for everyone, with nothing to do on the devices.
    let event = create_event(&alpha, None, 900).await;
    invite_to_event(&alpha, &event, &bravo).await;
    answer_event(&bravo, &event, true).await;
    assert!(b1.sees(&phone, SEES).await && phone.sees(&b1, SEES).await, "the event's channel is not on for the devices connected at its start");
    assert_eq!(device_channel_states(&phone_identity).await, states(&alpha.slug, true, &event.group, true));
    let away = connect(&away_identity, "away-back").await;
    assert_eq!(
        device_channel_states(&away_identity).await,
        states(&alpha.slug, true, &event.group, true),
        "the event's channel is not on for a device that was away at its start"
    );
    assert!(b1.sees(&away, SEES).await, "bravo does not receive the device that was away");
    // TAK Aware names its channels by their bit position: the one the platform switched on
    // for the device that was away carries the same as everyone's.
    let bit_of = |channels: &[Value]| channels.iter().find(|c| c["name"] == event.group.as_str()).map(|c| c["bitpos"].clone());
    let (as_away, as_phone) = (device_channels(&away_identity).await.unwrap(), device_channels(&phone_identity).await.unwrap());
    assert!(bit_of(&as_away).is_some_and(|bit| bit.as_i64() > Some(0)) && bit_of(&as_away) == bit_of(&as_phone), "{as_away:?}");

    // TAK Aware's call: the event's channel off. TAK Server switched it back on at once
    // when it added later groups switched on (TeamTAK 1.6.0 and older).
    assert_eq!(device_switch_channel_by_bits(&phone_identity, &event.group, false).await, 200);
    assert_eq!(
        device_channel_states(&phone_identity).await,
        states(&alpha.slug, true, &event.group, false),
        "a channel switched off as TAK Aware does came back on"
    );
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(!still_sees(&b1, &phone).await && !still_sees(&phone, &b1).await, "the event's channel is off, yet bravo and the phone see each other");
    assert!(a1.sees(&phone, SEES).await, "its team's channel is still on");
    // Neither a pass nor a reconnection undoes it, and the pass has nothing to say.
    let about_it = pass_about(&admin, &phone_username).await;
    assert!(about_it.is_empty(), "a channel switched off on the device is not the platform's to put right: {about_it:?}");
    phone.close();
    tokio::time::sleep(Duration::from_secs(2)).await;
    phone = connect(&phone_identity, "phone-again").await;
    assert!(a1.sees(&phone, SEES).await);
    assert_eq!(device_channel_states(&phone_identity).await, states(&alpha.slug, true, &event.group, false));
    assert!(!still_sees(&b1, &phone).await, "the channel came back on with the reconnection");

    // ATAK's call: the team's channel off too. Nothing is left on: nobody receives the phone,
    // it stays connected, and a pass leaves it alone instead of cutting it.
    assert_eq!(device_switch_channel(&phone_identity, &phone.uid, &alpha.slug, false).await, 200);
    assert_eq!(device_channel_states(&phone_identity).await, states(&alpha.slug, false, &event.group, false));
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(!still_sees(&a1, &phone).await && !still_sees(&b1, &phone).await, "every channel is off, yet the phone is received");
    for _ in 0..2 {
        let about_it = pass_about(&admin, &phone_username).await;
        assert!(about_it.is_empty(), "every channel off is the person's choice too: {about_it:?}");
    }
    assert!(!phone.is_closed(), "a device with every channel off was disconnected");

    // Back on, one with each call, on the same connection.
    assert_eq!(device_switch_channel_by_bits(&phone_identity, &event.group, true).await, 200);
    assert!(b1.sees(&phone, SEES).await && phone.sees(&b1, SEES).await, "the event's channel is back on");
    assert_eq!(device_channel_states(&phone_identity).await, states(&alpha.slug, false, &event.group, true));
    assert_eq!(device_switch_channel(&phone_identity, &phone.uid, &alpha.slug, true).await, 200);
    assert_eq!(device_channel_states(&phone_identity).await, states(&alpha.slug, true, &event.group, true));
    assert!(!phone.is_closed() && !a1.is_closed() && !b1.is_closed() && !away.is_closed());

    // What the person chose for a channel holds when another one is given: the team's
    // channel off, then a second event starts.
    assert_eq!(device_switch_channel_by_bits(&phone_identity, &alpha.slug, false).await, 200);
    let second = create_event(&alpha, None, 900).await;
    let mut expected = states(&alpha.slug, false, &event.group, true);
    expected.extend([format!("{}:IN:on", second.group), format!("{}:OUT:on", second.group)]);
    expected.sort();
    assert_eq!(device_channel_states(&phone_identity).await, expected, "the new channel on, the others as the person set them");
    assert!(!phone.is_closed());

    for event in [&event, &second] {
        alpha.leader.post(&format!("/teams/{}/events/{}/end", alpha.id, event.id), json!({})).await.ok();
    }
}
