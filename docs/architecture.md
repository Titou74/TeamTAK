# Architecture

How TeamTAK is put together and what it does behind the web UI. To install it, see the
[README](../README.md).

## Services

Everything runs with Docker Compose, in the project `teamtak`.

| Service | Role |
|---|---|
| `caddy` | Web entry point: HTTPS with Let's Encrypt in production, plain HTTP in local mode |
| `app` | The platform: Rust API (axum, sqlx) serving the React UI as static files, and the reconciliation loop |
| `postgres` | The platform's database, the source of truth |
| `openldap` | Directory of TAK accounts and groups, written by the platform, read by TAK Server ([its image](#the-directorys-image)) |
| `takserver`, `takserver-db` | TAK Server and its database, built from the official tak.gov ZIP of the installed version (tested: 5.8 and 5.9) |
| `agent` | The host agent: reads the state of the machine and of this stack, takes the backups, restarts a service on request. The only service that holds the Docker socket |
| `mailpit` | Local mode only: catches outgoing e-mail so login codes can be read |
| `mediamtx` | The video server ([MediaMTX](https://github.com/bluenviron/mediamtx), MIT licence), when `VIDEO=on`: drones, cameras and phones publish to it, ATAK and other players watch from it ([Video streams](#video-streams)) |
| `cloudtak`, `cloudtak-tiles`, `cloudtak-events`, `cloudtak-retention`, `cloudtak-db`, `cloudtak-store` | [CloudTAK](https://github.com/dfpc-coe/CloudTAK) (AGPL-3.0), a TAK client in the browser, when `CLOUDTAK=on`: its application, its map tiles, its imports, its nightly cleaning, its database (PostGIS) and its file store (Garage) ([CloudTAK](#cloudtak)) |

## Ports

| Port | Use |
|---|---|
| 443, 80 | Web UI in production (80 serves the Let's Encrypt challenge and redirects to HTTPS) |
| 8480 | Web UI in local mode |
| 8089, and any other port of `TAK_CLIENT_PORTS` | TAK clients, mutual TLS ([Client ports](configuration.md#client-ports)) |
| 8443 | TAK Server's API, for TAK clients, mutual TLS: their channels, the files they send ([Channels on the devices](#channels-on-the-devices)) |
| 443 on `CLOUDTAK_HOST`; 8447 in local mode, or `CLOUDTAK_PORT` | CloudTAK, when `CLOUDTAK=on`, served by Caddy ([CloudTAK](#cloudtak)) |
| 8446 | TAK certificate enrollment |
| 8444, or `TAK_ADMIN_PORT` | TAK Server's own administration pages, served by Caddy to the platform's administrators ([TAK Server's administration](configuration.md#tak-servers-administration)) |
| 8554/tcp, 1935/tcp, 8890/udp, or `VIDEO_*_PORT` | The video server, when `VIDEO=on`: RTSP, RTMP and SRT ([Video streams](#video-streams)) |

Every client port of the machine leads to the same TLS input of TAK Server, 8089 inside its
container: TAK Server itself has a single input, and the monitoring watches that one. 8443 of the
machine is TAK Server's own 8443, published as it is: it asks for a client certificate, and gives
the administrator role to none of the certificates handed to TAK clients. The platform and Caddy
reach it over the Docker network.

## How it works

- **Accounts.** Sign-in is passwordless: a six-digit code sent by e-mail, valid ten minutes, usable
  once, rate-limited per address and per IP. The first sign-in of an address creates its account;
  an account without a team can do nothing and has no TAK access. Before a code is sent, the
  sign-in page passes an invisible anti-bot check, and a new code for the same address waits for a
  countdown (see [Login protections](#login-protections)). Who may sign up is a setting (see
  [Sign-ups and team approval](#sign-ups-and-team-approval)). Every sign-in accepts the
  [terms of use](#terms-of-use) first.
- **Teams.** One team is one TAK group (its name is the channel shown in ATAK and iTAK, see
  [Channels on the devices](#channels-on-the-devices)). By default an
  administrator approves team requests and sets the member cap; that is the only approval step,
  and it can be turned off. A team leader invites members by e-mail, up to the cap. The name of a
  team that was once active is never given to another team, even once it is deleted.
- **TAK accesses.** The leader picks the mode: one shared identity for the team (the default), or
  one account per member. In either mode the leader can add named external accesses for people
  outside the platform. Each access can be handed over as a QR code, as a username and password, or as a
  zip (with or without a client certificate). No zip ever holds a callsign, a team colour, a role
  or a group.
- **Virtual teams.** An administrator can create a team for people who have no account on the
  platform: it has no member and holds one shared access, which the administrators hand out. See
  [Virtual teams](#virtual-teams).
- **Certificates** are issued by TAK Server's own enrollment, including those shipped in zips: the
  platform submits the signing request with the access's account. *Regenerate* revokes every
  certificate of the access, changes its password and enrolls again. *Remove* revokes, then deletes
  the account.
- **Cross-team events.** A team leader creates an event with a start and an end and invites other
  teams; each invited team's leader accepts or declines. No administrator is involved. While the
  event runs, every TAK account of the host and of the teams that accepted is also in a group of
  the event, which ATAK and iTAK show as one more channel, named
  `evt-<event name>-<YYMMDD>`: the teams see each other. The group appears at the start and
  disappears at the end by itself, on devices that stay connected; nothing is added to any zip.
  A team that leaves, is removed or is suspended loses it at once. Dates are entered and shown
  in the browser's time zone and stored in UTC.
  An event can have several groups (factions that must not see each other) and observers, who
  see every group and are seen by none of them: see
  [Event groups and observers](#event-groups-and-observers).
  An administrator can also organise an event from the administration area (`organizer = admin`
  in the `events` table): it has no host team, and the administrator puts active teams in it
  directly, with no invitation to answer, takes them out, changes the dates, ends it or cancels
  it. The leaders of a team put in are told by e-mail and can still make their team leave; the
  administrators are then told. An event hosted by a team stays the team's to run: an
  administrator can only cancel it.
- **Video streams.** A member or a leader declares a stream (a drone, a camera, a phone) for the
  team's channel or for an event; it gets an address to publish to and one to watch from, each
  with its own key, and TAK Server lists it to the members of the team's channel, or of the
  group the team plays in for an event's stream, so ATAK shows it without anything to type
  ([Video streams](#video-streams)).
- **Maps.** The administrators keep a catalogue of map sources; a team's leaders pick the team's
  maps from it, and an event's organisers the event's, which go to every group of the event. TAK
  Server hands them to the devices of each channel, as device profiles, when ATAK starts and
  connects, and ATAK lists them among its maps ([Maps](#maps)).
- **Team files.** A team's members see the TAK Server files of the team's channels (data
  packages, files of Data Sync missions), download them, and send files to them, from the team
  page ([Team files](#team-files)).
- **Reconciliation.** PostgreSQL is the source of truth. After every change, every minute, and at
  the instant an event starts or ends, a pass compares it with OpenLDAP and TAK Server and corrects
  the difference: accounts, group memberships (a player's group, or its read-only form for an
  observer), passwords, certificates that should not work, sessions left with no group, with a
  group in the wrong direction or without a group they must have (unless the person switched
  that channel off on the device), the video feeds TAK Server lists and the groups it lists
  each to, the devices still using a video stream that no longer works, and the device profiles
  that carry the maps. A pass reads
  every TAK access and every group of OpenLDAP in one search each, more than the 500 entries
  OpenLDAP answers by default: the directory's configuration lifts that limit for the platform's and
  TAK Server's service accounts (`olcLimits` in `deploy/ldap/config.ldif`). What a pass corrects without the platform having asked for
  it is reported as drift in the administration area. TAK Server sometimes keeps listing a
  session whose connection is gone, without any group, and refuses to cut it (when a device
  disconnects right after connecting, more often just after TAK Server started). Such a leftover
  sees nothing and nobody sees it: a pass logs it as a warning instead of failing, and it
  disappears when TAK Server restarts.
- **The web UI in the browser's cache.** The pages are sent with `Cache-Control: no-cache`: the
  browser asks each time whether they changed, so an update of TeamTAK shows at the next page load.
  The files under `/assets` have a hash of their content in their name and are kept for a year. One
  that belongs to another version is answered 404. The API's answers are never kept (`no-store`).

## Channels on the devices

A team's TAK group is what keeps it apart from the other teams: TAK Server only passes a device
the traffic of its groups, whatever the device shows. ATAK and iTAK also list those groups as
channels, which the user can switch off and on. Two things make that list appear:

- **The list comes from TAK Server's API.** The device asks for it with its own certificate
  (`GET /Marti/api/groups/all?useCache=true`) on port 8443 of the server, whatever port it streams
  on; ATAK reads it there again when TAK Server says the groups changed, an event's group for
  instance. Hence 8443 is published for TAK clients, and the monitoring shows it as not published
  when Docker does not lead it to TAK Server. TeamTAK 1.0.7 and older kept 8443 for TAK Server's
  administration pages, and devices showed no channel at all.
- **ATAK shows its Channels tool only once told to**, by two preferences: `prefs_enable_channels`
  and `prefs_enable_channels_host-<server>`. TAK Server hands them out in the profile a device gets
  when it enrolls (a QR code, a username and password, a zip without certificate), because
  channels are on in its configuration (`x509useGroupCache`). A device that connects with the
  certificate of a zip never enrolls, so every zip carries both preferences, for the server's
  address, as TAK Server writes them.

The team's group is switched on from the first connection (`x509useGroupCacheDefaultActive`). With
a shared identity, a channel switched off on one device is off for all the devices of the team
(phase 0).

**A channel given later is switched on by the platform.** TAK Server keeps, for every account
that connected once, the list of its channels and whether each is on. It is set to add a group
the account gets later switched off (`x509useGroupCacheDefaultUpdatesActive="false"`), and the
platform switches on what it gives, an event's channel at its start for instance. Right after
writing the membership, a pass reads what TAK Server keeps for the account
(`GET /Marti/api/groups/user?username=…`), adds the given channel to it, switched on, as TAK
Server describes it (`GET /Marti/api/groups/{name}/{direction}`, which registers a group TAK
Server has not met yet and gives its bit position), leaves every other channel as the person set
it, and stores the list (`PUT /Marti/api/groups/activeForce?username=…`). TAK Server applies it to
the account's open sessions and tells its devices to read their channels again. Nothing is stored
for an account that never connected: its first connection switches every channel on. A group
whose channel cannot be switched on is not left in the directory, where it would reach the
devices switched off without anything saying later that nobody chose that: while TAK Server does
not answer, an account that existed is given no group, and a membership whose channel TAK Server
failed to switch on is taken back; the pass reports it and the next one gives the group again.

The setting was `true` until TeamTAK 1.6.0, and TAK Server then switched back on, within the
second, every channel switched off in TAK Aware. TAK Aware does not send the channels with their
flags as ATAK does: it sends the bit positions of the channels left on
(`PUT /Marti/api/groups/activebits`). TAK Server then keeps those alone, reads the account's
groups again, finds the others missing from what it keeps and adds them back as groups the
account has just got, switched on or off as that setting says.

**A channel switched off is the person's choice, and the server's doing.** When a channel is
unticked in ATAK's Channels tool, the device sends its groups back with their `active` flags
(`PUT /Marti/api/groups/active?clientUid=…`); TAK Aware sends the channels left on, as above. TAK
Server keeps the choice with the account, not with the connection: it holds after the device
reconnects, after TAK Server reads the directory again (every `LDAP_UPDATE_INTERVAL` seconds),
and after the platform asks it to read the account's groups again. A channel that is off is off
both ways: the account is no longer received by the members of that group, who are told it left
(a `t-x-d-d` message), and no longer receives them; its session stays open, and
`subscriptions/all` stops listing that group for it. The platform leaves that choice alone: a
pass that finds a session without a group the directory gives asks TAK Server what the account
switched off (`GET /Marti/api/groups/user?username=…`, each group with its `active` flag) and
refreshes the session only for a group that is missing without having been switched off. A person
can switch every channel off: the session stays open without any group, receives and is received
by nobody, and gets a channel back on the same connection when the person switches one on; a
pass does not cut it. Checked on TAK Server 5.8 with scripted devices, with ATAK's call and with
TAK Aware's (`spike/tests/t9_group_directions.py`, section 8, and the integration tests).

**The only channel of an account cannot be switched off.** Each time TAK Server reads the groups
of an account that has one group only (at a connection, every `LDAP_UPDATE_INTERVAL` seconds,
when a channel is switched), it gives that group to the session whatever was chosen
(`ActiveGroupCacheHelper.assignGroupsCheckCache`), and no setting changes it. It still stores
the choice: the device shows the channel off while positions go on passing both ways. An
account that is left with its team's channel alone when an event ends, the channel off, gets it
back on the same way. Most accounts have their team's channel only outside events: there, the
switch of the device does nothing.

**A channel name is set once and never given twice.** Data Sync missions, points and files hang
on the name of a TAK group, and TAK Server keeps them after the group is gone: whoever got the
name again would get them. So:

- a team's channel is the slug of its name (lowercase, accents folded, 32 characters at most);
- an event's channel is `evt-<name part>-<YYMMDD>`: the slug of the event's name cut to 24
  characters, which the organiser may change in the creation form, and the day the event starts
  as entered, in the organiser's time zone. It stays when the dates of the event move.
  Events created before version 1.4 keep their `evt-<event name>`;
- a group added to an event has `<event's channel>-<group part>` (12 characters at most), 48
  characters in all at most. Renaming a group changes the name TeamTAK shows, never its channel;
- the table `channel_names` holds every name ever given, to a team once it is active or to a
  group of an event: a new team or event whose channel is in it is refused (`team_name_taken`,
  `event_name_taken`, `channel_name_taken`). Only a group deleted before its event starts gives
  its name back, since nothing ever existed in TAK Server under it; one deleted while the event
  runs keeps it taken for good, and so does one the organisers sent a data package to ahead of
  the start ([Team files](#team-files)): the file is in TAK Server under that name.

## Event groups and observers

An event starts with one group, named after it. Its organisers (the leaders of the host team, or
the administrators for an event they organise) can add groups, ten at most, at any time while the
event is open, before or during it: factions that must not see each other, "Blue force" and "Red
force" for instance. A group can be deleted at any time while the event is open, during it too,
but never the first: the teams placed in it go to the first group and its accesses back with
their team, on their open connections, and the leaders of the team of each such access are told
by e-mail. Once the event has started, its channel leaves the devices and the directory, and what
was shared on it (Data Sync missions, files) stays in TAK Server, where no device of the event
sees it any more.

- **Placements.** The organisers place each team, the host included, in a group or among the
  **observers**; a team nobody placed is in the first group. The group can be chosen with the
  invitation. They can also place a single individual or external access apart from its team, in
  another group or as an observer: a supervisor is usually an external access of the host team
  placed as an observer. A shared access is its team and always follows it. Placements change
  at any time while the event is open; the next pass, run with the request, applies them to the
  devices connected, without cutting them.
- **TAK Server's group directions.** A device sends to the groups it has IN and receives from
  those it has OUT; a message from A reaches B when A has a group IN that B has OUT. TAK Server
  derives the directions from the name of the LDAP group, with its default settings
  (`readGroupSuffix`, `writeGroupSuffix`; nothing is changed in `CoreConfig.xml`): `cn=X` gives
  the TAK group `X` in both directions, `cn=X_READ` gives `X` OUT only. Channel names are
  lowercase, so none ends in a suffix by accident.
- **A player** of a group is in `cn=<channel>` of that group, besides its team's group: it sees
  the members of its group and they see it, and it has nothing of the other groups.
- **An observer**, while the event runs, is in `cn=<channel>_READ` for the channel of every group
  of the event and for the observers' channel of the event (where the data packages meant for
  the observers alone are stored, see [Team files](#team-files)), and stays in `cn=<team>` like
  any access of its team: it receives every group of the event and none of them receives it. To be seen by a group, the person connects with
  another access, placed as a player. Before and after the event the access is an ordinary
  access of its team. An access is never in a group and in its read-only form at once.
- **Its own team still sees an observer**, on the team's channel, and a whole team that observes
  keeps seeing itself: the server does not hide an access from its team. Hiding from the team is
  the person's choice on the device: in ATAK's Channels tool, they switch the team's channel off
  (see [Channels on the devices](#channels-on-the-devices)), and the team stops receiving them
  at once. Three things follow, which the pages state: channels are on by default, so an
  observer is seen by its team until the person acts; a channel switched off no longer shows the
  team to the observer either; with a shared access the choice applies to every device of the
  team at once.
- **What an observer writes.** Its position and its messages to everyone or to a contact reach no
  group of the event, since TAK Server has no IN group there to route them to; they reach its own
  team while the team's channel is on. What it sends to the server on purpose does reach the
  groups, under its name:
  - a **data package** it uploads (`POST /Marti/sync/missionupload`) is stored for every group
    its account has switched on, directions ignored. With one channel left on in ATAK's Channels
    tool, it goes to that group alone. A package sent to a contact rather than to the server
    does not arrive: ATAK announces it with a message on the stream, which is routed like the
    chat;
  - in a **Data Sync mission** of a group it watches, it adds and removes files (HTTP, directions
    ignored) and places, edits and removes map items. ATAK sends a map item on the stream,
    addressed to the mission by its name. By default TAK Server gives it the groups its sender
    sends to: for an observer none of the mission's, and the item was dropped without a word.
    `MissionUseGroupsForContents="true"` (`<network>` of `CoreConfig.xml`, not set up to 1.9.0)
    gives it the mission's groups instead, provided the sender has one of them in either
    direction. The same holds for the mission's chat, with one consequence the pages state: ATAK
    writes the sender's position in the `<point>` of every chat message (`GeoChatService`), so a
    message written in a mission's chat hands it to the devices that follow the mission. ATAK
    does not show it on the map. An item addressed to a mission by its `mission-guid` is not
    covered by the setting (5.8); ATAK uses the name.

  `spike/tests/t10_observer_writes.py` checks all of it with the setting off and on.

  `MissionStrictUidMissionMembership="true"`, next to it in `CoreConfig.xml`, keeps a map item of a
  mission in that mission: sent again without the mission, or to another one, TAK Server drops it.
  It is the default of 5.8, but no longer of 5.9, so it is set since the release after 1.10.0.
- **Whether the observers may write to the groups** is the organisers' choice, a box on the
  event's page (`events.observers_may_write`, migration 0023, off by default;
  `PUT /api/teams/{id}/events/{event_id}/observer-writes` and
  `PUT /api/admin/events/{id}/observer-writes`, `{"allowed": …}`, while the event is open). It is
  **TeamTAK's rule only**: without it, a team that observes sends no file to a group and adds none
  to a mission one of the event's channels has (`403 observers_may_not_write`). Nothing of it is
  written to TAK Server, where nothing could enforce it: an upload takes the sender's groups
  whatever their direction, `MissionUseGroupsForContents` is one setting for the whole server read
  at its start, and a mission's role cannot be set below the mission's default one for an account
  (`validateRoleAssignment`). Receiving a group's channel is therefore enough to write to it from a
  device, and the page says so next to the box. Ticking it asks for a confirmation that states the
  risk (a data package sent from the device goes to every channel switched on there, so to every
  group) and the solution (leave only the channel of the intended group on while sending, or send
  from the team's Files tab, where the group is picked); the same stays on the page, for the
  organisers and the observers, as long as it is on.
- **What an observer is not.** Four limits are stated wherever an observer is chosen and on the
  page of the team whose access observes:
  - the last position of an access made an observer during the event stays on the devices of the
    event's groups until it goes stale: TAK Server tells them nothing;
  - devices on the same local network still see each other without the server (ATAK's mesh
    networking);
  - an observer is hidden on the map and in the chat, not from TAK Server's API: with their own
    certificate on 8443, a member of a group it watches can list its session
    (`/Marti/api/subscriptions/all`, `/Marti/api/contacts/all`: callsign, TAK username, IP
    address, groups), though not read its position. No setting of TAK Server closes this, and
    ATAK needs 8443;
  - what an observer writes says who wrote it: a data package carries its TAK username, a map
    item or a message in a mission its callsign, and it appears among the subscribers of a
    mission it joins.
- **What TAK Server hands by group, whatever the direction**: video feeds, device profiles, files
  of Enterprise Sync and Data Sync missions go to every account that has the group, OUT only
  included. An observer gets the video, the maps and the files of every group it watches, with
  nothing more to do ([Video streams](#video-streams), [Maps](#maps),
  [Team files](#team-files)).
- **Who sees the composition.** The organisers see every group, every team and every access
  placed apart (`GET …/events/{id}/placements`), observers included, and so do the administrators
  in the administration area. A participating team is shown its own group and channel, the teams
  that play in that same group, and where its own accesses stand (a member: their own access);
  nothing of the other groups or of who observes. The page of a team shows what that team is
  given, whoever reads it: an administrator who opens an event from a team that takes part in it,
  or is invited to it, sees what its leaders see, so who plays against whom is never on a page a
  player of the event may have open. A team that observes is listed to no other team. E-mails
  name the channel of the team they are written to.
- **An access placed apart stays where it is.** Moving a team (`PUT …/placements/teams/{id}`)
  changes the team's own placement and nothing else: the accesses that follow it go with it, the
  ones placed apart (an organiser's access among the observers, say) keep their place until the
  organisers move them or put them back with their team.
- **The event's page.** Each event has its own page: `/teams/<team>/events/<event>` seen from a
  team concerned by it (its host, a team taking part, a team invited), `/admin/events/<event>`
  from the administration area. It reads `GET /api/teams/{id}/events/{event_id}` or
  `GET /api/admin/events/{id}`, the same view of the event as the lists. The lists only give the
  event's name, dates and where the team stands, and link to the page. The page says when the
  event takes place, where the team stands (its group and the channel its devices show), what the
  viewer may change and, when nothing, why; then the groups, two on a line, each in a card with
  its channel, its teams, the accesses placed apart in it and, for those who run the event, its
  data packages; under them the observers, in one card over the whole width and in a colour of
  its own, with their data packages and the box that lets them send data to the groups; the
  video streams, the maps, and the ways to stop. For those who run the event, each team and each
  access placed apart has a **Move** button that lists where it can go, and a team opens on the
  list of its individual and external accesses, each with its place: with its team, or apart in
  a group or among the observers. Whoever may not change the event reads the same page without
  the buttons; `permissions.composition` of the view says whether the viewer is given the whole
  composition, also once the event is over. A new event opens on its page, and the page leads
  back to the **Events** tab of the team (`/teams/<team>?tab=events`), which the e-mails about
  an event link to as well.
- **In the database**: `event_groups` (display name, channel, position; the lowest position is the
  first group, whose channel `events.group_name` also holds) and `event_placements` (a team or an
  access, as a player of a group or as an observer). A placement of a team that left the event is
  forgotten with its participation. `events.observer_channel` (migration 0018, TeamTAK 1.7.0)
  held an observers' channel per event, in which the observers saw each other; migration 0019
  dropped it, and the names of those that were live stay in `channel_names`. Migration 0022
  brings the column back for another use: the channel of the data packages meant for the
  observers alone, which they hold read-only ([Team files](#team-files)).
- **In the reconciliation.** The groups of each access at a given time are computed by one pure
  function (`teamtak_core::events::access_groups`) from the events, their groups and the
  placements, read in one database snapshot. TAK Server lists a session's groups with their
  direction (`/Marti/api/subscriptions/all`): a pass compares both, so a player made an observer,
  whose group keeps its name and loses a direction, has its open session refreshed
  (`GET /Marti/api/groups/update/{username}`) within seconds, never cut. The LDAP group of the
  new place is written before the old one is removed, so the account is never without a group.
  What the start or the end of an event calls for is the schedule at work, not drift: every
  channel of the event and the read-only memberships. The group of an access's own team is never
  among them: an access keeps it whatever it does in an event.

Left out for now: reordering groups, a role seen by everyone that sees nothing (`_WRITE`), and
visibility between two groups that goes one way only. Still to be checked on a real device: how
ATAK's Channels tool shows a group received only and a 48-character name, and that unticking the
team's channel there does what the scripted devices did.

## Video streams

The video server, MediaMTX, runs next to TAK Server when `VIDEO=on` (the default of a new
installation; [configuration](configuration.md#video-server)). It carries the streams; the
platform decides which exist and who may use them.

- **A stream is declared.** On the team page, a leader or a member gives it a name ("Drone 1") and
  says what it is for: the team's channel, or an event the team takes part in and that is not
  over. Its path on the video server is `<channel>/<name>`, with the team's channel or the
  event's own (the one of its first group), for example `alpha/drone-1` or
  `evt-exercise-261205/drone-1`. The path is set when the stream is declared and never changes:
  it says nothing of the group the team plays in. A team has at most 20 streams of its own and
  20 per event, and a name serves once in an event. A member manages (changes the keys of,
  deletes) the streams they declared, a leader every stream of the team.
- **Two keys of its own.** One to publish (`publish` user), one to watch (`view` user). They are
  not TAK passwords: RTSP, RTMP and SRT send them unencrypted, and a key that leaks opens that one
  stream, never a TAK account. They are derived from `APP_SECRET`, the stream's identifier and a
  generation that *Change the keys* raises; nothing is stored. The keys are a secret of the team:
  its leaders and members see them, an administrator does not, and the audit log records who was
  shown them.
- **The addresses handed out** name the public host and the published ports:
  `rtsp://publish:<key>@host:8554/alpha/drone-1`,
  `rtmp://host:1935/alpha/drone-1?user=publish&pass=<key>`,
  `srt://host:8890?streamid=publish:alpha/drone-1:publish:<key>` (and the same with `view` and
  `read` to watch). RTSP only goes over TCP: one port to open, and it crosses NAT.
- **The video server asks the platform** about every device that connects (MediaMTX's HTTP
  authentication): the platform answers on its internal port, 8081, which Caddy does not pass on,
  over a Docker network the two share alone (`video`). A device is let in when the path is that of
  a declared stream, the stream is valid now, and the key is the right one for what it asks:
  publishing takes the publish key, watching either key. A relay path (below) names the view key
  itself and needs no credentials; it only watches.
- **Valid while its channel exists**: the team is active and, for an event's stream, the event
  runs and the team takes part. It is the rule of the team's TAK groups, applied at the same
  instants. Outside it, the keys are refused.
- **In ATAK by itself.** The reconciliation registers each valid stream in TAK Server's video
  manager, for its groups only (`POST /Marti/api/video?group=…`, one `group` per group), with its
  relay address and RTSP over TCP. TAK Server hands a feed to the devices that have one of its
  groups, so a stream shows up in ATAK among the server's videos for those members and nobody
  else; an event's streams appear at its start and leave at its end. New keys update the address
  there. Feeds whose identifier does not start with `teamtak-video-` were registered by someone
  else and are left alone.
- **The relay address, for ATAK.** ATAK imports the server's videos from TAK Server's legacy list
  (`GET /Marti/vcm`, XML), where TAK Server cuts each address into protocol, host, port and path
  and drops its user and password (`Feed(FeedV2)`, 5.8); TAK Aware reads the address whole
  (`GET /Marti/api/video`). An address with `view:<key>@` therefore played in TAK Aware and failed
  in ATAK. The feed's address puts the view key in the path instead, with no credentials:
  `rtsp://host:8554/alpha/drone-1/<view key>`. MediaMTX relays that path from the stream's own
  (a path of its configuration, `mediamtx.yml`, that reads `rtsp://view:<key>@127.0.0.1:8554/…`
  when a device asks for it), and the platform lets in whoever names the right key. Neither the
  journal, nor the logs, nor the team page, nor the monitoring shows a relay path: they name the
  stream's path, and count the devices watching through the relay among its viewers. New keys
  give a new relay path; the devices on the old one are cut. MediaMTX writes the paths it serves
  in its own container logs, key included, as it does any path. `install.sh` restarts the video
  server when `mediamtx.yml` changed: mounted as a single file, a new one stays unseen by a
  running container.
- **Which groups.** A stream of a team's channel is listed to the team's group. A stream declared
  for an event is listed to the channel of the group its team plays in; to every channel of the
  event when its team observes; and to every channel when the organisers of the event show it to
  every group (on the event's page, `PUT …/events/{id}/streams/{stream}`,
  recorded in the audit log on the team of the stream). Devices that observe get it through the
  groups they watch. When the team is moved to another group, the stream follows it: the group
  it left stops listing it at the next pass, the one it joins lists it, and a drone keeps
  publishing to the same address with the same key.
- **Changing the groups of a feed.** TAK Server sets the groups of a feed when it creates it,
  never changes them afterwards and does not give them back (`VideoConnectionManagerV2`, 5.8).
  The platform therefore remembers the groups each feed was last registered for
  (`video_streams.listed_groups`); a feed registered for other groups than it must have is
  removed and registered again under the same identifier (journal: "Video stream listed to other
  groups in TAK Server"). A team of another group is told the stream exists only while TAK
  Server lists it to its own devices, and never its keys.
- **Devices cut when a stream stops working.** The video server checks a key when a device
  connects, not afterwards. *Change the keys* and *Delete* disconnect at once whoever publishes
  to or watches the stream; at the end of an event, when a team is suspended or deleted, the
  reconciliation pass does the same (journal: "Devices disconnected from a video stream").
- **Nothing is recorded**, and nothing of the video server needs a backup: the streams are in the
  platform's database, their keys follow from `APP_SECRET`.

What the platform reads of the video server, the live streams and their viewers, comes from its
control API (9997), which is not published either. The team page shows each stream live or not;
the monitoring page lists the live streams of every team ([monitoring](monitoring.md)).

## CloudTAK

CloudTAK shows a team's map in the browser. It is another project's program, under the AGPL-3.0: it
runs unmodified, from the images its project publishes, and TeamTAK only calls its HTTP API over the
Docker network. None of its code is in TeamTAK. It is optional
([how to install it](configuration.md#cloudtak)).

**Opening it.** Somebody in several teams has several TAK accounts, so CloudTAK is reached from a team's
page, with one access: the **CloudTAK** button beside **Show the access**, on every access the person
may use, shows a link to CloudTAK with the username and the password to copy. People sign in on
CloudTAK's own page. CloudTAK has TAK Server check the password (port 8446) and, the first time,
enrolls a certificate for that username, as a phone does: TeamTAK lists it among the access's
certificates and devices. Nothing of this goes through TeamTAK; the audit log records who was shown the
credentials.

**CloudTAK** is also in the menu, for everybody signed in. No access is chosen there, so it
opens a dialog first: CloudTAK asks for the username and password of a TAK access, not for the TeamTAK
account, which has no password, and this is the way to them. From an access, where they are on screen,
the button opens CloudTAK at once.

The same username and password open CloudTAK's application for phones, which asks for the server's
address the first time (read in its code, not tried on a phone). It needs HTTPS with a publicly trusted
certificate, which a production installation has.

**The limits people see**, said where the link is:

- A browser holds one CloudTAK account at a time: to use another access, sign out of CloudTAK first.
- Everybody who opens CloudTAK with a shared access is one and the same contact on the map
  (`ANDROID-CloudTAK-<username>`), with one callsign and one set of drawings and settings.
- The first time, CloudTAK asks for a callsign, a colour and a role.

**What outlives an access.** CloudTAK keeps its own sessions, tied to the TAK username. After
**Regenerate**, they would work again as soon as anybody signed in with the new password: somebody who
left the team would be back on the map. So the platform has CloudTAK close them all as part of the
regeneration, before it shows the new password; the drawings and settings stay. CloudTAK's API tokens,
and the connections opened with them, could not be closed this way: Caddy lets nobody make any. When an
access is removed, CloudTAK deletes everything it keeps of it, within a minute. What is to be done is
noted in the platform's database (`cloudtak_cleanups`) with the change itself, and tried again while
CloudTAK does not answer, or the day it is turned on again.

**Its configuration** is the platform's doing, when CloudTAK starts for the first time and again at
each start of the platform: TAK Server's addresses, a certificate TAK Server knows as administrator
(`teamtak-cloudtak`, made by `install.sh`), and a TAK account of the same name, in no channel, which
administers CloudTAK. No access can take that name, and the reconciliation leaves both alone. Until
it is configured, CloudTAK accepts a configuration from anybody; Caddy refuses that request from
outside, before and after (`deploy/caddy/cloudtak.caddy`).

**Isolation.** CloudTAK's services sit on a Docker network of their own, which only Caddy, the platform
and TAK Server join: they reach neither the directory nor the databases of TeamTAK. They publish no
port. The browser's TeamTAK session is not passed on to them.

## Maps

An ATAK map source is a small XML file (`customMapSource`): a name, zoom levels, a tile type and
a URL template with `{$z}`, `{$x}` and `{$y}`. ATAK lists it among its maps (Mobile tab) and
fetches the tiles it needs while the map is shown. Nothing of the map itself goes through the
server or to the phone in advance.

- **The catalogue belongs to the administrators** (Administration, Maps). They upload map source
  files, or a zip of them such as a data package exported from ATAK, or add a suggested source.
  A file is checked before it is kept: a `customMapSource` root, a name, an `http(s)` tile URL
  with `{$z}`, `{$x}` and `{$y}` (or `{$q}`), and no DTD, since it goes to phones as it is. A
  device keeps a map source by its file name, so the catalogue keeps the uploaded name when it is
  plain (`IGN-Plan.xml`), and a file of the same name replaces the old one, on the phones too.
- **The catalogue is sorted by area.** An administrator who adds maps says which area they cover:
  the world, a continent or a country. The catalogue, the suggested sources, the maps of a team or
  of an event and the dialog that picks them list the maps under the name of their area, the world
  first. The area of a map can be changed afterwards (its next checks look there), and a map
  added before 1.15 whose area could not be told from its provider is listed under *Area to be
  specified*. An area is a region code of Unicode's CLDR (`001` the world, `150` Europe, `FR`
  France; `teamtak_core::regions`). The browser names the countries in the reader's language.
- **A team's leaders add sources of their own** from the team page, the same way (a file or a
  zip). Only their team sees them; they go on the team's channel at once, and the leaders can also
  pick them for an event their team hosts. They have no area: they are listed apart, as the team's
  own. The administrators see them in a list of their own, below the catalogue, with the team's
  name, and can remove them.
- **Every source is checked before anyone gets it.** Besides reading the file, TeamTAK fetches
  one of its tiles, the way a phone would: the lowest zoom level the source offers, then a few
  levels deeper, in the area it covers (the capital of a country: a national map has no tile
  elsewhere), then over France, the equator and New York, until one comes back as an image (PNG,
  JPEG, GIF or WebP). A source with no such tile is refused, with what the provider answered.
  The fetch goes to public addresses only: a name or address that leads to a private, local or
  reserved network (the stack's own services among them) is refused, even after a redirect.
  Every source is checked again every six hours; one that fails twice in a row is held back from
  the devices (its profiles no longer carry it, the team page and the catalogue say why) until a
  check finds it working again, which the audit log records too. *Check again* runs a check at
  once. A check runs from the server: a provider that answers the server differently from the
  phones (a blocked address range, a key bound to an app) gives a different result.
- **What each provider allows** is shown next to each source, as far as TeamTAK knows it: open
  data (the public services of mapping agencies), light use without mass downloads (OpenTopoMap, a
  volunteer server; EOX's Sentinel-2 mosaic), no offline use (OpenStreetMap's own tile servers,
  whose policy also wants an attribution on the map, which ATAK does not show; Belgium's CartoWeb;
  Esri's World Imagery), restricted (Google, Bing: their tiles only through their own
  applications and terms), or unknown. Only the first two kinds are suggested
  ([Suggested maps](#suggested-maps)). A restricted source can still be added, by an
  administrator or by a team's leaders; it is flagged wherever it is picked.
- **Who picks.** A team's leaders pick the maps of the team's channel, an event's organisers the
  maps of the event (the leaders of the host team, from the catalogue and their team's own
  sources, or the administrators for an event they organise, from the catalogue), at most 30
  per team and per event. The maps of an event are the same for every group of the event. Every
  member sees them and can download them.
- **Device profiles.** The reconciliation keeps one device profile in TAK Server per group that
  has maps and exists now (TAK Server 5.8's device profiles, `/Marti/api/device/profile`):
  - `teamtak-maps-<channel>`, applied on connection, for that group only. A device that asks for
    its profiles (`GET /Marti/api/device/profile/connection?clientUid=…&syncSecago=…`, with its
    certificate on 8443) gets the profiles of the groups of its streaming connection, as a data
    package that ATAK imports by itself. A running event has one such profile per group, each
    with the maps of the event: every channel gets them from the start to the end, a group added
    while the event runs from the pass that follows, and a device that observes through the
    groups it watches. A suspended team has none.
  - `teamtak-enrollment`, applied at enrollment, for the group of every active team. It holds one
    preference file, which turns on ATAK's *Apply TAK Server profile updates*
    (`deviceProfileEnableOnConnect`): it is off in ATAK by default, and ATAK then asks for no
    profile when it connects. A device enrolled by QR code or by username and password gets it;
    every connection zip sets the same preference. Nothing else is set: no callsign, team colour,
    role or group.

  Profiles whose name does not start with `teamtak-` were made by someone else, in TAK Server's
  own pages, and are left alone.
- **When a device gets them.** ATAK asks a server for its profiles once per launch: the first
  time it connects to that server after it starts, giving the seconds since it last asked that
  server (everything, the first time). TAK Server answers with the profiles changed since (every
  file added or removed counts as a change), and logs `Returning connection profile for <device
  uid>` only when it sends files. Reconnecting, or removing the server in ATAK and adding it
  again, asks for nothing: a device already running gets new maps, or those of an event that
  just started, the next time ATAK starts. ATAK imports the package by itself, without a prompt,
  copies each map source to `atak/imagery/` and deletes the package, so nothing shows among its
  data packages. Checked with ATAK 5.6.0 on Android 13, and in ATAK-CIV's source
  (`CotMapServerListener`, `DeviceProfileOperation`).
- **Limits.**
  - A profile adds files to a device and never removes any. A map taken off a channel, removed
    from the catalogue, or that of an event that ended, stays on the phones that have it: delete
    it there if it must go (its file is in `atak/imagery/`).
  - TAK Server's guide describes device profiles for ATAK only. For iTAK, or for ATAK with the
    setting off (a device set up with a zip from TeamTAK 1.1.0 or older), the team page offers the
    maps its devices get now (the team's and those of the events running) as a data package to
    import by hand.
  - Offline maps (MBTiles, SQLite) are not handed out: they are large. Downloading an area for
    offline use from a map source is up to the user, only where its provider allows it, and only
    for an event's zone.

### Suggested maps

Topographic maps and aerial photographs that need neither a key nor an account, and whose terms let
a server hand their address to a few dozen phones (`SUGGESTIONS` in `crates/core/src/maps.rs`; terms
read and tiles fetched on 2026-12-17). Their name in ATAK carries the provider's, which most licences
ask for and which ATAK shows nowhere on the map.

| Area | Topographic map | Aerial photographs |
|---|---|---|
| World | OpenTopoMap; TopPlusOpen World (zoom 13) | Sentinel-2 2016 (10 m a pixel) |
| Europe | TopPlusOpen Europe (zoom 16) | |
| France | Plan IGN; LiDAR HD relief | IGN |
| Germany | basemap.de | |
| Switzerland | swisstopo | SWISSIMAGE |
| Austria | basemap.at | basemap.at |
| Spain | IGN MTN | PNOA |
| Netherlands | BRT | Luchtfoto |
| Luxembourg | ACT | ACT |
| Czechia | ČÚZK | ČÚZK |
| Poland | | GUGiK |
| United States | USGS Topo (zoom 16) | USGS (zoom 16) |
| Argentina | IGN (zoom 13) | |
| Japan | GSI | GSI |

Looked at and left out: precise photographs of the whole world (none is open: Google, Bing and Esri
restrict theirs, and Sentinel-2 mosaics after 2016 are for non-commercial use); CyclOSM and the other
servers of OpenStreetMap France (public, non-profit sites only, attribution on the map); Belgium's
CartoWeb (non-commercial, no copies); Norway (the present service closes on 13 April 2027, a new one
opens in January); Canada (the base map without names); Finland and New Zealand (a key). An
administrator can still add one of them by hand, where its terms are met. To check every suggestion
against its provider:

```bash
cargo test -p teamtak-core suggested_map -- --ignored
```

## Team files

TAK Server keeps two kinds of files a team cares about: **data packages** in Enterprise Sync,
sent to the server by a device (ATAK lists them among the server's data packages), and the
**files of Data Sync missions**, created in ATAK. The team page shows both to the team's leaders
and members (not to an administrator outside the team: they are the team's, like its
credentials).

- **What a team sees is what its devices would get now.** A file or a mission is listed when its
  groups meet the team's: the team's own group and, for each event it takes part in while the
  event runs, the channel of the group it plays in, or every channel of the event when the team
  observes. An access placed apart from its team is not counted: the page is the team's. The
  platform reads TAK Server with an administrator's certificate, which
  sees every file and every mission, so it applies that rule itself, at every request, on what
  TAK Server answers: `GET /Marti/sync/search` (keys, sizes, senders) joined with
  `GET /Marti/api/files/metadata` (the groups of each upload) by content, name and time, and
  `GET /Marti/api/missions?passwordProtected=true&defaultRole=true`. The two listings write the
  time of an upload differently (5.8): the search counts the milliseconds without leading zeros
  (`16:42:31.79Z` is 79 ms, `.5Z` 5 ms, `.100Z` 100 ms), the metadata listing drops the trailing
  zeros of the fraction (`16:42:31.079`, `.1` for 100 ms). A file whose two times did not meet
  would have no groups, and be shown to nobody.
- **Never anything of a protected mission.** A mission with a password, or open on invitation
  only, is listed locked, without its files; its files are left out of the data packages too, and
  so are the archives TAK Server keeps of deleted missions (`ARCHIVED_MISSION`). This is needed:
  the administrator's certificate gets a protected mission's files without its password (checked
  on 5.8). Downloads go through the platform, which checks again each time.
- **Sending.** Any member of an active team sends a file to the team's channel or, for an event
  running, to the channel of the group the team plays in: it is stored for that group only
  (`Groups=` on `POST /Marti/sync/missionupload`: without it, an upload with the administrator's
  certificate would be stored for every group). A team that observes an event whose organisers let
  the observers write picks the group the file is for (`send_to` of the channel in
  `GET /api/teams/{id}/files`, empty when they do not; never the observers' own channel, which the
  organisers fill), and that group alone gets it. Up to 1.9.0 such a team sent nothing from TeamTAK.
  A file that is not a data package (a PDF, a KML, a picture) is wrapped in one, a manifest and
  the file, so that ATAK imports it. A member also adds a file to a mission the team sees, one of
  a group it observes included when the observers may write, unless it is protected or read-only (its default role does not
  write): the file is stored for the mission's groups and linked to it. The platform never creates a mission.
- **Removing.** TAK Server lets anyone who shares a group delete a file, without any notion of an
  owner; the platform is stricter. A member removes what they sent through TeamTAK, a leader what
  the team sent (through TeamTAK, or with one of its TAK accesses), and never another team's
  file. A data package is removed by its key, never by its content: several uploads can share one.
  Taking a file out of a mission only unlinks it. The table `team_files` records who of which team
  sent what through the platform, since TAK Server records the platform's own account.
- **A file stored for several channels.** A device sends a data package without naming a group,
  and TAK Server stores it for every group its account has switched on, directions ignored: what a
  device that observes sends goes to every group it watches and to its team, unless it leaves one
  channel on. Each team is shown the file with the channels it has itself, and a mark when there
  are others, without their names; only the team that sent it removes it, for everyone at once. The page reminds a team that observes, or
  whoever may use an access that does, of where that device sends.
- **The data packages of an event.** A team reaches an event through the group it plays in, so
  giving a group its package meant going through a member of a team of that group. Those who
  run the event (the leaders of the team that hosts it, or the administrators for an event they
  organise) manage the packages group by group, from the event's page: the card of each group has
  its own list, under its teams, and a package sent to a group is stored for the channel of that group
  (`/api/teams/{id}/events/{event_id}/files`, `/api/admin/events/{id}/files`, with `group=` the
  group's identifier). Every team that plays in the group finds it in ATAK among the server's
  data packages. A package belongs to one group: what two groups must have is sent to each. A
  plain file is wrapped as from a team's page.
  - **The observers** hold the channel of every group read-only, so they get the packages of
    every group. What is meant for them alone (`group=observers`) is stored for the observers'
    channel of the event, `<event's channel>-observers` (`events.observer_channel`, migration
    0022): the observers hold it read-only (`cn=<channel>_READ`) and no group has it. Nobody
    holds it the other way, so no position passes through it and nobody is seen there, the
    other observers included: it carries files. Its name is taken for good when the event is
    created; an observer's device lists it among its channels, and the event's page names it
    to those who run the event and to those who observe.
  - **Before the start too.** TAK Server stores a file for groups it does not know yet (checked
    on 5.8: it creates them), and the devices list it from the start, when their accounts get the
    channels. That is why a channel a package was sent to is not given back when its group is
    deleted before the start.
  - **What the organisers see** is what was sent from the event's page (the table `event_files`
    says which event an upload belongs to and who sent it), under the group it is stored for.
    What the teams and their devices store for the event's channels is each group's own, and is
    not listed there.
  - **What a team sees.** On its page the package of its group is listed with the channel the
    team has, marked as sent by the organisers of the event. It does not remove it, even the
    host's leaders from their team's page: the organisers remove it from the event's page, also
    once the event is over (TAK Server keeps what was sent). A team that observes sees the
    packages of every group and those of the observers.
  - **Limits.** A group added later has nothing until a package is sent to it. The package of a
    group that was deleted reaches no device of the event; the event's page lists it apart,
    under the deleted groups, so that it can still be removed. Version 1.8.0 sent one package
    to several groups at once: such a package is listed under each group that has it, marked,
    and removing it removes it from all of them.
- **Size.** A file sent from a team page or an event's is limited by a setting (**Monitoring,
  Settings**, 100 MB by default, at most TAK Server's own 400 MB, `enterpriseSyncSizeLimitMB`).
  The platform reads the request whole before sending it on: a large file uses that much memory
  for a moment.
- **Audit.** Every file sent, downloaded, removed, added to or taken out of a mission is in the
  audit log, with its name, its size and its channel or mission.

## Sign-ups and team approval

Two settings, in **Monitoring, Settings, Sign-ups and teams** (`invitation_only` and
`team_approval` in the `settings` row), let an administrator run anything from a server open to
all to one where they decide who comes in and which teams exist. Both read the same way: checked
(`true`), an administrator controls the step; unchecked, it is open to everyone. By default
sign-ups are open and new teams wait for approval, which is how the platform always worked.

- **Sign-ups by invitation only** (`invitation_only`). Checked, an address gets an account only
  when an invitation waits for it in an active team, or when an administrator invited it from **Administration,
  Accounts** (`POST /api/admin/accounts`, which creates the account at once and e-mails it an
  invitation; `account_invited` in the audit log). Accounts that exist keep signing in. To any
  other address, `request-code` sends an e-mail saying that sign-ups are by invitation only
  instead of a code, and answers the page exactly as when a code goes out, so the page does not
  learn who has an account or an invitation; that e-mail counts for the countdown and the hourly
  limits like a code. The sign-in page warns that new accounts are by invitation. A code sent
  while the address could sign up is refused with `signups_closed` if its invitation was
  withdrawn, or sign-ups closed, before it was used.
- **New teams wait for an administrator's approval** (`team_approval`). Unchecked, `POST /api/teams`
  creates the team active at once, with `DEFAULT_MEMBER_CAP`, its requester as leader;
  administrators are not e-mailed, the audit log says `team_created`, and the limit of three
  requests waiting per account does not apply. The home page then says "Create a team". Requests
  waiting when approval is unchecked stay for an administrator to decide.

The administration's **Teams** tab shows both settings with a link to change them.

## Virtual teams

An administrator who runs an event alone needs several teams to put in it, for people who have
no account on the platform and no reason to get one. A virtual team is such a team.

- **What it is.** A row of `teams` with `is_virtual` set (migration `0020_virtual_teams.sql`),
  created by an administrator from **Administration, Teams** (`POST /api/admin/teams` with a
  name; `virtual_team_created` in the audit log). It is active at once and is a TAK group like any
  team: its name is its channel, taken for good and never given again. It is virtual from its
  creation and for good: nothing turns it into an ordinary team, nor an ordinary team into a
  virtual one.
- **What it holds.** One shared access, created with the team, and nothing else: no member, no
  invitation, no external or individual access, no connection mode to change, no event of its
  own, no video stream, no map choice, no file. The access is handed out as any shared access is,
  by QR code, by username and password or as a zip.
- **Who holds it.** The administrators. Elsewhere an administrator never sees a team's TAK
  credentials; here nobody else could, since the team has no member
  (`teamtak_core::policy::can`, where a virtual team is the one exception to that rule). They
  see the access, regenerate it, remove it and create it again, see the devices connected with
  it, suspend the team and delete it. Whoever is not an administrator does not know the team
  exists. Every viewing of the credentials and every zip is in the audit log, as for any access.
- **In events.** An administrator puts a virtual team in the events they organise, with ordinary
  teams or with other virtual teams, and places it in a group or among the observers. A team
  cannot invite one to an event it hosts, and does not see it among the teams to invite: it has
  nobody to answer. Only the administrator who organises takes it out of an event.
- **E-mails.** A virtual team has no leader to write to: the e-mails about an event that go to a
  team's leaders are not sent for it, and the notice of a zip certificate about to expire goes
  to the administrators.

## Deleting an account

The terms of use let a user ask the administrators to erase their data and delete their account.
An administrator does it from **Administration, Accounts**: the bin of the account's row, then a
confirmation that says what goes and what stays (`DELETE /api/admin/accounts/{id}`, in
[`crates/server/src/admin.rs`](../crates/server/src/admin.rs)).

In one transaction, the platform deletes:

- the account itself, its sessions (it is signed out everywhere at once) and its place in its teams;
- its individual TAK accesses, the way removing a member does: their usernames are retired and
  their certificates marked for revocation, then the reconciliation revokes them in TAK Server and
  deletes the directory accounts, which disconnects its devices;
- the video streams it declared: the reconciliation takes them off TAK Server and disconnects
  whoever still publishes or watches them;
- the invitations it sent that wait for an answer, and every invitation addressed to its e-mail;
- its login codes and failed attempts, which carry its e-mail;
- the team requests it alone leads that never became active (pending or rejected).

What it did for its teams stays with them, tied to nobody (the references are `ON DELETE SET
NULL`, migration 0015): the teams it asked for or decided on, the invitations it sent that were
answered, the events it created or answered, the accesses it created for others, the map sources it
added and the files it sent to TAK Server, which its teams' leaders now manage.

The deletion is refused for the administrator's own account (`forbidden`: another administrator
does it, as for the administrator role), for the last administrator (`last_admin`; the
administrators' rows are locked so that two of them cannot delete each other at once), and while
the account is the only leader of an active or suspended team (`last_leader`): another leader must
be named, or the team deleted, first. The accounts list says which teams block it
(`sole_leader_of`), and the confirmation then has no button to confirm.

Afterwards the audit log records `account_deleted`, with the address as its object and the number
of accesses and streams removed, and, so that each team's history shows what it lost, a
`member_removed` for each of its teams, a `video_stream_removed` for each stream and a
`team_deleted` for each request withdrawn. The address gets an e-mail in its language saying what was
deleted (`email_sent` in the answer says whether the mail server took it).

Some traces outlive the account, on purpose:

- the **audit log** keeps the entries that name the address (who did what, and on whom) until they
  are purged with the rest, after `audit_retention_days` (a year by default), as the terms of use
  say; so do the e-mail of an administrator who changed the settings (`settings.updated_by`) and
  asked for a backup (`backup_runs`, 90 days);
- the **usernames** of its accesses, made from the start of the address (`alpha-jdupont`), stay
  in `retired_usernames` for good, so that a certificate issued to it never matches a new account;
  the certificates list keeps them, and the reconciliation's journal for 90 days;
- **backups** taken before the deletion still hold the account, until they leave the backup folder
  (the latest `backup_keep` archives are kept, 14 by default).

The address can sign up again afterwards, as a new account with nothing of the old one.

## Login protections

Asking for a login code sends an e-mail, so `POST /api/auth/request-code` is what a script would
hammer. Four layers stand in front of the mail server, checked in this order:

1. **An invisible anti-bot check.** As soon as the sign-in page opens, it fetches a challenge
   (`GET /api/auth/challenge`) and solves it in a Web Worker while the address is typed: find the
   number `n ≤ max_number` such that `SHA-256(salt + n)` equals the given hash. That is half a
   million hashes on average with the default `LOGIN_CHALLENGE_DIFFICULTY` (a fraction of a
   second on a computer, about a second on a phone), with no picture to click and no third-party
   service. The challenge is signed with `APP_SECRET`, expires after ten minutes and is accepted
   once (`login_challenges` table). A request without a valid solution gets `challenge_failed`.
   The page solves the next challenge in advance, for a "send a new code". SHA-256 is written in
   [`web/src/lib/proof-of-work.ts`](../web/src/lib/proof-of-work.ts) rather than taken from
   `crypto.subtle`, which only exists on HTTPS pages.
2. **A countdown per address.** Another code goes to the same address only
   `LOGIN_RESEND_COOLDOWN_SECONDS` after the previous one (60 by default). Earlier, the answer is
   `429 resend_too_soon` with the seconds left (`Retry-After` header, `retry_after` in the body),
   and the page counts them down on its "send a new code" button.
3. **Hourly limits** per address and per IP (`LOGIN_MAX_CODES_PER_EMAIL`, `LOGIN_MAX_CODES_PER_IP`).
4. **Wrong codes** burn the code after five tries, and an IP that submits too many wrong codes is
   blocked for the hour (`LOGIN_MAX_FAILURES_PER_IP`).

Codes made by the rescue command (`teamtak grant-admin`) go through none of these, nor through
[invitation-only sign-ups](#sign-ups-and-team-approval): the command creates the account. The
sign-in page offers "I already have a code" only while one of them waits to be used, not consumed,
not expired and not burnt (`rescue_code_pending` in `GET /api/config`): the first administrator
sees it right after the install, and once they are in nobody does until the command is run again.

## Terms of use

The sign-in page shows a box to tick, "I have read and accept the terms of use", with a link that
opens them; no code is asked for until it is ticked. The footer of every page opens them too, and
the profile page says when the account accepted them.

- **The text** is in `web/src/locales/<language>/terms.json`, next to the UI's translations, one
  file per language with the same sections (`pnpm check:i18n` checks they match). It sets apart
  the creator of TeamTAK, the maintainer who hosts the server, its administrators, team leaders
  and users, and puts on whoever adds a map source, a video, a file or a setting the
  responsibility for it: a Google Maps source added by an administrator is that administrator's
  doing, not the creator's nor the maintainer's.
- **The version** is the day the text last changed: `version` in each `terms.json`, and
  `TERMS_VERSION` in `crates/server/src/terms.rs`; a unit test fails while they differ.
- **Acceptance is recorded on the account** (`terms_version`, `terms_accepted_at`).
  `POST /api/auth/verify` refuses `terms_not_accepted` unless it carries the version in force
  (`terms_version`), before looking at the code, so no try is spent; each sign-in records it
  again. `GET /api/me` returns `terms.accepted_at`, `null` while the account has not accepted the
  version in force.
- **A new version** is asked for at the next visit: an account signed in before the terms
  existed, or before they changed, sees them in place of the platform, with "I accept" and
  "Sign out" (`POST /api/me/terms`), and nothing else until it accepts. TAK accesses and devices
  are not affected.

To change the text, edit every `terms.json` and set `version` there and `TERMS_VERSION` to the
day's date. A modified text is a modified version of TeamTAK in the sense of the licence
([NOTICE](../NOTICE)).

## Connection zips and the clients they are for

A connection zip must work in four clients: **ATAK**, **WinTAK**, **TAK Aware** and **iTAK**. A
change to what a zip holds (`crates/core/src/package.rs`) is checked against each of them, or
says which it could not be checked against.

The zip has the layout of TAK Server's own `make-connection-package.sh`: `config.pref`, the
truststore and, with a certificate, the client store, plus `MANIFEST/manifest.xml`. The clients
do not read `config.pref` the same way, so the client store is named twice there, both times
among the connection's entries (`cot_streams`):

- `certificateLocation0` and `clientPassword0`, with the connection's number: what ATAK reads.
- `certificateLocation` and `clientPassword`, without it: the only names under which TAK Aware
  finds a client store. With the numbered keys alone it imports the server and the truststore,
  keeps no certificate, and its connection shows "Failed" (zips of 1.3.1 and older: import the
  access's zip again after the update).

The unnumbered keys are not written under `com.atakmap.app_preferences`, where many data
packages put them: there ATAK takes them for the device's default certificate, and would use it
for the user's other servers too. Among the connection's entries ATAK reads numbered keys only
and ignores them.

What was checked, and how:

| Client | Checked |
| --- | --- |
| ATAK | On a phone (5.6.0, Android 13) for the zip itself; in ATAK-CIV's source (`PreferenceControl`) for the unnumbered keys being ignored |
| TAK Aware | With its own parser (SwiftTAK, public source of October 2026) and a TLS connection made the way its public source does, against TAK Server 5.8; not on a phone |
| WinTAK | Not checked: no device, and its source is not public |
| iTAK | Not checked: no device, and its source is not public |

## QR codes and port 8446

A zip carries its own truststore and works with the private certificate authority. A QR code
carries none: the phone must already trust the certificate presented on port 8446, which per the
official TAK Server guide means a publicly trusted one. With `--tak-enroll-letsencrypt`,
`deploy/scripts/sync-letsencrypt.sh` converts the certificate Caddy obtained into a Java keystore,
points the 8446 connector at it and restarts TAK Server. The install runs it once; afterwards the
platform asks the host agent to run it every day, which does nothing unless the certificate was
renewed, and an administrator can ask for it at once from the monitoring page ("Transmit now").
There is no cron job. **This path could not be tested** (no domain was available); see the
[phase 1](phase-1-report.md) and [phase 3](phase-3-report.md) reports.

## The directory's image

The OpenLDAP project publishes source code only. The image is built on the server, like the platform
and the agent, from Debian's `slapd` package and the files of `deploy/ldap`:

- **The configuration is not kept.** `entrypoint.sh` writes it again from `config.ldif` at every
  start: schema, rights, overlays, limits, the administrator's password of `deploy/.env`. Every
  installation has the one of its release, whatever it was first installed with. Only a changed
  index needs more (`slapindex` on the existing entries).
- **The data is never rewritten.** The `ldap-data` volume holds `data.mdb`, opened as it is. Only when
  there is none does the entrypoint create the first entries (`tree.ldif`): the branches, the password
  policy and the two service accounts. They are loaded aside and moved into place at the end, as is
  the export a restore loads (`teamtak-directory load`), so that an interruption leaves no half of one.
- **It follows TeamTAK's releases.** A new commit rebuilds the packages' layer (`BUILD_REVISION`), and
  so takes Debian's latest corrections. The directory stops for a few seconds during an update; the
  connected TAK clients stay connected.

Up to 1.13.0 the image was `vegardit/openldap`, pinned by digest, with the same `slapd` package. It
kept its configuration in a second volume, `teamtak_ldap-config`, which nothing uses any more. It is
left in place: going back to one of those versions needs it. It also wrote a copy of the directory
every night in the data volume (`data.ldif`), which stays there too. Going back to one of them from
an installation that never ran them is a restore, as that volume is missing.

## The host agent

The host agent is a small Rust program in its own container. It is the only component that sees
the machine (four host directories, read-only: `/etc`, `/var/lib`, `/run`, and `/sys/fs/cgroup` for
what each container uses of the processor and the memory) and the Docker socket; the web
application has neither. It listens on a Docker network that has no route to the outside
and that only the platform joins, and every call needs a secret generated by the install.

It can do five things besides reporting: restart one service of this stack, move one of the
services pulled from a registry to the image now served under its tag, write a backup, hand the
Let's Encrypt certificate to TAK Server, and tidy TAK Server's logs. It has no way to run a
command, and refuses anything that is not a service of the Compose project `teamtak`, whatever
else runs on the same Docker.

For an image update the agent runs Compose itself (`docker compose pull` then `up` for that one
service), with the Compose files and `deploy/.env` of the repository it mounts. The request names
a service of a fixed list (`caddy`, `postgres`, `mailpit`, `mediamtx`) and nothing else: which
image to pull is what the Compose file says. Relative paths (`./data/…`) are resolved against the
folder of the machine, read on the container being replaced, since Docker mounts them and knows
nothing of where the agent sees the repository. The agent still has no route out: Docker is the
one that downloads.

Without the agent the platform keeps working: the monitoring page says the agent is missing, shows
what the platform checks by itself, and tells which command brings it back.
