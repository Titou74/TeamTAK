//! CloudTAK, a TAK client in the browser, when it is installed (`CLOUDTAK=on`).
//!
//! CloudTAK is another project's program, run unmodified in containers of its own: the platform
//! only calls its HTTP API, over the Docker network. Here:
//!
//! - **its first configuration** ([`CloudTak::settle`]): CloudTAK needs TAK Server's addresses, a
//!   certificate TAK Server knows as administrator, and a TAK account that becomes its own
//!   administrator ([`ACCOUNT`], kept in the directory by the reconciliation, in no group). Until
//!   it has them it takes them from anybody, which is why Caddy lets nobody send them from
//!   outside (`deploy/caddy/cloudtak.caddy`). The settings are sent again at each start of the
//!   platform, so that a renewed certificate or a changed address follows;
//! - **opening it with an access** ([`open`]): somebody in several teams has several accounts, so
//!   they choose one on a team's page. The platform signs in to CloudTAK with the access's
//!   password, which never reaches the browser, and keeps the session a minute under a one-time
//!   code. The browser opens a small page of the platform on CloudTAK's own address
//!   ([`handover_page`], under `/teamtak/`), trades the code for the session
//!   ([`handover_session`]) and stores it where CloudTAK's pages look for it;
//! - **what CloudTAK must forget** ([`note_removed`], [`note_regenerated`]): its sessions and
//!   data belong to the TAK username and outlive the password and the certificates.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use axum::extract::{Path, Query, State};
use axum::http::header::CONTENT_TYPE;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::Json;
use reqwest::{Method, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::PgPool;
use teamtak_core::maps::SUGGESTIONS;
use teamtak_core::reconcile::DesiredAccount;
use teamtak_core::secret::SecretBox;
use teamtak_core::{random_string, UNAMBIGUOUS};
use time::OffsetDateTime;
use tokio::sync::Notify;
use uuid::Uuid;

use crate::accesses::access_to_use;
use crate::audit::{self, AuditAction, Detail, Details, Target};
use crate::auth::CurrentAccount;
use crate::config::{CloudTakConfig, Config};
use crate::error::{ApiError, ApiResult};
use crate::locale;
use crate::reconciler::PASSWORD_CONTEXT;
use crate::state::SharedState;

/// The TAK account that administers CloudTAK, and the name on the certificate CloudTAK shows TAK
/// Server as administrator (install.sh makes it). No access can have it (migration 0024), and the
/// reconciliation never revokes its certificates.
pub const ACCOUNT: &str = "teamtak-cloudtak";

/// How long the browser has to fetch the session opened for it.
const HANDOVER_TTL: Duration = Duration::from_secs(60);
/// Length of the one-time code of a hand-over.
const HANDOVER_CODE_LEN: usize = 40;
/// CloudTAK's first sign-in of an access enrolls a certificate with TAK Server.
const CALL_TIMEOUT: Duration = Duration::from_secs(30);
/// How often CloudTAK is looked at, once it works and until then.
const LOOK_EVERY: Duration = Duration::from_secs(60);
const RETRY_EVERY: Duration = Duration::from_secs(10);

/// Hours a sign-in holds without CloudTAK being opened. CloudTAK's own value is 30 days; opening
/// it again from a team's page asks nothing, so it can be short.
const SESSION_HOURS: i64 = 72;
/// Hours a session token holds; CloudTAK's pages renew it by themselves.
const TOKEN_HOURS: i64 = 12;

/// Where CloudTAK's map opens for somebody new: France, like the base maps it is given.
const MAP_CENTER: &str = "2.5,46.6";
const MAP_ZOOM: i64 = 5;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CloudTakError {
    /// No answer, or an answer that says CloudTAK or TAK Server is not ready.
    #[error("{0}")]
    Unavailable(String),
    /// CloudTAK answered no.
    #[error("CloudTAK refused ({status}): {message}")]
    Refused { status: u16, message: String },
    #[error("database: {0}")]
    Database(String),
}

impl CloudTakError {
    fn is_not_found(&self) -> bool {
        matches!(self, CloudTakError::Refused { status: 404, .. })
    }
}

impl From<sqlx::Error> for CloudTakError {
    fn from(e: sqlx::Error) -> Self {
        CloudTakError::Database(e.to_string())
    }
}

impl From<CloudTakError> for ApiError {
    fn from(e: CloudTakError) -> Self {
        tracing::warn!(error = %e, "CloudTAK call failed");
        match e {
            CloudTakError::Unavailable(_) => ApiError::CloudTakUnavailable,
            CloudTakError::Refused { .. } => ApiError::CloudTakRefused,
            CloudTakError::Database(_) => ApiError::Internal,
        }
    }
}

/// A session of CloudTAK, as it gives it at sign-in and as its pages store it.
#[derive(Clone, Serialize, Deserialize)]
pub struct Session {
    token: String,
    refresh: String,
    /// The TAK username.
    email: String,
    session: String,
}

/// The browser a session is opened for, as CloudTAK lists it to the person.
#[derive(Debug, Clone, Default)]
pub struct Browser {
    pub user_agent: String,
    pub ip: String,
}

/// Sessions waiting for the browser they were opened for, by one-time code.
#[derive(Default)]
struct Handovers(Mutex<HashMap<String, (Session, Instant)>>);

impl Handovers {
    fn put(&self, session: Session, now: Instant) -> String {
        let code = random_string(HANDOVER_CODE_LEN, UNAMBIGUOUS);
        let mut waiting = self.0.lock().unwrap();
        waiting.retain(|_, (_, at)| now.duration_since(*at) < HANDOVER_TTL);
        waiting.insert(code.clone(), (session, now));
        code
    }

    /// The session of a code, once, while it holds.
    fn take(&self, code: &str, now: Instant) -> Option<Session> {
        let (session, at) = self.0.lock().unwrap().remove(code)?;
        (now.duration_since(at) < HANDOVER_TTL).then_some(session)
    }
}

/// What the administration shows of CloudTAK.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Status {
    /// Configured and answering at the last look.
    pub ready: bool,
    /// Why it is not, as CloudTAK or the network says it.
    pub error: Option<String>,
    pub version: Option<String>,
}

pub struct CloudTak {
    http: reqwest::Client,
    api_url: String,
    /// Where browsers reach it.
    pub public_url: String,
    /// Where the platform's own pages are, for the links of CloudTAK's sign-in page.
    platform_url: String,
    cert_file: PathBuf,
    key_file: PathBuf,
    tak_stream_url: String,
    tak_api_url: String,
    tak_enroll_url: String,
    password: String,
    password_tag: String,
    handovers: Handovers,
    status: RwLock<Status>,
    /// The certificate files as last sent to CloudTAK since the platform started, with the rest of
    /// its configuration: sent again when they change (a certificate renewed by install.sh).
    sent: Mutex<Option<String>>,
    /// One change of CloudTAK's configuration or users at a time.
    work: tokio::sync::Mutex<()>,
    wake: Notify,
}

impl CloudTak {
    pub fn new(cloudtak: &CloudTakConfig, config: &Config, secrets: &SecretBox) -> anyhow::Result<Self> {
        let password = secrets.derived_password(ACCOUNT);
        Ok(Self {
            // Plain HTTP on the Docker network; the helper also sets up TLS, which reqwest wants.
            http: teamtak_core::public_http_client(CALL_TIMEOUT).map_err(anyhow::Error::msg)?,
            api_url: cloudtak.api_url.clone(),
            public_url: cloudtak.public_url.clone(),
            platform_url: config.public_url.clone(),
            cert_file: cloudtak.cert_file.clone(),
            key_file: cloudtak.key_file.clone(),
            tak_stream_url: cloudtak.tak_stream_url.clone(),
            tak_api_url: cloudtak.tak_api_url.clone(),
            // The name on the certificate TAK Server shows there: as the platform's own calls.
            tak_enroll_url: config.tak.enroll_url.clone(),
            password_tag: secrets.password_tag(ACCOUNT, &password),
            password,
            handovers: Handovers::default(),
            status: RwLock::default(),
            sent: Mutex::default(),
            work: tokio::sync::Mutex::new(()),
            wake: Notify::new(),
        })
    }

    /// The account of CloudTAK's administrator in the directory. In no group: it sees nobody.
    pub fn directory_account(&self) -> DesiredAccount {
        DesiredAccount {
            username: ACCOUNT.to_string(),
            password: self.password.clone(),
            password_tag: self.password_tag.clone(),
            groups: Default::default(),
        }
    }

    pub fn status(&self) -> Status {
        self.status.read().unwrap().clone()
    }

    /// Has CloudTAK looked at now, without waiting for its turn.
    pub fn wake(&self) {
        self.wake.notify_one();
    }

    async fn call(&self, method: Method, path: &str, token: Option<&str>, body: Option<Value>) -> Result<Value, CloudTakError> {
        let request = self.http.request(method, format!("{}{path}", self.api_url));
        self.send(request, token, body).await
    }

    async fn send(
        &self,
        mut request: reqwest::RequestBuilder,
        token: Option<&str>,
        body: Option<Value>,
    ) -> Result<Value, CloudTakError> {
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request
            .send()
            .await
            .map_err(|e| CloudTakError::Unavailable(format!("CloudTAK does not answer: {}", e.without_url())))?;
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        answer(status, &text)
    }

    /// Opens a session with a TAK account, as CloudTAK's sign-in page does. CloudTAK checks the
    /// password with TAK Server, and enrolls a certificate when it holds no valid one.
    pub async fn sign_in(&self, username: &str, password: &str, browser: &Browser) -> Result<Session, CloudTakError> {
        let mut request = self.http.post(format!("{}/api/login", self.api_url));
        if !browser.user_agent.is_empty() {
            request = request.header("user-agent", &browser.user_agent);
        }
        if !browser.ip.is_empty() {
            request = request.header("x-forwarded-for", &browser.ip);
        }
        let answer = self.send(request, None, Some(json!({ "username": username, "password": password }))).await?;
        serde_json::from_value(answer).map_err(|e| CloudTakError::Unavailable(format!("unexpected answer to a sign-in: {e}")))
    }

    /// Whether CloudTAK was given its configuration. It says so to anybody while it was not, and
    /// asks for a session afterwards.
    async fn is_configured(&self) -> Result<bool, CloudTakError> {
        match self.call(Method::GET, "/api/server", None, None).await {
            Ok(server) => Ok(server["status"] != "unconfigured"),
            Err(CloudTakError::Refused { status: 401 | 403, .. }) => Ok(true),
            Err(e) => Err(e),
        }
    }

    /// One line for `teamtak status`, which install.sh reads: `ok` once CloudTAK can be opened.
    pub async fn describe(&self) -> String {
        match self.is_configured().await {
            Ok(true) => match self.administrator().await {
                Ok(_) => format!("ok ({})", self.public_url),
                Err(e) => format!("NOT READY ({e})"),
            },
            Ok(false) => "NOT CONFIGURED YET (the platform does it by itself, once TAK Server answers)".to_string(),
            Err(e) => format!("NOT READY ({e})"),
        }
    }

    async fn administrator(&self) -> Result<String, CloudTakError> {
        Ok(self.sign_in(ACCOUNT, &self.password, &Browser::default()).await?.token)
    }

    /// Looks at CloudTAK and brings it to what the platform wants: configured, with the
    /// platform's settings, and rid of what it must forget.
    async fn settle(&self, db: &PgPool) -> Result<(), CloudTakError> {
        let _guard = self.work.lock().await;
        let configured = self.is_configured().await?;
        let settings = self.send_configuration(db, configured).await;
        // Whatever became of the settings: an expired certificate must not keep old sessions open.
        let forgotten = if configured || settings.is_ok() { self.clean_up(db, None).await } else { Ok(()) };
        settings.and(forgotten)
    }

    /// Configures CloudTAK when it is not, when the platform has just started, or when the files of
    /// its certificate changed.
    async fn send_configuration(&self, db: &PgPool, configured: bool) -> Result<(), CloudTakError> {
        let read = |path: &PathBuf| {
            std::fs::read_to_string(path).map_err(|e| CloudTakError::Unavailable(format!("reading {}: {e}", path.display())))
        };
        let (cert, key) = (pem_block(&read(&self.cert_file)?, "CERTIFICATE")?, pem_block(&read(&self.key_file)?, "PRIVATE KEY")?);
        let files = format!("{cert}{key}");
        if configured && self.sent.lock().unwrap().as_ref() == Some(&files) {
            return Ok(());
        }
        self.configure(configured, &cert, &key).await?;
        sqlx::query("INSERT INTO cloudtak_status (id) VALUES (1) ON CONFLICT DO NOTHING").execute(db).await?;
        *self.sent.lock().unwrap() = Some(files);
        tracing::info!(first = !configured, "CloudTAK configured");
        Ok(())
    }

    async fn configure(&self, already: bool, cert: &str, key: &str) -> Result<(), CloudTakError> {
        // Configured already: only its administrator may change it. Not yet: the account sent
        // with the settings becomes that administrator.
        let token = if already { Some(self.administrator().await?) } else { None };
        let mut server = json!({
            "name": "TeamTAK",
            "url": self.tak_stream_url,
            "api": self.tak_api_url,
            "webtak": self.tak_enroll_url,
            // No connection of CloudTAK's own to TAK Server, on top of people's: in no group, it
            // would see nothing and be cut at each change.
            "connection": false,
            "auth": { "cert": cert, "key": key },
        });
        if !already {
            server["username"] = json!(ACCOUNT);
            server["password"] = json!(self.password);
        }
        self.call(Method::PATCH, "/api/server", token.as_deref(), Some(server)).await?;

        let token = match token {
            Some(token) => token,
            None => self.administrator().await?,
        };
        let settings = json!({
            // A passkey would open CloudTAK without the platform, and after the access is
            // regenerated.
            "passkey::enabled": false,
            "login::token::expiry": TOKEN_HOURS,
            "login::refresh::expiry": SESSION_HOURS,
            // The two links of its sign-in page lead where accounts and passwords really are.
            "login::signup": self.platform_url,
            "login::forgot": self.platform_url,
        });
        self.call(Method::PUT, "/api/config", Some(&token), Some(settings)).await?;
        self.set_base_maps(&token).await
    }

    /// CloudTAK comes with Google's maps, which it fetches from Google's tile servers directly,
    /// against their terms: they give way to the sources the platform suggests for its own map
    /// catalogue. Base maps anybody adds in CloudTAK are left alone.
    async fn set_base_maps(&self, token: &str) -> Result<(), CloudTakError> {
        let list = self.call(Method::GET, "/api/basemap?scope=server&limit=100&hidden=all", Some(token), None).await?;
        let maps: Vec<BaseMap> = serde_json::from_value(list["items"].clone()).unwrap_or_default();
        let shipped: Vec<&BaseMap> = maps.iter().filter(|m| is_google(&m.url)).collect();
        if maps.len() == shipped.len() {
            let mut default = None;
            for source in SUGGESTIONS {
                let body = json!({
                    "name": source.name,
                    "scope": "server",
                    "url": source.url,
                    "protocol": "zxy",
                    "type": "raster",
                    "format": if source.tile_type == "jpg" { "jpeg" } else { source.tile_type },
                    "minzoom": source.min_zoom,
                    "maxzoom": source.max_zoom,
                });
                let created = self.call(Method::POST, "/api/basemap", Some(token), Some(body)).await?;
                default = default.or(created["id"].as_i64());
            }
            let view = json!({ "map::basemap": default, "map::center": MAP_CENTER, "map::zoom": MAP_ZOOM });
            self.call(Method::PUT, "/api/config", Some(token), Some(view)).await?;
        }
        for map in shipped {
            self.call(Method::DELETE, &format!("/api/basemap/{}", map.id), Some(token), None).await?;
        }
        Ok(())
    }

    /// Has CloudTAK forget what it must of every access, or of `only` this one. One that fails
    /// does not hold the others back; the first failure is returned.
    async fn clean_up(&self, db: &PgPool, only: Option<&str>) -> Result<(), CloudTakError> {
        let due: Vec<(String, bool, OffsetDateTime)> = sqlx::query_as(
            "SELECT username, erase, requested_at FROM cloudtak_cleanups WHERE $1::text IS NULL OR username = $1 ORDER BY requested_at",
        )
        .bind(only)
        .fetch_all(db)
        .await?;
        if due.is_empty() {
            return Ok(());
        }
        let token = self.administrator().await?;
        let mut outcome = Ok(());
        for (username, erase, requested_at) in due {
            let done = if erase { self.erase(&token, &username).await } else { self.cut(&token, &username).await };
            match done {
                Ok(()) => {}
                // Never opened CloudTAK.
                Err(e) if e.is_not_found() => {}
                Err(e) => {
                    tracing::warn!(username, erase, error = %e, "CloudTAK did not forget what it had to");
                    outcome = outcome.and(Err(e));
                    continue;
                }
            }
            // Asked again in the meantime: left for the next time.
            sqlx::query("DELETE FROM cloudtak_cleanups WHERE username = $1 AND requested_at = $2")
                .bind(&username)
                .bind(requested_at)
                .execute(db)
                .await?;
            tracing::info!(username, erase, "CloudTAK forgot what it had to");
        }
        outcome
    }

    /// Deletes a user and everything CloudTAK keeps of them.
    async fn erase(&self, admin_token: &str, username: &str) -> Result<(), CloudTakError> {
        self.call(Method::DELETE, &format!("/api/user/{username}?username={username}"), Some(admin_token), None).await.map(drop)
    }

    /// Closes every session of a user, with the connections opened by them: disabling a user does
    /// it. They keep what they drew and set. CloudTAK's API tokens would outlive this, and so would
    /// a connection opened with one: nobody can make any (`deploy/caddy/cloudtak.caddy`).
    async fn cut(&self, admin_token: &str, username: &str) -> Result<(), CloudTakError> {
        for disabled in [true, false] {
            self.call(Method::PATCH, &format!("/api/user/{username}"), Some(admin_token), Some(json!({ "disabled": disabled })))
                .await?;
        }
        Ok(())
    }

    /// Signs in with an access for a browser; returns the address that browser must open.
    /// `password_enc` is the password as the database holds it, to see that it is still the one.
    pub async fn open_for(
        &self,
        db: &PgPool,
        username: &str,
        (password, password_enc): (&str, &str),
        browser: &Browser,
        language: &str,
    ) -> Result<String, CloudTakError> {
        {
            // Before anything gives the username a valid certificate again: an older session of
            // it would come back to life.
            let _guard = self.work.lock().await;
            self.clean_up(db, Some(username)).await?;
        }
        let session = self.sign_in(username, password, browser).await?;
        // Regenerated or removed while CloudTAK was signing in, which takes seconds the first time:
        // its sessions may have been closed before this one existed. After this check, they are
        // closed with this one among them.
        let (current,): (bool,) = sqlx::query_as(
            "SELECT EXISTS (SELECT 1 FROM tak_accesses WHERE username = $1 AND password_enc = $2)
                AND NOT EXISTS (SELECT 1 FROM cloudtak_cleanups WHERE username = $1)",
        )
        .bind(username)
        .bind(password_enc)
        .fetch_one(db)
        .await?;
        if !current {
            self.call(Method::DELETE, &format!("/api/user/{username}/session/{}", session.session), Some(&session.token), None)
                .await?;
            return Err(CloudTakError::Unavailable(format!("{username} changed while CloudTAK was signing in")));
        }
        let code = self.handovers.put(session, Instant::now());
        // After the #, the code stays in the browser: no server and no log sees it.
        Ok(format!("{}/teamtak/open?lang={}#{code}", self.public_url, locale::resolve(language)))
    }
}

/// What CloudTAK's answer means. Its errors are `{"status": 400, "message": "…"}`.
fn answer(status: StatusCode, text: &str) -> Result<Value, CloudTakError> {
    let body: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    if status.is_success() {
        return Ok(body);
    }
    let message: String = body["message"].as_str().unwrap_or("no reason given").chars().take(300).collect();
    // It answers 400 as well when it is not configured yet, and when TAK Server does not answer
    // it: nothing about the account.
    let not_ready = status.is_server_error()
        || (status == StatusCode::BAD_REQUEST
            && (message.contains("has not been configured")
                || ["ECONN", "ETIMEDOUT", "ENOTFOUND", "EAI_AGAIN"].iter().any(|e| message.contains(e))));
    if not_ready {
        Err(CloudTakError::Unavailable(format!("CloudTAK is not ready ({}): {message}", status.as_u16())))
    } else {
        Err(CloudTakError::Refused { status: status.as_u16(), message })
    }
}

/// The first block of a PEM file with this label, alone: TAK Server's script writes a readable
/// description of the certificate before it.
fn pem_block(pem: &str, label: &str) -> Result<String, CloudTakError> {
    let (begin, end) = (format!("-----BEGIN {label}-----"), format!("-----END {label}-----"));
    let found =
        pem.find(&begin).and_then(|start| pem[start..].find(&end).map(|stop| pem[start..start + stop + end.len()].to_string()));
    found.ok_or_else(|| CloudTakError::Unavailable(format!("no {label} block in CloudTAK's certificate files")))
}

#[derive(Deserialize)]
struct BaseMap {
    id: i64,
    url: String,
}

/// One of the base maps CloudTAK comes with.
fn is_google(url: &str) -> bool {
    let host = url.split_once("://").map_or(url, |(_, rest)| rest).split(['/', ':', '?']).next().unwrap_or_default();
    host == "google.com" || host.ends_with(".google.com")
}

/// The periodic look at CloudTAK. Returns at once when it is not installed.
pub async fn run_periodically(state: SharedState) {
    let Some(cloudtak) = state.cloudtak.clone() else { return };
    loop {
        let outcome = cloudtak.settle(&state.db).await;
        let version = match &outcome {
            Ok(()) => {
                cloudtak.call(Method::GET, "/api", None, None).await.ok().and_then(|v| v["version"].as_str().map(str::to_string))
            }
            Err(_) => None,
        };
        let status = Status { ready: outcome.is_ok(), error: outcome.err().map(|e| e.to_string()), version };
        let before = std::mem::replace(&mut *cloudtak.status.write().unwrap(), status.clone());
        if status.error != before.error {
            match &status.error {
                Some(error) => tracing::warn!(error, "CloudTAK is not ready"),
                None => tracing::info!("CloudTAK is ready"),
            }
        }
        let pause = if status.ready { LOOK_EVERY } else { RETRY_EVERY };
        tokio::select! {
            _ = tokio::time::sleep(pause) => {}
            _ = cloudtak.wake.notified() => {}
        }
    }
}

// ------------------------------------------------------------------------- what to forget

/// Notes, with the removal of an access, that CloudTAK must delete what it keeps of it. Noted
/// even while CloudTAK is turned off, if it was ever configured here: its data waits with it.
pub async fn note_removed(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>, username: &str) -> Result<(), sqlx::Error> {
    note(tx, username, true).await
}

/// Notes, with the regeneration of an access, that CloudTAK must close what was opened with it.
pub async fn note_regenerated(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>, username: &str) -> Result<(), sqlx::Error> {
    note(tx, username, false).await
}

async fn note(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>, username: &str, erase: bool) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO cloudtak_cleanups (username, erase)
         SELECT $1, $2 WHERE EXISTS (SELECT 1 FROM cloudtak_status)
         ON CONFLICT (username) DO UPDATE
            SET erase = cloudtak_cleanups.erase OR EXCLUDED.erase, requested_at = clock_timestamp()",
    )
    .bind(username)
    .bind(erase)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

// -------------------------------------------------------------------------------- the API

/// `POST /api/accesses/{id}/cloudtak`: opens CloudTAK with an access the caller may use. The
/// answer is the address the browser must open, good for a minute and for one visit.
pub async fn open(
    State(state): State<SharedState>,
    CurrentAccount(account): CurrentAccount,
    Path(access_id): Path<Uuid>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let (access, team) = access_to_use(&state, access_id, &account).await?;
    let cloudtak = state.cloudtak.as_ref().ok_or(ApiError::CloudTakOff)?;
    team.require_active()?;
    let password = state.secrets.open_string(PASSWORD_CONTEXT, &access.password_enc)?;
    let browser = Browser {
        user_agent: headers.get("user-agent").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string(),
        ip: audit::request_ip(),
    };
    let url =
        cloudtak.open_for(&state.db, &access.username, (&password, &access.password_enc), &browser, &account.language).await?;
    tracing::info!(username = %access.username, by = %account.email, "CloudTAK opened");
    let details = Details::new().text(Detail::Kind, &access.kind);
    audit::record(
        &state.db,
        audit::Actor::Account(&account),
        AuditAction::AccessOpenedInCloudTak,
        Target::in_team(&team, &access.username),
        details,
    )
    .await;
    Ok(Json(json!({ "url": url })))
}

#[derive(Deserialize, Default)]
pub struct HandoverQuery {
    #[serde(default)]
    lang: String,
}

/// `GET /api/cloudtak/open`, which browsers see as `/teamtak/open` on CloudTAK's address.
pub async fn handover_page(State(state): State<SharedState>, Query(query): Query<HandoverQuery>) -> Response {
    if state.cloudtak.is_none() {
        return ApiError::NotFound.into_response();
    }
    let page = locale::cloudtak_page(&query.lang, &state.config.public_url);
    ([(CONTENT_TYPE, "text/html; charset=utf-8")], page).into_response()
}

/// `GET /api/cloudtak/open.js`: what that page runs.
pub async fn handover_script(State(state): State<SharedState>) -> Response {
    if state.cloudtak.is_none() {
        return ApiError::NotFound.into_response();
    }
    ([(CONTENT_TYPE, "text/javascript; charset=utf-8")], include_str!("cloudtak/open.js")).into_response()
}

#[derive(Deserialize)]
pub struct HandoverBody {
    code: String,
}

/// `POST /api/cloudtak/session`: the session of a one-time code. Whoever has the code is the
/// browser it was given to: CloudTAK's address may not share the platform's cookie.
pub async fn handover_session(State(state): State<SharedState>, Json(body): Json<HandoverBody>) -> ApiResult<Json<Session>> {
    let cloudtak: &Arc<CloudTak> = state.cloudtak.as_ref().ok_or(ApiError::NotFound)?;
    cloudtak.handovers.take(&body.code, Instant::now()).map(Json).ok_or(ApiError::NotFound)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(username: &str) -> Session {
        Session { token: "t".into(), refresh: "r".into(), email: username.into(), session: "s".into() }
    }

    #[test]
    fn a_session_is_handed_over_once_and_within_a_minute() {
        let handovers = Handovers::default();
        let start = Instant::now();
        let code = handovers.put(session("alpha-shared"), start);
        assert_eq!(code.len(), HANDOVER_CODE_LEN);
        assert!(handovers.take("another", start).is_none());
        assert_eq!(handovers.take(&code, start + Duration::from_secs(5)).unwrap().email, "alpha-shared");
        assert!(handovers.take(&code, start + Duration::from_secs(6)).is_none(), "a code serves once");

        let late = handovers.put(session("alpha-shared"), start);
        assert!(handovers.take(&late, start + HANDOVER_TTL).is_none(), "nor after a minute");
        handovers.put(session("bravo-shared"), start);
        handovers.put(session("bravo-shared"), start + HANDOVER_TTL);
        assert_eq!(handovers.0.lock().unwrap().len(), 1, "what nobody fetched does not pile up");
    }

    #[test]
    fn an_answer_says_whether_to_wait_or_to_give_up() {
        let error = |status: u16, message: &str| {
            answer(
                StatusCode::from_u16(status).unwrap(),
                &json!({ "status": status, "message": message, "messages": [] }).to_string(),
            )
            .unwrap_err()
        };
        let unavailable = |e: CloudTakError| matches!(e, CloudTakError::Unavailable(_));
        // Seen on CloudTAK 14.17.2.
        assert!(unavailable(error(400, "Server has not been configured")));
        assert!(unavailable(error(400, "ECONNREFUSED: connect ECONNREFUSED 172.21.0.5:8443")), "TAK Server is restarting");
        assert!(unavailable(answer(StatusCode::BAD_GATEWAY, "<html>502</html>").unwrap_err()), "its API is starting");
        assert!(!unavailable(error(401, "Invalid username or password")));
        assert!(error(404, "Item Not Found").is_not_found());
        assert_eq!(answer(StatusCode::OK, "{\"version\":\"14.17.2\"}").unwrap()["version"], "14.17.2");
    }

    #[test]
    fn only_the_shipped_base_maps_are_replaced() {
        assert!(is_google("https://mts1.google.com/vt/lyrs=m&hl=en&x={$x}&y={$y}&z={$z}"));
        for kept in [
            "https://tile.opentopomap.org/{$z}/{$x}/{$y}.png",
            "https://maps.example.org/google.com/{z}/{x}/{y}.png",
            "https://notgoogle.com/{z}",
        ] {
            assert!(!is_google(kept), "{kept}");
        }
        assert!(SUGGESTIONS.iter().all(|s| !is_google(s.url) && matches!(s.tile_type, "png" | "jpg")));
    }

    #[test]
    fn the_certificate_is_sent_without_what_precedes_it() {
        let file = "Certificate:\n    Data:\n-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n";
        assert_eq!(pem_block(file, "CERTIFICATE").unwrap(), "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----");
        assert!(pem_block(file, "PRIVATE KEY").is_err());
    }
}
