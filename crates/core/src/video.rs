//! Video streams on the video server (MediaMTX): their names and paths, their keys, who may
//! publish or watch, the addresses handed to devices, and the feeds registered in TAK Server.
//!
//! A team declares a stream for its own channel or for an event it takes part in. The
//! stream's path on the video server is `<channel>/<name>`, with the team's channel or the
//! event's own (the channel of its first group); it is set when the stream is declared and
//! never changes, so a drone keeps publishing to the same address whatever happens to its
//! team in the event. It has two keys of its own, derived from the application key: one to
//! publish, one to watch. Neither is a TAK password: RTSP, RTMP and SRT carry them
//! unencrypted, and a key that leaks opens that one stream, never a TAK account.
//!
//! A stream is valid while its team has the channel: the team is active and, for an event's
//! stream, the event runs and the team takes part. Only then does the video server accept its
//! keys, and only then does TAK Server list it among its video feeds.
//!
//! ATAK learns a stream from TAK Server's video feeds without its key: TAK Server hands ATAK
//! (`/Marti/vcm`) the host, the port and the path of a feed's address, and drops the user and
//! the password. The address TAK Server lists therefore carries the view key in its path,
//! [`relay_path`]: the video server relays that path from the stream's own (mediamtx.yml), and
//! lets in whoever names it, with or without credentials.
//!
//! Whom TAK Server lists it to is a matter of groups ([`event_feed_groups`]): the team's group
//! for a team's stream; for an event's stream, the channel of the group its team plays in
//! (every channel of the event for a team that observes), or every channel when the
//! organisers chose to show it to every group. These follow the team when it is moved to
//! another group. TAK Server gives a feed to every account that has one of its groups,
//! whatever the direction: observers get the feeds of the groups they watch.

use std::collections::BTreeSet;

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use uuid::Uuid;

use crate::events::ScheduledEvent;
use crate::login::hashes_equal;
use crate::names::{is_valid_event_channel, is_valid_slug, slugify};
use crate::tak::VideoFeed;

/// Longest stream name, the last segment of its path.
pub const MAX_STREAM_NAME_LEN: usize = 32;
/// Longest stream label, the name ATAK shows.
pub const MAX_STREAM_LABEL_LEN: usize = 40;
/// User names that go with the two keys. The path says which stream, the user which key.
pub const PUBLISH_USER: &str = "publish";
pub const VIEW_USER: &str = "view";
/// Prefix of the identifiers of the feeds TeamTAK registers in TAK Server. A feed without it
/// was registered by someone else, and is left alone.
pub const FEED_UID_PREFIX: &str = "teamtak-video-";

/// 32 letters and digits, none of which can be mistaken for another: each character of a key
/// carries 5 bits.
const KEY_ALPHABET: &[u8; 32] = b"abcdefghijkmnpqrstuvwxyz23456789";
/// 24 characters: 120 bits.
const KEY_LEN: usize = 24;

/// The two keys of a stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyRole {
    Publish,
    View,
}

/// A key of a stream: an HMAC of its identifier and generation under the application's key.
/// Nothing is stored; "regenerate" raises the generation, which changes both keys.
pub fn stream_key(mac_key: &[u8], stream_id: Uuid, generation: i32, role: KeyRole) -> String {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(mac_key).expect("HMAC accepts any key length");
    mac.update(b"video-stream\0");
    mac.update(stream_id.as_bytes());
    mac.update(&generation.to_be_bytes());
    mac.update(match role {
        KeyRole::Publish => b"\0publish",
        KeyRole::View => b"\0view",
    });
    // 256 is a multiple of 32: every character is drawn evenly.
    mac.finalize().into_bytes().iter().take(KEY_LEN).map(|b| KEY_ALPHABET[(b % 32) as usize] as char).collect()
}

/// Both keys of a stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamKeys {
    pub publish: String,
    pub view: String,
}

impl StreamKeys {
    pub fn derive(mac_key: &[u8], stream_id: Uuid, generation: i32) -> Self {
        Self {
            publish: stream_key(mac_key, stream_id, generation, KeyRole::Publish),
            view: stream_key(mac_key, stream_id, generation, KeyRole::View),
        }
    }
}

/// A stream label as typed, its spaces collapsed; `None` when it is empty, too long or holds
/// control characters.
pub fn clean_label(raw: &str) -> Option<String> {
    let label = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let length = label.chars().count();
    ((1..=MAX_STREAM_LABEL_LEN).contains(&length) && !label.chars().any(char::is_control)).then_some(label)
}

/// The name of a stream, from its label: the last segment of its path. `None` when the label
/// leaves no letter or digit.
pub fn stream_name(label: &str) -> Option<String> {
    let name = slugify(label, MAX_STREAM_NAME_LEN);
    is_valid_stream_name(&name).then_some(name)
}

/// 1 to 32 characters, `[a-z0-9-]`, not starting or ending with a dash.
pub fn is_valid_stream_name(name: &str) -> bool {
    (1..=MAX_STREAM_NAME_LEN).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !name.starts_with('-')
        && !name.ends_with('-')
}

/// Path of a stream on the video server.
pub fn stream_path(group: &str, name: &str) -> String {
    format!("{group}/{name}")
}

/// The group and the name of a path as the video server gives it (`alpha/drone-1`, with or
/// without a leading slash). `None` for anything that cannot be a stream's path.
pub fn split_path(path: &str) -> Option<(&str, &str)> {
    let (group, name) = path.strip_prefix('/').unwrap_or(path).split_once('/')?;
    let group_ok = is_valid_slug(group) || is_valid_event_channel(group);
    (group_ok && is_valid_stream_name(name)).then_some((group, name))
}

/// The path TAK Server hands to devices for a stream: its own path, then its view key
/// (`alpha/drone-1/<view key>`). The video server relays it from the stream's path.
pub fn relay_path(path: &str, view_key: &str) -> String {
    format!("{path}/{view_key}")
}

/// The stream's path and the key of a relay path ([`relay_path`]), with or without a leading
/// slash. `None` for any other path, a stream's own included.
pub fn split_relay_path(path: &str) -> Option<(&str, &str)> {
    let (stream, key) = path.strip_prefix('/').unwrap_or(path).rsplit_once('/')?;
    let key_like = key.len() == KEY_LEN && key.bytes().all(|b| KEY_ALPHABET.contains(&b));
    (key_like && split_path(stream).is_some()).then_some((stream, key))
}

/// The path to name in logs and in the journal: a relay path without its key.
pub fn shown_path(path: &str) -> &str {
    split_relay_path(path).map_or(path, |(stream, _)| stream)
}

/// What a client asks the video server, as MediaMTX names it in its authentication requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoAction {
    Publish,
    Read,
    /// Recordings, the control API, metrics: never granted to a stream's keys.
    Other,
}

impl VideoAction {
    pub fn parse(raw: &str) -> Self {
        match raw {
            "publish" => VideoAction::Publish,
            "read" => VideoAction::Read,
            _ => VideoAction::Other,
        }
    }
}

/// Whether `user` and `password` may do `action` on a valid stream that has these keys.
/// Publishing takes the publish key. Watching takes the view key, or the publish key, so that
/// whoever publishes can check the picture.
pub fn may(action: VideoAction, user: &str, password: &str, keys: &StreamKeys) -> bool {
    let publisher = user == PUBLISH_USER && hashes_equal(password, &keys.publish);
    match action {
        VideoAction::Publish => publisher,
        VideoAction::Read => publisher || (user == VIEW_USER && hashes_equal(password, &keys.view)),
        VideoAction::Other => false,
    }
}

/// Whether a device that names a relay path with this key may do `action` on a valid stream
/// that has these keys: watch, with the view key. Whatever user and password it sends.
pub fn may_relay(action: VideoAction, key: &str, keys: &StreamKeys) -> bool {
    action == VideoAction::Read && hashes_equal(key, &keys.view)
}

/// Where devices reach the video server: the platform's public host and the published ports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoEndpoints {
    pub host: String,
    pub rtsp_port: u16,
    pub rtmp_port: u16,
    /// UDP.
    pub srt_port: u16,
}

/// The address of a stream in each protocol, with a key in it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct StreamUrls {
    pub rtsp: String,
    pub rtmp: String,
    pub srt: String,
}

impl VideoEndpoints {
    /// The host as it goes in a URL: an IPv6 address between brackets.
    fn url_host(&self) -> String {
        if self.host.contains(':') && !self.host.starts_with('[') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        }
    }

    /// The addresses to publish to (a drone, a phone, OBS), with the publish key.
    pub fn publish_urls(&self, path: &str, key: &str) -> StreamUrls {
        self.urls(path, PUBLISH_USER, key, "publish")
    }

    /// The addresses to watch from (ATAK, iTAK, VLC), with the view key.
    pub fn view_urls(&self, path: &str, key: &str) -> StreamUrls {
        self.urls(path, VIEW_USER, key, "read")
    }

    /// The address TAK Server lists for a stream: RTSP, its relay path, no credentials
    /// ([`relay_path`]). ATAK asks for TCP itself (`rtspReliable` of the feed).
    pub fn feed_url(&self, path: &str, view_key: &str) -> String {
        format!("rtsp://{}:{}/{}", self.url_host(), self.rtsp_port, relay_path(path, view_key))
    }

    /// Keys and paths only hold `[a-z0-9-/]`: nothing to escape. SRT carries the credentials
    /// in its stream identifier, `<action>:<path>:<user>:<password>`, as MediaMTX reads it.
    fn urls(&self, path: &str, user: &str, key: &str, srt_action: &str) -> StreamUrls {
        let host = self.url_host();
        StreamUrls {
            rtsp: format!("rtsp://{user}:{key}@{host}:{}/{path}", self.rtsp_port),
            rtmp: format!("rtmp://{host}:{}/{path}?user={user}&pass={key}", self.rtmp_port),
            srt: format!("srt://{host}:{}?streamid={srt_action}:{path}:{user}:{key}", self.srt_port),
        }
    }
}

/// Identifier of the feed of a stream in TAK Server.
pub fn feed_uid(stream_id: Uuid) -> String {
    format!("{FEED_UID_PREFIX}{stream_id}")
}

/// The stream's path in a feed's address, for the journal: never the key
/// (`rtsp://host:8554/alpha/drone-1/<view key>` and `rtsp://view:…@host:8554/alpha/drone-1`
/// both give `alpha/drone-1`); `None` when it has none.
pub fn path_of_url(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let path = rest.split_once('/')?.1;
    let path = path.split(['?', '#']).next().unwrap_or_default();
    (!path.is_empty()).then(|| shown_path(path).to_string())
}

/// The TAK groups the stream a team declared for an event is listed to: the channels the
/// team has in the event (the one of its group, or every channel when it observes), or every
/// channel of the event when its organisers show the stream to every group. None for a team
/// that does not take part.
pub fn event_feed_groups(event: &ScheduledEvent, team_id: Uuid, every_group: bool) -> BTreeSet<String> {
    let of_team = event.team_channels(team_id);
    if every_group && !of_team.is_empty() {
        event.channels().into_iter().collect()
    } else {
        of_team.into_iter().collect()
    }
}

/// The groups of a feed as the journal names them: `evt-drill`, or `evt-drill, evt-drill-red`.
pub fn said_groups(groups: &BTreeSet<String>) -> String {
    groups.iter().map(String::as_str).collect::<Vec<_>>().join(", ")
}

/// A feed TAK Server must list, and the groups it must list it to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesiredFeed {
    pub feed: VideoFeed,
    pub groups: BTreeSet<String>,
    /// Path of the stream on the video server.
    pub path: String,
    /// The groups the platform last registered the feed for, when it remembers: TAK Server
    /// does not give the groups of a feed back.
    pub registered_for: Option<BTreeSet<String>>,
}

/// What a pass does to TAK Server's video feeds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FeedAction {
    Add(DesiredFeed),
    /// Same identifier, another name or address (the keys were regenerated).
    Update(DesiredFeed),
    /// Same identifier, other groups (its team was moved to another group of the event, or
    /// the organisers show it to every group): TAK Server never changes the groups of a
    /// feed, so it is removed and registered again.
    Relist(DesiredFeed),
    /// A feed of TeamTAK whose stream is gone or not valid any more.
    Remove(VideoFeed),
}

/// Compares the feeds TAK Server lists with those it must list. Only TeamTAK's own feeds
/// ([`FEED_UID_PREFIX`]) are ever removed. The groups of a listed feed cannot be read back:
/// they are those the platform remembers having registered it for
/// ([`DesiredFeed::registered_for`]), and a feed it remembers nothing of is registered again.
pub fn plan_feeds(desired: &[DesiredFeed], listed: &[VideoFeed]) -> Vec<FeedAction> {
    let mut actions = Vec::new();
    for want in desired {
        match listed.iter().find(|f| f.uid == want.feed.uid) {
            None => actions.push(FeedAction::Add(want.clone())),
            // Registered again with its name and address of now: no update is needed besides.
            Some(_) if want.registered_for.as_ref() != Some(&want.groups) => actions.push(FeedAction::Relist(want.clone())),
            Some(have) if have.alias != want.feed.alias || have.url != want.feed.url => {
                actions.push(FeedAction::Update(want.clone()))
            }
            Some(_) => {}
        }
    }
    for have in listed {
        if have.uid.starts_with(FEED_UID_PREFIX) && !desired.iter().any(|d| d.feed.uid == have.uid) {
            actions.push(FeedAction::Remove(have.clone()));
        }
    }
    actions
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &[u8] = b"0123456789abcdef0123456789abcdef";

    #[test]
    fn keys_are_long_distinct_and_change_with_the_generation() {
        let id = Uuid::new_v4();
        let keys = StreamKeys::derive(KEY, id, 1);
        assert_eq!(keys.publish.len(), 24);
        assert!(keys.publish.bytes().all(|b| KEY_ALPHABET.contains(&b)));
        assert_ne!(keys.publish, keys.view, "watching must not give the right to publish");
        assert_eq!(keys, StreamKeys::derive(KEY, id, 1), "derived again, not stored");
        let regenerated = StreamKeys::derive(KEY, id, 2);
        assert_ne!(regenerated.publish, keys.publish);
        assert_ne!(regenerated.view, keys.view);
        assert_ne!(StreamKeys::derive(KEY, Uuid::new_v4(), 1).publish, keys.publish, "another stream");
        assert_ne!(StreamKeys::derive(b"another application key", id, 1).publish, keys.publish);
    }

    #[test]
    fn who_may_publish_and_watch() {
        let keys = StreamKeys { publish: "p".repeat(24), view: "v".repeat(24) };
        let (p, v) = (keys.publish.clone(), keys.view.clone());
        assert!(may(VideoAction::Publish, "publish", &p, &keys));
        assert!(!may(VideoAction::Publish, "view", &v, &keys), "the view key cannot publish");
        assert!(!may(VideoAction::Publish, "view", &p, &keys), "the key goes with its user");
        assert!(may(VideoAction::Read, "view", &v, &keys));
        assert!(may(VideoAction::Read, "publish", &p, &keys), "the publisher may check the picture");
        assert!(!may(VideoAction::Read, "publish", &v, &keys));
        assert!(!may(VideoAction::Read, "", "", &keys), "no credentials: the server asks for them");
        assert!(!may(VideoAction::Read, "view", &v[..23], &keys));
        for other in ["playback", "api", "metrics", "pprof", ""] {
            assert!(!may(VideoAction::parse(other), "publish", &p, &keys), "{other}");
        }
    }

    #[test]
    fn a_relay_path_lets_in_whoever_names_the_view_key() {
        let keys = StreamKeys::derive(KEY, Uuid::new_v4(), 1);
        let relay = relay_path("alpha/drone-1", &keys.view);
        assert_eq!(split_relay_path(&relay), Some(("alpha/drone-1", keys.view.as_str())));
        assert_eq!(split_relay_path(&format!("/{relay}")), Some(("alpha/drone-1", keys.view.as_str())), "as RTSP names it");
        assert_eq!(shown_path(&relay), "alpha/drone-1");
        assert_eq!(shown_path("alpha/drone-1"), "alpha/drone-1");
        for not_relay in [
            "alpha/drone-1".to_string(),
            "alpha".to_string(),
            format!("alpha/{}", keys.view),
            format!("alpha/drone-1/{}", &keys.view[..23]),
            format!("alpha/drone-1/{}x", keys.view),
            format!("alpha/drone-1/{}", "l".repeat(24)),
            format!("alpha/Drone/{}", keys.view),
            format!("alpha/drone-1/x/{}", keys.view),
        ] {
            assert_eq!(split_relay_path(&not_relay), None, "{not_relay:?}");
        }

        assert!(may_relay(VideoAction::Read, &keys.view, &keys));
        assert!(!may_relay(VideoAction::Publish, &keys.view, &keys), "a relay path is for watching");
        assert!(!may_relay(VideoAction::Read, &keys.publish, &keys), "the video server relays with the view key");
        assert!(!may_relay(VideoAction::Read, &StreamKeys::derive(KEY, Uuid::new_v4(), 1).view, &keys), "another stream's");
        assert!(!may_relay(VideoAction::parse("playback"), &keys.view, &keys));
    }

    #[test]
    fn names_and_paths() {
        assert_eq!(stream_name("Drone 1").as_deref(), Some("drone-1"));
        assert_eq!(stream_name("Caméra d'Élise").as_deref(), Some("camera-d-elise"));
        assert_eq!(stream_name("7").as_deref(), Some("7"));
        assert_eq!(stream_name("!!!"), None);
        assert_eq!(stream_name(&"x".repeat(50)).map(|n| n.len()), Some(32));
        assert_eq!(clean_label("  Drone   1 ").as_deref(), Some("Drone 1"));
        assert_eq!(clean_label("   "), None);
        assert_eq!(clean_label(&"x".repeat(41)), None);
        assert_eq!(clean_label("a\u{7}b"), None);

        assert_eq!(stream_path("alpha", "drone-1"), "alpha/drone-1");
        assert_eq!(split_path("alpha/drone-1"), Some(("alpha", "drone-1")));
        assert_eq!(split_path("/evt-exercise/cam"), Some(("evt-exercise", "cam")));
        for bad in
            ["alpha", "alpha/", "/drone", "alpha/drone/1", "alpha/Drone", "a/drone", "anon/drone", "../x", "alpha/-x", "evt-/x"]
        {
            assert_eq!(split_path(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn addresses() {
        let at = VideoEndpoints { host: "tak.example.org".into(), rtsp_port: 8554, rtmp_port: 1935, srt_port: 8890 };
        let publish = at.publish_urls("alpha/drone-1", "pkey");
        assert_eq!(publish.rtsp, "rtsp://publish:pkey@tak.example.org:8554/alpha/drone-1");
        assert_eq!(publish.rtmp, "rtmp://tak.example.org:1935/alpha/drone-1?user=publish&pass=pkey");
        assert_eq!(publish.srt, "srt://tak.example.org:8890?streamid=publish:alpha/drone-1:publish:pkey");
        let view = at.view_urls("alpha/drone-1", "vkey");
        assert_eq!(view.rtsp, "rtsp://view:vkey@tak.example.org:8554/alpha/drone-1");
        assert_eq!(view.srt, "srt://tak.example.org:8890?streamid=read:alpha/drone-1:view:vkey");
        let v6 = VideoEndpoints { host: "::1".into(), ..at };
        assert_eq!(v6.view_urls("alpha/x", "k").rtsp, "rtsp://view:k@[::1]:8554/alpha/x");

        assert_eq!(path_of_url(&view.rtsp).as_deref(), Some("alpha/drone-1"));
        assert_eq!(path_of_url(&publish.rtmp).as_deref(), Some("alpha/drone-1"));

        // What TAK Server lists: no user, no password, the view key in the path.
        let key = "abcdefghijkmnpqrstuvwxyz";
        let feed = at.feed_url("alpha/drone-1", key);
        assert_eq!(feed, format!("rtsp://tak.example.org:8554/alpha/drone-1/{key}"));
        assert_eq!(v6.feed_url("alpha/x", key), format!("rtsp://[::1]:8554/alpha/x/{key}"));
        assert_eq!(path_of_url(&feed).as_deref(), Some("alpha/drone-1"), "the journal never shows the key");
        assert_eq!(path_of_url(&format!("{feed}?tcp")).as_deref(), Some("alpha/drone-1"));
        assert_eq!(path_of_url("rtsp://host:8554"), None);
        assert_eq!(path_of_url("not a url"), None);
    }

    fn feed(uid: &str, url: &str) -> VideoFeed {
        VideoFeed { uid: uid.into(), alias: "Drone 1 · Alpha".into(), url: url.into() }
    }

    fn groups(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|g| g.to_string()).collect()
    }

    fn desired(uid: &str, url: &str) -> DesiredFeed {
        DesiredFeed {
            feed: feed(uid, url),
            groups: groups(&["alpha"]),
            path: "alpha/drone-1".into(),
            registered_for: Some(groups(&["alpha"])),
        }
    }

    #[test]
    fn feeds_are_added_updated_and_removed() {
        let ours = format!("{FEED_UID_PREFIX}1");
        let gone = format!("{FEED_UID_PREFIX}2");
        let want = vec![desired(&ours, "rtsp://view:new@h:8554/alpha/drone-1")];
        assert_eq!(plan_feeds(&want, &[]), vec![FeedAction::Add(want[0].clone())]);
        assert_eq!(plan_feeds(&want, &[want[0].feed.clone()]), vec![], "nothing to do");
        let stale = feed(&ours, "rtsp://view:old@h:8554/alpha/drone-1");
        assert_eq!(plan_feeds(&want, &[stale]), vec![FeedAction::Update(want[0].clone())], "keys regenerated");
        let someone_elses = feed("camera-at-the-gate", "rtsp://cam/1");
        let leftover = feed(&gone, "rtsp://view:k@h:8554/alpha/old");
        assert_eq!(
            plan_feeds(&want, &[want[0].feed.clone(), someone_elses, leftover.clone()]),
            vec![FeedAction::Remove(leftover)],
            "only TeamTAK's own feeds are removed"
        );
    }

    #[test]
    fn a_feed_is_registered_again_when_its_groups_change() {
        let uid = format!("{FEED_UID_PREFIX}1");
        let url = "rtsp://view:k@h:8554/evt-drill/drone-1";
        let listed = [feed(&uid, url)];
        let mut want = desired(&uid, url);
        want.groups = groups(&["evt-drill-red"]);
        want.registered_for = Some(groups(&["evt-drill"]));
        assert_eq!(
            plan_feeds(std::slice::from_ref(&want), &listed),
            vec![FeedAction::Relist(want.clone())],
            "its team was moved"
        );
        want.registered_for = Some(groups(&["evt-drill-red"]));
        assert_eq!(plan_feeds(std::slice::from_ref(&want), &listed), vec![], "listed to the right group: nothing to do");
        want.groups = groups(&["evt-drill", "evt-drill-red"]);
        assert_eq!(
            plan_feeds(std::slice::from_ref(&want), &listed),
            vec![FeedAction::Relist(want.clone())],
            "shown to every group"
        );
        want.registered_for = None;
        assert_eq!(
            plan_feeds(std::slice::from_ref(&want), &listed),
            vec![FeedAction::Relist(want.clone())],
            "nothing remembered"
        );
        // New keys and new groups at once: registering it again carries both.
        want.feed.url = "rtsp://view:new@h:8554/evt-drill/drone-1".into();
        assert_eq!(plan_feeds(std::slice::from_ref(&want), &listed), vec![FeedAction::Relist(want.clone())]);
        // Not listed at all: added, whatever is remembered.
        want.registered_for = Some(groups(&["evt-drill"]));
        assert_eq!(plan_feeds(std::slice::from_ref(&want), &[]), vec![FeedAction::Add(want.clone())]);
        assert_eq!(said_groups(&want.groups), "evt-drill, evt-drill-red");
    }

    #[test]
    fn an_event_stream_is_listed_to_the_group_of_its_team() {
        use crate::events::{GroupChannel, Placement};
        use time::macros::datetime;
        let (blue, red, staff) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        let (alpha, bravo, charlie, delta) = (Uuid::from_u128(10), Uuid::from_u128(11), Uuid::from_u128(12), Uuid::from_u128(13));
        let mut event = ScheduledEvent {
            id: Uuid::from_u128(100),
            starts_at: datetime!(2026-12-05 08:00 UTC),
            ends_at: datetime!(2026-12-05 18:00 UTC),
            cancelled_at: None,
            groups: vec![
                GroupChannel { id: blue, channel: "evt-drill".into() },
                GroupChannel { id: red, channel: "evt-drill-red".into() },
                GroupChannel { id: staff, channel: "evt-drill-staff".into() },
            ],
            observer_channel: Some("evt-drill-observers".into()),
            teams: [alpha, bravo, charlie].into(),
            team_placements: [(bravo, Placement::Group(red)), (charlie, Placement::Observer)].into(),
            access_placements: Default::default(),
        };
        let every = groups(&["evt-drill", "evt-drill-red", "evt-drill-staff"]);
        assert_eq!(event_feed_groups(&event, alpha, false), groups(&["evt-drill"]), "a team nobody placed: the first group");
        assert_eq!(event_feed_groups(&event, bravo, false), groups(&["evt-drill-red"]));
        assert_eq!(event_feed_groups(&event, charlie, false), every, "a team that observes: every channel");
        assert_eq!(event_feed_groups(&event, bravo, true), every, "the organisers show it to every group");
        assert!(event_feed_groups(&event, delta, true).is_empty(), "a team that does not take part: listed to nobody");
        // Moved to another group: listed there, and no longer where it was.
        event.team_placements.insert(bravo, Placement::Group(staff));
        assert_eq!(event_feed_groups(&event, bravo, false), groups(&["evt-drill-staff"]));
        // A group added during the event is among "every group" at once.
        event.groups.push(GroupChannel { id: Uuid::from_u128(4), channel: "evt-drill-press".into() });
        assert!(event_feed_groups(&event, alpha, true).contains("evt-drill-press"));
    }
}
