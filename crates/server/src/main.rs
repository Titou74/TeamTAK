//! TeamTAK server: the JSON API, the static web UI and the reconciliation loop.

mod accesses;
mod admin;
mod audit;
mod auth;
mod channels;
mod cloudtak;
mod config;
mod error;
mod event_files;
mod events;
mod files;
mod locale;
mod mail;
mod maps;
mod monitor;
mod reconciler;
mod settings;
mod state;
mod tak_admin;
mod teams;
mod terms;
mod video;

use std::net::SocketAddr;
use std::path::Path;

use anyhow::{bail, Context, Result};
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};
use clap::{Parser, Subcommand};
use serde_json::json;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::trace::TraceLayer;

use crate::config::Config;
use crate::error::ApiError;
use crate::state::SharedState;

#[derive(Parser)]
#[command(name = "teamtak", version, about = "Self-service team management for a TAK Server")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Runs the web server and the reconciliation loop.
    Serve,
    /// Rescue: makes an account administrator (creating it if needed) and prints a one-time
    /// login code for it. Works when e-mail is down.
    GrantAdmin {
        /// E-mail address of the account.
        email: String,
    },
    /// Checks that the database, the directory and TAK Server can be reached.
    Status,
    /// Sends a test e-mail through the configured mail server and prints its answer. Works
    /// before anyone can sign in.
    SendTestMail {
        /// E-mail address of the recipient.
        email: String,
        /// Language of the e-mail.
        #[arg(long, default_value = locale::DEFAULT_LANGUAGE)]
        language: String,
    },
    /// Runs one reconciliation pass now and prints what it changed.
    Reconcile,
    /// Exits with 0 when the local server answers (container healthcheck).
    Healthcheck,
}

/// State-changing requests must carry this header. A page of another site cannot add a
/// custom header to a cross-site request, so it cannot act with a visitor's session.
const CSRF_HEADER: &str = "x-requested-with";
const CSRF_VALUE: &str = "teamtak";

async fn require_csrf_header(request: Request, next: Next) -> Response {
    let safe = matches!(*request.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    let present = request.headers().get(CSRF_HEADER).and_then(|v| v.to_str().ok()) == Some(CSRF_VALUE);
    if safe || present {
        next.run(request).await
    } else {
        ApiError::Forbidden.into_response()
    }
}

/// Largest request body the API accepts. Its requests are small JSON documents.
const MAX_BODY_BYTES: usize = 64 * 1024;
/// Largest body of an upload of map sources: one file, base64 in JSON.
const MAX_UPLOAD_BODY_BYTES: usize = teamtak_core::maps::MAX_UPLOAD_BYTES * 4 / 3 + 4096;

/// How large a request's body may be: the map sources and the team files take more than the
/// API's small JSON documents; a team file, what the settings allow.
fn body_limit(request: &Request, file_limit: u64) -> usize {
    // Inside `/api`, the path no longer carries it.
    let path = request.uri().path();
    let path = path.strip_prefix("/api").unwrap_or(path);
    let post = request.method() == Method::POST;
    let map_upload = path == "/admin/map-sources" || (path.starts_with("/teams/") && path.ends_with("/map-sources"));
    // A team's files and a mission's, and the data packages of an event (from its host team,
    // or from the administration area).
    let file_upload = (path.starts_with("/teams/") || path.starts_with("/admin/events/")) && path.ends_with("/files");
    if post && map_upload {
        MAX_UPLOAD_BODY_BYTES
    } else if post && file_upload {
        usize::try_from(file_limit).unwrap_or(usize::MAX)
    } else {
        MAX_BODY_BYTES
    }
}

/// Reads the whole request body before the handler runs. A handler that takes no body would
/// otherwise leave it unread; the connection is then closed with data pending and the proxy
/// sees a reset instead of the answer.
async fn read_whole_body(State(state): State<SharedState>, request: Request, next: Next) -> Response {
    let limit = body_limit(&request, state.file_upload_limit.load(std::sync::atomic::Ordering::Relaxed));
    let (parts, body) = request.into_parts();
    let expected = parts.headers.get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()?.parse::<usize>().ok());
    match read_body(body, limit, expected).await {
        Ok(bytes) => next.run(Request::from_parts(parts, axum::body::Body::from(bytes))).await,
        Err(()) if limit > MAX_BODY_BYTES => ApiError::FileTooLarge.into_response(),
        Err(()) => ApiError::InvalidInput.into_response(),
    }
}

/// Once a body is past its limit, what is left of it is still read, and dropped, before the
/// refusal is sent: a connection closed with data unread is reset, and Caddy, still sending the
/// rest, then answers 502 instead of the platform's 413. Up to the largest file the settings can
/// allow, for a minute at most; past either, the connection is dropped.
const DRAIN_MAX_BYTES: usize = settings::FILE_UPLOAD_MAX_MB as usize * 1_000_000;
const DRAIN_TIME: std::time::Duration = std::time::Duration::from_secs(60);

/// The whole body, or `Err` when it is larger than `limit` (read to its end, within the bounds
/// above) or broken off.
async fn read_body(body: axum::body::Body, limit: usize, expected: Option<usize>) -> Result<axum::body::Bytes, ()> {
    use axum::body::HttpBody;
    let mut body = std::pin::pin!(body);
    let mut data = Vec::with_capacity(expected.unwrap_or(0).min(limit));
    loop {
        match std::future::poll_fn(|cx| body.as_mut().poll_frame(cx)).await {
            None => return Ok(data.into()),
            Some(Err(_)) => return Err(()),
            Some(Ok(frame)) => {
                let Ok(chunk) = frame.into_data() else { continue };
                if data.len() + chunk.len() > limit {
                    break;
                }
                data.extend_from_slice(&chunk);
            }
        }
    }
    drop(data);
    let mut drained = 0usize;
    let _ = tokio::time::timeout(DRAIN_TIME, async {
        while let Some(Ok(frame)) = std::future::poll_fn(|cx| body.as_mut().poll_frame(cx)).await {
            drained += frame.data_ref().map_or(0, |chunk| chunk.len());
            if drained > DRAIN_MAX_BYTES {
                break;
            }
        }
    })
    .await;
    Err(())
}

async fn no_store(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    // Answers hold credentials and personal data: never cached.
    response.headers_mut().entry(header::CACHE_CONTROL).or_insert(HeaderValue::from_static("no-store"));
    response
}

async fn security_headers(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert("x-content-type-options", HeaderValue::from_static("nosniff"));
    headers.insert("x-frame-options", HeaderValue::from_static("DENY"));
    headers.insert("referrer-policy", HeaderValue::from_static("same-origin"));
    headers.insert(
        "content-security-policy",
        HeaderValue::from_static(
            "default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; frame-ancestors 'none'; base-uri 'self'",
        ),
    );
    response
}

fn api_router(state: SharedState) -> Router {
    Router::new()
        .route("/health", get(|| async { Json(json!({ "status": "ok" })) }))
        .route("/config", get(auth::public_config))
        .route("/auth/challenge", get(auth::challenge))
        .route("/auth/request-code", post(auth::request_code))
        .route("/auth/verify", post(auth::verify))
        .route("/auth/logout", post(auth::logout))
        .route("/me", get(auth::me).patch(auth::update_me))
        .route("/me/terms", post(terms::accept))
        .route("/teams", post(teams::request_team))
        .route("/teams/{id}", get(teams::team_detail).patch(teams::update_team).delete(teams::delete_team))
        .route("/teams/{id}/invitations", post(teams::invite))
        .route("/teams/{id}/invitations/{invitation_id}", delete(teams::cancel_invitation))
        .route("/teams/{id}/members/{account_id}", patch(teams::set_member_role).delete(teams::remove_member))
        .route("/teams/{id}/accesses", post(accesses::create_access))
        .route("/teams/{id}/devices", get(monitor::devices::team_devices))
        .route("/teams/{id}/invitable-teams", get(events::invitable_teams))
        .route("/teams/{id}/events", get(events::list_team_events).post(events::create_event))
        .route("/teams/{id}/events/{event_id}", get(events::get_team_event).patch(events::update_event))
        .route("/teams/{id}/events/{event_id}/end", post(events::end_event))
        .route("/teams/{id}/events/{event_id}/cancel", post(events::cancel_event))
        .route("/teams/{id}/events/{event_id}/teams", post(events::invite_team))
        .route("/teams/{id}/events/{event_id}/teams/{other_team_id}", delete(events::remove_team))
        .route("/teams/{id}/events/{event_id}/groups", post(events::create_group))
        .route("/teams/{id}/events/{event_id}/groups/{group_id}", patch(events::update_group).delete(events::delete_group))
        .route("/teams/{id}/events/{event_id}/placements", get(events::event_placements))
        .route("/teams/{id}/events/{event_id}/placements/teams/{other_team_id}", put(events::set_team_placement))
        .route(
            "/teams/{id}/events/{event_id}/placements/accesses/{access_id}",
            put(events::set_access_placement).delete(events::clear_access_placement),
        )
        .route("/teams/{id}/events/{event_id}/observer-writes", put(events::set_observer_writes))
        .route("/teams/{id}/events/{event_id}/streams/{stream_id}", put(events::set_stream_audience))
        .route("/teams/{id}/events/{event_id}/answer", post(events::answer_event))
        .route("/teams/{id}/events/{event_id}/leave", post(events::leave_event))
        .route("/teams/{id}/video", get(video::team_video).post(video::create_stream))
        .route("/video-streams/{id}", get(video::stream_detail).delete(video::delete_stream))
        .route("/video-streams/{id}/regenerate", post(video::regenerate_stream))
        .route("/teams/{id}/maps", get(maps::team_maps).put(maps::set_team_maps))
        .route("/teams/{id}/maps/package", get(maps::team_maps_package))
        .route("/teams/{id}/map-sources", post(maps::team_upload))
        .route("/teams/{id}/map-sources/{source_id}", delete(maps::team_remove_source))
        .route("/map-sources/{id}/check", post(maps::check_now))
        .route("/teams/{id}/files", get(files::team_files).post(files::upload))
        .route("/teams/{id}/files/{key}", delete(files::delete))
        .route("/teams/{id}/files/{key}/content", get(files::download))
        .route("/teams/{id}/missions/{mission}/files", post(files::upload_to_mission))
        .route("/teams/{id}/missions/{mission}/files/{hash}", delete(files::remove_from_mission))
        .route("/teams/{id}/missions/{mission}/files/{hash}/content", get(files::download_mission_file))
        .route("/teams/{id}/events/{event_id}/maps", get(events::event_maps).put(events::set_event_maps))
        .route("/teams/{id}/events/{event_id}/files", get(event_files::event_files).post(event_files::send_event_file))
        .route("/teams/{id}/events/{event_id}/files/{key}", delete(event_files::delete_event_file))
        .route("/teams/{id}/events/{event_id}/files/{key}/content", get(event_files::event_file_content))
        .route("/invitations/{id}/answer", post(teams::answer_invitation))
        .route("/accesses/{id}", get(accesses::access_detail).delete(accesses::delete_access))
        .route("/accesses/{id}/package/{form}", get(accesses::access_package))
        .route("/accesses/{id}/regenerate", post(accesses::regenerate_access))
        .route("/admin/teams", get(admin::list_teams).post(admin::create_virtual_team))
        .route("/admin/teams/{id}", patch(admin::update_team))
        .route("/admin/teams/{id}/decision", post(admin::decide_team))
        .route("/admin/events", get(events::admin_list_events).post(events::admin_create_event))
        .route("/admin/events/{id}", get(events::admin_get_event).patch(events::admin_update_event))
        .route("/admin/events/{id}/end", post(events::admin_end_event))
        .route("/admin/events/{id}/cancel", post(events::admin_cancel_event))
        .route("/admin/events/{id}/teams", post(events::admin_assign_team))
        .route("/admin/events/{id}/teams/{team_id}", delete(events::admin_remove_team))
        .route("/admin/events/{id}/groups", post(events::admin_create_group))
        .route("/admin/events/{id}/groups/{group_id}", patch(events::admin_update_group).delete(events::admin_delete_group))
        .route("/admin/events/{id}/placements", get(events::admin_event_placements))
        .route("/admin/events/{id}/placements/teams/{team_id}", put(events::admin_set_team_placement))
        .route(
            "/admin/events/{id}/placements/accesses/{access_id}",
            put(events::admin_set_access_placement).delete(events::admin_clear_access_placement),
        )
        .route("/admin/events/{id}/observer-writes", put(events::admin_set_observer_writes))
        .route("/admin/events/{id}/streams/{stream_id}", put(events::admin_set_stream_audience))
        .route("/admin/events/{id}/maps", get(events::admin_event_maps).put(events::admin_set_event_maps))
        .route("/admin/events/{id}/files", get(event_files::admin_event_files).post(event_files::admin_send_event_file))
        .route("/admin/events/{id}/files/{key}", delete(event_files::admin_delete_event_file))
        .route("/admin/events/{id}/files/{key}/content", get(event_files::admin_event_file_content))
        .route("/admin/map-sources", get(maps::admin_catalogue).post(maps::upload))
        .route("/admin/map-sources/suggestions", post(maps::add_suggestions))
        .route("/admin/map-sources/{id}", delete(maps::remove_source))
        .route("/admin/map-sources/{id}/region", put(maps::set_region))
        .route("/admin/accounts", get(admin::list_accounts).post(admin::invite_account))
        .route("/admin/accounts/{id}", patch(admin::update_account).delete(admin::delete_account))
        .route("/admin/reconciliation", get(admin::reconciliation))
        .route("/admin/reconciliation/run", post(admin::run_reconciliation))
        .route("/admin/monitoring", get(monitor::api::monitoring))
        .route("/admin/monitoring/history", get(monitor::api::history))
        .route("/admin/alerts/summary", get(monitor::api::alerts_summary))
        .route("/admin/devices", get(monitor::devices::admin_devices))
        .route("/admin/services/{service}/restart", post(monitor::api::restart_service))
        .route("/admin/services/{service}/update", post(monitor::api::update_service))
        .route("/admin/backups/run", post(monitor::api::run_backup))
        .route("/admin/letsencrypt/sync", post(monitor::api::letsencrypt_sync))
        .route("/admin/release/check", post(monitor::api::check_release))
        .route("/admin/settings", get(settings::get).patch(settings::update))
        .route("/admin/settings/webhook-test", post(monitor::api::webhook_test))
        .route("/admin/settings/mail-test", post(monitor::api::mail_test))
        .route("/admin/audit", get(audit::list))
        // Asked by Caddy about each request to TAK Server's administration pages.
        .route("/tak-admin/authorize", get(tak_admin::authorize))
        .fallback(|| async { ApiError::NotFound })
        // The client's address, for the audit log.
        .layer(middleware::from_fn(audit::with_request_ip))
        // The bodies are read whole and limited just below; extractors need no limit of their own.
        .layer(DefaultBodyLimit::disable())
        .layer(middleware::from_fn_with_state(state.clone(), read_whole_body))
        .layer(middleware::from_fn(require_csrf_header))
        .layer(middleware::from_fn(no_store))
        .with_state(state)
}

/// What the other services of the stack ask the platform, on its internal port: the video
/// server, about each device that wants to publish or watch. Caddy passes nothing to this
/// port, so nothing outside the stack reaches it.
fn internal_router(state: SharedState) -> Router {
    Router::new()
        .route("/internal/video/auth", post(video::authorize))
        .fallback(|| async { StatusCode::NOT_FOUND })
        .layer(middleware::from_fn_with_state(state.clone(), read_whole_body))
        .with_state(state)
}

/// The files of the web UI. A browser told nothing keeps index.html for a while on its own, so
/// after an update people went on with the previous UI: it asks each time whether the page
/// changed, and downloads it again only then. What is under /assets has a hash of its content in
/// its name, so it never changes and is kept.
fn web_router(dir: &Path) -> Router {
    let assets = Router::new().fallback_service(ServeDir::new(dir.join("assets"))).layer(middleware::from_fn(cache_hashed_files));
    Router::new()
        // A file of another version is not found, rather than answered with index.html.
        .nest("/assets", assets)
        // Single-page application: unknown paths get index.html and the UI routes them.
        .fallback_service(ServeDir::new(dir).fallback(ServeFile::new(dir.join("index.html"))))
        .layer(middleware::from_fn(revalidate))
}

async fn cache_hashed_files(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    if response.status().is_success() || response.status() == StatusCode::NOT_MODIFIED {
        response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("public, max-age=31536000, immutable"));
    }
    response
}

async fn revalidate(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    response.headers_mut().entry(header::CACHE_CONTROL).or_insert(HeaderValue::from_static("no-cache"));
    response
}

fn app(state: SharedState) -> Router {
    let web_dir = state.config.web_dir.clone();
    let router = Router::new().nest("/api", api_router(state));
    let router = match web_dir {
        Some(dir) => router.merge(web_router(&dir)),
        None => router.fallback(|| async { (StatusCode::NOT_FOUND, "web UI not bundled") }),
    };
    router.layer(middleware::from_fn(security_headers)).layer(TraceLayer::new_for_http())
}

async fn serve(config: Config) -> Result<()> {
    let listen_addr = config.listen_addr;
    let internal_addr = config.internal_listen_addr;
    let interval = config.reconcile_interval;
    let state = state::build_state(config).await?;
    tokio::spawn(reconciler::run_periodically(state.reconciler.clone(), interval));
    tokio::spawn(monitor::run_periodically(state.monitor.clone()));
    tokio::spawn(maps::run_checks_periodically(state.clone()));
    tokio::spawn(cloudtak::run_periodically(state.clone()));

    let internal = tokio::net::TcpListener::bind(internal_addr).await.with_context(|| format!("listening on {internal_addr}"))?;
    let internal_app = internal_router(state.clone());
    tokio::spawn(async move {
        if let Err(e) = axum::serve(internal, internal_app).await {
            tracing::error!(error = %e, "the internal port stopped");
        }
    });
    let listener = tokio::net::TcpListener::bind(listen_addr).await.with_context(|| format!("listening on {listen_addr}"))?;
    tracing::info!(%listen_addr, %internal_addr, video = state.video.is_some(), cloudtak = state.cloudtak.is_some(), languages = ?locale::languages(), "TeamTAK is listening");
    axum::serve(listener, app(state).into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(async {
            let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("signal handler");
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            }
        })
        .await?;
    Ok(())
}

async fn status(config: Config) -> Result<()> {
    println!("TeamTAK:    {}", monitor::release::INSTALLED);
    let db = state::connect_database(&config).await?;
    let (accounts,): (i64,) = sqlx::query_as("SELECT count(*) FROM accounts").fetch_one(&db).await?;
    println!("database:   ok ({accounts} accounts)");
    let state::Backends { directory, tak, .. } = state::build_backends(&config)?;
    let mut failed = false;
    match directory.snapshot().await {
        Ok(s) => println!("directory:  ok ({} accounts, {} groups)", s.users.len(), s.groups.len()),
        Err(e) => {
            failed = true;
            println!("directory:  FAILED: {e}");
        }
    }
    // The version alone only proves the port answers; listing certificates also proves that
    // the platform's certificate is accepted as administrator.
    let tak_version = tak.version().await;
    match &tak_version {
        Ok(v) => match tak.active_certificates().await {
            Ok(c) => println!("TAK Server: ok (version {v}, {} active client certificates)", c.len()),
            Err(e) => {
                failed = true;
                println!("TAK Server: version {v}, but the administrator API refused the platform's certificate: {e}");
            }
        },
        Err(e) => {
            failed = true;
            println!("TAK Server: FAILED: {e}");
        }
    }
    // CloudTAK is an extra: the platform works without it, and goes on trying to configure it.
    if let Some(c) = &config.cloudtak {
        let secrets = teamtak_core::secret::SecretBox::new(config.app_secret.as_bytes());
        println!("CloudTAK:   {}", cloudtak::CloudTak::new(c, &config, &secrets)?.describe().await);
    }
    // The agent is not a backend: the platform works without it, so this line never fails
    // the check. It says what the dashboard would say.
    match config.monitor.agent_url.as_deref() {
        None => println!("host agent: not configured (the server and the services are not monitored)"),
        Some(url) => match monitor::agent::AgentClient::new(url, &config.monitor.agent_token) {
            Ok(agent) => match agent.report().await {
                Ok(report) => println!("host agent: ok ({} services of this stack, {} backup archives)", report.containers.containers.len(), report.backups.files.len()),
                Err(e) => println!("host agent: NOT ANSWERING ({e}); monitoring, backups and restarts from the web UI need it"),
            },
            Err(e) => println!("host agent: NOT ANSWERING ({e})"),
        },
    }
    // What the monitoring last heard from GitHub; never a failure of the check either.
    let check = monitor::release::load(&db).await.unwrap_or_default();
    let (release, _) = monitor::release::status(config.monitor.release_repository.as_deref(), &check);
    let latest = release.latest.as_ref();
    match release.status {
        "update_available" => println!(
            "releases:   TeamTAK {} is published ({}); to update, see \"Updating TeamTAK\" in the README",
            latest.map_or("", |l| l.version.as_str()),
            latest.map_or("", |l| l.url.as_str())
        ),
        "up_to_date" => println!("releases:   up to date (latest on GitHub: {})", latest.map_or("", |l| l.version.as_str())),
        "no_release" => println!("releases:   none published yet on github.com/{}", release.repository.unwrap_or_default()),
        "off" => println!("releases:   not looked for (RELEASE_REPOSITORY=off)"),
        _ => println!("releases:   GitHub has not answered yet{}", release.error.map(|e| format!(" ({e})")).unwrap_or_default()),
    }
    // Said only when there is something to do: the version that runs is on the line above.
    let recorded = settings::load(&db).await?.values.tak_latest_known_version;
    let known = monitor::release::latest_tak_server(config.monitor.release_repository.as_deref(), &check, &recorded).version;
    if let (Some(latest), Some(installed)) = (known, tak_version.as_deref().ok().and_then(teamtak_core::versions::parse_tak_version)) {
        if latest > installed {
            println!("            TAK Server {latest} is on tak.gov; to upgrade, see \"Upgrading TAK Server\" in the README");
        }
    }
    if failed {
        bail!("at least one backend cannot be reached");
    }
    Ok(())
}

async fn send_test_mail(config: Config, to: &str, language: &str) -> Result<()> {
    if !locale::is_supported(language) {
        bail!("unknown language {language:?}; the platform has: {}", locale::languages().join(", "));
    }
    let smtp = &config.smtp;
    if smtp.host.is_empty() {
        bail!("SMTP_HOST is empty in deploy/.env: no e-mail can be sent");
    }
    let login = if smtp.username.is_empty() { "without authentication".to_string() } else { format!("as {}", smtp.username) };
    println!("Mail server: {}:{} ({}), {login}", smtp.host, smtp.port, smtp.tls.name());
    println!("Sender:      {}", smtp.from);
    // Counted like any e-mail when the database answers, so the monitoring page sees it.
    let db = match state::connect_database(&config).await {
        Ok(db) => Some(db),
        Err(e) => {
            println!("Database:    not reachable ({e:#}): the attempt is not counted");
            None
        }
    };
    let mailer = mail::Mailer::new(smtp, &config.public_url, db)?;
    mailer.send_test(to, language).await.context("the test e-mail was not sent")?;
    println!("The mail server accepted the test e-mail for {to}. Check that it arrives, spam folder included.");
    Ok(())
}

async fn healthcheck(listen_addr: SocketAddr) -> Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let target = SocketAddr::from(([127, 0, 0, 1], listen_addr.port()));
    let mut stream = tokio::time::timeout(std::time::Duration::from_secs(3), tokio::net::TcpStream::connect(target)).await??;
    stream.write_all(b"GET /api/health HTTP/1.0\r\nHost: localhost\r\n\r\n").await?;
    let mut answer = String::new();
    tokio::time::timeout(std::time::Duration::from_secs(3), stream.read_to_string(&mut answer)).await??;
    if answer.starts_with("HTTP/1.0 200") || answer.starts_with("HTTP/1.1 200") {
        Ok(())
    } else {
        bail!("unexpected answer: {}", answer.lines().next().unwrap_or(""))
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,tower_http=warn,sqlx=warn".into()),
        )
        .init();
    let cli = Cli::parse();
    if let Command::Healthcheck = cli.command {
        let addr: SocketAddr = std::env::var("LISTEN_ADDR").unwrap_or_else(|_| "0.0.0.0:8080".into()).parse()?;
        return healthcheck(addr).await;
    }
    let config = Config::from_env()?;
    match cli.command {
        Command::Serve => serve(config).await,
        Command::Status => status(config).await,
        Command::SendTestMail { email, language } => send_test_mail(config, &email, &language).await,
        Command::GrantAdmin { email } => {
            let state = state::build_state(config).await?;
            let (code, minutes) = auth::grant_admin(&state, &email).await?;
            println!("{email} is a platform administrator.");
            println!("One-time login code (valid {minutes} minutes): {code}");
            println!("Enter it on the sign-in page of {} with that e-mail address.", state.config.public_url);
            Ok(())
        }
        Command::Reconcile => {
            let state = state::build_state(config).await?;
            let report = state.reconciler.run(reconciler::Trigger::Manual).await?;
            for change in &report.changes {
                println!("{} {} {}", change.kind(), change.subject(), change.group().unwrap_or(""));
            }
            for error in &report.errors {
                println!("ERROR {error}");
            }
            for warning in &report.warnings {
                println!("WARNING {warning}");
            }
            println!("{} change(s), {} error(s)", report.changes.len(), report.errors.len());
            if report.errors.is_empty() {
                Ok(())
            } else {
                bail!("the pass ended with errors")
            }
        }
        Command::Healthcheck => unreachable!("handled above"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn read(data: &'static [u8], limit: usize) -> Result<axum::body::Bytes, ()> {
        read_body(axum::body::Body::from(data), limit, Some(data.len())).await
    }

    #[tokio::test]
    async fn a_body_within_its_limit_is_read_whole() {
        assert_eq!(read(b"", 4).await.unwrap(), &b""[..]);
        assert_eq!(read(b"abc", 4).await.unwrap(), &b"abc"[..]);
        assert_eq!(read(b"abcd", 4).await.unwrap(), &b"abcd"[..]);
    }

    #[tokio::test]
    async fn a_body_past_its_limit_is_refused() {
        assert!(read(b"abcde", 4).await.is_err());
        // A Content-Length larger than the limit reserves no more than the limit.
        assert!(read_body(axum::body::Body::from(vec![7u8; 10]), 4, Some(usize::MAX)).await.is_err());
    }

    #[tokio::test]
    async fn browsers_check_the_pages_again_and_keep_the_hashed_files() {
        let dir = std::env::temp_dir().join(format!("teamtak-web-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        std::fs::write(dir.join("index.html"), "<p>page</p>").unwrap();
        std::fs::write(dir.join("theme-init.js"), "1").unwrap();
        std::fs::write(dir.join("assets/index-abc.js"), "2").unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        // Beside the API, as in `app`: its answers keep their own header.
        let api = Router::new().route("/health", get(|| async { "ok" })).layer(middleware::from_fn(no_store));
        let router = Router::new().nest("/api", api).merge(web_router(&dir));
        tokio::spawn(async move { axum::serve(listener, router).await });
        let http = teamtak_core::public_http_client(std::time::Duration::from_secs(5)).unwrap();
        let cache = |r: &reqwest::Response| r.headers().get(header::CACHE_CONTROL).map(|v| v.to_str().unwrap().to_owned()).unwrap_or_default();

        // The pages, whatever their path, and the files whose name never changes.
        for path in ["/", "/index.html", "/teams/some-id", "/theme-init.js"] {
            let response = http.get(format!("{base}{path}")).send().await.unwrap();
            assert_eq!((response.status().as_u16(), cache(&response).as_str()), (200, "no-cache"), "{path}");
        }
        // Asked again, an unchanged page is not downloaded again.
        let modified = http.get(format!("{base}/teams/some-id")).send().await.unwrap().headers()[header::LAST_MODIFIED].clone();
        let again = http.get(format!("{base}/teams/some-id")).header(header::IF_MODIFIED_SINCE, modified).send().await.unwrap();
        assert_eq!((again.status().as_u16(), cache(&again).as_str()), (304, "no-cache"));

        let asset = http.get(format!("{base}/assets/index-abc.js")).send().await.unwrap();
        assert_eq!((asset.status().as_u16(), cache(&asset).as_str()), (200, "public, max-age=31536000, immutable"));
        // A file of another version is missing: neither index.html in its place, nor kept.
        let missing = http.get(format!("{base}/assets/index-old.js")).send().await.unwrap();
        assert_eq!((missing.status().as_u16(), cache(&missing).as_str()), (404, "no-cache"));

        let api = http.get(format!("{base}/api/health")).send().await.unwrap();
        assert_eq!((api.status().as_u16(), cache(&api).as_str()), (200, "no-store"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn uploads_get_their_own_limits() {
        let request = |method: Method, path: &str| Request::builder().method(method).uri(path).body(axum::body::Body::empty()).unwrap();
        assert_eq!(body_limit(&request(Method::POST, "/api/teams/x/files"), 5_000_000), 5_000_000);
        assert_eq!(body_limit(&request(Method::POST, "/api/teams/x/events/y/files?name=a.zip"), 5_000_000), 5_000_000);
        assert_eq!(body_limit(&request(Method::POST, "/api/admin/events/y/files"), 5_000_000), 5_000_000);
        assert_eq!(body_limit(&request(Method::POST, "/api/admin/events/y/groups"), 5_000_000), MAX_BODY_BYTES);
        assert_eq!(body_limit(&request(Method::POST, "/api/admin/map-sources"), 5_000_000), MAX_UPLOAD_BODY_BYTES);
        assert_eq!(body_limit(&request(Method::POST, "/api/auth/request-code"), 5_000_000), MAX_BODY_BYTES);
        assert_eq!(body_limit(&request(Method::GET, "/api/teams/x/files"), 5_000_000), MAX_BODY_BYTES);
    }
}
