# Testing

## Unit tests

```bash
scripts/test-unit.sh
```

Runs the Rust unit tests (domain rules, authorisation, login-code limits and the anti-bot challenge, the rules of events and
which groups an account gets at a given time, reconciliation against in-memory backends, zip and
PKCS#12 generation, e-mail texts, the alert rules, the reading of what a host reports with output
captured from real Debian and Ubuntu systems, what the host agent refuses, and the check that
every API error code, reconciliation event, alert kind and audit action is translated in every
language) and the web checks (translation files, lint rule against hard-coded text, type check,
and the unit tests of `web/tests`). It needs no running service.

For the groups of an event, the Rust tests cover every case of the groups an access gets
(`crates/core/src/events.rs`: a player, an observer, a whole team that observes, an access placed
apart from its team, a shared access, a team nobody placed, a placement in a group that is gone,
observing one event while playing in another, before the start and after the end), the channel
names and their limits (`names.rs`), sessions compared on the direction of each group, a player
made an observer and back without a cut, a channel switched off on the device left alone by the
reconciliation, what each viewer of an event is shown, the channels a
team has in an event, the groups a video stream is listed to and when its feed is registered
again (`video.rs`, `reconcile.rs`), and what the schedule of an event explains in the journal
(`crates/server/src/reconciler.rs`).

`web/tests` holds the unit tests of the web side (`pnpm --dir web test:unit`): Node runs the
TypeScript files as they are (Node 22.6 or later), without a test framework. `names.test.ts`
checks that the channel names the forms propose are those the server builds: it carries the
vectors of the Rust tests of `crates/core/src/names.rs`, to keep in step with them.

## Integration tests

```bash
scripts/test-integration.sh
```

Runs the integration tests against the real stack, which must be up in local mode
(`./install.sh --local`). They drive the platform through its HTTP API, read login codes in the
mail catcher, read what was written to OpenLDAP, and connect scripted TAK clients to TAK Server on
8089, 8443 and 8446.

They prove, among other things, that nobody signs in without accepting the terms of use in force
and that an account is asked again when they change, that two members of a team see each other, that another team does
not see them, that a device reads its team's channel, and only it, on TAK Server's API on 8443 as
ATAK and iTAK do, that regenerating a shared identity cuts every old certificate, and that two teams
see each other from the scheduled start of an event to its scheduled end and not a moment outside
it, without reconnecting, and that teams an administrator puts in an event see each other at once.

For virtual teams (`an_administrator_alone_runs_an_event_between_virtual_teams` in
`tests/events.rs`) they prove that an administrator creates one with its shared access and holds
its credentials, that nothing else can be created in it, that nobody but an administrator sees it
and that no team can invite it; then, with devices connected from the zips, that two virtual
teams do not see each other outside an event, see each other and an ordinary team at once in an
event the administrator organises, that regenerating cuts the old zip, and that deleting the team
cuts its devices and takes it out of the event.

For the channels the devices switch (`tests/channels.rs`), with ATAK's call and with TAK Aware's,
they prove that an event's channel is on from its start for a device connected then and for one
that was away, with the bit position TAK Aware names it by; that a channel switched off stays
off through a pass and a reconnection, and comes back on the same connection; that a device
with every channel off stays connected and is not cut by a pass; and that a channel given later
arrives on while the others stay as the person set them.

For the groups of an event they prove, on connections opened before the event and never reopened,
that two teams of a group see each other and not the team of another group; that an access
placed as an observer receives every team, that no team of the event receives it and that its
own team still does; that once its device switches the team's channel off, as ATAK's Channels
tool does, its team no longer receives it either, it still receives the event, nobody is cut and
a reconciliation pass neither undoes nor reports it, and that the channel comes back on the same
way; that all of it comes with the scheduled start and goes with the end; that an observer made
a player and an observer again, a group added while the event runs and a team moved into it
follow within seconds; that a group deleted while the event runs puts its team back in the first
group, still on the same connection, leaves the directory and keeps its channel taken; and that
the journal counts
none of it as drift. Without a TAK client, they prove the rules of the routes: the channel an
organiser confirms and its refusals, the names of groups, who may call what, what the organisers, the
administrators, a team of another group, a team that observes and an invited team are shown (in
the lists and, the same, on the event's own page), the audit entries and the e-mails; that the
name of an event refused once stays refused when the event is cancelled, and the name of a
deleted team too.

For the monitoring they prove that the host agent reports this stack and
refuses every other container, that a stopped service raises one alert e-mail in each
administrator's language and one more when it is back, who sees which connected devices, what the
audit log records, that a backup asked from the API is written and readable, and that the test
e-mail arrives, from the settings page and from the command line, or says why it could not. For
TAK Server's administration pages they prove that nobody without an administrator's session gets
anything of TAK Server, and that an administrator gets it with TAK Server's administrator role.

With the video server on (`VIDEO=on`, the default), they publish and watch with ffmpeg in
containers on the video server's network (MediaMTX's own image with ffmpeg, pulled by the script):
a stream takes its publish key to publish and its view key to watch, over RTSP, RTMP and SRT, and
nothing else (a wrong key, the view key to publish, a path nobody declared, no credentials); new
keys cut the device publishing and retire the old ones; only the team's members see the keys; TAK
Server lists a stream to its channel's devices and to no other team's; an event's stream works and
is listed from the event's start to its end, its publisher is cut at the end, and the journal
counts none of that as drift; in an event with several groups, a stream is listed to the devices
of the group its team plays in and to those that observe, not to another group; when its team is
moved, the group it left stops listing it and the one it joined lists it, with the same address
and the same key, which still publishes; only the organisers show it to every group, a group
added while the event runs included, and back; the stream of a team that observes is listed to
every group; the platform's answers to the video server cannot be reached through the web port.

For CloudTAK (`tests/cloudtak.rs`), installed with `--cloudtak on`, they prove that the username and
password the platform shows a member sign in to CloudTAK, as a plain user, in the team's channel and no
other, and that somebody in two teams has two accounts, each in its channel; that once an access is
regenerated, a session opened before stays dead even when somebody signs in at once with the new
password, and that removing the access closes the rest; and that nobody configures CloudTAK from outside
or makes an API token, however the request is written. Without CloudTAK, that the platform says so.

For the maps they prove that the catalogue takes an ATAK data package of map sources as it is and
refuses what is not a map source, a source whose tiles do not come back (with the provider's
answer) and a source that points inside the stack; that each map of the catalogue has an area, which
an administrator can change; that only administrators keep it and only
leaders pick a team's maps; that a leader's own source reaches the team's devices and no other
team can see or pick it; that a device of the team, asking for its profiles as ATAK does when it
connects, gets the team's map and a device of another team does not; that a phone enrolling with
a username and password gets the preference that turns those profiles on, and every zip carries
it; that approving a team, creating one without approval and deleting an active one update that
enrollment profile in TAK Server at once, so that no later check has anything left to correct; that a map replaced in the catalogue reaches the device and one taken off no longer does; and
that an event's map reaches the devices of its teams from its start to its end, and no other team,
without the journal counting it as drift; and that in an event with several groups every group
gets the map, through one device profile per channel, a group added while the event runs
included, and that every profile leaves with the event. These tests fetch tiles from IGN's
Géoplateforme and OpenTopoMap: they need the Internet.

For the team files they prove that a data package a device sends is seen by its team and not by
another, nor by an administrator outside the team; that a plain file a member sends is wrapped
in a data package that the team's devices list and another team's do not, and comes back as it
was through the platform; that a member removes only what they sent and a leader what the team
sent; that the size setting applies; that a mission's files are listed and can be added to and
taken out, but nothing of a password-protected mission, and nothing goes into a read-only one.
In an event with several groups they prove that a file sent from TeamTAK goes to the channel of
the sender's group and to no other, on the devices as on the pages; that a team that observes
sees and downloads the files of every group, sends nothing to them until the organisers let the
observers write, then sends a file to the group it picks and to no other and adds one to a mission
of a group it watches; that what a device that observes sends, allowed or not, is stored
for every channel it watches, shown to each team with the channel it has and a mark that there are
others, and removed by its own team only, for everyone, and for one group alone when the device
left only that channel on; that a map item such a device places in the group's mission reaches
the devices that follow it and enters the mission, while a player of another group writes nothing
there and nobody receives the observer's position; and that a team moved to another group sees the files
of its new group. For the data packages of an event they prove that its organisers, and nobody
else, send a package to one group, which the devices of that group and of the observers list and
those of the other groups do not; that a package sent to the observers is listed by them alone;
that each team is shown the package of its group as sent by the organisers and cannot remove it,
and a team that observes those of every group and of the observers; that the organisers
download a package and remove it, also once the event is over, when nothing more is sent; that
a package an administrator sends ahead of the start is listed by the devices from the start;
that a channel a package went to is not given back when its group is deleted before the start,
while one nothing was sent to is; and that the package of a deleted group reaches no device and
is still listed to the organisers, apart. The events tests prove that an observer holds the
observers' channel read-only and that nobody holds it both ways.

For the deletion of an account they prove that an administrator cannot delete their own account,
a team's only leader or an unknown one, and that nobody else can delete any; that once deleted, the
account is signed out, its device is cut and cannot reconnect, its directory account is gone, the
invitations it sent and received and its pending team request are withdrawn, its video stream is
gone, the rest of its team is untouched, the address gets an e-mail and the audit log names who
did it.

For the reconciliation (`reconciliation_repairs_drift_and_reports_it` in `tests/e2e.rs`) they
prove that a member slipped into another team's group, an account and a group the platform does
not know, and a password changed by hand are put right, and reported as drift. The platform also
checks the directory by itself every `RECONCILE_INTERVAL_SECONDS`, so the test freezes its
process (SIGSTOP) while it does the damage and looks at it: no pass can repair it before it was
seen. It then lets the platform go, asks for a check and reads the result in the directory, on TAK
Server and in the journal: it fails if nothing repairs. Another test that changes the directory by
hand and looks at the result must do the same (`PlatformFrozen` in `tests/common/mod.rs`). To try
such a test, run it many times with `RECONCILE_INTERVAL_SECONDS=1`. If it is interrupted at that
moment the platform stays frozen: `docker compose kill -s CONT app`, in `deploy/`, wakes it up.

The dates of an event are sent with nanoseconds, on every system, and must come back to the
microsecond, the precision of PostgreSQL, in the answer as in what is read later: the platform
drops the rest (`as_stored` in `crates/core/src/events.rs`). A clock counts nanoseconds on Linux
and microseconds on macOS: a test that takes its dates from the clock alone can pass on one and
fail on the other (`with_nanoseconds` in `tests/common/mod.rs` gives such dates everywhere).

The tests use random names and can be replayed on the same stack. A word after the command runs
only the tests whose name contains it. The whole suite takes about twenty minutes; it stops and
restarts the `app` container, stops the reverse proxy for a minute, and stops and restarts the mail
catcher.

## Checks against a bare TAK Server

The folder `spike/` holds the stack of phase 0: TAK Server and OpenLDAP alone, without the
platform, and scripted TAK clients in Python (`spike/README.md` says how to start it; its ports
can be moved in `spike/work/.env` so that it runs beside a local TeamTAK). It is where a
behaviour of TAK Server is established before the platform relies on it.

```bash
spike/tests/run-all.sh
```

`spike/tests/t9_group_directions.py` is the one behind the groups of an event: 80 checks of what
TAK Server (5.8 and 5.9) does with LDAP groups named `X`, `X_READ` and `X_WRITE` (who receives
whom, chat, a direction changed on an open session without a cut, an observer, the JSON of
`subscriptions/all`, what a member that only receives gets of a video feed, a device profile, a
file and a mission, what a player can learn of an observer through the API, a 48-character
name, and an observer that stays in its team's group and switches the team's channel off and on
as ATAK's Channels tool does). Run it again on a new version of TAK Server: a check that fails
says what changed.
`spike/tests/t10_observer_writes.py` is the one behind what an observer writes: 24 checks of the
data packages it uploads and of the Data Sync missions it writes in, and that nobody receives its
position meanwhile. It reads `MissionUseGroupsForContents` in `spike/work/tak/CoreConfig.xml` and
expects what goes with it: run it with the setting off, then on.
`python3 tests/t9_group_directions.py --phone 1` keeps a scene running for a real ATAK (its
header says how).

## A change of the directory's image

`scripts/test-directory.sh` builds the image of `deploy/ldap` and tries it on throwaway containers,
without a running stack: a new directory, the rights of each account, what the platform writes, a
crash, the load of an export. With `--from-stack` it also opens a **copy** of the running stack's
directory and compares every entry, as the platform and TAK Server read them, before and after.

## Restore proof

```bash
scripts/prove-restore.sh --yes
```

Proves the restore on a local installation: prepares teams, accesses and zips, takes a backup,
destroys the project's volumes and generated files, restores, and checks with the zips of before.

## A new version of TAK Server

How 5.9-RELEASE-24 was checked on 2026-12-14, to be done again for the next one:

1. **Compare the two ZIPs** before running anything: `CoreConfig.xsd` (a default that changes
   applies to every attribute `deploy/takserver/CoreConfig.tpl.xml` does not name), the
   Dockerfiles, the version of PostgreSQL, the database migrations in `SchemaManager.jar`, the
   certificate scripts `deploy/takserver/make-certs.sh` patches.
2. **Upgrade a throwaway installation.** The Compose project is always named `teamtak`, so a second
   one needs a Docker of its own: here an Ubuntu 24.04 container running its own Docker daemon, with
   a clone of the repository. Install the old version, run the integration tests, leave an event
   running, run `./install.sh --upgrade-tak`, check what was there before, then run the integration
   tests again and the restore proof.
3. **Go back**, both ways of the README: with the three lines of `deploy/.env`, then run the
   integration tests on the old version; by restoring the backup, then check what was there before.
4. **Install the new version from nothing.**
5. **Run the checks of `spike/`** on it (the version is written in `docker-compose.yml`,
   `scripts/lib.sh` and the tests `t4`, `t6` and `t8`).
6. **Read TAK Server's logs** and compare them with those of the old version: the tests do not see
   an error TAK Server catches.

All of it passed with 5.9, but for one test that failed on Linux with 5.8 too
(`event_rules_invitations_and_emails`: the platform answered with dates finer than those it
stores, corrected since). It was not checked with a real ATAK, WinTAK, iTAK
or TAK Aware, on an amd64 machine, with a real Let's Encrypt certificate on 8446 (one made for the
test was handed over), or on a large TAK Server database.

## A new version of CloudTAK

CloudTAK's version is written in `deploy/docker-compose.cloudtak.yml` (four images with the same tag).
Before moving to a new one, on a local installation with CloudTAK:

1. **Read its changelog** for the sign-in, its administration API (`crates/server/src/cloudtak.rs` calls
   it), `docker-compose.yml` and `.env.example` (a new service or variable).
2. **Update an installation that has data**, so that CloudTAK's database migrations run, then run the
   integration tests.
3. **Open it in a browser** from a team's page: sign in, see the map and the team's channel, regenerate
   the access and see the page signed out.

The installer was checked on throwaway installations, in a Debian 13 container running its own Docker
daemon: an installation of 1.11.1 updated without CloudTAK, then CloudTAK added with the command the
administration shows, the same command run twice, CloudTAK turned off and on again, a backup and a
restore with a file imported in CloudTAK, and new installations in production mode answering yes and
no.
