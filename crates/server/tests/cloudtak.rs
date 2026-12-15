//! Integration tests of CloudTAK against the real stack: opened from a team's page with the
//! access a person chooses, cut when that access is regenerated or removed, and closed to
//! whoever would configure it from outside.
//!
//! Like the other suites they need the stack in local mode (`./install.sh --local`) and are
//! ignored by a plain `cargo test`; run them with `scripts/test-integration.sh`. Without
//! CloudTAK (`CLOUDTAK=off`), only what the platform then says is checked.
//!
//! What a browser does with the session (`src/cloudtak/open.js`) is checked by hand at each
//! version of CloudTAK: docs/testing.md.

mod common;

use std::net::{Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};

use common::*;
use serde_json::{json, Value};

/// CloudTAK's address, when it is installed.
fn cloudtak_url() -> Option<String> {
    let on = env().get("CLOUDTAK").is_some_and(|v| v == "on");
    if !on {
        eprintln!("CLOUDTAK=off: nothing to open");
    }
    on.then(|| setting("CLOUDTAK_URL").trim_end_matches('/').to_string())
}

/// A browser on CloudTAK's address.
struct Browser {
    http: reqwest::Client,
    base: String,
}

impl Browser {
    fn new(base: &str) -> Self {
        install_crypto();
        // Names under .localhost are this machine: browsers know, resolvers not always.
        let (host, port) = base.split_once("://").unwrap().1.rsplit_once(':').expect("local mode: an address with a port");
        let here = SocketAddr::from((Ipv4Addr::LOCALHOST, port.parse().unwrap()));
        let http = reqwest::Client::builder()
            .resolve(host, here)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(60))
            .build()
            .unwrap();
        Self { http, base: base.to_string() }
    }

    async fn call(&self, method: &str, path: &str, token: Option<&str>, body: Option<Value>) -> (u16, Value) {
        let mut request =
            self.http.request(method.parse().unwrap(), format!("{}{path}", self.base)).header("X-Requested-With", "teamtak");
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap_or_else(|e| panic!("CloudTAK at {}: {e}", self.base));
        let status = response.status().as_u16();
        let text = response.text().await.unwrap_or_default();
        (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
    }

    /// Follows the address the platform gave: trades its code for the session, like the
    /// hand-over page.
    async fn arrive(&self, url: &str) -> Value {
        let (status, session) = self.trade(url).await;
        assert_eq!(status, 200, "{session}");
        session
    }

    async fn trade(&self, url: &str) -> (u16, Value) {
        let code = url.split_once('#').expect("a code after the #").1;
        self.call("POST", "/teamtak/session", None, Some(json!({ "code": code }))).await
    }

    /// Whether CloudTAK still takes a session's token.
    async fn accepts(&self, session: &Value) -> bool {
        let (status, body) = self.call("GET", "/api/login", session["token"].as_str(), None).await;
        assert!(matches!(status, 200 | 401), "{status} {body}");
        status == 200
    }

    /// The TAK groups CloudTAK sees with a session: the channels of its map.
    async fn channels(&self, session: &Value) -> Vec<String> {
        let (status, body) = self.call("GET", "/api/marti/group?useCache=true", session["token"].as_str(), None).await;
        assert_eq!(status, 200, "{body}");
        let mut names: Vec<String> =
            body["data"].as_array().unwrap().iter().map(|g| g["name"].as_str().unwrap().to_string()).collect();
        names.sort();
        names.dedup();
        names
    }
}

async fn open(session: &Session, access: &str) -> String {
    session.post(&format!("/accesses/{access}/cloudtak"), json!({})).await.ok()["url"].as_str().unwrap().to_string()
}

#[tokio::test]
#[ignore = "needs the running stack"]
async fn the_platform_says_whether_cloudtak_is_installed() {
    let installed = env().get("CLOUDTAK").is_some_and(|v| v == "on");
    let admin = Session::admin().await;
    assert_eq!(admin.get("/me").await.ok()["cloudtak"], installed, "the team pages offer it only then");
    let shown = admin.get("/admin/monitoring").await.ok()["cloudtak"].clone();
    if installed {
        assert_eq!(
            (shown["url"].as_str(), shown["status"]["ready"].as_bool()),
            (Some(setting("CLOUDTAK_URL")), Some(true)),
            "{shown}"
        );
        assert!(shown["status"]["version"].as_str().is_some_and(|v| v.starts_with(char::is_numeric)), "{shown}");
        return;
    }
    assert_eq!(shown, Value::Null);
    let team = approved_team(&admin, "shared", 3).await;
    let access = create_access(&team.leader, &team.id, json!({ "kind": "shared" })).await;
    team.leader.post(&format!("/accesses/{access}/cloudtak"), json!({})).await.expect_error(409, "cloudtak_off");
    Session::anonymous().get("/cloudtak/open").await.expect_error(404, "not_found");
}

#[tokio::test]
#[ignore = "needs the running stack"]
async fn cloudtak_opens_with_the_access_a_member_chooses() {
    let Some(base) = cloudtak_url() else { return };
    let browser = Browser::new(&base);
    let admin = Session::admin().await;
    let alpha = approved_team(&admin, "shared", 6).await;
    let member = add_member(&alpha).await;
    let shared = create_access(&alpha.leader, &alpha.id, json!({ "kind": "shared" })).await;
    let guest = create_access(&alpha.leader, &alpha.id, json!({ "kind": "external", "label": "Guest" })).await;

    // A member opens CloudTAK with the team's access, and lands signed in as that access, in
    // the team's channel. No password anywhere in what the browser gets.
    let answer = member.post(&format!("/accesses/{shared}/cloudtak"), json!({})).await.ok();
    let url = answer["url"].as_str().unwrap().to_string();
    assert!(url.starts_with(&format!("{base}/teamtak/open?lang=en#")), "{url}");
    let (status, page) = browser.call("GET", "/teamtak/open?lang=fr", None, None).await;
    assert!(status == 200 && page.as_str().unwrap().contains("Ouverture de CloudTAK"), "{page}");
    let (status, script) = browser.call("GET", "/teamtak/open.js", None, None).await;
    assert!(status == 200 && script.as_str().unwrap().contains("CapacitorStorage."), "{script}");
    let session = browser.arrive(&url).await;
    let username = member.get(&format!("/accesses/{shared}")).await.ok();
    assert_eq!(session["email"], username["username"]);
    assert!(!answer.to_string().contains(username["password"].as_str().unwrap()));
    assert!(browser.accepts(&session).await);
    assert_eq!(browser.channels(&session).await, vec![alpha.slug.clone()]);
    // What CloudTAK's pages do with it on arrival: a new pair of tokens.
    let (status, renewed) =
        browser.call("POST", "/api/login/refresh", None, Some(json!({ "refresh": session["refresh"] }))).await;
    assert_eq!((status, &renewed["email"]), (200, &session["email"]), "{renewed}");

    // The address serves once.
    assert_eq!(browser.trade(&url).await.0, 404);
    assert_eq!(browser.trade(&format!("{base}/teamtak/open#made-up")).await.0, 404);

    // The rule is the one of "Connect": a member has no say on a guest's access, the leader does,
    // and nobody from another team.
    member.post(&format!("/accesses/{guest}/cloudtak"), json!({})).await.expect_error(404, "not_found");
    let bravo = approved_team(&admin, "individual", 6).await;
    bravo.leader.post(&format!("/accesses/{shared}/cloudtak"), json!({})).await.expect_error(404, "not_found");
    Session::anonymous().post(&format!("/accesses/{shared}/cloudtak"), json!({})).await.expect_error(401, "unauthenticated");
    let as_guest = browser.arrive(&open(&alpha.leader, &guest).await).await;
    assert_ne!(as_guest["email"], session["email"]);

    // Somebody in two teams goes from one account to the other, each in its own channel.
    bravo.leader.post(&format!("/teams/{}/invitations", bravo.id), json!({ "email": member.email })).await.ok();
    let invitation = member.get("/me").await.ok()["invitations"][0]["id"].as_str().unwrap().to_string();
    member.post(&format!("/invitations/{invitation}/answer"), json!({ "accept": true })).await.ok();
    let own = create_access(&member, &bravo.id, json!({ "kind": "individual" })).await;
    let elsewhere = browser.arrive(&open(&member, &own).await).await;
    assert_ne!(elsewhere["email"], session["email"]);
    assert_eq!(browser.channels(&elsewhere).await, vec![bravo.slug.clone()]);

    // Recorded, like credentials shown.
    let log = admin.get(&format!("/admin/audit?action=access_opened_in_cloudtak&actor={}", member.email)).await.ok();
    assert_eq!(log["entries"].as_array().unwrap().len(), 2, "{log}");

    // A suspended team opens nothing.
    admin.patch(&format!("/admin/teams/{}", alpha.id), json!({ "suspended": true })).await.ok();
    member.post(&format!("/accesses/{shared}/cloudtak"), json!({})).await.expect_error(409, "team_not_active");
}

#[tokio::test]
#[ignore = "needs the running stack"]
async fn regenerating_or_removing_an_access_closes_what_was_opened_with_it() {
    let Some(base) = cloudtak_url() else { return };
    let browser = Browser::new(&base);
    let admin = Session::admin().await;
    let team = approved_team(&admin, "shared", 6).await;
    let shared = create_access(&team.leader, &team.id, json!({ "kind": "shared" })).await;

    // Somebody who leaves the team keeps a session.
    let kept = browser.arrive(&open(&team.leader, &shared).await).await;
    assert!(browser.accepts(&kept).await);
    // Not a token for a script, which nothing would take back.
    for path in ["/api/profile/token", "/api/profile/token/", "/API/profile//token"] {
        let (status, body) = browser.call("POST", path, kept["token"].as_str(), Some(json!({ "name": "script" }))).await;
        assert_eq!(status, 403, "{path}: {body}");
    }

    team.leader.post(&format!("/accesses/{shared}/regenerate"), json!({})).await.ok();
    // The one who stays opens CloudTAK again, with the new password they never see: a valid
    // certificate is back behind the username, which must not bring the old session back.
    let fresh = browser.arrive(&open(&team.leader, &shared).await).await;
    assert_eq!(fresh["email"], kept["email"]);
    assert!(browser.accepts(&fresh).await, "the new session works");
    assert_eq!(browser.channels(&fresh).await, vec![team.slug.clone()]);
    assert!(!browser.accepts(&kept).await, "the old one does not");
    let (status, _) = browser.call("POST", "/api/login/refresh", None, Some(json!({ "refresh": kept["refresh"] }))).await;
    assert_eq!(status, 401, "nor can it be renewed");

    // Removed: nothing is left of the user in CloudTAK, within the next look of the platform.
    team.leader.delete(&format!("/accesses/{shared}")).await.ok();
    let deadline = Instant::now() + Duration::from_secs(90);
    while browser.accepts(&fresh).await {
        assert!(Instant::now() < deadline, "the session of a removed access still works");
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    team.leader.post(&format!("/accesses/{shared}/cloudtak"), json!({})).await.expect_error(404, "not_found");
}

#[tokio::test]
#[ignore = "needs the running stack"]
async fn nobody_configures_cloudtak_from_outside() {
    let Some(base) = cloudtak_url() else { return };
    let browser = Browser::new(&base);
    // Configured by the platform: it asks for a session.
    assert_eq!(browser.call("GET", "/api/server", None, None).await.0, 401);
    // And its connection to TAK Server is out of reach, however the path is written.
    let takeover = json!({ "url": "ssl://evil.example.org:8089", "api": "https://evil.example.org", "webtak": "https://evil.example.org", "username": "x", "password": "x" });
    for path in
        ["/api/server", "/api/server/", "/api//server", "/API/Server", "/api/%73erver", "/api/./server", "/api/server?x=1"]
    {
        let (status, body) = browser.call("PATCH", path, None, Some(takeover.clone())).await;
        assert_eq!(status, 403, "{path}: {body}");
        assert_ne!(body["message"], "No Auth Present", "{path} reached CloudTAK");
    }

    // What it administers CloudTAK with belongs to no access, and the reconciliation leaves it.
    let admin = Session::admin().await;
    admin.post("/admin/reconciliation/run", json!({})).await.ok();
    assert!(ldap_user_exists("teamtak-cloudtak"));
    assert!(ldap_member_of("teamtak-cloudtak").is_empty(), "it is in no channel");
    let (ok, status) = compose_exec("app", &["teamtak", "status"], None);
    assert!(ok && status.contains("CloudTAK:   ok"), "{status}");

    // Google's base maps, which come with CloudTAK, gave way to the platform's suggestions.
    let team = approved_team(&admin, "shared", 3).await;
    let shared = create_access(&team.leader, &team.id, json!({ "kind": "shared" })).await;
    let session = browser.arrive(&open(&team.leader, &shared).await).await;
    let (status, maps) = browser.call("GET", "/api/basemap?limit=100", session["token"].as_str(), None).await;
    assert_eq!(status, 200, "{maps}");
    let names: Vec<&str> = maps["items"].as_array().unwrap().iter().map(|m| m["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"IGN - Plan IGN") && names.contains(&"OpenTopoMap"), "{names:?}");
    assert!(!names.iter().any(|n| n.contains("Google")), "{names:?}");
}
