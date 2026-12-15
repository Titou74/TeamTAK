//! Platform accounts: passwordless login by one-time e-mail code, sessions, profile.

use std::net::SocketAddr;

use axum::extract::{ConnectInfo, FromRequestParts, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use axum_extra::extract::cookie::{Cookie, SameSite};
use axum_extra::extract::CookieJar;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use teamtak_core::challenge;
use teamtak_core::login::{self, RequestDecision};
use teamtak_core::names::normalize_email;
use teamtak_core::policy::{can, Action, Actor};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::audit::{self, AuditAction, Details, Target};
use crate::error::{ApiError, ApiResult, Refusal};
use crate::locale::{self, Template};
use crate::settings;
use crate::state::SharedState;
use crate::terms;

pub const SESSION_COOKIE: &str = "tm_session";

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Account {
    pub id: Uuid,
    pub email: String,
    pub display_name: String,
    pub language: String,
    /// Colour theme of the web UI: `auto` (the device's setting), `light` or `dark`.
    pub theme: String,
    pub is_admin: bool,
}

impl Account {
    /// What the account is on the platform, outside any team.
    pub fn platform_actor(&self) -> Actor {
        Actor::on_platform(self.is_admin)
    }

    /// Refuses unless the account may do `action` on the platform as a whole. Like every
    /// other decision, it is taken by `policy::can`.
    pub fn require_platform(&self, action: Action) -> ApiResult<()> {
        if can(self.platform_actor(), action) {
            Ok(())
        } else {
            Err(ApiError::Forbidden)
        }
    }

    /// How the account is named to others: its display name, or its address.
    pub fn label(&self) -> &str {
        if self.display_name.trim().is_empty() {
            &self.email
        } else {
            &self.display_name
        }
    }
}

/// Address of the client. Caddy is the only way in and sets `X-Forwarded-For` itself (it
/// drops what the client sent), so the last element is the address Caddy saw.
pub fn client_ip(headers: &HeaderMap, peer: SocketAddr) -> String {
    headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.rsplit(',').next())
        .map(|s| s.trim().to_string())
        .filter(|s| s.parse::<std::net::IpAddr>().is_ok())
        .unwrap_or_else(|| peer.ip().to_string())
}

fn hash_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

/// The signed-in account, from the session cookie.
pub struct CurrentAccount(pub Account);

impl FromRequestParts<SharedState> for CurrentAccount {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &SharedState) -> Result<Self, Self::Rejection> {
        let jar = CookieJar::from_headers(&parts.headers);
        let token = jar.get(SESSION_COOKIE).map(|c| c.value().to_string()).ok_or(ApiError::Unauthenticated)?;
        let account: Option<Account> = sqlx::query_as(
            "SELECT a.id, a.email, a.display_name, a.language, a.theme, a.is_admin
               FROM sessions s JOIN accounts a ON a.id = s.account_id
              WHERE s.token_hash = $1 AND s.expires_at > now()",
        )
        .bind(hash_token(&token))
        .fetch_optional(&state.db)
        .await?;
        let account = account.ok_or(ApiError::Unauthenticated)?;
        // Sliding expiry, written at most once every few minutes.
        sqlx::query(
            "UPDATE sessions SET last_seen_at = now(), expires_at = now() + make_interval(days => $2)
              WHERE token_hash = $1 AND last_seen_at < now() - interval '5 minutes'",
        )
        .bind(hash_token(&token))
        .bind(state.config.session_ttl_days as i32)
        .execute(&state.db)
        .await?;
        Ok(CurrentAccount(account))
    }
}

/// A signed-in platform administrator.
pub struct AdminAccount(pub Account);

impl FromRequestParts<SharedState> for AdminAccount {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &SharedState) -> Result<Self, Self::Rejection> {
        let CurrentAccount(account) = CurrentAccount::from_request_parts(parts, state).await?;
        account.require_platform(Action::AdministerPlatform)?;
        Ok(AdminAccount(account))
    }
}

/// `GET /api/auth/challenge`: a new anti-bot challenge, which the page solves in the
/// background while the address is typed and sends back with `request-code`. Nothing is
/// stored until it comes back.
pub async fn challenge(State(state): State<SharedState>) -> Json<Value> {
    let c = challenge::issue(state.secrets.mac_key(), OffsetDateTime::now_utc().unix_timestamp(), state.config.login.challenge_max_number);
    Json(json!({
        "algorithm": challenge::ALGORITHM,
        "salt": c.salt,
        "challenge": c.challenge,
        "max_number": c.max_number,
        "signature": c.signature,
        // Relative, so that a wrong clock on the phone does not matter.
        "expires_in": challenge::TTL_SECS,
    }))
}

/// A solved challenge, sent back with the request for a code.
#[derive(Deserialize)]
pub struct Proof {
    salt: String,
    challenge: String,
    number: u64,
    signature: String,
}

/// Accepts a solved challenge once: it is recorded until it expires.
async fn redeem(state: &SharedState, proof: Option<&Proof>) -> ApiResult<()> {
    let Some(proof) = proof else {
        return Err(ApiError::ChallengeFailed);
    };
    let now = OffsetDateTime::now_utc().unix_timestamp();
    let expires = challenge::verify(state.secrets.mac_key(), &proof.salt, &proof.challenge, proof.number, &proof.signature, now)
        .map_err(|e| {
            tracing::warn!(error = %e, "login code refused: anti-bot challenge");
            ApiError::ChallengeFailed
        })?;
    let first_use = sqlx::query(
        "INSERT INTO login_challenges (salt, expires_at) VALUES ($1, to_timestamp($2)) ON CONFLICT (salt) DO NOTHING",
    )
    .bind(&proof.salt)
    .bind(expires as f64)
    .execute(&state.db)
    .await?;
    if first_use.rows_affected() != 1 {
        tracing::warn!("login code refused: anti-bot challenge used twice");
        return Err(ApiError::ChallengeFailed);
    }
    Ok(())
}

#[derive(Deserialize)]
pub struct RequestCodeBody {
    email: String,
    /// Language of the UI when the code is requested: used for the e-mail when the address
    /// has no account yet.
    #[serde(default)]
    language: Option<String>,
    /// The solved anti-bot challenge; refused when missing.
    #[serde(default)]
    proof: Option<Proof>,
}

/// `POST /api/auth/request-code`: e-mails a one-time code. The answer does not tell whether
/// the address has an account.
pub async fn request_code(
    State(state): State<SharedState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(body): Json<RequestCodeBody>,
) -> Result<StatusCode, Refusal> {
    let email = normalize_email(&body.email).ok_or(ApiError::InvalidEmail)?;
    let ip = client_ip(&headers, peer);
    let policy = state.config.login;
    redeem(&state, body.proof.as_ref()).await?;

    let (for_email, from_ip, since_last): (i64, i64, Option<f64>) = sqlx::query_as(
        // Codes made by the server-side rescue command are not requests from the network
        // and do not count: an administrator locked out by the limit could not be rescued.
        "SELECT count(*) FILTER (WHERE email = $1 AND ip <> 'rescue-command'), count(*) FILTER (WHERE ip = $2),
                EXTRACT(EPOCH FROM now() - max(created_at) FILTER (WHERE email = $1 AND ip <> 'rescue-command'))::float8
           FROM login_codes WHERE created_at > now() - make_interval(secs => $3)",
    )
    .bind(&email)
    .bind(&ip)
    .bind(policy.window_secs as f64)
    .fetch_one(&state.db)
    .await?;
    match policy.check_request(for_email, from_ip, since_last) {
        RequestDecision::Send => {}
        RequestDecision::TooSoon { wait_secs } => {
            tracing::info!(email, ip, wait_secs, "login code refused: one was sent moments ago");
            return Err(Refusal::retry_after(ApiError::ResendTooSoon, wait_secs));
        }
        RequestDecision::EmailLimited | RequestDecision::IpLimited => {
            tracing::warn!(email, ip, for_email, from_ip, "login code refused: rate limit");
            return Err(ApiError::RateLimited.into());
        }
    }

    // With sign-ups by invitation only, an address that may not get an account is told so
    // by e-mail instead of getting a code. The page gets the same answer either way, so it
    // does not learn who has an account or an invitation.
    let allowed = may_sign_in(&state, &email).await?;
    let code = login::generate_code();
    // The row of a refused address is used up from the start: it only counts for the limits,
    // so the e-mail saying no cannot be sent more often than a code.
    sqlx::query(
        "INSERT INTO login_codes (id, email, code_hash, ip, expires_at, consumed_at)
         VALUES ($1, $2, $3, $4, now() + make_interval(secs => $5), CASE WHEN $6 THEN NULL ELSE now() END)",
    )
    .bind(Uuid::new_v4())
    .bind(&email)
    .bind(login::hash_code(state.secrets.mac_key(), &email, &code))
    .bind(&ip)
    .bind(policy.code_ttl_secs as f64)
    .bind(allowed)
    .execute(&state.db)
    .await?;

    // The recipient's saved language; for a new address, the language of the page they are on.
    let saved: Option<(String,)> =
        sqlx::query_as("SELECT language FROM accounts WHERE email = $1").bind(&email).fetch_optional(&state.db).await?;
    let language = saved.map(|(l,)| l).or(body.language).unwrap_or_default();
    let minutes = (policy.code_ttl_secs / 60).to_string();
    let sent = if allowed {
        state.mailer.send(&email, &language, Template::LoginCode, &[("code", &code), ("minutes", &minutes)]).await
    } else {
        tracing::info!(email, ip, "login code refused: sign-ups are by invitation only");
        state.mailer.send(&email, &language, Template::SignupsClosed, &[("url", state.config.public_url.as_str())]).await
    };
    sent.map_err(|e| {
        tracing::error!(email, error = %format!("{e:#}"), "login code not sent");
        Refusal::from(ApiError::MailUnavailable)
    })?;
    Ok(StatusCode::NO_CONTENT)
}

/// Whether `email` may sign in: always when sign-ups are open; otherwise only when it has an
/// account, or an invitation waiting for it in an active team.
async fn may_sign_in(state: &SharedState, email: &str) -> ApiResult<bool> {
    if !settings::load(&state.db).await?.values.invitation_only {
        return Ok(true);
    }
    let (allowed,): (bool,) = sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM accounts WHERE email = $1)
             OR EXISTS (SELECT 1 FROM invitations i JOIN teams t ON t.id = i.team_id
                         WHERE i.email = $1 AND i.status = 'pending' AND t.status = 'active')",
    )
    .bind(email)
    .fetch_one(&state.db)
    .await?;
    Ok(allowed)
}

#[derive(Deserialize)]
pub struct VerifyBody {
    email: String,
    code: String,
    #[serde(default)]
    language: Option<String>,
    /// The version of the terms of use the person accepted on the sign-in page; refused
    /// unless it is the version in force.
    #[serde(default)]
    terms_version: Option<String>,
}

/// `POST /api/auth/verify`: exchanges a code for a session. The first successful login of an
/// address creates its account, when sign-ups are open or an invitation waits for it. Every
/// sign-in accepts the terms of use in force, and records it on the account.
pub async fn verify(
    State(state): State<SharedState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    jar: CookieJar,
    Json(body): Json<VerifyBody>,
) -> ApiResult<(CookieJar, Json<Value>)> {
    let email = normalize_email(&body.email).ok_or(ApiError::InvalidEmail)?;
    let code = login::normalize_code(&body.code);
    let ip = client_ip(&headers, peer);
    let policy = state.config.login;
    // Before the code is even looked at: no attempt is spent on a form sent without them.
    terms::require_current(body.terms_version.as_deref())?;

    let (failures,): (i64,) =
        sqlx::query_as("SELECT count(*) FROM login_failures WHERE ip = $1 AND created_at > now() - make_interval(secs => $2)")
            .bind(&ip)
            .bind(policy.window_secs as f64)
            .fetch_one(&state.db)
            .await?;
    if policy.verification_blocked(failures) {
        tracing::warn!(email, ip, "login refused: too many wrong codes from this address");
        return Err(ApiError::RateLimited);
    }

    let submitted = login::hash_code(state.secrets.mac_key(), &email, &code);
    let candidates: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT id, code_hash FROM login_codes
          WHERE email = $1 AND consumed_at IS NULL AND expires_at > now() AND attempts < $2",
    )
    .bind(&email)
    .bind(policy.max_attempts_per_code)
    .fetch_all(&state.db)
    .await?;
    let matched = candidates.iter().find(|(_, hash)| login::hashes_equal(hash, &submitted)).map(|(id, _)| *id);
    let Some(code_id) = matched else {
        sqlx::query(
            "UPDATE login_codes SET attempts = attempts + 1 WHERE email = $1 AND consumed_at IS NULL AND expires_at > now()",
        )
        .bind(&email)
        .execute(&state.db)
        .await?;
        sqlx::query("INSERT INTO login_failures (ip, email) VALUES ($1, $2)").bind(&ip).bind(&email).execute(&state.db).await?;
        return Err(ApiError::InvalidCode);
    };

    // The code was sent while the address could sign in; sign-ups may have closed since, or
    // its invitation been withdrawn.
    if !may_sign_in(&state, &email).await? {
        tracing::info!(email, ip, "login refused: sign-ups are by invitation only");
        return Err(ApiError::SignupsClosed);
    }

    let mut tx = state.db.begin().await?;
    // Consumed exactly once, even if two requests race.
    let consumed = sqlx::query("UPDATE login_codes SET consumed_at = now() WHERE id = $1 AND consumed_at IS NULL")
        .bind(code_id)
        .execute(&mut *tx)
        .await?;
    if consumed.rows_affected() != 1 {
        return Err(ApiError::InvalidCode);
    }
    // Every other code of this address dies with it.
    sqlx::query("UPDATE login_codes SET consumed_at = now() WHERE email = $1 AND consumed_at IS NULL")
        .bind(&email)
        .execute(&mut *tx)
        .await?;
    let language = body.language.as_deref().map(locale::resolve).unwrap_or(locale::DEFAULT_LANGUAGE);
    let account: Account = sqlx::query_as(
        "INSERT INTO accounts (id, email, language, last_login_at, terms_version, terms_accepted_at)
         VALUES ($1, $2, $3, now(), $4, now())
         ON CONFLICT (email) DO UPDATE SET last_login_at = now(), terms_version = $4, terms_accepted_at = now()
         RETURNING id, email, display_name, language, theme, is_admin",
    )
    .bind(Uuid::new_v4())
    .bind(&email)
    .bind(language)
    .bind(terms::TERMS_VERSION)
    .fetch_one(&mut *tx)
    .await?;
    let token = teamtak_core::random_string(48, teamtak_core::UNAMBIGUOUS);
    sqlx::query(
        "INSERT INTO sessions (id, token_hash, account_id, expires_at) VALUES ($1, $2, $3, now() + make_interval(days => $4))",
    )
    .bind(Uuid::new_v4())
    .bind(hash_token(&token))
    .bind(account.id)
    .bind(state.config.session_ttl_days as i32)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    housekeeping(&state).await;

    let cookie = Cookie::build((SESSION_COOKIE, token))
        .path("/")
        .http_only(true)
        .secure(state.config.cookie_secure)
        .same_site(SameSite::Lax)
        .expires(OffsetDateTime::now_utc() + Duration::days(state.config.session_ttl_days))
        .build();
    tracing::info!(email, ip, "signed in");
    // Administrator sign-ins are part of the audit log; other sign-ins are not recorded.
    if account.is_admin {
        audit::record(&state.db, audit::Actor::Account(&account), AuditAction::AdminSignedIn, Target::none(), Details::new()).await;
    }
    Ok((jar.add(cookie), Json(me_payload(&state, &account).await?)))
}

/// Removes rows that no longer serve a purpose.
async fn housekeeping(state: &SharedState) {
    for sql in [
        "DELETE FROM login_codes WHERE created_at < now() - interval '2 days'",
        "DELETE FROM login_failures WHERE created_at < now() - interval '2 days'",
        "DELETE FROM login_challenges WHERE expires_at < now()",
        "DELETE FROM sessions WHERE expires_at < now()",
    ] {
        if let Err(e) = sqlx::query(sql).execute(&state.db).await {
            tracing::warn!(error = %e, "housekeeping");
        }
    }
}

/// `POST /api/auth/logout`
pub async fn logout(State(state): State<SharedState>, jar: CookieJar) -> ApiResult<(CookieJar, StatusCode)> {
    if let Some(cookie) = jar.get(SESSION_COOKIE) {
        sqlx::query("DELETE FROM sessions WHERE token_hash = $1").bind(hash_token(cookie.value())).execute(&state.db).await?;
    }
    let removal = Cookie::build((SESSION_COOKIE, "")).path("/").build();
    Ok((jar.remove(removal), StatusCode::NO_CONTENT))
}

#[derive(Serialize, sqlx::FromRow)]
struct MyTeam {
    id: Uuid,
    name: String,
    slug: String,
    status: String,
    mode: String,
    role: String,
    decision_note: String,
    /// Invitations to events waiting for an answer; counted for the team's leaders only.
    event_invitations: i64,
}

#[derive(Serialize, sqlx::FromRow)]
struct MyInvitation {
    id: Uuid,
    team_id: Uuid,
    team_name: String,
    invited_by: String,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
}

/// The account with its teams and the invitations waiting for it.
pub async fn me_payload(state: &SharedState, account: &Account) -> ApiResult<Value> {
    let teams: Vec<MyTeam> = sqlx::query_as(
        "SELECT t.id, t.name, t.slug, t.status, t.mode, m.role, t.decision_note,
                CASE WHEN m.role = 'leader' THEN
                     (SELECT count(*) FROM event_teams p JOIN events e ON e.id = p.event_id
                       WHERE p.team_id = t.id AND p.status = 'invited' AND e.cancelled_at IS NULL AND e.ends_at > now())
                     ELSE 0 END AS event_invitations
           FROM team_members m JOIN teams t ON t.id = m.team_id
          WHERE m.account_id = $1
          ORDER BY t.created_at",
    )
    .bind(account.id)
    .fetch_all(&state.db)
    .await?;
    let invitations: Vec<MyInvitation> = sqlx::query_as(
        "SELECT i.id, i.team_id, t.name AS team_name,
                COALESCE(NULLIF(a.display_name, ''), a.email, '') AS invited_by, i.created_at
           FROM invitations i JOIN teams t ON t.id = i.team_id LEFT JOIN accounts a ON a.id = i.invited_by
          WHERE i.email = $1 AND i.status = 'pending' AND t.status = 'active'
          ORDER BY i.created_at",
    )
    .bind(&account.email)
    .fetch_all(&state.db)
    .await?;
    // Only administrators may open TAK Server's administration; nobody else is told where.
    let tak_admin_url = if account.is_admin { state.config.tak_admin_url.clone() } else { None };
    // Until the account accepts the terms in force, the UI shows them and nothing else.
    let terms = terms::status(&state.db, account.id).await?;
    // Where the accesses' credentials open CloudTAK, when it is installed.
    let cloudtak_url = state.cloudtak.as_ref().map(|c| &c.public_url);
    Ok(json!({
        "account": account,
        "teams": teams,
        "invitations": invitations,
        "tak_admin_url": tak_admin_url,
        "cloudtak_url": cloudtak_url,
        "terms": terms,
    }))
}

/// `GET /api/me`
pub async fn me(State(state): State<SharedState>, CurrentAccount(account): CurrentAccount) -> ApiResult<Json<Value>> {
    Ok(Json(me_payload(&state, &account).await?))
}

#[derive(Deserialize)]
pub struct UpdateMeBody {
    display_name: Option<String>,
    language: Option<String>,
    theme: Option<String>,
}

/// Colour themes an account may choose.
const THEMES: [&str; 3] = ["auto", "light", "dark"];

/// `PATCH /api/me`: display name, language and colour theme.
pub async fn update_me(
    State(state): State<SharedState>,
    CurrentAccount(account): CurrentAccount,
    Json(body): Json<UpdateMeBody>,
) -> ApiResult<Json<Value>> {
    if let Some(language) = &body.language {
        if !locale::is_supported(language) {
            return Err(ApiError::InvalidInput);
        }
    }
    if body.theme.as_deref().is_some_and(|t| !THEMES.contains(&t)) {
        return Err(ApiError::InvalidInput);
    }
    let display_name = body.display_name.map(|n| n.trim().to_string());
    if display_name.as_ref().is_some_and(|n| n.chars().count() > 80 || n.chars().any(char::is_control)) {
        return Err(ApiError::InvalidInput);
    }
    let updated: Account = sqlx::query_as(
        "UPDATE accounts SET display_name = COALESCE($2, display_name), language = COALESCE($3, language),
                theme = COALESCE($4, theme)
          WHERE id = $1 RETURNING id, email, display_name, language, theme, is_admin",
    )
    .bind(account.id)
    .bind(display_name)
    .bind(body.language)
    .bind(body.theme)
    .fetch_one(&state.db)
    .await?;
    Ok(Json(me_payload(&state, &updated).await?))
}

/// `GET /api/config`: what the UI needs before anyone is signed in.
pub async fn public_config(State(state): State<SharedState>) -> ApiResult<Json<Value>> {
    let settings = settings::load(&state.db).await?;
    // A code made by the rescue command is waiting to be typed: the sign-in page then offers
    // "I already have a code" (the first administrator after the install, or one locked out
    // when e-mail is down). Otherwise nobody can hold such a code and the link is not shown.
    let (rescue_code_pending,): (bool,) = sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM login_codes
                         WHERE ip = 'rescue-command' AND consumed_at IS NULL AND expires_at > now() AND attempts < $1)",
    )
    .bind(state.config.login.max_attempts_per_code)
    .fetch_one(&state.db)
    .await?;
    Ok(Json(json!({
        "languages": locale::languages(),
        "default_language": locale::DEFAULT_LANGUAGE,
        "code_ttl_minutes": state.config.login.code_ttl_secs / 60,
        "resend_cooldown_seconds": state.config.login.resend_cooldown_secs,
        // Shown on the sign-in page, so it is no secret.
        "server_name": settings.values.server_name,
        // The version that runs, shown in the footer of every page: the source code is
        // public, so it is no secret either.
        "version": crate::monitor::release::INSTALLED,
        // The sign-in page says when new accounts need an invitation; the home page asks
        // for a team or creates one.
        "invitation_only": settings.values.invitation_only,
        "team_approval": settings.values.team_approval,
        "rescue_code_pending": rescue_code_pending,
    })))
}

/// Server-side rescue: makes `email` an administrator and returns a one-time login code for
/// it, so an administrator can get in when e-mail is down.
pub async fn grant_admin(state: &SharedState, email: &str) -> anyhow::Result<(String, i64)> {
    let email = normalize_email(email).ok_or_else(|| anyhow::anyhow!("{email:?} is not an e-mail address"))?;
    sqlx::query(
        "INSERT INTO accounts (id, email, is_admin) VALUES ($1, $2, true)
         ON CONFLICT (email) DO UPDATE SET is_admin = true",
    )
    .bind(Uuid::new_v4())
    .bind(&email)
    .execute(&state.db)
    .await?;
    let code = login::generate_code();
    sqlx::query(
        "INSERT INTO login_codes (id, email, code_hash, ip, expires_at)
         VALUES ($1, $2, $3, 'rescue-command', now() + make_interval(secs => $4))",
    )
    .bind(Uuid::new_v4())
    .bind(&email)
    .bind(login::hash_code(state.secrets.mac_key(), &email, &code))
    .bind(state.config.login.code_ttl_secs as f64)
    .execute(&state.db)
    .await?;
    // The rescue command is a way in that bypasses e-mail: its use is recorded.
    audit::record(&state.db, audit::Actor::CommandLine, AuditAction::RescueCodeIssued, Target::object(&email), Details::new()).await;
    Ok((code, state.config.login.code_ttl_secs / 60))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_address_comes_from_the_proxy_header() {
        let peer: SocketAddr = "172.18.0.5:4321".parse().unwrap();
        let mut headers = HeaderMap::new();
        assert_eq!(client_ip(&headers, peer), "172.18.0.5");
        headers.insert("x-forwarded-for", "203.0.113.7".parse().unwrap());
        assert_eq!(client_ip(&headers, peer), "203.0.113.7");
        headers.insert("x-forwarded-for", "10.0.0.1, 203.0.113.9".parse().unwrap());
        assert_eq!(client_ip(&headers, peer), "203.0.113.9", "the element added by the proxy");
        headers.insert("x-forwarded-for", "not an address".parse().unwrap());
        assert_eq!(client_ip(&headers, peer), "172.18.0.5");
    }
}
