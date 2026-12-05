//! TAK Server 5.8 over HTTPS, with the calls validated in phase 0:
//!
//! - port 8443, client certificate declared administrator: groups, sessions, certificates,
//!   video feeds, device profiles, Enterprise Sync files and missions;
//! - port 8446, HTTP Basic with the directory account: certificate enrollment.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use serde_json::Value;
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

use super::enroll;
use super::{
    normalize_fingerprint, DeviceProfile, DirectedGroups, Direction, EnrolledCertificate, FileUpload, IssuedCertificate,
    ProfileFile, ProfileKind, Subscription, TakError, TakFiles, TakServer, VideoFeed,
};
use crate::files::{join_listings, EnterpriseFile, MetadataRow, Mission, MissionFile, SearchRow};

#[derive(Clone)]
pub struct HttpTakConfig {
    /// For example `https://takserver:8443`.
    pub api_url: String,
    /// For example `https://takserver:8446`.
    pub enroll_url: String,
    /// CA certificates that sign TAK Server's own certificate (root and intermediate), PEM.
    pub ca_pem: Vec<u8>,
    /// The platform's client certificate, declared administrator in TAK Server, PEM.
    pub client_cert_pem: Vec<u8>,
    /// Its private key, unencrypted PEM.
    pub client_key_pem: Vec<u8>,
    /// Value of the `version` parameter of enrollment requests, shown by TAK Server next to
    /// the certificate.
    pub client_version: String,
}

pub struct HttpTakServer {
    config: HttpTakConfig,
    api: reqwest::Client,
    enroll: reqwest::Client,
    /// Same as `api`, with room for large files on slow links.
    transfers: reqwest::Client,
}

fn crypto(e: impl std::fmt::Display) -> TakError {
    TakError::Crypto(e.to_string())
}

fn unavailable(e: reqwest::Error) -> TakError {
    TakError::Unavailable(format!("{e}{}", e.source_chain()))
}

trait SourceChain {
    fn source_chain(&self) -> String;
}

impl SourceChain for reqwest::Error {
    fn source_chain(&self) -> String {
        let mut out = String::new();
        let mut source = std::error::Error::source(self);
        while let Some(e) = source {
            out.push_str(&format!(": {e}"));
            source = e.source();
        }
        out
    }
}

/// Longest time a connection to TAK Server waits in the pool for its next request.
///
/// TAK Server closes a connection after 60 seconds without a request (it answers
/// `Keep-Alive: timeout=60`), and the periodic reconciliation also comes every 60 seconds by
/// default. With reqwest's own 90 seconds, a pass could send its first call on a connection
/// at the very moment TAK Server closed it, and fail with "connection closed before message
/// completed". Dropped well before, a connection is never reused near that moment.
const POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(30);

/// Characters that may appear in a path segment sent to TAK Server. Platform usernames and
/// subscription identifiers (`tls:12`) only use these; anything else is percent-encoded.
fn encode_segment(segment: &str) -> String {
    let mut out = String::new();
    for b in segment.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~:".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

impl HttpTakServer {
    pub fn new(config: HttpTakConfig) -> Result<Self, TakError> {
        let provider = Arc::new(rustls::crypto::ring::default_provider());

        let mut roots = rustls::RootCertStore::empty();
        let mut private = 0;
        for cert in CertificateDer::pem_slice_iter(&config.ca_pem) {
            roots.add(cert.map_err(crypto)?).map_err(crypto)?;
            private += 1;
        }
        if private == 0 {
            return Err(TakError::Crypto("no CA certificate found in the TAK Server CA file".into()));
        }

        // 8443: private CA only, with the platform's administrator certificate.
        let chain: Vec<CertificateDer<'static>> =
            CertificateDer::pem_slice_iter(&config.client_cert_pem).collect::<Result<_, _>>().map_err(crypto)?;
        let key = PrivateKeyDer::from_pem_slice(&config.client_key_pem).map_err(crypto)?;
        let api_tls = rustls::ClientConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()
            .map_err(crypto)?
            .with_root_certificates(roots.clone())
            .with_client_auth_cert(chain, key)
            .map_err(crypto)?;

        // 8446: the private CA, or a public one when the connector presents a Let's Encrypt
        // certificate (QR enrollment). No client certificate.
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let enroll_tls = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(crypto)?
            .with_root_certificates(roots)
            .with_no_client_auth();

        let build = |tls: rustls::ClientConfig, timeout: u64| {
            reqwest::Client::builder()
                .tls_backend_preconfigured(tls)
                .connect_timeout(Duration::from_secs(5))
                .timeout(Duration::from_secs(timeout))
                .pool_idle_timeout(POOL_IDLE_TIMEOUT)
                .build()
                .map_err(crypto)
        };
        Ok(Self {
            api: build(api_tls.clone(), 30)?,
            transfers: build(api_tls, 30 * 60)?,
            enroll: build(enroll_tls, 30)?,
            config,
        })
    }

    async fn api_call(&self, method: reqwest::Method, path: &str) -> Result<reqwest::Response, TakError> {
        let url = format!("{}{}", self.config.api_url, path);
        let response =
            self.api.request(method.clone(), &url).header("Accept", "application/json").send().await.map_err(unavailable)?;
        if !response.status().is_success() {
            return Err(TakError::Status { call: format!("{method} {path}"), status: response.status().as_u16() });
        }
        Ok(response)
    }

    /// A call with a JSON body.
    async fn api_send(&self, method: reqwest::Method, path: &str, body: &Value) -> Result<(), TakError> {
        let url = format!("{}{}", self.config.api_url, path);
        let response = self.api.request(method.clone(), &url).json(body).send().await.map_err(unavailable)?;
        if !response.status().is_success() {
            return Err(TakError::Status { call: format!("{method} {path}"), status: response.status().as_u16() });
        }
        Ok(())
    }

    /// A call with a raw body.
    async fn api_send_bytes(&self, method: reqwest::Method, path: &str, body: Vec<u8>) -> Result<(), TakError> {
        let url = format!("{}{}", self.config.api_url, path);
        let response = self
            .api
            .request(method.clone(), &url)
            .header("Content-Type", "application/octet-stream")
            .body(body)
            .send()
            .await
            .map_err(unavailable)?;
        if !response.status().is_success() {
            return Err(TakError::Status { call: format!("{method} {path}"), status: response.status().as_u16() });
        }
        Ok(())
    }

    async fn api_data(&self, path: &str) -> Result<Vec<Value>, TakError> {
        let body: Value = self.api_call(reqwest::Method::GET, path).await?.json().await.map_err(unavailable)?;
        match body.get("data") {
            Some(Value::Array(items)) => Ok(items.clone()),
            Some(Value::Null) | None => Ok(Vec::new()),
            Some(other) => Err(TakError::Protocol(format!("{path}: data is not a list: {other}"))),
        }
    }
}

fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(|x| x.as_str()).filter(|s| !s.is_empty()).map(str::to_string)
}

fn date(v: &Value, key: &str) -> Option<OffsetDateTime> {
    match v.get(key)? {
        Value::String(s) => OffsetDateTime::parse(s, &Rfc3339).ok(),
        Value::Number(n) => n.as_i64().and_then(|ms| OffsetDateTime::from_unix_timestamp_nanos(ms as i128 * 1_000_000).ok()),
        _ => None,
    }
}

/// Reads one element of `certadmin/cert`, whatever its state.
pub fn parse_certificate(v: &Value) -> Option<IssuedCertificate> {
    Some(IssuedCertificate {
        id: v.get("id")?.as_i64()?,
        username: text(v, "userDn")?,
        fingerprint: normalize_fingerprint(&text(v, "hash")?),
        client_uid: text(v, "clientUid"),
        issued_at: date(v, "issuanceDate"),
        expires_at: date(v, "expirationDate"),
    })
}

/// True when TAK Server still accepts the certificate: neither revoked nor expired.
pub fn is_usable(v: &Value, now: OffsetDateTime) -> bool {
    let revoked = v.get("revocationDate").is_some_and(|d| !d.is_null());
    let expired = date(v, "expirationDate").is_some_and(|expiry| expiry <= now);
    !revoked && !expired
}

/// Reads the answer of `GET /Marti/api/video` (video connection manager, version 2): one
/// feed per collection, the first one, which is how the platform registers them.
pub fn parse_video_collections(body: &Value) -> Result<Vec<VideoFeed>, TakError> {
    let items = match body.get("videoConnections") {
        Some(Value::Array(items)) => items,
        Some(Value::Null) | None => return Ok(Vec::new()),
        Some(other) => return Err(TakError::Protocol(format!("/Marti/api/video: videoConnections is not a list: {other}"))),
    };
    Ok(items
        .iter()
        .filter_map(|collection| {
            let feed = collection.get("feeds").and_then(|f| f.as_array()).and_then(|f| f.first());
            Some(VideoFeed {
                uid: text(collection, "uuid")?,
                alias: text(collection, "alias").unwrap_or_default(),
                url: feed.and_then(|f| text(f, "url")).unwrap_or_default(),
            })
        })
        .collect())
}

/// A video collection holding one feed, as `POST` and `PUT /Marti/api/video` take it. The
/// feed asks ATAK for RTSP over TCP (`rtspReliable`): the video server only takes TCP.
pub fn video_collection(feed: &VideoFeed) -> Value {
    serde_json::json!({
        "uuid": feed.uid,
        "active": true,
        "alias": feed.alias,
        "feeds": [{
            "uuid": feed.uid,
            "active": true,
            "alias": feed.alias,
            "url": feed.url,
            "rtspReliable": "1",
        }],
    })
}

/// Reads one element of `GET /Marti/api/device/profile`.
pub fn parse_device_profile(v: &Value) -> Option<DeviceProfile> {
    let groups = v.get("groups").and_then(|g| g.as_array()).map(|items| items.iter().filter_map(|g| g.as_str()).map(str::to_string).collect());
    Some(DeviceProfile {
        id: v.get("id")?.as_i64()?,
        name: text(v, "name")?,
        kind: text(v, "type").as_deref().and_then(ProfileKind::from_tak_type),
        active: v.get("active").and_then(|a| a.as_bool()).unwrap_or(false),
        groups: groups.unwrap_or_default(),
    })
}

/// The body of `PUT /Marti/api/device/profile/{name}`. TAK Server sets the profile's groups
/// from `groups`, and when it is applied from `type`: a profile is applied at enrollment or
/// at connection, not both.
pub fn device_profile_body(id: i64, name: &str, kind: ProfileKind, groups: &[String]) -> Value {
    serde_json::json!({ "id": id, "name": name, "active": true, "type": kind.as_tak_type(), "tool": null, "groups": groups })
}

/// The files of the data package TAK Server makes of a profile
/// (`GET /Marti/api/device/profile/{name}/missionpackage`): file `i` of the profile, in the
/// order of `GET …/files`, is at `file<i>/<name>`.
pub fn read_profile_package(zip_bytes: &[u8]) -> Result<std::collections::BTreeMap<usize, (String, Vec<u8>)>, TakError> {
    use std::io::Read;
    let bad = |e: &dyn std::fmt::Display| TakError::Protocol(format!("profile package: {e}"));
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip_bytes)).map_err(|e| bad(&e))?;
    let mut files = std::collections::BTreeMap::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| bad(&e))?;
        let path = entry.name().map_err(|e| bad(&e))?.to_string();
        let Some((dir, name)) = path.split_once('/') else { continue };
        let Some(index) = dir.strip_prefix("file").and_then(|n| n.parse::<usize>().ok()) else { continue };
        if entry.is_dir() || name.is_empty() {
            continue;
        }
        let mut data = Vec::new();
        entry.read_to_end(&mut data).map_err(|e| bad(&e))?;
        files.insert(index, (name.to_string(), data));
    }
    Ok(files)
}

fn number(v: &Value, key: &str) -> Option<i64> {
    match v.get(key)? {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn strings(v: &Value, key: &str) -> Vec<String> {
    match v.get(key) {
        Some(Value::Array(items)) => items.iter().filter_map(|i| i.as_str()).map(str::to_string).collect(),
        Some(Value::String(s)) => s.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect(),
        _ => Vec::new(),
    }
}

/// The submission time of a result of `GET /Marti/sync/search`. TAK Server 5.8 writes its
/// fraction as a count of milliseconds without leading zeros: 79 ms past 16:42:31 come out as
/// `2026-12-05T16:42:31.79Z`, 5 ms as `.5Z`, none as `.0Z`, and 100 ms as `.100Z`. Read as
/// RFC 3339, `.79` would be 790 ms: the file would then miss its row of the metadata listing,
/// and with it its groups.
fn search_date(v: &Value, key: &str) -> Option<OffsetDateTime> {
    match v.get(key)? {
        Value::String(s) => OffsetDateTime::parse(&whole_milliseconds(s), &Rfc3339).ok(),
        _ => date(v, key),
    }
}

/// `2026-12-05T16:42:31.79Z` as `2026-12-05T16:42:31.079Z`: a fraction of one or two digits is
/// a count of milliseconds, to be filled with zeros on its left. Three digits and more are
/// already what they say.
fn whole_milliseconds(raw: &str) -> String {
    let Some((seconds, rest)) = raw.split_once('.') else { return raw.to_string() };
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 || digits >= 3 {
        return raw.to_string();
    }
    format!("{seconds}.{:0>3}{}", &rest[..digits], &rest[digits..])
}

/// Reads one result of `GET /Marti/sync/search`.
pub fn parse_search_row(v: &Value) -> Option<SearchRow> {
    Some(SearchRow {
        primary_key: number(v, "PrimaryKey")?,
        hash: text(v, "Hash")?,
        name: text(v, "Name").unwrap_or_default(),
        size: number(v, "Size").unwrap_or_default(),
        submitter: text(v, "SubmissionUser").unwrap_or_default(),
        creator_uid: text(v, "CreatorUid").unwrap_or_default(),
        submitted_at: search_date(v, "SubmissionDateTime"),
        keywords: strings(v, "Keywords"),
        mime_type: text(v, "MIMEType").unwrap_or_default(),
    })
}

/// Reads one element of `GET /Marti/api/files/metadata`, whose groups are names separated by
/// commas.
pub fn parse_metadata_row(v: &Value) -> Option<MetadataRow> {
    Some(MetadataRow {
        hash: text(v, "Hash")?,
        name: text(v, "Name").unwrap_or_default(),
        time: text(v, "Time").unwrap_or_default(),
        groups: strings(v, "Groups").into_iter().collect(),
    })
}

/// Reads one mission of `GET /Marti/api/missions`. A mission whose default role is the
/// standard one (subscriber: read and write) has no `defaultRole`.
pub fn parse_mission(v: &Value) -> Option<Mission> {
    let writable = match v.get("defaultRole") {
        None | Some(Value::Null) => true,
        Some(role) => strings(role, "permissions").iter().any(|p| p == "MISSION_WRITE"),
    };
    Some(Mission {
        name: text(v, "name")?,
        description: text(v, "description").unwrap_or_default(),
        groups: strings(v, "groups").into_iter().collect(),
        password_protected: v.get("passwordProtected").and_then(Value::as_bool).unwrap_or(false),
        invite_only: v.get("inviteOnly").and_then(Value::as_bool).unwrap_or(false),
        writable,
        creator_uid: text(v, "creatorUid").unwrap_or_default(),
        created_at: date(v, "createTime"),
    })
}

/// Reads one element of a mission's `contents`.
pub fn parse_mission_file(v: &Value) -> Option<MissionFile> {
    let data = v.get("data")?;
    Some(MissionFile {
        hash: text(data, "hash")?,
        name: text(data, "name").unwrap_or_default(),
        size: number(data, "size").unwrap_or_default(),
        submitter: text(data, "submitter").unwrap_or_default(),
        creator_uid: text(v, "creatorUid").or_else(|| text(data, "creatorUid")).unwrap_or_default(),
        added_at: date(v, "timestamp").or_else(|| date(data, "submissionTime")),
        mime_type: text(data, "mimeType").unwrap_or_default(),
    })
}

/// The hash in the answer of `POST /Marti/sync/missionupload`: the address of the content.
pub fn hash_of_upload_answer(answer: &str) -> Option<String> {
    let hash = answer.trim().split("hash=").nth(1)?.split(['&', '"', ' ']).next()?;
    (hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())).then(|| hash.to_ascii_lowercase())
}

/// Adds one group element (`{"name": "alpha", "direction": "IN", …}`) to a set of groups.
fn add_group_element(groups: &mut DirectedGroups, group: &Value) {
    let Some(name) = text(group, "name") else { return };
    match text(group, "direction").as_deref() {
        Some("IN") => groups.extend([(name, Direction::In)]),
        Some("OUT") => groups.extend([(name, Direction::Out)]),
        // No direction given: taken as both, as before directions were read.
        _ => groups.extend([(name.clone(), Direction::In), (name, Direction::Out)]),
    }
}

/// Reads the answer of `GET /Marti/api/groups/user?username=`: the groups of an account, each
/// with the `active` flag its device set (ATAK's Channels tool). Returns those switched off.
pub fn parse_switched_off(items: &[Value]) -> DirectedGroups {
    let mut off = DirectedGroups::new();
    for group in items.iter().filter(|g| g.get("active").and_then(Value::as_bool) == Some(false)) {
        add_group_element(&mut off, group);
    }
    off
}

/// The channels of an account as TAK Server keeps them (`GET /Marti/api/groups/user`), with
/// the given ones switched on: the list to store back, and the given channels it does not
/// hold yet, which must be read from TAK Server first. `None` when there is nothing to
/// change: every given channel is already on, or TAK Server keeps no channel for the account.
pub fn channels_with_given_on(kept: &[Value], given: &DirectedGroups) -> Option<(Vec<Value>, DirectedGroups)> {
    if kept.is_empty() {
        return None;
    }
    let mut channels = kept.to_vec();
    let mut missing = given.clone();
    let mut changed = false;
    for channel in channels.iter_mut() {
        let mut this = DirectedGroups::new();
        add_group_element(&mut this, channel);
        if this.is_empty() || !this.iter().all(|c| given.contains(c)) {
            continue;
        }
        missing.retain(|c| !this.contains(c));
        if channel.get("active").and_then(Value::as_bool) != Some(true) {
            channel["active"] = Value::Bool(true);
            changed = true;
        }
    }
    (changed || !missing.is_empty()).then_some((channels, missing))
}

fn direction_name(direction: Direction) -> &'static str {
    match direction {
        Direction::In => "IN",
        Direction::Out => "OUT",
    }
}

/// Reads one element of `subscriptions/all`. Its `groups` hold one element per group and
/// direction (`{"name": "alpha", "direction": "IN", …}`), the name without any suffix: a
/// member in both directions has two elements of the same name, an observer one (`OUT`).
/// A group the account switched off on its device is not listed at all.
pub fn parse_subscription(v: &Value) -> Option<Subscription> {
    let mut groups = DirectedGroups::new();
    for group in v.get("groups").and_then(|g| g.as_array()).into_iter().flatten() {
        add_group_element(&mut groups, group);
    }
    // TAK Server writes "unknown" where a client said nothing about itself.
    let said = |key: &str| text(v, key).map(|s| s.trim().to_string()).filter(|s| !s.is_empty() && s != "unknown");
    let client = match (said("takClient"), said("takVersion")) {
        (Some(name), Some(version)) => Some(format!("{name} {version}")),
        (Some(name), None) => Some(name),
        (None, version) => version,
    };
    Some(Subscription {
        subscription_uid: text(v, "subscriptionUid")?,
        username: text(v, "username").unwrap_or_default(),
        callsign: text(v, "callsign"),
        client_uid: text(v, "clientUid"),
        groups,
        last_report_at: date(v, "lastReportMilliseconds"),
        ip_address: said("ipAddress"),
        client,
    })
}

#[async_trait]
impl TakServer for HttpTakServer {
    async fn version(&self) -> Result<String, TakError> {
        let body = self.api_call(reqwest::Method::GET, "/Marti/api/version").await?.text().await.map_err(unavailable)?;
        Ok(body.trim().trim_matches('"').to_string())
    }

    async fn refresh_groups(&self, username: &str) -> Result<(), TakError> {
        let path = format!("/Marti/api/groups/update/{}", encode_segment(username));
        self.api_call(reqwest::Method::GET, &path).await.map(|_| ())
    }

    async fn switched_off_groups(&self, username: &str) -> Result<DirectedGroups, TakError> {
        let path = format!("/Marti/api/groups/user?username={}", encode_segment(username));
        Ok(parse_switched_off(&self.api_data(&path).await?))
    }

    async fn switch_on_channels(&self, username: &str, given: &DirectedGroups) -> Result<bool, TakError> {
        let user = encode_segment(username);
        let kept = self.api_data(&format!("/Marti/api/groups/user?username={user}")).await?;
        let Some((mut channels, missing)) = channels_with_given_on(&kept, given) else { return Ok(false) };
        for (name, direction) in missing {
            // The group as TAK Server knows it, with its bit position: TAK Aware names the
            // channels it leaves on by that number. Asking for a group TAK Server has not
            // met yet makes it register the group.
            let path = format!("/Marti/api/groups/{}/{}", encode_segment(&name), direction_name(direction));
            let answer: Value = self.api_call(reqwest::Method::GET, &path).await?.json().await.map_err(unavailable)?;
            let mut channel = answer.get("data").filter(|d| d.is_object()).cloned().ok_or_else(|| TakError::Protocol(format!("{path}: no group")))?;
            channel["active"] = Value::Bool(true);
            channels.push(channel);
        }
        // Stores the list for the account, applies it to its open sessions and tells its
        // devices that their channels changed (SubscriptionApi.setActiveGroupsForce).
        self.api_send(reqwest::Method::PUT, &format!("/Marti/api/groups/activeForce?username={user}"), &Value::Array(channels)).await?;
        Ok(true)
    }

    async fn subscriptions(&self) -> Result<Vec<Subscription>, TakError> {
        let items = self.api_data("/Marti/api/subscriptions/all").await?;
        Ok(items.iter().filter_map(parse_subscription).collect())
    }

    async fn cut_subscription(&self, subscription_uid: &str) -> Result<(), TakError> {
        let path = format!("/Marti/api/subscriptions/delete/{}", encode_segment(subscription_uid));
        self.api_call(reqwest::Method::DELETE, &path).await.map(|_| ())
    }

    async fn active_certificates(&self) -> Result<Vec<IssuedCertificate>, TakError> {
        // Not `certadmin/cert/active`: on TAK Server 5.8 that list is "the latest certificate
        // of each user and device", so it still shows a revoked certificate when it is the
        // latest, and hides an older one that was never revoked and still works. The full
        // list is read instead, and filtered here.
        let items = self.api_data("/Marti/api/certadmin/cert").await?;
        let now = OffsetDateTime::now_utc();
        Ok(items.iter().filter(|v| is_usable(v, now)).filter_map(parse_certificate).collect())
    }

    async fn revoke_certificate(&self, id: i64) -> Result<(), TakError> {
        self.api_call(reqwest::Method::DELETE, &format!("/Marti/api/certadmin/cert/revoke/{id}")).await.map(|_| ())
    }

    async fn enroll(&self, username: &str, password: &str, client_uid: &str) -> Result<EnrolledCertificate, TakError> {
        let config_url = format!("{}/Marti/api/tls/config", self.config.enroll_url);
        let response = self.enroll.get(&config_url).basic_auth(username, Some(password)).send().await.map_err(unavailable)?;
        if !response.status().is_success() {
            return Err(TakError::Status { call: "GET /Marti/api/tls/config".into(), status: response.status().as_u16() });
        }
        let name_entries = enroll::parse_name_entries(&response.text().await.map_err(unavailable)?);

        let cn = username.to_string();
        let made =
            tokio::task::spawn_blocking(move || enroll::generate_key_and_csr(&name_entries, &cn)).await.map_err(crypto)??;

        let sign_url = format!(
            "{}/Marti/api/tls/signClient/v2?clientUid={}&version={}",
            self.config.enroll_url,
            encode_segment(client_uid),
            encode_segment(&self.config.client_version)
        );
        let response = self
            .enroll
            .post(&sign_url)
            .basic_auth(username, Some(password))
            .header("Content-Type", "text/plain")
            .header("Accept", "application/json")
            .body(enroll::csr_body(&made.csr_der))
            .send()
            .await
            .map_err(unavailable)?;
        if !response.status().is_success() {
            return Err(TakError::Status {
                call: "POST /Marti/api/tls/signClient/v2".into(),
                status: response.status().as_u16(),
            });
        }
        let body: Value = response.json().await.map_err(unavailable)?;
        enroll::read_signed_response(username, made.private_key_der, &body)
    }

    async fn video_feeds(&self) -> Result<Vec<VideoFeed>, TakError> {
        let body: Value = self.api_call(reqwest::Method::GET, "/Marti/api/video").await?.json().await.map_err(unavailable)?;
        parse_video_collections(&body)
    }

    async fn add_video_feed(&self, feed: &VideoFeed, groups: &[String]) -> Result<(), TakError> {
        // Without a group, TAK Server would store the feed for every group of the caller: all of them.
        if groups.is_empty() {
            return Err(TakError::Protocol(format!("video feed {}: no group to list it to", feed.uid)));
        }
        let query: Vec<String> = groups.iter().map(|group| format!("group={}", encode_segment(group))).collect();
        let path = format!("/Marti/api/video?{}", query.join("&"));
        self.api_send(reqwest::Method::POST, &path, &serde_json::json!({ "videoConnections": [video_collection(feed)] })).await
    }

    async fn update_video_feed(&self, feed: &VideoFeed) -> Result<(), TakError> {
        let path = format!("/Marti/api/video/{}", encode_segment(&feed.uid));
        self.api_send(reqwest::Method::PUT, &path, &video_collection(feed)).await
    }

    async fn delete_video_feed(&self, uid: &str) -> Result<(), TakError> {
        self.api_call(reqwest::Method::DELETE, &format!("/Marti/api/video/{}", encode_segment(uid))).await.map(|_| ())
    }

    async fn device_profiles(&self) -> Result<Vec<DeviceProfile>, TakError> {
        let items = self.api_data("/Marti/api/device/profile").await?;
        Ok(items.iter().filter_map(parse_device_profile).collect())
    }

    async fn profile_files(&self, profile: &str) -> Result<Vec<ProfileFile>, TakError> {
        // The list gives identifiers and names, the profile's data package the contents: two
        // calls, whatever the number of files.
        let base = format!("/Marti/api/device/profile/{}", encode_segment(profile));
        let listed = self.api_data(&format!("{base}/files")).await?;
        let listed: Vec<(i64, String)> =
            listed.iter().filter_map(|f| Some((f.get("id")?.as_i64()?, text(f, "name")?))).collect();
        if listed.is_empty() {
            return Ok(Vec::new());
        }
        let package = self.api_call(reqwest::Method::GET, &format!("{base}/missionpackage")).await?;
        let package = read_profile_package(&package.bytes().await.map_err(unavailable)?)?;
        let mut files = Vec::with_capacity(listed.len());
        for (index, (id, name)) in listed.into_iter().enumerate() {
            let data = match package.get(&index) {
                Some((packed, data)) if *packed == name => data.clone(),
                // Not where expected (a file added meanwhile): asked for alone.
                _ => {
                    let path = format!("{base}/file/{id}");
                    self.api_call(reqwest::Method::GET, &path).await?.bytes().await.map_err(unavailable)?.to_vec()
                }
            };
            files.push(ProfileFile { id, name, data });
        }
        Ok(files)
    }

    async fn create_device_profile(&self, name: &str, groups: &[String]) -> Result<(), TakError> {
        let query: Vec<String> = groups.iter().map(|g| format!("group={}", encode_segment(g))).collect();
        let path = format!("/Marti/api/device/profile/{}?{}", encode_segment(name), query.join("&"));
        self.api_call(reqwest::Method::POST, &path).await.map(|_| ())
    }

    async fn set_device_profile(&self, id: i64, name: &str, kind: ProfileKind, groups: &[String]) -> Result<(), TakError> {
        let path = format!("/Marti/api/device/profile/{}", encode_segment(name));
        self.api_send(reqwest::Method::PUT, &path, &device_profile_body(id, name, kind, groups)).await
    }

    async fn add_profile_file(&self, profile: &str, file_name: &str, data: &[u8]) -> Result<(), TakError> {
        let path = format!("/Marti/api/device/profile/{}/file?filename={}", encode_segment(profile), encode_segment(file_name));
        self.api_send_bytes(reqwest::Method::PUT, &path, data.to_vec()).await
    }

    async fn delete_profile_file(&self, profile: &str, file_id: i64) -> Result<(), TakError> {
        let path = format!("/Marti/api/device/profile/{}/file/{file_id}", encode_segment(profile));
        self.api_call(reqwest::Method::DELETE, &path).await.map(|_| ())
    }

    async fn delete_device_profile(&self, id: i64) -> Result<(), TakError> {
        self.api_call(reqwest::Method::DELETE, &format!("/Marti/api/device/profile/{id}")).await.map(|_| ())
    }
}

#[async_trait]
impl TakFiles for HttpTakServer {
    async fn enterprise_files(&self) -> Result<Vec<EnterpriseFile>, TakError> {
        // The search has the primary keys and sizes, the metadata listing the groups.
        let search: Value = self.api_call(reqwest::Method::GET, "/Marti/sync/search").await?.json().await.map_err(unavailable)?;
        let rows = match search.get("results") {
            Some(Value::Array(items)) => items.iter().filter_map(parse_search_row).collect(),
            _ => Vec::new(),
        };
        let metadata = self.api_data("/Marti/api/files/metadata?page=0&limit=100000").await?;
        let metadata: Vec<MetadataRow> = metadata.iter().filter_map(parse_metadata_row).collect();
        Ok(join_listings(rows, &metadata))
    }

    async fn missions(&self) -> Result<Vec<Mission>, TakError> {
        // Without these, TAK Server leaves out protected missions and those whose default role
        // is not the usual one.
        let items = self.api_data("/Marti/api/missions?passwordProtected=true&defaultRole=true").await?;
        Ok(items.iter().filter_map(parse_mission).collect())
    }

    async fn mission_files(&self, mission: &str) -> Result<Vec<MissionFile>, TakError> {
        let items = self.api_data(&format!("/Marti/api/missions/{}", encode_segment(mission))).await?;
        let contents = items.first().and_then(|m| m.get("contents")).and_then(Value::as_array).cloned().unwrap_or_default();
        Ok(contents.iter().filter_map(parse_mission_file).collect())
    }

    async fn upload_file(&self, upload: FileUpload<'_>) -> Result<String, TakError> {
        if upload.groups.is_empty() {
            return Err(TakError::Protocol("a file must be stored for at least one group".into()));
        }
        // `Groups`, capital G: the lowercase parameter is read but does not restrict anything.
        let mut query = format!(
            "filename={}&creatorUid={}&keyword={}&mimetype={}",
            encode_segment(upload.name),
            encode_segment(upload.creator_uid),
            encode_segment(upload.keyword),
            encode_segment(upload.mime_type)
        );
        for group in upload.groups {
            query.push_str(&format!("&Groups={}", encode_segment(group)));
        }
        let path = format!("/Marti/sync/missionupload?{query}");
        let part = reqwest::multipart::Part::bytes(upload.data)
            .file_name(upload.name.to_string())
            .mime_str(upload.mime_type)
            .map_err(|e| TakError::Protocol(e.to_string()))?;
        let form = reqwest::multipart::Form::new().part("assetfile", part);
        let url = format!("{}{}", self.config.api_url, path);
        let response = self.transfers.post(&url).multipart(form).send().await.map_err(unavailable)?;
        if !response.status().is_success() {
            return Err(TakError::Status { call: "POST /Marti/sync/missionupload".into(), status: response.status().as_u16() });
        }
        let answer = response.text().await.map_err(unavailable)?;
        hash_of_upload_answer(&answer).ok_or_else(|| TakError::Protocol(format!("no hash in the upload's answer: {answer}")))
    }

    async fn file_content(&self, hash: &str) -> Result<reqwest::Response, TakError> {
        let url = format!("{}/Marti/sync/content?hash={}", self.config.api_url, encode_segment(hash));
        let response = self.transfers.get(&url).send().await.map_err(unavailable)?;
        if !response.status().is_success() {
            return Err(TakError::Status { call: "GET /Marti/sync/content".into(), status: response.status().as_u16() });
        }
        Ok(response)
    }

    async fn delete_file(&self, primary_key: i64) -> Result<(), TakError> {
        // GET: TAK Server refuses the DELETE method on /Marti/sync/delete.
        self.api_call(reqwest::Method::GET, &format!("/Marti/sync/delete?PrimaryKey={primary_key}")).await.map(|_| ())
    }

    async fn add_to_mission(&self, mission: &str, hash: &str, creator_uid: &str) -> Result<(), TakError> {
        let path = format!("/Marti/api/missions/{}/contents?creatorUid={}", encode_segment(mission), encode_segment(creator_uid));
        self.api_send(reqwest::Method::PUT, &path, &serde_json::json!({ "hashes": [hash] })).await
    }

    async fn remove_from_mission(&self, mission: &str, hash: &str, creator_uid: &str) -> Result<(), TakError> {
        let path = format!(
            "/Marti/api/missions/{}/contents?hash={}&creatorUid={}",
            encode_segment(mission),
            encode_segment(hash),
            encode_segment(creator_uid)
        );
        self.api_call(reqwest::Method::DELETE, &path).await.map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tak::directed_groups;
    use serde_json::json;

    #[test]
    fn certificates_are_read_as_the_server_lists_them() {
        // Shape observed on TAK Server 5.8-RELEASE-103 (phase 0, question 4).
        let v = json!({"id": 7, "userDn": "dave", "clientUid": "spike-dave", "serialNumber": "7c8b879b",
            "hash": "AB:CD:EF:01", "issuanceDate": "2026-11-19T14:49:32.461Z",
            "expirationDate": "2026-12-19T14:49:32.460Z", "revocationDate": null});
        let c = parse_certificate(&v).unwrap();
        assert_eq!((c.id, c.username.as_str(), c.fingerprint.as_str()), (7, "dave", "abcdef01"));
        assert_eq!(c.client_uid.as_deref(), Some("spike-dave"));
        assert_eq!(c.expires_at.unwrap().unix_timestamp(), 1797691772);
        assert!(parse_certificate(&json!({"id": 1})).is_none());
    }

    #[test]
    fn the_channels_given_are_switched_on_and_the_others_left_as_they_are() {
        let kept = |name: &str, direction: &str, active: bool| json!({"name": name, "direction": direction, "created": "2026-12-05", "type": "SYSTEM", "bitpos": 7, "active": active});
        let given = directed_groups(["evt-drill", "evt-red_READ"]);
        // Nothing kept: the account never connected, its first connection switches all on.
        assert_eq!(channels_with_given_on(&[], &given), None);
        // The team's channel was switched off by the person, the event's arrived switched
        // off one way, and the read-only one is not kept yet.
        let list = [kept("alpha", "IN", false), kept("alpha", "OUT", false), kept("evt-drill", "IN", false), kept("evt-drill", "OUT", true)];
        let (channels, missing) = channels_with_given_on(&list, &given).unwrap();
        let state: Vec<(&str, &str, bool)> =
            channels.iter().map(|c| (c["name"].as_str().unwrap(), c["direction"].as_str().unwrap(), c["active"].as_bool().unwrap())).collect();
        assert_eq!(state, [("alpha", "IN", false), ("alpha", "OUT", false), ("evt-drill", "IN", true), ("evt-drill", "OUT", true)]);
        assert_eq!(channels[2]["bitpos"], 7, "sent back as TAK Server gave it");
        assert_eq!(missing, DirectedGroups::from([("evt-red".to_string(), Direction::Out)]));
        // Everything given is already on: nothing to store.
        assert_eq!(channels_with_given_on(&channels, &directed_groups(["evt-drill"])), None);
    }

    #[test]
    fn revoked_and_expired_certificates_are_not_active() {
        let now = OffsetDateTime::parse("2026-11-20T00:00:00Z", &Rfc3339).unwrap();
        let cert = |revoked: Value, expires: &str| json!({"id": 1, "userDn": "u", "hash": "ab", "revocationDate": revoked, "expirationDate": expires});
        assert!(is_usable(&cert(Value::Null, "2027-11-19T15:49:32.952Z"), now));
        // Shape returned by TAK Server for a revoked certificate, which it still lists under
        // certadmin/cert/active when it is the latest one of its user and device.
        assert!(!is_usable(&cert(json!("2026-11-19T15:50:15.906Z"), "2027-11-19T15:49:32.952Z"), now));
        assert!(!is_usable(&cert(Value::Null, "2026-11-19T15:49:32.952Z"), now));
        assert!(
            is_usable(&json!({"id": 1, "userDn": "u", "hash": "ab"}), now),
            "no dates: assume usable, so it gets revoked when it should"
        );
    }

    #[test]
    fn subscriptions_are_read_as_the_server_lists_them() {
        let v = json!({"subscriptionUid": "tls:11", "username": "frank", "callsign": "FRANK", "clientUid": "U1",
            "groups": [{"name": "team-bravo", "direction": "IN"}, {"name": "team-bravo", "direction": "OUT"}]});
        let s = parse_subscription(&v).unwrap();
        assert_eq!(s.subscription_uid, "tls:11");
        assert_eq!(s.groups, directed_groups(["team-bravo"]));
        assert_eq!(s.group_names(), ["team-bravo"]);
        // As listed on TAK Server 5.8-RELEASE-103 for an observer (`cn=evt-t9-blue_READ`,
        // `cn=team_READ`), a member seen without seeing (`_WRITE`), and a player.
        let element = |name: &str, direction: &str| json!({"name": name, "direction": direction, "active": true, "bitpos": 6, "created": "2026-11-30", "type": "SYSTEM"});
        let listed = |groups: Vec<Value>| {
            parse_subscription(&json!({"subscriptionUid": "tls:13", "username": "obs", "groups": groups})).unwrap().groups
        };
        let observer = listed(vec![element("evt-t9-blue", "OUT"), element("team", "OUT")]);
        assert_eq!(observer, directed_groups(["evt-t9-blue_READ", "team_READ"]));
        assert_ne!(observer, directed_groups(["evt-t9-blue", "team"]), "the same names as a player, not the same groups");
        assert_eq!(listed(vec![element("evt-t9-blue", "IN")]), directed_groups(["evt-t9-blue_WRITE"]));
        let player = listed(vec![
            element("team", "OUT"),
            element("evt-t9-blue", "IN"),
            element("team", "IN"),
            element("evt-t9-blue", "OUT"),
        ]);
        assert_eq!(player, directed_groups(["evt-t9-blue", "team"]), "whatever the order");
        assert_eq!(listed(vec![json!({"name": "team"})]), directed_groups(["team"]), "no direction: both");
        let none = parse_subscription(&json!({"subscriptionUid": "tls:12", "username": "x", "groups": []})).unwrap();
        assert!(none.groups.is_empty());
        assert_eq!((none.last_report_at, none.ip_address, none.client), (None, None, None));
    }

    #[test]
    fn what_a_device_says_about_itself_is_read() {
        // Shapes observed on TAK Server 5.8-RELEASE-103: a phone, and a session without any
        // group, which the server lists without its account.
        let phone = json!({"subscriptionUid": "tls:21", "username": "alpha-shared", "callsign": "ALPHA-1", "clientUid": "ANDROID-1",
            "lastReportMilliseconds": 1795108155112i64, "takClient": "ATAK-CIV", "takVersion": "5.4.0.2", "ipAddress": " 192.168.186.1",
            "groups": [{"name": "alpha", "direction": "IN"}]});
        let s = parse_subscription(&phone).unwrap();
        assert_eq!(s.client.as_deref(), Some("ATAK-CIV 5.4.0.2"));
        assert_eq!(s.ip_address.as_deref(), Some("192.168.186.1"), "the server pads the address with a space");
        assert_eq!(s.last_report_at.unwrap().unix_timestamp(), 1795108155);
        let ghost = json!({"subscriptionUid": "tls:3", "username": null, "dn": null, "callsign": "E2E-x", "takClient": "unknown",
            "takVersion": "", "role": "unknown", "ipAddress": "", "groups": []});
        let s = parse_subscription(&ghost).unwrap();
        assert_eq!((s.username.as_str(), s.client, s.ip_address), ("", None, None));
    }

    #[test]
    fn channels_switched_off_are_read_as_the_server_lists_them() {
        // Shape observed on TAK Server 5.8 (`GET /Marti/api/groups/user?username=`) for an
        // observer that switched its team's channel off in ATAK's Channels tool.
        let data = json!([
            {"name": "alpha", "distinguishedName": "cn=alpha", "direction": "OUT", "created": "2026-11-30", "type": "SYSTEM", "bitpos": 8, "active": false},
            {"name": "alpha", "distinguishedName": "cn=alpha", "direction": "IN", "created": "2026-11-30", "type": "SYSTEM", "bitpos": 8, "active": false},
            {"name": "evt-drill", "distinguishedName": "cn=evt-drill", "direction": "OUT", "created": "2026-11-30", "type": "SYSTEM", "bitpos": 6, "active": true},
            {"name": "evt-old", "direction": "OUT"},
        ]);
        let off = parse_switched_off(data.as_array().unwrap());
        assert_eq!(off, DirectedGroups::from([("alpha".to_string(), Direction::In), ("alpha".to_string(), Direction::Out)]));
        assert!(parse_switched_off(&[]).is_empty(), "nothing switched off");
    }

    #[test]
    fn video_feeds_are_read_as_the_server_lists_them() {
        // Shape observed on TAK Server 5.8-RELEASE-103.
        let body = json!({"videoConnections": [{"active": true, "alias": "Drone 1 · Alpha", "thumbnail": null, "classification": null,
            "feeds": [{"uuid": "teamtak-video-1", "active": true, "alias": "Drone 1 · Alpha", "url": "rtsp://view:k@h:8554/alpha/drone-1",
                "order": null, "macAddress": null, "rtspReliable": "1"}],
            "uuid": "teamtak-video-1"}, {"uuid": "empty-collection", "alias": "x", "feeds": []}, {"alias": "no uid"}]});
        let feeds = parse_video_collections(&body).unwrap();
        assert_eq!(feeds.len(), 2);
        assert_eq!(feeds[0], VideoFeed { uid: "teamtak-video-1".into(), alias: "Drone 1 · Alpha".into(), url: "rtsp://view:k@h:8554/alpha/drone-1".into() });
        assert_eq!(feeds[1].url, "", "a collection without feed is listed, so that it can be removed");
        assert_eq!(parse_video_collections(&json!({"videoConnections": []})).unwrap(), vec![]);
        assert!(parse_video_collections(&json!({"videoConnections": 3})).is_err());

        let sent = video_collection(&feeds[0]);
        assert_eq!(sent["uuid"], "teamtak-video-1");
        assert_eq!(sent["feeds"][0]["url"], "rtsp://view:k@h:8554/alpha/drone-1");
        assert_eq!(sent["feeds"][0]["rtspReliable"], "1");
        assert_eq!(parse_video_collections(&json!({"videoConnections": [sent]})).unwrap(), vec![feeds[0].clone()], "read back as written");
    }

    #[test]
    fn device_profiles_are_read_as_the_server_lists_them() {
        // Shape observed on TAK Server 5.8-RELEASE-103.
        let v = json!({"id": 1, "name": "teamtak-maps-alpha", "active": true, "applyOnEnrollment": false, "applyOnConnect": true,
            "type": "Connection", "updated": 1795287469274i64, "tool": null, "groups": ["evt-exercise", "alpha"]});
        let p = parse_device_profile(&v).unwrap();
        assert_eq!((p.id, p.name.as_str(), p.kind, p.active), (1, "teamtak-maps-alpha", Some(ProfileKind::Connection), true));
        assert_eq!(p.groups.iter().map(String::as_str).collect::<Vec<_>>(), ["alpha", "evt-exercise"]);
        let tool = parse_device_profile(&json!({"id": 2, "name": "t", "active": false, "type": "Tool", "groups": []})).unwrap();
        assert_eq!((tool.kind, tool.active), (None, false));
        let body = device_profile_body(1, "teamtak-enrollment", ProfileKind::Enrollment, &["alpha".into()]);
        assert_eq!(body["type"], "Enrollment");
        assert_eq!(body["groups"], json!(["alpha"]));
        assert_eq!(body["active"], true);
    }

    #[test]
    fn a_profile_package_is_read_by_file_index() {
        use std::io::Write;
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        // The layout of TAK Server 5.8's profile packages.
        for (path, data) in [("file0/", ""), ("file0/a.xml", "A"), ("file1/", ""), ("file1/b.xml", "B"), ("MANIFEST/manifest.xml", "<m/>")] {
            if path.ends_with('/') {
                zip.add_directory(path, options).unwrap();
            } else {
                zip.start_file(path, options).unwrap();
                zip.write_all(data.as_bytes()).unwrap();
            }
        }
        let files = read_profile_package(&zip.finish().unwrap().into_inner()).unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(files[&0], ("a.xml".to_string(), b"A".to_vec()));
        assert_eq!(files[&1], ("b.xml".to_string(), b"B".to_vec()));
        assert!(read_profile_package(b"not a zip").is_err());
    }

    #[test]
    fn the_search_counts_its_milliseconds_without_leading_zeros() {
        // The same upload in the two listings of TAK Server 5.8-RELEASE-103, as the local stack
        // wrote them on 2026-12-05: the search's `SubmissionDateTime`, the metadata's `Time`.
        for (search, metadata) in [
            // Resources 118, 109, 97 and 72: invisible when `.79` was read as 790 ms.
            ("2026-12-05T16:42:31.79Z", "2026-12-05 16:42:31.079"),
            ("2026-12-05T16:40:46.97Z", "2026-12-05 16:40:46.097"),
            ("2026-12-05T16:39:31.5Z", "2026-12-05 16:39:31.005"),
            ("2026-12-05T01:03:27.40Z", "2026-12-05 01:03:27.04"),
            // Resources 119 and 10: three digits are already milliseconds.
            ("2026-12-05T16:42:31.211Z", "2026-12-05 16:42:31.211"),
            ("2026-11-22T10:11:38.630Z", "2026-11-22 10:11:38.63"),
            // One file whose milliseconds were set to 0, 1, 10, 99, 100, 110, 200 and 999.
            ("2026-12-05T17:18:08.0Z", "2026-12-05 17:18:08.0"),
            ("2026-12-05T17:18:08.1Z", "2026-12-05 17:18:08.001"),
            ("2026-12-05T17:18:08.10Z", "2026-12-05 17:18:08.01"),
            ("2026-12-05T17:18:08.99Z", "2026-12-05 17:18:08.099"),
            ("2026-12-05T17:18:08.100Z", "2026-12-05 17:18:08.1"),
            ("2026-12-05T17:18:08.110Z", "2026-12-05 17:18:08.11"),
            ("2026-12-05T17:18:08.200Z", "2026-12-05 17:18:08.2"),
            ("2026-12-05T17:18:08.999Z", "2026-12-05 17:18:08.999"),
        ] {
            let row = json!({"PrimaryKey":"118","Hash":"95f6","Name":"e2e-3aw5rq-blue.zip","SubmissionDateTime":search});
            let meta = json!({"Hash":"95f6","Name":"e2e-3aw5rq-blue.zip","Time":metadata,"Groups":"evt-exercise-bcwrtj-261205"});
            let joined = join_listings(vec![parse_search_row(&row).unwrap()], &[parse_metadata_row(&meta).unwrap()]);
            assert_eq!(joined[0].groups.len(), 1, "{search} and {metadata} are the same instant");
        }

        let milliseconds = |raw: &str| search_date(&json!({ "at": raw }), "at").map(|at| at.millisecond());
        assert_eq!(milliseconds("2026-12-05T16:42:31.79Z"), Some(79));
        assert_eq!(milliseconds("2026-12-05T16:39:31.5Z"), Some(5));
        assert_eq!(milliseconds("2026-12-05T17:18:08.0Z"), Some(0));
        assert_eq!(milliseconds("2026-12-05T17:18:08.100Z"), Some(100));
        assert_eq!(milliseconds("2026-12-05T17:18:08Z"), Some(0), "no fraction at all");
        assert_eq!(milliseconds("2026-12-05T17:18:08.079123Z"), Some(79), "a longer fraction is a fraction");
        assert_eq!(milliseconds("2026-12-05T18:18:08.79+01:00"), Some(79), "the offset stays where it is");
        assert_eq!(milliseconds("yesterday"), None);
        // The server's other dates are RFC 3339 and stay read as such.
        assert_eq!(date(&json!({"at":"2026-11-22T09:17:36.5Z"}), "at").map(|at| at.millisecond()), Some(500));
    }

    #[test]
    fn files_and_missions_are_read_as_the_server_lists_them() {
        // Shapes observed on TAK Server 5.8-RELEASE-103.
        let row = json!({"EXPIRATION":"-1","UID":"9aaa","SubmissionDateTime":"2026-11-22T10:00:51.568Z","Keywords":["missionpackage"],
            "MIMEType":"application/x-zip-compressed","Size":"480","SubmissionUser":"teamtak-api","PrimaryKey":"6","Hash":"9aaa",
            "CreatorUid":"teamtak-probe","Name":"probe-a.zip","Tool":"public"});
        let row = parse_search_row(&row).unwrap();
        assert_eq!((row.primary_key, row.size, row.keywords.as_slice()), (6, 480, ["missionpackage".to_string()].as_slice()));
        let meta = json!({"User":"teamtak-api","Keywords":"missionpackage,missionpackage","Size":"480B","Groups":"equipe-cartes,evt-x",
            "Expiration":"none","Time":"2026-11-22 10:00:51.568","Creator":"","Hash":"9aaa","Name":"probe-a.zip","Tool":"public"});
        let meta = parse_metadata_row(&meta).unwrap();
        assert_eq!(meta.groups.iter().map(String::as_str).collect::<Vec<_>>(), ["equipe-cartes", "evt-x"]);
        let joined = join_listings(vec![row], &[meta]);
        assert_eq!(joined[0].groups.len(), 2, "the two listings meet on the submission time");

        let mission = json!({"name":"probe-ro","description":"","tool":"public","creatorUid":"teamtak-probe","createTime":"2026-11-22T09:17:36.697Z",
            "groups":["equipe-cartes"],"passwordProtected":false,"inviteOnly":false,
            "defaultRole":{"permissions":["MISSION_READ"],"type":"MISSION_READONLY_SUBSCRIBER"}});
        let mission = parse_mission(&mission).unwrap();
        assert!(!mission.writable && !mission.locked());
        let open = parse_mission(&json!({"name":"open","groups":["a"],"passwordProtected":false,"inviteOnly":false})).unwrap();
        assert!(open.writable, "the standard default role is not listed and can write");
        let locked = parse_mission(&json!({"name":"l","groups":["a"],"passwordProtected":true,"inviteOnly":false})).unwrap();
        assert!(locked.locked());

        let content = json!({"creatorUid":"teamtak-probe","timestamp":"2026-11-22T09:18:00.000Z","data":{"creatorUid":"teamtak-probe",
            "expiration":-1,"hash":"9aaa","keywords":["missionpackage"],"mimeType":"application/x-zip-compressed","name":"probe-grouped.zip",
            "size":480,"submissionTime":"2026-11-22T09:17:24.054Z","submitter":"teamtak-api","tool":"public","uid":"9aaa"}});
        let file = parse_mission_file(&content).unwrap();
        assert_eq!((file.name.as_str(), file.size, file.submitter.as_str()), ("probe-grouped.zip", 480, "teamtak-api"));
        assert_eq!(file.added_at.unwrap().unix_timestamp(), 1795339080);

        let hash = "9aaa5159f44725c30068e43e2307223379df09a90816040b78bdc64b299761b9";
        assert_eq!(hash_of_upload_answer(&format!("https://takserver:8443/Marti/sync/content?hash={hash}\n")).as_deref(), Some(hash));
        assert_eq!(hash_of_upload_answer("<html>error</html>"), None);
    }

    #[test]
    fn path_segments_are_encoded() {
        assert_eq!(encode_segment("alpha-shared"), "alpha-shared");
        assert_eq!(encode_segment("tls:11"), "tls:11");
        assert_eq!(encode_segment("a/b ?"), "a%2Fb%20%3F");
    }
}
