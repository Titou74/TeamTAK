#!/usr/bin/env python3
"""Event groups and observers, step A (docs/PLAN.md) — directions of TAK groups from LDAP.

TAK Server's LdapAuthenticator (default readGroupSuffix / writeGroupSuffix, no CoreConfig
change) is expected to turn the LDAP group `cn=X` into the TAK group X in both directions,
`cn=X_READ` into X OUT only (receives, is not seen) and `cn=X_WRITE` into X IN only (is
seen, receives nothing). Checked here on the running stack:

  1. who receives whose position: a and d in X, b in X_READ, c in X_WRITE;
  2. what the API says of each session's groups (subscriptions/all, groups/all): the JSON
     the platform will compare sessions on;
  3. chat from and to an OUT-only member;
  4. an open session moved from X to X_READ and back by a group refresh, without a cut;
  5. an observer: an open session moved from its team to team_READ + X_READ + Y_READ;
  6. what OUT-only and IN-only members get of a video feed, a device profile, a file and
     a mission of the group, and what a player can learn of an observer through the API;
  7. a 48-character group name (Y), its 53-character `_READ` and a 61-character profile;
  8. the observer of the rule of 2026-11-30: an account in cn=<team>, cn=X_READ and cn=Y_READ,
     seen by its team alone, which switches its team's channel off as ATAK's Channels tool
     does (PUT /Marti/api/groups/active), then back on.

Lines starting with "finding:" record behaviour the plan did not predict; they are checks
too, so that a later TAK Server version that behaves differently makes this script fail.

For the check on a real ATAK (its Channels tool), `--phone 1` keeps a scene running until
Ctrl-C: the account t9-phone is a member of its team and of Y (48 characters), and watches
X through cn=X_READ; simulated devices a (X), y (Y) and t (team) send positions and say
whether they receive the phone, and b watches the team through cn=team_READ (the phone
must not show it). `--phone 2` makes the phone an observer of all three. `--phone off`
removes the groups.
"""
import io
import json
import uuid
import zipfile
from urllib.parse import quote

from taklib import *
from taklib import _iso

X = "evt-t9-blue"
Y = "evt-exercise-mountain-rescue-261130-red-force-12"   # event part 24, date, group part 12
TEAM = "t9-team"
GROUPS = [X, f"{X}_READ", f"{X}_WRITE", Y, f"{Y}_READ", TEAM, f"{TEAM}_READ"]
USERS = ["t9-a", "t9-b", "t9-c", "t9-d", "t9-y", "t9-t", "t9-obs"]
RUN = uuid.uuid4().hex[:8]          # names of what this run stores in TAK Server
SETTLE = 8                          # seconds for a change of groups to show in the streams


# --------------------------------------------------------------------------- helpers

def refresh(*users: str) -> None:
    """What the platform does after each LDAP write (TakServer::refresh_groups)."""
    for u in users:
        api("GET", f"/Marti/api/groups/update/{u}")


def identity(user: str) -> tuple:
    return (CLIENTS / user / "client.pem", CLIENTS / user / "client.key", None)


def matrix(clients: dict[str, TakClient], window: float = 5.0) -> dict[str, set[str]]:
    """receiver → the senders whose positions it received during the last `window` seconds."""
    since = time.time() - window
    return {r: {s for s, sender in clients.items() if s != r and receiver.received_from(sender, since)}
            for r, receiver in clients.items()}


def show_matrix(m: dict[str, set[str]]) -> None:
    for r, senders in m.items():
        print(f"   {r:7s} receives: {', '.join(sorted(senders)) or '-'}")


def seen_by(m: dict[str, set[str]], who: str) -> set[str]:
    return {r for r, senders in m.items() if who in senders}


def session_groups(callsign: str) -> list[tuple[str, str]] | None:
    for s in subscriptions():
        if s.get("callsign") == callsign:
            return sorted((g["name"], g["direction"]) for g in s["groups"])
    return None


def session_uid(callsign: str) -> str | None:
    return next((s.get("subscriptionUid") for s in subscriptions() if s.get("callsign") == callsign), None)


def my_groups(user: str, query: str = "") -> list[dict]:
    st, data = api("GET", f"/Marti/api/groups/all{query}", cert=identity(user))
    return data.get("data", []) if st == 200 and isinstance(data, dict) else [{"http": st}]


def directions(groups: list[dict]) -> list[tuple[str, str]]:
    return sorted((g.get("name", "?"), g.get("direction", "?")) for g in groups)


def chat(sender: TakClient, text: str, to: TakClient | None = None) -> str:
    """Sends a GeoChat message as ATAK writes it: to everyone, or to one callsign."""
    now = datetime.now(timezone.utc)
    room = to.callsign if to else "All Chat Rooms"
    room_uid = to.uid if to else "All Chat Rooms"
    msg = uuid.uuid4().hex
    uid = f"GeoChat.{sender.uid}.{room_uid}.{msg}"
    dest = f'<marti><dest callsign="{to.callsign}"/></marti>' if to else ""
    sender.send(
        f'<event version="2.0" uid="{uid}" type="b-t-f" how="h-g-i-g-o" time="{_iso(now)}" start="{_iso(now)}" '
        f'stale="{_iso(now + timedelta(days=1))}"><point lat="45.9" lon="6.1" hae="450" ce="10" le="10"/><detail>'
        f'<__chat parent="RootContactGroup" groupOwner="false" messageId="{msg}" chatroom="{room}" id="{room_uid}" '
        f'senderCallsign="{sender.callsign}"><chatgrp uid0="{sender.uid}" uid1="{room_uid}" id="{room_uid}"/></__chat>'
        f'<link uid="{sender.uid}" type="a-f-G-U-C" relation="p-p"/>'
        f'<remarks source="BAO.F.ATAK.{sender.uid}" to="{room_uid}" time="{_iso(now)}">{text}</remarks>'
        f'{dest}</detail></event>')
    return uid


def package_names(body: bytes) -> set[str]:
    """Names of the files of a data package (directories and manifest dropped)."""
    try:
        with zipfile.ZipFile(io.BytesIO(body)) as z:
            return {i.filename.rsplit("/", 1)[-1] for i in z.infolist()
                    if not i.is_dir() and not i.filename.startswith("MANIFEST/")}
    except zipfile.BadZipFile:
        return set()


def profile_id(name: str) -> int | None:
    _, data = api("GET", "/Marti/api/device/profile")
    return next((p["id"] for p in (data.get("data") or []) if p.get("name") == name), None)


def make_profile(name: str, group: str, kind: str, file_name: str) -> int | None:
    """A device profile as the platform makes one: created for a group, one file, a type."""
    st, _ = api("POST", f"/Marti/api/device/profile/{quote(name)}?group={quote(group)}")
    pid = profile_id(name)
    st2, _ = http("PUT", 8443, f"/Marti/api/device/profile/{quote(name)}/file?filename={quote(file_name)}", cert=ADMIN,
                  body=f"<customMapSource><name>{name}</name></customMapSource>".encode(),
                  headers={"Content-Type": "application/octet-stream"})
    st3, _ = api("PUT", f"/Marti/api/device/profile/{quote(name)}",
                 body={"id": pid, "name": name, "active": True, "type": kind, "tool": None, "groups": [group]})
    print(f"   profile {name} ({len(name)} characters, {kind}, group {group}): create {st}, file {st2}, set {st3}, id {pid}")
    return pid if (st, st2, st3) == (201, 200, 200) else None


def on_connect(user: str, client: TakClient) -> set[str]:
    """Files TAK Server hands a connected device that asks for its profiles, as ATAK does."""
    st, body = http("GET", 8443, f"/Marti/api/device/profile/connection?syncSecago=-1&clientUid={quote(client.uid)}",
                    cert=identity(user))
    return package_names(body) if st == 200 else set()


def on_enrollment(user: str) -> set[str]:
    """Files TAK Server hands a device that enrolls with this username and its password."""
    st, body = http("GET", 8446, f"/Marti/api/tls/profile/enrollment?clientUid=enroll-{user}", basic=(user, USER_PW))
    return package_names(body) if st == 200 else set()


def upload(name: str, data: bytes, *, groups: list[str] | None = None, cert: tuple = ADMIN) -> tuple[int, str | None]:
    """POST /Marti/sync/missionupload, as the platform does (`Groups`, capital G)."""
    query = f"filename={quote(name)}&creatorUid=t9&keyword=t9&mimetype=text/plain"
    query += "".join(f"&Groups={quote(g)}" for g in groups or [])
    boundary = "t9" + uuid.uuid4().hex
    body = (f'--{boundary}\r\nContent-Disposition: form-data; name="assetfile"; filename="{name}"\r\n'
            f"Content-Type: text/plain\r\n\r\n").encode() + data + f"\r\n--{boundary}--\r\n".encode()
    st, raw = http("POST", 8443, f"/Marti/sync/missionupload?{query}", cert=cert, body=body,
                   headers={"Content-Type": f"multipart/form-data; boundary={boundary}"})
    m = re.search(r"hash=([0-9a-fA-F]{64})", raw.decode(errors="replace"))
    return st, m.group(1).lower() if m else None


def listed_files(user: str) -> set[str]:
    st, data = api("GET", "/Marti/sync/search", cert=identity(user))
    return {r.get("Hash", "").lower() for r in data.get("results", [])} if st == 200 and isinstance(data, dict) else set()


def can_download(user: str, file_hash: str) -> int:
    return http("GET", 8443, f"/Marti/sync/content?hash={file_hash}", cert=identity(user))[0]


def file_groups(file_hash: str) -> str | None:
    _, data = api("GET", "/Marti/api/files/metadata?page=0&limit=100000")
    return next((str(r.get("Groups")) for r in (data.get("data") or []) if str(r.get("Hash", "")).lower() == file_hash), None)


def listed_feeds(user: str) -> set[str]:
    st, data = api("GET", "/Marti/api/video", cert=identity(user))
    return {c.get("uuid") for c in data.get("videoConnections") or []} if st == 200 and isinstance(data, dict) else set()


def listed_missions(user: str) -> set[str]:
    st, data = api("GET", "/Marti/api/missions?passwordProtected=true&defaultRole=true", cert=identity(user))
    return {m.get("name") for m in data.get("data") or []} if st == 200 and isinstance(data, dict) else set()


def table(title: str, rows: dict[str, object]) -> None:
    print(f"   {title}")
    for who, what in rows.items():
        print(f"      {who:7s} {what}")


# --------------------------------------------------------------------------- scene for a real ATAK

def phone_scene(stage: str) -> None:
    phone = "t9-phone"
    if stage == "off":
        for g in GROUPS:
            ldap_set_group(g, [])
        refresh(phone)
        return
    sims = ["t9-a", "t9-y", "t9-t", "t9-b"]
    for u in sims + [phone]:
        ldap_ensure_user(u)
    member = {"1": {X: ["t9-a"], f"{X}_READ": [phone], Y: ["t9-y", phone], TEAM: ["t9-t", phone], f"{TEAM}_READ": ["t9-b"]},
              "2": {X: ["t9-a"], f"{X}_READ": [phone], Y: ["t9-y"], f"{Y}_READ": [phone], TEAM: ["t9-t"],
                    f"{TEAM}_READ": [phone, "t9-b"]}}[stage]
    for g in GROUPS:
        ldap_set_group(g, member.get(g, []))
    refresh(phone, *sims)
    clients = {u: connect_user(u) for u in sims}
    print(f"scene {stage}: {phone} is in " + ", ".join(f"cn={g}" for g, users in member.items() if phone in users))
    try:
        while True:
            time.sleep(5)
            since = time.time() - 5
            groups = [sorted((g["name"], g["direction"]) for g in s["groups"]) for s in subscriptions() if s.get("username") == phone]
            seen = {u: sorted({uid for ts, uid, ty, _ in cl.events if ts >= since and not uid.startswith("SPIKE-")}) for u, cl in clients.items()}
            log(f"phone sessions: {groups or 'not connected'} — events from other devices received by the simulated ones: {seen}")
    except KeyboardInterrupt:
        pass
    finally:
        for cl in clients.values():
            cl.close()


if "--phone" in sys.argv:
    phone_scene(sys.argv[sys.argv.index("--phone") + 1])
    sys.exit(0)

# --------------------------------------------------------------------------- start state

assert len(Y) == 48, len(Y)
print(f"X = {X}\nY = {Y} ({len(Y)} characters, its _READ group {len(Y) + 5})\nteam = {TEAM}\n")
for u in USERS:
    ldap_ensure_user(u)
start = {X: ["t9-a", "t9-d"], f"{X}_READ": ["t9-b"], f"{X}_WRITE": ["t9-c"], Y: ["t9-y"], TEAM: ["t9-t", "t9-obs"]}
for g in GROUPS:
    ldap_set_group(g, start.get(g, []))
refresh(*USERS)

out = ldap_search(f"ou=Group,{BASE_DN}", f"(|(cn={Y})(cn={Y}_READ))", ["cn"])
check(f"cn: {Y}\n" in out, f"the directory takes a group whose cn has {len(Y)} characters")

c = {u.removeprefix("t9-"): connect_user(u) for u in USERS}
a, b, cw, d, y, t, obs = (c[k] for k in ("a", "b", "c", "d", "y", "t", "obs"))
time.sleep(SETTLE)

print("\n== 1. Routing: a, d in X; b in X_READ; c in X_WRITE; y in Y; t, obs in the team")
m = matrix(c)
show_matrix(m)
check(m["a"] == {"c", "d"} and m["d"] == {"a", "c"}, "a and d (cn=X) see each other and c")
check(m["b"] == {"a", "c", "d"}, "b (cn=X_READ) receives every member that sends: a, c, d")
check(seen_by(m, "b") == set(), "nobody receives b: an OUT-only member is not seen")
check(m["c"] == set(), "c (cn=X_WRITE) receives nothing")
check(seen_by(m, "c") == {"a", "b", "d"}, "c is seen by a, d and b: an IN-only member is seen")
check(m["y"] == set() and seen_by(m, "y") == set() and m["t"] == {"obs"} and m["obs"] == {"t"},
      "the other groups stay apart (y alone in Y; t and obs see each other in the team)")

print("\n== 2. What the API says of each session's groups")
subs = {s.get("callsign"): s for s in subscriptions()}
print("   one element of GET /Marti/api/subscriptions/all (a), as TAK Server writes it:")
print("      " + json.dumps(subs.get("t9-a"), indent=1, sort_keys=True).replace("\n", "\n      "))
got = {u: session_groups(u) for u in USERS}
table("groups of each session in subscriptions/all, as (name, direction):", got)
check(got["t9-a"] == [(X, "IN"), (X, "OUT")], "a: one element per direction, X IN and X OUT")
check(got["t9-b"] == [(X, "OUT")], "b: X OUT only")
check(got["t9-c"] == [(X, "IN")], "c: X IN only")
check(got["t9-y"] == [(Y, "IN"), (Y, "OUT")], "y: the 48-character name is given whole")
extra_keys = sorted({k for s in subs.values() for g in s["groups"] for k in g})
print(f"   keys of a group element: {extra_keys}")

print("\n   GET /Marti/api/groups/all with each account's certificate (what ATAK's Channels tool reads):")
print("      b, whole answer: " + json.dumps(my_groups("t9-b")))
cached = {u: directions(my_groups(u, "?useCache=true")) for u in USERS}
table("groups/all?useCache=true (ATAK's call), as (name, direction):", cached)
check(cached["t9-a"] == [(X, "IN"), (X, "OUT")] and cached["t9-b"] == [(X, "OUT")] and cached["t9-c"] == [(X, "IN")],
      "groups/all?useCache=true: a has X IN and OUT, b X OUT only, c X IN only")
check(cached["t9-y"] == [(Y, "IN"), (Y, "OUT")], "groups/all?useCache=true: the 48-character name is given whole")
plain = {u: directions(my_groups(u)) for u in USERS}
table("groups/all without useCache:", plain)
check(all(plain[u] == [g for g in cached[u] if g[1] == "OUT"] for u in USERS),
      "finding: without useCache, groups/all lists the OUT groups only (nothing for the IN-only member c)")

print("\n== 3. Chat from and to an OUT-only member")
t0 = time.time()
sent = {
    "b to everyone": chat(b, "from b to all"),
    "b to a": chat(b, "from b to a", a),
    "a to everyone": chat(a, "from a to all"),
    "a to b": chat(a, "from a to b", b),
    "a to c": chat(a, "from a to c", cw),
    "a to y": chat(a, "from a to y", y),
}
time.sleep(4)
got_chat = {label: {k: [ty for ts, u, ty, _ in client.events if u == uid and ts >= t0] for k, client in c.items()}
            for label, uid in sent.items()}
reached = {label: sorted(k for k, types in per.items() if "b-t-f" in types) for label, per in got_chat.items()}
table("who received each message:", reached)
check(reached["a to everyone"] == ["b", "d"], "a's message to everyone reaches d and b (b reads the group's chat)")
check(reached["b to everyone"] == [], "b's message to everyone reaches nobody")
check(reached["b to a"] == [], "b's direct message to a is dropped too")
check(reached["a to b"] == ["b"], "a's direct message to b reaches b")
check(reached["a to c"] == [] and reached["a to y"] == [],
      "a direct message does not reach an IN-only member (c) nor another group (y)")
bounced = {label: per["a"] for label, per in got_chat.items() if label.startswith("a to ")}
print(f"   what a itself got back for each of its messages: {bounced}")
check(bounced["a to c"] == ["b-t-f-s"] and bounced["a to y"] == ["b-t-f-s"] and bounced["a to b"] == [],
      "finding: TAK Server returns an undeliverable direct message to its sender as type b-t-f-s")
check(got_chat["b to a"]["b"] == [], "finding: b gets nothing back for its dropped direct message")

print("\n== 4. An open session moved from X to X_READ, and back")
uid_a, uid_obs = session_uid("t9-a"), session_uid("t9-obs")
st_post, _ = api("POST", "/Marti/api/groups/update/t9-a")
print(f"   POST /Marti/api/groups/update/t9-a → HTTP {st_post} (the platform uses GET)")
ldap_member(f"{X}_READ", "t9-a", "add")
refresh("t9-a")
time.sleep(3)
both = session_groups("t9-a")
check(both == [(X, "IN"), (X, "OUT")] and bool(d.received_from(a, time.time() - 2)),
      f"in cn=X and cn=X_READ at once (between two LDAP writes), a keeps both directions: {both}")
t0 = time.time()
ldap_member(X, "t9-a", "delete")
refresh("t9-a")
last = d.wait_silence_from(a, t0, 40)
check(last is not None, "d stops receiving a" + (f" ({max(0.0, last - t0):.1f} s after the LDAP write)" if last else ""))
time.sleep(3)
m = matrix(c, 3.0)
check(a.connected, f"a's session was not cut{'' if a.connected else ' — ' + str(a.error)}")
check(m["a"] == {"c", "d"} and seen_by(m, "a") == set(), "a still receives c and d, and nobody receives a any more")
got_a = session_groups("t9-a")
check(got_a == [(X, "OUT")] and session_uid("t9-a") == uid_a,
      f"subscriptions/all shows the new direction under the same subscriptionUid ({uid_a}): {got_a}")
check(directions(my_groups("t9-a", "?useCache=true")) == [(X, "OUT")], "groups/all?useCache=true as a: X OUT only")
told = [(round(ts - t0, 1), u, ty) for ts, u, ty, _ in d.events if ts >= t0 and (u == a.uid and ty != "a-f-G-U-C" or not u.startswith("SPIKE-"))]
print(f"   what d was told about a besides its positions (delete, group change…): {told or 'nothing'}")
check(not told, "finding: the other devices are told nothing; a's last position stays on them until it goes stale")

late = connect_user("t9-d", name="t9-late")
time.sleep(5)
replayed = [(u, re.search(r'time="([^"]*)"', xml).group(1)) for ts, u, ty, xml in late.events if u in (a.uid, b.uid)]
print(f"   positions of a or b handed to a device of d that connects now: {replayed or 'none'}")
check(not replayed, "a device that connects afterwards gets no remembered position of a or of b (latestSA)")
late.close()

t0 = time.time()
ldap_member(X, "t9-a", "add")
ldap_member(f"{X}_READ", "t9-a", "delete")
refresh("t9-a")
first = d.wait_first_from(a, t0, 40)
check(first is not None, "back in cn=X, a is seen by d again" + (f" ({first - t0:.1f} s after the LDAP write)" if first else ""))
time.sleep(2)
got_a = session_groups("t9-a")
check(a.connected and got_a == [(X, "IN"), (X, "OUT")], f"same session, X IN and OUT again: {got_a}")

print("\n== 5. An observer: obs moved from its team to team_READ, X_READ and Y_READ, session open")
t0 = time.time()
for g in (f"{TEAM}_READ", f"{Y}_READ"):
    ldap_set_group(g, ["t9-obs"])
ldap_member(f"{X}_READ", "t9-obs", "add")
ldap_member(TEAM, "t9-obs", "delete")
refresh("t9-obs")
last = t.wait_silence_from(obs, t0, 40)
check(last is not None, "t stops receiving obs" + (f" ({max(0.0, last - t0):.1f} s after the LDAP write)" if last else ""))
time.sleep(SETTLE - 4)
m = matrix(c)
show_matrix(m)
check(obs.connected, f"obs's session was not cut{'' if obs.connected else ' — ' + str(obs.error)}")
check(m["obs"] == {"a", "c", "d", "y", "t"}, "obs receives the members of X (a, c, d), of Y (y) and of its team (t)")
check(seen_by(m, "obs") == set(), "nobody receives obs, its own team included")
got_obs = session_groups("t9-obs")
print(f"   obs in subscriptions/all: {got_obs}")
check(got_obs == sorted([(TEAM, "OUT"), (X, "OUT"), (Y, "OUT")]) and session_uid("t9-obs") == uid_obs,
      "subscriptions/all: same subscriptionUid, three groups OUT only, the 53-character cn read as the 48-character group")
print(f"   obs in groups/all?useCache=true: {directions(my_groups('t9-obs', '?useCache=true'))}")

print("\n== 6. Video, device profiles, files and missions of a group, by direction")
who = {"a": "t9-a", "b": "t9-b", "c": "t9-c", "obs": "t9-obs", "y": "t9-y", "t": "t9-t"}
print("   a: X IN+OUT   b: X OUT   c: X IN   obs: X OUT, Y OUT, team OUT   y: Y IN+OUT   t: team IN+OUT")

feed = f"t9-{RUN}"
collection = {"uuid": feed, "active": True, "alias": f"t9 {RUN}",
              "feeds": [{"uuid": feed, "active": True, "alias": f"t9 {RUN}", "url": f"rtsp://video.example:8554/{feed}", "rtspReliable": "1"}]}
st, _ = api("POST", f"/Marti/api/video?group={quote(X)}", body={"videoConnections": [collection]})
feeds = {k: feed in listed_feeds(u) for k, u in who.items()}
table(f"video feed registered for X (HTTP {st}) — listed by GET /Marti/api/video:", feeds)
check(feeds["a"] and feeds["b"] and feeds["obs"], "the feed of X is listed for a and for the OUT-only members b and obs")
check(not feeds["y"] and not feeds["t"], "the feed is not listed outside X")
check(feeds["c"], "finding: the feed is listed for the IN-only member c too (the API does not look at directions)")
api("DELETE", f"/Marti/api/video/{feed}")

profiles = {}
_, existing = api("GET", "/Marti/api/device/profile")
for old in existing.get("data") or []:       # left by a run that stopped half-way
    if old["name"].startswith(("t9-enroll-", "teamtak-maps-evt-")):
        api("DELETE", f"/Marti/api/device/profile/{old['id']}")
for group, tag in ((X, "x"), (Y, "y")):
    for kind in ("Connection", "Enrollment"):
        name = f"teamtak-maps-{group}" if kind == "Connection" else f"t9-enroll-{tag}-{RUN}"
        profiles[(tag, kind)] = (make_profile(name, group, kind, f"t9-{tag}-{kind.lower()}-{RUN}.xml"), f"t9-{tag}-{kind.lower()}-{RUN}.xml")
check(all(pid is not None for pid, _ in profiles.values()),
      f"the four profiles are created, one named teamtak-maps-<Y> ({len('teamtak-maps-' + Y)} characters)")
time.sleep(2)
handed = {k: sorted(n for n in on_connect(u, c[k]) | on_enrollment(u) if n.startswith("t9-")) for k, u in who.items()}
table("profile files handed on connection (8443, certificate) and on enrollment (8446, password):", handed)
f = {key: name for key, (_, name) in profiles.items()}
x_files, y_files = sorted([f[("x", "Connection")], f[("x", "Enrollment")]]), sorted([f[("y", "Connection")], f[("y", "Enrollment")]])
check(handed["a"] == x_files and handed["y"] == y_files and handed["t"] == [], "members get their group's profiles, of both types, and no other")
check(handed["b"] == x_files, "the OUT-only member b gets the profiles of X")
check(handed["obs"] == sorted(x_files + y_files), "obs gets the profiles of X and of Y (long names)")
check(handed["c"] == x_files, "finding: the IN-only member c gets the profiles of X too")
for pid, _ in profiles.values():
    if pid is not None:
        api("DELETE", f"/Marti/api/device/profile/{pid}")

stx, hx = upload(f"t9-x-{RUN}.txt", f"file of X {RUN}".encode(), groups=[X])
sty, hy = upload(f"t9-y-{RUN}.txt", f"file of Y {RUN}".encode(), groups=[Y])
print(f"   files uploaded by the administrator: Groups=X → HTTP {stx}, groups {file_groups(hx)}; Groups=Y → HTTP {sty}, groups {file_groups(hy)}")
files = {k: {"X listed": hx in listed_files(u), "X download": can_download(u, hx),
             "Y listed": hy in listed_files(u), "Y download": can_download(u, hy)} for k, u in who.items()}
table("files (GET /Marti/sync/search, GET /Marti/sync/content):", files)
check(files["a"]["X listed"] and files["a"]["X download"] == 200 and not files["a"]["Y listed"], "a lists and downloads the file of X, not the file of Y")
check(files["b"]["X listed"] and files["b"]["X download"] == 200, "the OUT-only member b lists and downloads the file of X")
check(all(files["obs"][k] for k in ("X listed", "Y listed")) and files["obs"]["X download"] == files["obs"]["Y download"] == 200,
      "obs lists and downloads the files of X and of Y")
check(files["c"]["X listed"] and files["c"]["X download"] == 200, "finding: the IN-only member c lists and downloads the file of X too")
check(not files["t"]["X listed"] and not files["y"]["X listed"] and files["y"]["Y listed"], "files stay in their group")

own = {}
for k in ("a", "b", "c", "obs"):
    st, h = upload(f"t9-own-{k}-{RUN}.txt", f"file sent by {k} {RUN}".encode(), cert=identity(who[k]))
    own[k] = {"upload": st, "groups": file_groups(h) if h else None,
              "listed by": sorted(o for o, u in who.items() if h and h in listed_files(u))}
table("a file each sends itself, without naming a group (as ATAK does):", own)
check(own["a"]["groups"] == X and own["a"]["listed by"] == ["a", "b", "c", "obs"], "a's own file goes to X: every member of X lists it")
check(own["b"]["upload"] == 200 and own["b"]["groups"] == X and own["b"]["listed by"] == ["a", "b", "c", "obs"],
      "finding: a file the OUT-only member b uploads goes to X all the same, and every member of X lists it")
check(own["obs"]["upload"] == 200 and own["obs"]["listed by"] == ["a", "b", "c", "obs", "t", "y"],
      f"finding: a file the observer uploads goes to all its groups ({own['obs']['groups']}): every team it watches lists it")
_, as_a = api("GET", "/Marti/sync/search", cert=identity("t9-a"))
submitters = {r.get("Name"): r.get("SubmissionUser") for r in as_a.get("results", []) if f"own-obs-{RUN}" in str(r.get("Name"))}
print(f"   the observer's file as a lists it (name: SubmissionUser): {submitters}")
check(list(submitters.values()) == ["t9-obs"], "finding: that listing names the observer's TAK username as the submitter")

mission = f"t9-mission-{RUN}"
st, _ = api("PUT", f"/Marti/api/missions/{mission}?creatorUid=t9&group={quote(X)}")
missions = {k: mission in listed_missions(u) for k, u in who.items()}
table(f"Data Sync mission created for X (HTTP {st}) — listed by GET /Marti/api/missions:", missions)
check(missions["a"] and missions["b"] and missions["obs"] and not missions["y"] and not missions["t"],
      "the mission of X is listed for a and for the OUT-only members b and obs, not outside X")
check(missions["c"], "finding: the mission is listed for the IN-only member c too")
st, _ = api("PUT", f"/Marti/api/missions/{mission}/subscription?uid={quote(obs.uid)}", cert=identity("t9-obs"))
_, subs_a = api("GET", f"/Marti/api/missions/{mission}/subscriptions", cert=identity("t9-a"))
_, roles_a = api("GET", f"/Marti/api/missions/{mission}/subscriptions/roles", cert=identity("t9-a"))
seen_uids = subs_a.get("data") if isinstance(subs_a, dict) else subs_a
seen_names = sorted({str(r.get("username")) for r in roles_a.get("data") or []}) if isinstance(roles_a, dict) else roles_a
print(f"   obs subscribes to the mission (HTTP {st}); a then reads its subscribers: {seen_uids}, usernames {seen_names}")
check(st in (200, 201) and obs.uid in (seen_uids or []),
      "finding: an observer that subscribes to a mission appears in the list of subscribers a player can read")
api("DELETE", f"/Marti/api/missions/{mission}?creatorUid=t9&deepDelete=true")

print("\n   what the player a can list through the API on 8443 while b and obs only watch X:")
_, as_a = api("GET", "/Marti/api/subscriptions/all", cert=identity("t9-a"))
sessions_a = sorted(str(x.get("callsign")) for x in as_a.get("data") or []) if isinstance(as_a, dict) else as_a
obs_as_a = next((x for x in as_a.get("data") or [] if x.get("callsign") == "t9-obs"), {}) if isinstance(as_a, dict) else {}
_, as_a = api("GET", "/Marti/api/contacts/all", cert=identity("t9-a"))
contacts_a = sorted(str(x.get("callsign")) for x in as_a) if isinstance(as_a, list) else as_a
_, as_a = api("GET", "/Marti/api/clientEndPoints", cert=identity("t9-a"))
endpoints_a = sorted(str(x.get("callsign")) for x in as_a.get("data") or []) if isinstance(as_a, dict) else as_a
table("callsigns:", {"subscriptions/all": sessions_a, "contacts/all": contacts_a, "clientEndPoints": endpoints_a})
shown = {k: obs_as_a.get(k) for k in ("callsign", "username", "clientUid", "ipAddress", "team", "role", "takClient")}
print(f"   the observer's session as a reads it: {shown}, groups {sorted((g['name'], g['direction']) for g in obs_as_a.get('groups', []))}")
check("t9-obs" in sessions_a and "t9-b" in sessions_a and "t9-obs" in contacts_a,
      "finding: with its own certificate, a player lists the sessions of the OUT-only members of its group "
      "(subscriptions/all, contacts/all): an observer is hidden on the map, not from the API")
check("t9-c" not in sessions_a, "finding: the same list leaves out the IN-only member c, which the map shows")
positions = {k: http("GET", 8443, f"/Marti/api/cot/xml/{quote(c[k].uid)}", cert=identity("t9-a")) for k in ("d", "b", "obs")}
positions = {k: (st, len(body), "<point" in body.decode(errors="replace")) for k, (st, body) in positions.items()}
print(f"   last position asked by a (GET /Marti/api/cot/xml/<uid>), as (status, bytes, has a point): {positions}")
check(positions["d"][2], "a reads the last position of the player d through the API")
check(not positions["b"][2] and not positions["obs"][2], "a cannot read the position of b nor of the observer through the API")

_, search = api("GET", "/Marti/sync/search")
for r in search.get("results", []) if isinstance(search, dict) else []:
    if RUN in str(r.get("Name", "")):
        api("GET", f"/Marti/sync/delete?PrimaryKey={r['PrimaryKey']}")

print("\n== 7. End of the event: obs back in its team")
t0 = time.time()
ldap_member(TEAM, "t9-obs", "add")
for g in (f"{TEAM}_READ", f"{Y}_READ"):
    ldap_set_group(g, [])
ldap_member(f"{X}_READ", "t9-obs", "delete")
refresh("t9-obs")
first = t.wait_first_from(obs, t0, 40)
check(first is not None, "t sees obs again" + (f" ({first - t0:.1f} s after the LDAP write)" if first else ""))
time.sleep(SETTLE - 2)
m = matrix(c)
got_obs = session_groups("t9-obs")
check(obs.connected and m["obs"] == {"t"} and got_obs == [(TEAM, "IN"), (TEAM, "OUT")],
      f"same session, an ordinary member of its team again: receives {sorted(m['obs'])}, groups {got_obs}")
check(all(client.connected for client in c.values()),
      "every session stayed connected throughout" + "".join(f" — {k}: {cl.error}" for k, cl in c.items() if not cl.connected))

print("\n== 8. An observer that keeps its team's channel, and switches it off on the device")
# The rule of 2026-11-30 (docs/PLAN.md): an observer stays in cn=<team>, like any access of its
# team, and gets cn=<channel>_READ for every group of the event. Whether its team sees it is
# then the person's choice, in ATAK's Channels tool, which switches a channel off with
# PUT /Marti/api/groups/active (SubscriptionApi.setActiveGroups in the 5.8 bytecode): the
# groups as groups/all?useCache=true gave them, each with its `active` flag.


def channels(user: str) -> list[dict]:
    return my_groups(user, "?useCache=true")


def active_flags(user: str) -> list[tuple[str, str, bool]]:
    return sorted((g.get("name", "?"), g.get("direction", "?"), bool(g.get("active"))) for g in channels(user))


def switch_channel(user: str, client: TakClient, name: str, on: bool) -> int:
    """What ATAK's Channels tool sends when a channel is ticked or unticked."""
    groups = channels(user)
    for g in groups:
        if g.get("name") == name:
            g["active"] = on
    st, _ = api("PUT", f"/Marti/api/groups/active?clientUid={quote(client.uid)}", cert=identity(user), body=groups)
    return st


t0 = time.time()
ldap_member(f"{X}_READ", "t9-obs", "add")
ldap_set_group(f"{Y}_READ", ["t9-obs"])
refresh("t9-obs")
time.sleep(SETTLE)
m = matrix(c)
show_matrix(m)
got_obs = session_groups("t9-obs")
print(f"   obs in subscriptions/all: {got_obs}")
check(got_obs == sorted([(TEAM, "IN"), (TEAM, "OUT"), (X, "OUT"), (Y, "OUT")]) and session_uid("t9-obs") == uid_obs,
      "obs in cn=team, cn=X_READ and cn=Y_READ: its team in both directions, X and Y OUT only, same session")
check(m["obs"] == {"a", "c", "d", "y", "t"}, "obs receives the members of X (a, c, d), of Y (y) and of its team (t)")
check(seen_by(m, "obs") == {"t"}, "obs is received by its own team (t) and by nobody of X or Y")
flags = active_flags("t9-obs")
print(f"   obs's channels as its device reads them (name, direction, active): {flags}")
check(all(on for _, _, on in flags), "every channel is switched on by default: an observer is seen by its team until it acts")

t0 = time.time()
st = switch_channel("t9-obs", obs, TEAM, False)
print(f"   obs switches its team's channel off: PUT /Marti/api/groups/active → HTTP {st}")
check(st == 200, "TAK Server accepts the channel switched off")
last = t.wait_silence_from(obs, t0, 40)
check(last is not None, "t stops receiving obs" + (f" ({max(0.0, last - t0):.1f} s after the call)" if last else ""))
told = sorted({ty for ts, ty, xml in t.other_types(t0) if obs.uid in xml})
print(f"   what t was told about obs besides positions: {told or 'nothing'}")
time.sleep(SETTLE)
m = matrix(c)
show_matrix(m)
check(obs.connected and session_uid("t9-obs") == uid_obs, f"obs's session was not cut{'' if obs.connected else ' — ' + str(obs.error)}")
check(seen_by(m, "obs") == set(), "nobody receives obs any more, its own team included")
check({"a", "c", "d", "y"} <= m["obs"], "obs still receives X (a, c, d) and Y (y)")
check("t" not in m["obs"], "finding: with its team's channel off, obs no longer receives its team either (a channel is off both ways)")
got_obs = session_groups("t9-obs")
flags = active_flags("t9-obs")
print(f"   obs in subscriptions/all: {got_obs}\n   obs's channels as its device reads them: {flags}")
check((TEAM, "IN", False) in flags and (TEAM, "OUT", False) in flags and (X, "OUT", True) in flags,
      "the device reads its team's channel as off and the others as on")
check(got_obs == sorted([(X, "OUT"), (Y, "OUT")]),
      "finding: subscriptions/all no longer lists the team among the session's groups while its channel is off")

# What the platform does after any change of groups must not switch the channel back on.
t0 = time.time()
refresh("t9-obs")
time.sleep(SETTLE)
check(not t.received_from(obs, t0 + 1), "a refresh of the account's groups (the platform's call) leaves the channel off")

# The device reconnects: the choice belongs to the account, not to the connection.
obs.close()
time.sleep(2)
obs = c["obs"] = connect_user("t9-obs")
t0 = time.time()
time.sleep(SETTLE)
m = matrix(c)
check(seen_by(m, "obs") == set() and {"a", "c", "d", "y"} <= m["obs"],
      "finding: after the device reconnects, its team's channel is still off (the choice is kept with the account)")

# The end of the event: the platform takes the read-only groups away. The channel the person
# switched off stays off: it is theirs to switch back on.
t0 = time.time()
ldap_member(f"{X}_READ", "t9-obs", "delete")
ldap_set_group(f"{Y}_READ", [])
refresh("t9-obs")
time.sleep(SETTLE)
m = matrix(c)
flags = active_flags("t9-obs")
print(f"   after the event (only cn=team left): obs receives {sorted(m['obs'])}, is received by {sorted(seen_by(m, 'obs'))}, channels {flags}")
still_off = seen_by(m, "obs") == set()
check(obs.connected, f"obs stays connected with its only channel off{'' if obs.connected else ' — ' + str(obs.error)}")
print("   finding: once the event is over, " + ("the team's channel is still off: obs stays hidden from its team until it switches it back on"
                                                if still_off else "TAK Server switched the team's channel back on by itself"))

t0 = time.time()
st = switch_channel("t9-obs", obs, TEAM, True)
first = t.wait_first_from(obs, t0, 40)
check(st == 200 and first is not None,
      f"obs switches its team's channel back on (HTTP {st}): t sees it again" + (f" ({first - t0:.1f} s after the call)" if first else ""))
time.sleep(SETTLE - 2)
m = matrix(c)
got_obs = session_groups("t9-obs")
check(obs.connected and m["obs"] == {"t"} and got_obs == [(TEAM, "IN"), (TEAM, "OUT")],
      f"an ordinary member of its team again: receives {sorted(m['obs'])}, groups {got_obs}")

for client in c.values():
    client.close()
for g in GROUPS:
    ldap_set_group(g, [])
finish()
