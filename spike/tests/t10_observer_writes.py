#!/usr/bin/env python3
"""An observer that writes: data packages and Data Sync, without being seen on the map.

An observer of an event is in `cn=<channel>_READ` for every group of the event: OUT only, so
nobody receives its position. This script says what such an account can still write, and what
`MissionUseGroupsForContents` of CoreConfig.xml (`<network>`) changes. Run it once with the
setting absent or false, once with it true (restart TAK Server in between): it reads the
setting from work/tak/CoreConfig.xml and expects what goes with it.

  1. nobody of the groups receives the observer (checked again at the end, after everything
     it wrote);
  2. data packages: an upload without groups, with `Groups=`, and with channels switched off
     on the device; the announcement of a package to one contact (`b-f-t-r`, ATAK's "send to");
  3. a Data Sync mission of a group: a file added over HTTP, a map item sent on the stream with
     `<dest mission="…"/>` as ATAK does, the same with `mission-guid`, an item edited and
     removed; who receives the item live, who reads it afterwards, who is told of the change;
  4. a mission the observer creates for one group;
  5. what stays closed: a mission of a group the sender does not have at all.
"""
import json
import re
import sys
import uuid
from urllib.parse import quote

from taklib import *
from taklib import _iso

X = "evt-t10-blue"
Y = "evt-t10-red"
TEAM = "t10-team"
GROUPS = [X, f"{X}_READ", Y, f"{Y}_READ", TEAM]
USERS = ["t10-a", "t10-a2", "t10-y", "t10-t", "t10-obs"]
RUN = uuid.uuid4().hex[:8]
SETTLE = 8

CONFIG = (WORK / "tak" / "CoreConfig.xml").read_text()
MISSION_GROUPS = bool(re.search(r'\bMissionUseGroupsForContents="true"', CONFIG))


def refresh(*users: str) -> None:
    for u in users:
        api("GET", f"/Marti/api/groups/update/{u}")


def identity(user: str) -> tuple:
    return (CLIENTS / user / "client.pem", CLIENTS / user / "client.key", None)


def upload(user: str, name: str, *, groups: list[str] | None = None) -> tuple[int, str | None]:
    """POST /Marti/sync/missionupload with the account's certificate, as ATAK does."""
    query = f"filename={quote(name)}&creatorUid=SPIKE-{user}&keyword=missionpackage"
    query += "".join(f"&Groups={quote(g)}" for g in groups or [])
    boundary = "t10" + uuid.uuid4().hex
    body = (f'--{boundary}\r\nContent-Disposition: form-data; name="assetfile"; filename="{name}"\r\n'
            f"Content-Type: application/x-zip-compressed\r\n\r\n{name}\r\n--{boundary}--\r\n").encode()
    st, raw = http("POST", 8443, f"/Marti/sync/missionupload?{query}", cert=identity(user), body=body,
                   headers={"Content-Type": f"multipart/form-data; boundary={boundary}"})
    m = re.search(r"hash=([0-9a-fA-F]{64})", raw.decode(errors="replace"))
    return st, m.group(1).lower() if m else None


def file_groups(file_hash: str | None) -> str | None:
    _, data = api("GET", "/Marti/api/files/metadata?page=0&limit=100000")
    return next((str(r.get("Groups")) for r in (data.get("data") or []) if str(r.get("Hash", "")).lower() == file_hash), None)


def lists_file(user: str, file_hash: str | None) -> bool:
    st, data = api("GET", "/Marti/sync/search", cert=identity(user))
    return st == 200 and file_hash in {r.get("Hash", "").lower() for r in data.get("results", [])}


def who_lists(file_hash: str | None) -> list[str]:
    return [u for u in USERS if lists_file(u, file_hash)]


def create_mission(user: str, name: str, group: str) -> int:
    st, _ = api("PUT", f"/Marti/api/missions/{name}?creatorUid=SPIKE-{user}&group={quote(group)}"
                       f"&defaultRole=MISSION_SUBSCRIBER", cert=identity(user))
    return st


def subscribe(user: str, mission: str) -> int:
    return api("PUT", f"/Marti/api/missions/{mission}/subscription?uid=SPIKE-{user}", cert=identity(user))[0]


def mission(user: str, name: str) -> dict:
    st, data = api("GET", f"/Marti/api/missions/{name}", cert=identity(user))
    rows = data.get("data") if st == 200 and isinstance(data, dict) else None
    return rows[0] if rows else {"http": st}


def mission_uids(user: str, name: str) -> set[str]:
    return {u.get("data") for u in mission(user, name).get("uids") or []}


def mission_files(user: str, name: str) -> set[str]:
    return {str(c.get("data", {}).get("hash", "")).lower() for c in mission(user, name).get("contents") or []}


def mission_cot(user: str, name: str) -> str:
    """What a device that opens the Data Sync reads: the map items themselves."""
    st, raw = http("GET", 8443, f"/Marti/api/missions/{name}/cot", cert=identity(user))
    return raw.decode(errors="replace") if st == 200 else f"HTTP {st}"


def marker(sender: TakClient, uid: str, dest: str, *, title: str = "point", kind: str = "a-u-G") -> None:
    """A map item sent to a destination, as ATAK's core writes it (setTAKServerMissionRecipient)."""
    now = datetime.now(timezone.utc)
    sender.send(f'<event version="2.0" uid="{uid}" type="{kind}" how="h-g-i-g-o" time="{_iso(now)}" start="{_iso(now)}" '
                f'stale="{_iso(now + timedelta(days=1))}"><point lat="45.91" lon="6.11" hae="450" ce="10" le="10"/><detail>'
                f'<contact callsign="{title}"/><archive/><link uid="{sender.uid}" type="a-f-G-U-C" relation="p-p"/>'
                f"<marti>{dest}</marti></detail></event>")


def got(client: TakClient, uid: str, since: float) -> bool:
    return any(ts >= since and u == uid for ts, u, _, _ in client.events)


def told(client: TakClient, name: str, since: float) -> bool:
    """Whether the device got TAK Server's "this mission changed" message (t-x-m-c)."""
    return any(ts >= since and ty.startswith("t-x-m-c") and name in xml for ts, _, ty, xml in client.events)


def expect(ok: bool, label: str) -> None:
    """A check that holds with MissionUseGroupsForContents, and must fail without it."""
    check(ok == MISSION_GROUPS, f"{label}: {'yes' if ok else 'no'}")


def unseen(clients: dict[str, TakClient], label: str) -> None:
    since = time.time()
    time.sleep(4)
    who = [k for k in ("a", "a2", "y") if clients[k].received_from(clients["obs"], since)]
    sees = [k for k in ("a", "a2", "y") if clients["obs"].received_from(clients[k], since)]
    check(who == [], f"{label}: no member of the groups receives the observer's position {who or ''}")
    check(sees == ["a", "a2", "y"], f"{label}: the observer receives them all")


print(f"MissionUseGroupsForContents = {MISSION_GROUPS}\n")
for u in USERS:
    ldap_ensure_user(u)
members = {X: ["t10-a", "t10-a2"], Y: ["t10-y"], f"{X}_READ": ["t10-obs"], f"{Y}_READ": ["t10-obs"], TEAM: ["t10-t", "t10-obs"]}
for g in GROUPS:
    ldap_set_group(g, members.get(g, []))
refresh(*USERS)
c = {u.removeprefix("t10-"): connect_user(u) for u in USERS}
a, a2, y, t, obs = (c[k] for k in ("a", "a2", "y", "t", "obs"))
time.sleep(SETTLE)
# Earlier runs may have left a channel switched off: switch everything on.
api("PUT", "/Marti/api/groups/active?clientUid=" + obs.uid, cert=identity("t10-obs"),
    body=[{**g, "active": True} for g in api("GET", "/Marti/api/groups/all?useCache=true", cert=identity("t10-obs"))[1]["data"]])
time.sleep(2)

print("== 1. The observer is not seen")
unseen(c, "before writing")

print("\n== 2. Data packages")
st, h = upload("t10-obs", f"all-{RUN}.zip")
print(f"   upload without groups → HTTP {st}, stored for {file_groups(h)}, listed by {who_lists(h)}")
check(st == 200 and who_lists(h) == USERS, "a package sent without naming a group reaches every group the observer has")
st, h = upload("t10-obs", f"blue-{RUN}.zip", groups=[X])
print(f"   upload with Groups={X} → HTTP {st}, stored for {file_groups(h)}, listed by {who_lists(h)}")
check(st == 200 and who_lists(h) == ["t10-a", "t10-a2", "t10-obs"], "a package sent to one group is that group's only")

listed = api("GET", "/Marti/api/groups/all?useCache=true", cert=identity("t10-obs"))[1]["data"]
st, _ = api("PUT", "/Marti/api/groups/active?clientUid=" + obs.uid, cert=identity("t10-obs"),
            body=[{**g, "active": g["name"] == Y} for g in listed])
time.sleep(4)
st2, h = upload("t10-obs", f"ticked-{RUN}.zip")
print(f"   only {Y} left ticked on the device (HTTP {st}), upload without groups → HTTP {st2}, "
      f"stored for {file_groups(h)}, listed by {who_lists(h)}")
check(st2 == 200 and who_lists(h) == ["t10-y", "t10-obs"],
      "with one channel left ticked on the device, the package goes to that group only")
api("PUT", "/Marti/api/groups/active?clientUid=" + obs.uid, cert=identity("t10-obs"),
    body=[{**g, "active": True} for g in listed])
time.sleep(4)

t0 = time.time()
share = f"share-{RUN}"
now = datetime.now(timezone.utc)
obs.send(f'<event version="2.0" uid="{share}" type="b-f-t-r" how="h-e" time="{_iso(now)}" start="{_iso(now)}" '
         f'stale="{_iso(now + timedelta(seconds=30))}"><point lat="0" lon="0" hae="0" ce="10" le="10"/><detail>'
         f'<fileshare filename="p.zip" senderUrl="https://takserver:8443/Marti/sync/content?hash={h}" sizeInBytes="10" '
         f'sha256="{h}" senderUid="{obs.uid}" senderCallsign="{obs.callsign}" name="p"/>'
         f'<marti><dest callsign="{a.callsign}"/></marti></detail></event>')
time.sleep(3)
check(not got(a, share, t0), "a package sent from the observer to one contact (b-f-t-r) does not arrive")

print("\n== 3. A Data Sync mission of a group, created by a player")
MX = f"t10-blue-{RUN}"
print(f"   {MX} created by a for {X}: HTTP {create_mission('t10-a', MX, X)}; subscriptions: "
      f"{ {u: subscribe(u, MX) for u in ('t10-a', 't10-a2', 't10-obs')} }")
time.sleep(1)
role = api("GET", f"/Marti/api/missions/{MX}/role", cert=identity("t10-obs"))
print(f"   role of the observer: {role}")

t0 = time.time()
_, h = upload("t10-obs", f"doc-{RUN}.txt", groups=[X])
st, _ = api("PUT", f"/Marti/api/missions/{MX}/contents?creatorUid={obs.uid}", cert=identity("t10-obs"), body={"hashes": [h]})
time.sleep(3)
print(f"   file added over HTTP: HTTP {st}; a told: {told(a, MX, t0)}, a2 told: {told(a2, MX, t0)}")
check(st == 200 and h in mission_files("t10-a", MX) and told(a, MX, t0), "the observer adds a file to the mission, and the players are told")

for attr in ("mission", "mission-guid"):
    t0 = time.time()
    uid = f"obs-{attr}-{RUN}"
    marker(obs, uid, f'<dest {attr}="{MX if attr == "mission" else mission("t10-a", MX).get("guid")}"/>')
    time.sleep(4)
    inside, live, read = uid in mission_uids("t10-a", MX), got(a, uid, t0), uid in mission_cot("t10-a", MX)
    print(f"   item sent with dest {attr}: in the mission {inside}, received live by a {live} and a2 {got(a2, uid, t0)}, "
          f"read by a when it opens the mission {read}, a told {told(a, MX, t0)}; y {got(y, uid, t0)}, t {got(t, uid, t0)}")
    if attr == "mission":
        expect(inside, "the observer's map item enters the mission")
        expect(live and got(a2, uid, t0), "the players who follow the mission receive it live")
        expect(read, "a player who opens the mission afterwards reads it")
    check(not got(y, uid, t0) and not got(t, uid, t0), f"dest {attr}: the item reaches neither the other group nor the observer's team")

t0 = time.time()
uid = f"a-item-{RUN}"
marker(a, uid, f'<dest mission="{MX}"/>', title="placed by a")
time.sleep(3)
check(uid in mission_uids("t10-obs", MX) and got(obs, uid, t0), "an item placed by a player reaches the observer")
t0 = time.time()
marker(obs, uid, f'<dest mission="{MX}"/>', title="renamed by obs")
time.sleep(4)
expect("renamed by obs" in mission_cot("t10-a2", MX), "the observer edits a player's item")
st, _ = api("DELETE", f"/Marti/api/missions/{MX}/contents?uid={quote(uid)}&creatorUid={obs.uid}", cert=identity("t10-obs"))
time.sleep(2)
check(st == 200 and uid not in mission_uids("t10-a", MX), f"the observer removes an item (HTTP {st})")

t0 = time.time()
now = datetime.now(timezone.utc)
chat = f"GeoChat.{obs.uid}.{MX}.{RUN}"
obs.send(f'<event version="2.0" uid="{chat}" type="b-t-f" how="h-g-i-g-o" time="{_iso(now)}" start="{_iso(now)}" '
         f'stale="{_iso(now + timedelta(days=1))}"><point lat="45.9" lon="6.1" hae="450" ce="10" le="10"/><detail>'
         f'<__chat parent="DataSyncMissionsList" groupOwner="false" messageId="{RUN}" chatroom="{MX}" id="{MX}" '
         f'senderCallsign="{obs.callsign}"><chatgrp uid0="{obs.uid}" uid1="{MX}" id="{MX}"/></__chat>'
         f'<remarks source="BAO.F.ATAK.{obs.uid}" to="{MX}" time="{_iso(now)}">from the observer</remarks>'
         f'<marti><dest mission="{MX}"/></marti></detail></event>')
time.sleep(3)
print(f"   message in the mission's chat: a {got(a, chat, t0)}, a2 {got(a2, chat, t0)}, y {got(y, chat, t0)}")
expect(got(a, chat, t0), "what the observer writes in the mission's chat reaches its followers")

print("\n== 4. A mission the observer creates for one group")
MO = f"t10-obs-{RUN}"
print(f"   {MO} created by the observer for {Y}: HTTP {create_mission('t10-obs', MO, Y)}; subscriptions: "
      f"{ {u: subscribe(u, MO) for u in ('t10-y', 't10-obs')} }; groups {mission('t10-obs', MO).get('groups')}")
t0 = time.time()
uid = f"obs-own-{RUN}"
marker(obs, uid, f'<dest mission="{MO}"/>')
time.sleep(4)
check(mission("t10-y", MO).get("name") == MO and "http" in mission("t10-a", MO), "the mission is listed to its group and to no other")
expect(uid in mission_uids("t10-y", MO) and got(y, uid, t0), "the observer's item in its own mission reaches the group")
t0 = time.time()
uid = f"y-own-{RUN}"
marker(y, uid, f'<dest mission="{MO}"/>')
time.sleep(4)
check(uid in mission_uids("t10-obs", MO) and got(obs, uid, t0), "a player of the group writes in the observer's mission")

print("\n== 5. What stays closed")
t0 = time.time()
uid = f"y-in-x-{RUN}"
marker(y, uid, f'<dest mission="{MX}"/>')
time.sleep(3)
check(uid not in mission_uids("t10-a", MX) and not got(a, uid, t0), "a player of another group writes nothing in the mission of X")
t0 = time.time()
gone = [f"obs-nowhere-{i}-{RUN}" for i in range(3)]
marker(obs, gone[0], f'<dest mission="t10-none-{RUN}"/>')
marker(obs, gone[1], f'<dest mission="t10-none-{RUN}"/>', kind="a-f-G-U-C")
marker(y, gone[2], f'<dest mission="t10-none-{RUN}"/>')
time.sleep(3)
check(not any(got(x, u, t0) for x in c.values() for u in gone), "an item sent to a mission that does not exist reaches nobody")
t0 = time.time()
uid = f"obs-open-{RUN}"
now = datetime.now(timezone.utc)
obs.send(f'<event version="2.0" uid="{uid}" type="a-u-G" how="h-g-i-g-o" time="{_iso(now)}" start="{_iso(now)}" '
         f'stale="{_iso(now + timedelta(days=1))}"><point lat="45.9" lon="6.1" hae="0" ce="10" le="10"/><detail>'
         f'<contact callsign="open"/></detail></event>')
time.sleep(3)
check(not any(got(x, uid, t0) for x in (a, a2, y)), "an item the observer sends to everyone still reaches no group of the event")
unseen(c, "after everything it wrote")

for name, who in ((MX, "t10-a"), (MO, "t10-obs")):
    api("DELETE", f"/Marti/api/missions/{name}?creatorUid=SPIKE-{who}&deepDelete=true")
_, search = api("GET", "/Marti/sync/search")
for r in search.get("results", []):
    if RUN in str(r.get("Name")):
        api("GET", f"/Marti/sync/delete?PrimaryKey={r['PrimaryKey']}")
for client in c.values():
    client.close()
for g in GROUPS:
    ldap_set_group(g, [])
finish()
