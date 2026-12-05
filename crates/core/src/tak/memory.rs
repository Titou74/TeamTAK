//! In-memory TAK Server for unit tests: it records what it is asked and keeps a list of
//! certificates and sessions that tests can prepare.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use async_trait::async_trait;
use time::{Duration, OffsetDateTime};

use super::{
    directed_groups, DeviceProfile, DirectedGroups, EnrolledCertificate, IssuedCertificate, ProfileFile, ProfileKind,
    Subscription, TakError, TakServer, VideoFeed,
};

#[derive(Default)]
struct State {
    certificates: Vec<IssuedCertificate>,
    subscriptions: Vec<Subscription>,
    calls: Vec<String>,
    next_id: i64,
    down: bool,
    /// Sessions that close right after the next listing.
    closing: Vec<String>,
    /// Sessions whose next cut answers an error: its status, and whether the session is
    /// closed anyway.
    faulty_cuts: BTreeMap<String, (u16, bool)>,
    /// Channels each account switched off on its device, as LDAP group names.
    switched_off: BTreeMap<String, Vec<String>>,
    /// The channels TAK Server keeps for each account that connected once, each on or off.
    kept: BTreeMap<String, BTreeMap<(String, super::Direction), bool>>,
    /// The next call whose name starts with this fails, once.
    failing: Option<String>,
    /// Video feeds and the groups each one was registered for.
    video_feeds: Vec<(VideoFeed, Vec<String>)>,
    /// Sessions listed with no connection behind them: no cut or revocation removes them.
    leftovers: BTreeSet<String>,
    /// Device profiles and their files.
    profiles: Vec<(DeviceProfile, Vec<ProfileFile>)>,
    next_profile_id: i64,
}

#[derive(Default)]
pub struct MemoryTakServer {
    state: Mutex<State>,
}

impl MemoryTakServer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_unavailable(&self, down: bool) {
        self.state.lock().unwrap().down = down;
    }

    /// Adds an active certificate, as if a device had enrolled by itself.
    pub fn add_certificate(&self, username: &str, fingerprint: &str) -> i64 {
        let mut s = self.state.lock().unwrap();
        s.next_id += 1;
        let id = s.next_id;
        let now = OffsetDateTime::now_utc();
        s.certificates.push(IssuedCertificate {
            id,
            username: username.into(),
            fingerprint: fingerprint.into(),
            client_uid: None,
            issued_at: Some(now),
            expires_at: Some(now + Duration::days(365)),
        });
        id
    }

    /// Adds a session of an account that was in these LDAP groups when its groups were last
    /// read: as TAK Server does, a plain name gives the group in both directions, `X_READ`
    /// gives `X` OUT only and `X_WRITE` gives `X` IN only.
    pub fn add_subscription(&self, uid: &str, username: &str, ldap_groups: &[&str]) {
        self.state.lock().unwrap().subscriptions.push(Subscription {
            subscription_uid: uid.into(),
            username: username.into(),
            callsign: None,
            client_uid: None,
            groups: directed_groups(ldap_groups.iter().copied()),
            ..Default::default()
        });
    }

    /// Makes the open sessions of `username` hold what these LDAP groups give, as TAK Server
    /// does within a second of a refresh of the account's groups.
    pub fn set_session_groups(&self, username: &str, ldap_groups: &[&str]) {
        let groups = directed_groups(ldap_groups.iter().copied());
        for session in self.state.lock().unwrap().subscriptions.iter_mut().filter(|s| s.username == username) {
            session.groups = groups.clone();
        }
    }

    /// The channels TAK Server keeps for an account that connected once (LDAP group names),
    /// all on or all off: what [`TakServer::switch_on_channels`] starts from.
    pub fn keep_channels(&self, username: &str, ldap_groups: &[&str], on: bool) {
        let mut s = self.state.lock().unwrap();
        let kept = s.kept.entry(username.into()).or_default();
        kept.extend(directed_groups(ldap_groups.iter().copied()).into_iter().map(|channel| (channel, on)));
    }

    /// The channels kept for an account, with their state.
    pub fn kept_channels(&self, username: &str) -> BTreeMap<(String, super::Direction), bool> {
        self.state.lock().unwrap().kept.get(username).cloned().unwrap_or_default()
    }

    /// The account switches these channels off on its device (the others on), as ATAK's
    /// Channels tool does: TAK Server keeps the choice with the account, and its open
    /// sessions no longer list those groups.
    pub fn switch_off(&self, username: &str, channels: &[&str]) {
        let mut s = self.state.lock().unwrap();
        let off = directed_groups(channels.iter().copied());
        for session in s.subscriptions.iter_mut().filter(|x| x.username == username) {
            session.groups.retain(|g| !off.contains(g));
        }
        s.switched_off.insert(username.into(), channels.iter().map(|c| c.to_string()).collect());
    }

    /// Adds an entry TAK Server 5.8 keeps listing after the connection is gone, as it does when
    /// a client disconnects right after its first message: no group, sometimes the account's
    /// username, and every cut answers 400 and leaves it listed.
    pub fn add_leftover(&self, uid: &str, username: &str) {
        self.add_subscription(uid, username, &[]);
        self.state.lock().unwrap().leftovers.insert(uid.into());
    }

    /// The next listing still shows this session, which closes right after it, as when a
    /// device disconnects while a pass runs.
    pub fn close_after_next_listing(&self, uid: &str) {
        self.state.lock().unwrap().closing.push(uid.into());
    }

    /// The next cut of this session answers `status`. With `closes`, the session is closed
    /// anyway, as TAK Server 5.8 sometimes does with a 400.
    pub fn fail_next_cut(&self, uid: &str, status: u16, closes: bool) {
        self.state.lock().unwrap().faulty_cuts.insert(uid.into(), (status, closes));
    }

    /// Makes the next call whose name starts with `call` (`add_video_feed`) fail, once.
    pub fn fail_call(&self, call: &str) {
        self.state.lock().unwrap().failing = Some(call.into());
    }

    /// The video feeds registered, with their groups.
    pub fn video_feeds_by_group(&self) -> Vec<(VideoFeed, Vec<String>)> {
        self.state.lock().unwrap().video_feeds.clone()
    }

    /// Adds a feed, as if someone had registered it in TAK Server's own pages.
    pub fn add_foreign_video_feed(&self, feed: VideoFeed, group: &str) {
        self.state.lock().unwrap().video_feeds.push((feed, vec![group.into()]));
    }

    /// The device profiles, each with its files.
    pub fn profiles(&self) -> Vec<(DeviceProfile, Vec<ProfileFile>)> {
        self.state.lock().unwrap().profiles.clone()
    }

    /// Adds a profile, as if someone had made it in TAK Server's own pages.
    pub fn add_foreign_profile(&self, name: &str, groups: &[&str]) -> i64 {
        let mut s = self.state.lock().unwrap();
        s.next_profile_id += 1;
        let id = s.next_profile_id;
        let profile = DeviceProfile {
            id,
            name: name.into(),
            kind: Some(ProfileKind::Enrollment),
            active: true,
            groups: groups.iter().map(|g| g.to_string()).collect(),
        };
        s.profiles.push((profile, Vec::new()));
        id
    }

    /// Changes a profile behind the platform's back, as an administrator could in TAK Server.
    pub fn edit_profile(&self, name: &str, edit: impl FnOnce(&mut DeviceProfile, &mut Vec<ProfileFile>)) {
        let mut s = self.state.lock().unwrap();
        if let Some((profile, files)) = s.profiles.iter_mut().find(|(p, _)| p.name == name) {
            edit(profile, files);
        }
    }

    pub fn certificates(&self) -> Vec<IssuedCertificate> {
        self.state.lock().unwrap().certificates.clone()
    }

    pub fn subscription_uids(&self) -> Vec<String> {
        self.state.lock().unwrap().subscriptions.iter().map(|s| s.subscription_uid.clone()).collect()
    }

    /// Every call received, in order (for example `refresh_groups alice`).
    pub fn calls(&self) -> Vec<String> {
        self.state.lock().unwrap().calls.clone()
    }

    pub fn clear_calls(&self) {
        self.state.lock().unwrap().calls.clear();
    }

    fn enter(&self, call: String) -> Result<std::sync::MutexGuard<'_, State>, TakError> {
        let mut s = self.state.lock().unwrap();
        if s.down {
            return Err(TakError::Unavailable("memory TAK Server set unavailable".into()));
        }
        if s.failing.as_ref().is_some_and(|failing| call.starts_with(failing.as_str())) {
            s.failing = None;
            return Err(TakError::Status { call, status: 500 });
        }
        s.calls.push(call);
        Ok(s)
    }
}

#[async_trait]
impl TakServer for MemoryTakServer {
    async fn version(&self) -> Result<String, TakError> {
        drop(self.enter("version".into())?);
        Ok("memory".into())
    }

    async fn refresh_groups(&self, username: &str) -> Result<(), TakError> {
        self.enter(format!("refresh_groups {username}")).map(|_| ())
    }

    async fn switched_off_groups(&self, username: &str) -> Result<DirectedGroups, TakError> {
        let s = self.enter(format!("switched_off_groups {username}"))?;
        let mut off = directed_groups(s.switched_off.get(username).into_iter().flatten().map(String::as_str));
        off.extend(s.kept.get(username).into_iter().flatten().filter(|(_, on)| !**on).map(|(channel, _)| channel.clone()));
        Ok(off)
    }

    async fn switch_on_channels(&self, username: &str, given: &DirectedGroups) -> Result<bool, TakError> {
        let names: Vec<String> = given.iter().map(|(name, direction)| format!("{name}:{direction:?}")).collect();
        let mut s = self.enter(format!("switch_on_channels {username} {}", names.join(",")))?;
        // No channel kept: the account never connected, its first connection switches all on.
        let Some(kept) = s.kept.get_mut(username).filter(|kept| !kept.is_empty()) else { return Ok(false) };
        let mut changed = false;
        for channel in given {
            changed |= kept.insert(channel.clone(), true) != Some(true);
        }
        Ok(changed)
    }

    async fn subscriptions(&self) -> Result<Vec<Subscription>, TakError> {
        let mut s = self.enter("subscriptions".into())?;
        let listed = s.subscriptions.clone();
        let closing = std::mem::take(&mut s.closing);
        s.subscriptions.retain(|x| !closing.contains(&x.subscription_uid));
        Ok(listed)
    }

    async fn cut_subscription(&self, subscription_uid: &str) -> Result<(), TakError> {
        let mut s = self.enter(format!("cut_subscription {subscription_uid}"))?;
        let answered =
            |status| TakError::Status { call: format!("DELETE /Marti/api/subscriptions/delete/{subscription_uid}"), status };
        if s.leftovers.contains(subscription_uid) {
            return Err(answered(400));
        }
        let listed = s.subscriptions.iter().any(|x| x.subscription_uid == subscription_uid);
        let fault = s.faulty_cuts.remove(subscription_uid);
        if listed && fault.is_none_or(|(_, closes)| closes) {
            s.subscriptions.retain(|x| x.subscription_uid != subscription_uid);
        }
        match fault {
            Some((status, _)) => Err(answered(status)),
            // What TAK Server answers for a session it does not list.
            None if !listed => Err(answered(400)),
            None => Ok(()),
        }
    }

    async fn active_certificates(&self) -> Result<Vec<IssuedCertificate>, TakError> {
        Ok(self.enter("active_certificates".into())?.certificates.clone())
    }

    async fn revoke_certificate(&self, id: i64) -> Result<(), TakError> {
        let mut s = self.enter(format!("revoke_certificate {id}"))?;
        let username = s.certificates.iter().find(|c| c.id == id).map(|c| c.username.clone());
        s.certificates.retain(|c| c.id != id);
        // TAK Server closes the connections of a revoked certificate; with one certificate
        // per account in these tests, that means the account's sessions.
        if let Some(username) = username {
            if !s.certificates.iter().any(|c| c.username == username) {
                let State { subscriptions, leftovers, .. } = &mut *s;
                subscriptions.retain(|x| x.username != username || leftovers.contains(&x.subscription_uid));
            }
        }
        Ok(())
    }

    async fn enroll(&self, username: &str, _password: &str, client_uid: &str) -> Result<EnrolledCertificate, TakError> {
        let mut s = self.enter(format!("enroll {username}"))?;
        s.next_id += 1;
        let id = s.next_id;
        let now = OffsetDateTime::now_utc();
        let certificate_der = format!("fake certificate {id} for {username}").into_bytes();
        let fingerprint = super::fingerprint(&certificate_der);
        s.certificates.push(IssuedCertificate {
            id,
            username: username.into(),
            fingerprint: fingerprint.clone(),
            client_uid: Some(client_uid.into()),
            issued_at: Some(now),
            expires_at: Some(now + Duration::days(365)),
        });
        Ok(EnrolledCertificate {
            certificate_der,
            private_key_der: b"fake key".to_vec(),
            ca_ders: vec![b"fake ca".to_vec()],
            fingerprint,
            not_before: now,
            not_after: now + Duration::days(365),
        })
    }

    async fn video_feeds(&self) -> Result<Vec<VideoFeed>, TakError> {
        Ok(self.enter("video_feeds".into())?.video_feeds.iter().map(|(f, _)| f.clone()).collect())
    }

    async fn add_video_feed(&self, feed: &VideoFeed, groups: &[String]) -> Result<(), TakError> {
        let mut s = self.enter(format!("add_video_feed {} {}", feed.uid, groups.join(",")))?;
        // As TAK Server does: a feed it already lists for one of these groups is updated, and
        // keeps the groups it has.
        match s.video_feeds.iter_mut().find(|(f, g)| f.uid == feed.uid && g.iter().any(|g| groups.contains(g))) {
            Some((f, _)) => *f = feed.clone(),
            None => s.video_feeds.push((feed.clone(), groups.to_vec())),
        }
        Ok(())
    }

    async fn update_video_feed(&self, feed: &VideoFeed) -> Result<(), TakError> {
        let mut s = self.enter(format!("update_video_feed {}", feed.uid))?;
        match s.video_feeds.iter_mut().find(|(f, _)| f.uid == feed.uid) {
            Some((f, _)) => {
                *f = feed.clone();
                Ok(())
            }
            None => Err(TakError::Status { call: format!("PUT /Marti/api/video/{}", feed.uid), status: 500 }),
        }
    }

    async fn delete_video_feed(&self, uid: &str) -> Result<(), TakError> {
        self.enter(format!("delete_video_feed {uid}"))?.video_feeds.retain(|(f, _)| f.uid != uid);
        Ok(())
    }
    async fn device_profiles(&self) -> Result<Vec<DeviceProfile>, TakError> {
        Ok(self.enter("device_profiles".into())?.profiles.iter().map(|(p, _)| p.clone()).collect())
    }

    async fn profile_files(&self, profile: &str) -> Result<Vec<ProfileFile>, TakError> {
        let s = self.enter(format!("profile_files {profile}"))?;
        let found = s.profiles.iter().find(|(p, _)| p.name == profile).map(|(_, f)| f.clone());
        found.ok_or(TakError::Status { call: format!("GET /Marti/api/device/profile/{profile}/files"), status: 404 })
    }

    async fn create_device_profile(&self, name: &str, groups: &[String]) -> Result<(), TakError> {
        let mut s = self.enter(format!("create_device_profile {name} {}", groups.join(",")))?;
        // TAK Server answers 200 and changes nothing when the name exists.
        if s.profiles.iter().any(|(p, _)| p.name == name) {
            return Ok(());
        }
        s.next_profile_id += 1;
        let id = s.next_profile_id;
        let profile =
            DeviceProfile { id, name: name.into(), kind: Some(ProfileKind::Enrollment), active: true, groups: groups.iter().cloned().collect() };
        s.profiles.push((profile, Vec::new()));
        Ok(())
    }

    async fn set_device_profile(&self, id: i64, name: &str, kind: ProfileKind, groups: &[String]) -> Result<(), TakError> {
        let mut s = self.enter(format!("set_device_profile {name} {} {}", kind.as_tak_type(), groups.join(",")))?;
        match s.profiles.iter_mut().find(|(p, _)| p.id == id) {
            Some((p, _)) => {
                p.kind = Some(kind);
                p.active = true;
                p.groups = groups.iter().cloned().collect();
                Ok(())
            }
            None => Err(TakError::Status { call: format!("PUT /Marti/api/device/profile/{name}"), status: 500 }),
        }
    }

    async fn add_profile_file(&self, profile: &str, file_name: &str, data: &[u8]) -> Result<(), TakError> {
        let mut s = self.enter(format!("add_profile_file {profile} {file_name}"))?;
        s.next_profile_id += 1;
        let id = s.next_profile_id;
        match s.profiles.iter_mut().find(|(p, _)| p.name == profile) {
            Some((_, files)) => {
                files.push(ProfileFile { id, name: file_name.into(), data: data.to_vec() });
                Ok(())
            }
            None => Err(TakError::Status { call: format!("PUT /Marti/api/device/profile/{profile}/file"), status: 404 }),
        }
    }

    async fn delete_profile_file(&self, profile: &str, file_id: i64) -> Result<(), TakError> {
        let mut s = self.enter(format!("delete_profile_file {profile} {file_id}"))?;
        for (_, files) in s.profiles.iter_mut() {
            files.retain(|f| f.id != file_id);
        }
        Ok(())
    }

    async fn delete_device_profile(&self, id: i64) -> Result<(), TakError> {
        self.enter(format!("delete_device_profile {id}"))?.profiles.retain(|(p, _)| p.id != id);
        Ok(())
    }
}
