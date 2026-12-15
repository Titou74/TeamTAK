//! Integration tests of CloudTAK against the real stack: the username and password of an access
//! open it, its sessions are closed when the access is regenerated or removed, and nobody configures
//! it from outside.
//!
//! Like the other suites they need the stack in local mode (`./install.sh --local`) and are
//! ignored by a plain `cargo test`; run them with `scripts/test-integration.sh`. Without
//! CloudTAK (`CLOUDTAK=off`), only what the platform then says is checked.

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

    /// Signs in on CloudTAK's page, with what the platform shows of an access.
    async fn sign_in(&self, credentials: &Value) -> (u16, Value) {
        let body = json!({ "username": credentials["username"], "password": credentials["password"] });
        self.call("POST", "/api/login", None, Some(body)).await
    }

    async fn signed_in(&self, credentials: &Value) -> Value {
        let (status, session) = self.sign_in(credentials).await;
        assert_eq!((status, &session["email"]), (200, &credentials["username"]), "{session}");
        session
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

/// The username and password of an access, as its dialog shows them.
async fn credentials(session: &Session, access: &str) -> Value {
    session.get(&format!("/accesses/{access}")).await.ok()
}

#[tokio::test]
#[ignore = "needs the running stack"]
async fn the_platform_says_whether_cloudtak_is_installed() {
    let address = cloudtak_url().map_or(Value::Null, Value::String);
    let admin = Session::admin().await;
    let member = Session::new_account("cloudtak").await;
    for session in [&admin, &member] {
        assert_eq!(session.get("/me").await.ok()["cloudtak_url"], address, "what the team pages link to");
    }
    let shown = admin.get("/admin/monitoring").await.ok()["cloudtak"].clone();
    if address.is_null() {
        assert_eq!(shown, Value::Null);
        return;
    }
    assert_eq!((&shown["url"], shown["status"]["ready"].as_bool()), (&address, Some(true)), "{shown}");
    assert!(shown["status"]["version"].as_str().is_some_and(|v| v.starts_with(char::is_numeric)), "{shown}");
}

#[tokio::test]
#[ignore = "needs the running stack"]
async fn an_access_signs_in_to_cloudtak_in_its_teams_channel() {
    let Some(base) = cloudtak_url() else { return };
    let browser = Browser::new(&base);
    let admin = Session::admin().await;
    let alpha = approved_team(&admin, "shared", 6).await;
    let member = add_member(&alpha).await;
    let shared = create_access(&alpha.leader, &alpha.id, json!({ "kind": "shared" })).await;

    // What the platform shows a member of the team's access opens CloudTAK, in the team's channel
    // and no other.
    let shown = credentials(&member, &shared).await;
    let session = browser.signed_in(&shown).await;
    assert_eq!(session["access"], "user", "nobody administers CloudTAK with an access");
    assert_eq!(browser.channels(&session).await, vec![alpha.slug.clone()]);
    // What its pages do to stay signed in.
    let (status, renewed) =
        browser.call("POST", "/api/login/refresh", None, Some(json!({ "refresh": session["refresh"] }))).await;
    assert_eq!((status, &renewed["email"]), (200, &session["email"]), "{renewed}");
    let (status, body) = browser.sign_in(&json!({ "username": shown["username"], "password": "wrong" })).await;
    assert!((400..500).contains(&status), "{status} {body}");

    // Somebody in two teams has two accounts, each in its own channel.
    let bravo = approved_team(&admin, "individual", 6).await;
    bravo.leader.post(&format!("/teams/{}/invitations", bravo.id), json!({ "email": member.email })).await.ok();
    let invitation = member.get("/me").await.ok()["invitations"][0]["id"].as_str().unwrap().to_string();
    member.post(&format!("/invitations/{invitation}/answer"), json!({ "accept": true })).await.ok();
    let own = create_access(&member, &bravo.id, json!({ "kind": "individual" })).await;
    let elsewhere = browser.signed_in(&credentials(&member, &own).await).await;
    assert_ne!(elsewhere["email"], session["email"]);
    assert_eq!(browser.channels(&elsewhere).await, vec![bravo.slug.clone()]);

    // The mobile application calls CloudTAK from an address of its own, before any sign-in.
    let (status, version) = browser.call("GET", "/api", None, None).await;
    assert!(status == 200 && version["version"].is_string(), "{version}");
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
    let old = credentials(&team.leader, &shared).await;
    let kept = browser.signed_in(&old).await;
    assert!(browser.accepts(&kept).await);
    // Not a token for a script, which nothing would take back.
    for path in ["/api/profile/token", "/api/profile/token/", "/API/profile//token"] {
        let (status, body) = browser.call("POST", path, kept["token"].as_str(), Some(json!({ "name": "script" }))).await;
        assert_eq!(status, 403, "{path}: {body}");
    }

    team.leader.post(&format!("/accesses/{shared}/regenerate"), json!({})).await.ok();
    // The one who stays signs in again at once, with the new password: a valid certificate is
    // back behind the username, which must not bring the old session back.
    let fresh = browser.signed_in(&credentials(&team.leader, &shared).await).await;
    assert_eq!(fresh["email"], kept["email"]);
    assert!(browser.accepts(&fresh).await, "the new session works");
    assert_eq!(browser.channels(&fresh).await, vec![team.slug.clone()]);
    assert!(!browser.accepts(&kept).await, "the old one does not");
    let (status, _) = browser.call("POST", "/api/login/refresh", None, Some(json!({ "refresh": kept["refresh"] }))).await;
    assert_eq!(status, 401, "nor can it be renewed");
    assert_ne!(browser.sign_in(&old).await.0, 200, "nor the old password used again");

    // Removed: nothing is left of the user in CloudTAK, within the next look of the platform.
    let last = credentials(&team.leader, &shared).await;
    team.leader.delete(&format!("/accesses/{shared}")).await.ok();
    let deadline = Instant::now() + Duration::from_secs(90);
    while browser.accepts(&fresh).await {
        assert!(Instant::now() < deadline, "the session of a removed access still works");
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    assert_ne!(browser.sign_in(&last).await.0, 200);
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
    let session = browser.signed_in(&credentials(&team.leader, &shared).await).await;
    let (status, maps) = browser.call("GET", "/api/basemap?limit=100", session["token"].as_str(), None).await;
    assert_eq!(status, 200, "{maps}");
    let names: Vec<&str> = maps["items"].as_array().unwrap().iter().map(|m| m["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"IGN - Plan IGN") && names.contains(&"OpenTopoMap"), "{names:?}");
    assert!(!names.iter().any(|n| n.contains("Google")), "{names:?}");
}
