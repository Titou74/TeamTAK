# TeamTAK — specification and roadmap

Reference document for the project. Each phase is developed in a separate session that starts from this
file, then from the previous phase's report (`docs/phase-N-report.md`). If a decision changes, this file
is updated in the same session.

## 1. Goal

A self-service web platform, centred on teams, to manage a brand-new TAK Server (independent of the
.deb TAK Server already in production elsewhere). Existing tools (infra-TAK, FastTAK) are centred on
the administrator; this one is centred on teams: a user creates a team, invites members, chooses how
they connect to TAK Server, and can pool teams together for the duration of an event.

Sizing: about a dozen teams, ~10 users per team at peak, 30 to 40 simultaneous TAK clients. No
federation for now.

## 2. Software choices (settled)

| Component | Choice |
|---|---|
| TAK Server | 5.8, official "hardened" Docker ZIP from tak.gov (`takserver-docker-hardened-5.8-RELEASE-103.zip` at the repo root, not versioned) |
| API and host agent | Rust (axum, tokio, sqlx) |
| Web UI | React + TypeScript + Vite, Tailwind, shadcn/ui; static files served by the Rust binary |
| Internationalisation | react-i18next; English by default, French available |
| Platform database | PostgreSQL |
| TAK accounts and groups | OpenLDAP (directory read by TAK Server) |
| HTTPS / reverse proxy | Caddy + Let's Encrypt |
| E-mail | Brevo (SMTP), SPF and DKIM on the domain; SMTP settings come from the environment, and local mode uses a mail-catcher container |
| Deployment | Docker Compose on a new VPS, 8 GB RAM minimum |
| Monitoring | Home-made Rust agent, no Prometheus or Grafana |

Rejected, do not re-propose: Go, Next.js, LLDAP, Authentik, Google login, uncontrolled sign-up,
mandatory per-device certificates.

## 3. Architecture

Docker Compose services: `caddy`, `app` (Rust API + static UI), `postgres` (platform), `openldap`,
`takserver`, `takserver-db`, `agent` (host agent), and `mediamtx` (video server) when `VIDEO=on`.
Local mode adds `mailpit` (mail catcher).

- **Source of truth**: the platform's PostgreSQL database. An idempotent reconciliation loop compares
  the desired state with the actual state of the directory (and of TAK Server for certificates) and
  fixes any drift. Detected drift is visible in the admin area.
- **Groups**: written to OpenLDAP by the platform; TAK Server re-reads them by itself (`updateinterval`
  on the `<ldap>` element) and pushes them to already-connected clients. No group is ever baked into a
  zip. After each write the platform calls `GET /Marti/api/groups/update/{username}`: the change then
  applies in under a second and `updateinterval` is only a safety net. The group of a cross-team
  event is handled the same way: it exists only between the event's start and its end.
- **Certificates**: issued and revoked by TAK Server (enrollment on 8446, TAK Server's own CA), on the
  platform's request. The platform does not hold the CA key. For a zip that carries a client
  certificate, the platform submits the CSR itself with the LDAP account concerned, then packs key and
  certificate into a `.p12`. Revocation: `DELETE /Marti/api/certadmin/cert/revoke/{ids}`.
- **Platform access to the TAK Server API** (8443): a client certificate declared administrator with
  `UserManager.jar certmod -A`; the resulting `UserAuthenticationFile.xml` must live in a volume. The
  `adminGroup` attribute of `<ldap>` does not grant that role.
- **Directory and TAK Server access are isolated** behind a module (trait) so the backend can change
  without touching the rest.
- **Host agent**: reports the VPS state and runs privileged actions from an allowlist; the web
  application has no access to the Docker socket.
- **Exposed ports**: 443 (web; 80 as well, for the ACME challenge and the redirect), 8089 (TAK
  clients, TLS), 8443 (TAK Server's API, for TAK clients, mutual TLS) and 8446 (TAK enrollment).
  Phase 1 had kept TAK Server's 8443 unpublished; real devices then showed no channel, because
  ATAK and iTAK read their list of groups there, on 8443 whatever port they stream on: it is
  published as it is since 2026-11-20. Caddy publishes 8444 of the machine (`TAK_ADMIN_PORT`) for
  TAK Server's own administration pages: only for the platform's administrators, through their
  TeamTAK session, with a certificate Caddy alone holds (decided on 2026-11-20; on 8443 until the
  devices needed it).

TAK Server settings found in the official 5.8 guide (`tak/docs/TAK_Server_Configuration_Guide.pdf`
inside the ZIP), to use in `CoreConfig.xml`, `<auth>` element:

- `x509groups="true"`, `x509addAnonymous="false"`: groups looked up from the certificate CN, no
  `__ANON__` group (teams stay isolated).
- `x509useGroupCache="true"`: enables ATAK channels.
- `x509useGroupCacheDefaultActive` and `x509useGroupCacheDefaultUpdatesActive` set to `true`: channels,
  including those added after the first login (events), are active by default.
- `x509useGroupCacheRequiresExtKeyUsage` (default `true`, keep it): channels can only be toggled with
  certificates issued through TAK enrollment (extended key usage `challengePassword`). Every platform
  certificate goes through enrollment, including those shipped inside zips.
- `x509checkRevocation="true"`: immediate revocation of enrollment certificates.
- `<ldap>` element: `style="DS"`, `updateinterval`, `serviceAccountDN`, `serviceAccountCredential`,
  `groupObjectClass`, `userObjectClass`, `groupBaseRDN`, `userBaseRDN`, `groupprefix`.

Established in phase 0 (details and evidence in `docs/phase-0-report.md`, reference configuration in
`spike/`):

- `updateinterval` is in **seconds** (the official guide wrongly says milliseconds).
- With `style="DS"`, TAK Server reads the `memberOf` attribute of the entry
  `uid={username},ou=People,…`: OpenLDAP needs the memberOf overlay, set to `groupOfNames` / `member`.
  The LDAP URL carries no base DN; `userstring`, `userBaseRDN` and `groupBaseRDN` are full DNs.
- Directory layout: `inetOrgPerson` users under `ou=People`, `groupOfNames` groups under `ou=Group`; the
  TAK group name is the group's `cn`. A `groupOfNames` cannot be empty: a group exists in the directory
  only while it has at least one member.
- OpenLDAP image: `vegardit/openldap` (2.6, rebuilt weekly, amd64 and arm64), pinned by digest. Two
  service accounts: read-only for TAK Server, read-write for the platform.
- A connected user removed from their **last** group keeps the old groups for as long as the session
  stays open. The platform must then cut the session
  (`DELETE /Marti/api/subscriptions/delete/{subscriptionUid}`) or revoke the certificate. Deleting the
  LDAP account without revoking the certificate does not cut an open session either.
- CA: an intermediate CA (`makeCert.sh ca`) signs enrollment certificates
  (`<certificateSigning CA="TAKServer">`); the truststore handed to clients holds root and intermediate.
- `TAKIgniteConfig.xml` must exist before the TAK Server container first starts (otherwise one of its
  processes dies on first launch), and the container does not supervise its five Java processes:
  monitoring relies on the healthcheck and on `/actuator/health`.
- The database image build downloads packages over plain HTTP from `dl.rockylinux.org`; the install
  script must carry the HTTPS workaround used in the spike.
- Stated by the official guide (appendix E, "Quick Connect"), not tested: enrolling from a QR code, with
  no truststore preloaded on the phone, requires the 8446 connector to present a Let's Encrypt (or
  DigiCert) certificate. Port 8446 is served by TAK Server, not by Caddy, so that certificate must also
  be provisioned inside TAK Server and reloaded at each renewal. A zip carries its own truststore and
  does not depend on this.

Decided or established in phase 1 (details and evidence in `docs/phase-1-report.md`):

- **Certificate validity**: client certificates last 365 days, configurable at install
  (`CERT_VALIDITY_DAYS`). The platform records the expiry of every certificate it knows in its own
  database (`tak_certificates.expires_at`) for the monitoring phase.
- **Intermediate CA**: valid 10 years. The ZIP's `makeCert.sh` hard-codes 730 days for every
  certificate, CA included, which would end every client certificate after two years; the install
  runs a patched copy of the script inside a throwaway container. TAK Server's own certificate and
  the platform's API certificate keep 730 days and must be renewed (phase 3 alerts on them).
- **No LDAP lockout** on TAK accounts: passwords are 24 random characters generated by the platform,
  and a lockout on the exposed port 8446 would let anyone lock a known username. The rest of the
  password policy is kept.
- **LDAP stays unencrypted** inside the Docker network for now (known limitation).
- **Port 8446 and QR codes**: optional at install (`--tak-enroll-letsencrypt`): the Let's Encrypt
  certificate obtained by Caddy is converted to a JKS, the 8446 connector points at it, and TAK
  Server is restarted at each renewal (daily cron). Without it, 8446 uses the private CA and only
  zips work. Implemented, **not tested** (no domain).
- **Zip layout**: the one of the official `make-connection-package.sh`, behind a single function
  (`build_connection_zip`) so an iTAK variant can be added after the phone tests.
- **`certadmin/cert/active` is not "not revoked"**: on TAK Server 5.8 it is the latest certificate
  of each user and device. It keeps listing a revoked certificate, and hides an older one that a
  device replaced by enrolling again, although that older one still connects. The platform reads the
  full list (`GET /Marti/api/certadmin/cert`) and filters it itself.
- **Open sessions and groups**: TAK Server updates the groups of an open session only when the
  session has at least one group before and after. It never removes the last group (phase 0) and
  never gives a first group to a session opened without any (phase 1). In both cases the platform
  cuts the session and the client reconnects. A session without any group is listed by TAK Server
  without its username.
- **TAK Server's database** creates its tables at startup with a tool that connects to the host name
  `tak-database`; the `takserver-db` service carries that network alias.
- **Supervision**: the `takserver` container runs our entrypoint, which starts TAK Server as the
  image does and exits when one of its five Java processes is gone, so the restart policy brings it
  back. The administrator role of the platform's certificate survives (bind-mounted
  `UserAuthenticationFile.xml`).
- **Usernames** of TAK accesses are derived from the team (`<team>-shared`, `<team>-<member>`,
  `<team>-x-<label>`) and are never reused once an access is removed.

Decided or established in phase 2 (details and evidence in `docs/phase-2-report.md`):

- **An event has no stored state.** It has a start, an end and a cancellation date; whether it is
  upcoming, running, ended or cancelled follows from the clock. Every reconciliation pass computes
  the groups of each account for the instant it runs at: its team's group, plus the group of each
  running event its team takes part in. Starting and ending an event is therefore only a matter of
  running a pass at the right moment, and a pass run late gives the right result.
- **Scheduler.** Besides the periodic pass, the platform sleeps until the next start or end of an
  event and runs a pass then (origin `schedule` in the journal). Measured on the development
  machine: about 0.2 s between the scheduled time and the change reaching connected clients.
- **Drift and events.** A membership that a pass adds or removes for a group whose event started
  or ended since the last complete pass is the schedule at work, not drift, whatever triggered the
  pass (including the first pass after a restart). `reconcile_status.desired_at` holds the time
  the last complete pass computed its desired state for.
- **TAK Server applies an added or removed event group to open sessions**, without reconnection,
  as phase 0 predicted: the account keeps its team group throughout. This now holds for the
  platform as a whole and is asserted by the integration tests.
- **Group-less sessions are cut less often.** A pass that only moved accounts in or out of
  additional groups (an event starting or ending) no longer cuts the sessions TAK Server lists
  without a username; they are still cut when an account receives its first group.
- **If the platform is down when an event ends, its group stays** until the platform is back:
  nothing else writes to the directory. The first pass after the restart removes it.
- **Dates in e-mails are in UTC**, written in the recipient's language: the server does not know
  where the reader is. The web UI shows and reads dates in the browser's time zone.

Decided or established in phase 3 (details and evidence in `docs/phase-3-report.md`):

- **The host agent is a Compose service**, not a systemd unit: the install stays "Docker Compose
  only". It holds the Docker socket and three host directories read-only (`/etc`, `/var/lib`,
  `/run`), not the whole host: that is all its report needs, and on the development Mac a mount of
  `/` would have exposed the Mac's own files through the Docker VM. It sits alone on a Docker
  network without route to the outside (`internal`), which only `app` also joins, and every call
  carries a secret generated by the install (`AGENT_TOKEN`).
- **What the agent can do is a closed list**: one report, and four actions (restart one service of
  this stack, write a backup, hand the Let's Encrypt certificate to TAK Server, tidy TAK Server's
  logs). No command, path or container can be named in a request; a service is checked against a
  fixed list and resolved to a container through the Compose labels of this project only.
- **The agent has no outgoing connection.** What needs the Internet (asking registries about
  newer images, the webhook) is done by `app`.
- **Pending system updates** are read without running anything on the host: the agent runs its
  own `apt-get -s dist-upgrade` pointed at the host's package database and lists, both read-only.
  Debian and Ubuntu only, behind a trait; elsewhere the report says "unknown". "Restart required"
  is the flag file `/run/reboot-required`. The clock is the kernel's own answer (`adjtimex`).
- **"A newer image exists"** means: for an image pulled by tag, the registry serves another image
  under that tag; for the image pinned by digest (OpenLDAP), information only; for the images
  built here, nothing (TAK Server has its own version check). Registries are asked at most every
  twelve hours, with a `HEAD` request.
- **A newer TAK Server** is known in two ways: the administrator records the latest version seen
  on tak.gov, and a ZIP of another version at the repository root is noticed. The upgrade is
  `./install.sh --upgrade-tak`, written and **not tested** (only one ZIP exists).
- **Monitoring never sits on a user's path.** One loop looks at everything every
  `MONITOR_INTERVAL_SECONDS` (60; 10 in local mode), with a timeout on every probe, and keeps the
  result in memory; pages read that. The list of connected devices a team leader sees comes from
  it too.
- **Probing TAK Server's client port with TLS is logged by TAK Server as an error** when no client
  certificate is presented. Port 8089 is therefore only asked whether it accepts connections; the
  server's certificate is read on 8443, which stays quiet.
- **Alerts.** Rules are pure functions of what was observed. A problem is an alert once seen on
  two looks in a row, and resolved once gone on two; what could not be read is neither raised nor
  resolved. One e-mail per look that has something to say, to every administrator in their
  language; a reminder at most once per `reminder_hours` (24); the same transitions go to an
  optional webhook as JSON. Thresholds are settings.
- **Backups** are logical: `slapcat` of the directory, `pg_dump` of both databases, plus
  `deploy/data` and `deploy/.env`, in one archive, optionally encrypted (`openssl`, AES-256,
  PBKDF2). The directory is exported first and the platform's database last, so a restore never
  gives the platform less than the directory holds. A restore replaces the four parts together,
  never one alone. It was proven for real (phase 3 report, section 4).
- **A restore un-revokes** what was regenerated or removed after the backup: TAK Server's
  revocations live in its database, which goes back with the rest. Observed, not assumed.
- **The audit log is a table.** Its details are a closed list of named fields, none of which can
  hold a secret; administrator sign-ins, the rescue command and every action of the agent are in
  it. Retention is a setting (one year).
- **The monitoring has its own page** (`/monitoring`), next to the administration: overview,
  connected devices, backups, audit log, settings.

## 4. Functional scope

### Accounts and approval
- Passwordless login to the platform: one-time code sent by e-mail, short-lived, rate-limited per
  address and per IP. No Google login.
- Anyone can sign in, but an account without a team can do nothing and has no TAK access.
- The administrator approves team creation requests only.
- An approved team leader invites members without administrator approval, up to a per-team member cap.
- A server-side rescue command grants administrator access if e-mail is down: it flags the account
  as administrator and prints a one-time login code (`teamtak grant-admin <email>`).
- Roles: platform administrator, team leader, member. A team can have several leaders and always
  keeps at least one. An administrator runs the platform (approval, member cap, suspension,
  deletion) but does not see a team's TAK credentials unless they are a member of it.
- An administrator can suspend a team: its accounts are kept but lose their TAK group, and their
  sessions are cut, until the team is reactivated.

### Teams and connecting to TAK Server
One team = one TAK group, named after the team (lowercase, accents folded; the `evt-` prefix is
kept for events). The team leader picks the mode (shared identity by default), and can change it
later (accesses that do not fit the new mode are revoked):
- **Shared identity**: a single TAK account and a single zip for the whole team. "Regenerate" revokes
  the certificate and produces a new zip. The risk (lost phone, departing member) is accepted by the
  team. Limit found in phase 0: channel state belongs to the account, so one device switching a channel
  off switches it off for the whole team.
- **Individual accounts**: one access per person, revocable one by one.
- **External accounts**: TAK access for a person who has no account on the platform, added by the
  leader in either mode. Until version 1.0.4 "external accounts only" was a third mode; it added
  nothing, so it was dropped and the teams in it moved to the shared identity, keeping their accesses.

An access is created explicitly (by the leader, or by a member for their own individual access), not
automatically, so that no TAK account exists before it is needed.

Each access can be handed over in three forms:
- QR code (iTAK: `name,host,8089,ssl`; ATAK:
  `tak://com.atakmap.app/enroll?host=…&username=…&token=…`, the password travels inside the QR; both
  still have to be validated on real phones);
- username and password (manual enrollment);
- zip (data package) containing only the server address, the truststore and, optionally, the client
  certificate, plus three ATAK settings about the connection itself: the channels shown for the
  server, and TAK Server's profile updates applied (for the maps, added in phase 4). **Never** a
  callsign, team colour, role or group in the zip.

### Cross-team events
A team creates a dated event (start, end) and invites other teams. On acceptance, the platform creates
a dedicated TAK group and adds the members of all participating teams to it; the group is removed at
the end. Outside events, teams do not see each other.

- **Who does what.** A leader of an active team creates an event for their team (the host), invites
  other teams, changes the dates, ends the event early, cancels it, and removes a participating
  team. A leader of an invited team accepts or declines, and can make the team leave later. Members
  see the events their team takes part in (name, dates, participating teams, state) and manage
  nothing. An administrator sees every event and can cancel one; **events need no approval**.
- **Events organised by an administrator** (added after phase 3). An administrator who organises
  a gathering creates the event from the administration area and puts active teams in it
  directly: there is no host team and no invitation to answer, each team takes part at once and
  its leaders get an e-mail. The administrator adds and removes teams, changes the dates, ends the
  event early or cancels it. A leader can still make their team leave; every administrator is
  then told by e-mail. The rules of the group, the dates and the schedule are those of any event.
- **Finding a team to invite.** A leader of an active team can list the names of the other active
  teams, for that purpose only. Nothing else about them is given out.
- **The group** is named `evt-<slug of the event's name>-<YYMMDD>`, the day the event starts (events
  created before version 1.4 keep `evt-<slug of the event's name>`), and a name is never given
  twice, even once its event is over. An event can have several groups and observers: see "Event
  groups and observers" in section 5, being built. It holds every TAK account (shared, individual, external)
  of the host and of each team that accepted, from the start to the end, and only while the team is
  active. An access created during the event gets it; a team that accepts while the event runs
  joins at once; a team that leaves, is removed, is suspended or is deleted loses it at once.
  Deleting the host team cancels the event. A finished event leaves nothing in the directory.
- **Dates** are stored in UTC and entered and shown in the browser's time zone. An event may start
  at once, lasts between one minute and 366 days, and once it runs only its end can move.
- **E-mails**, to team leaders, in their saved language: invitation; answer (accepted, declined,
  left) to the host; cancellation, new dates and early end to every team concerned; removal to the
  team removed; an access made an observer, moved to a group or put back with its team, to the
  team of that access. A message that names a channel names the one of the team it is written to.
- **Shared identity.** The event applies to the whole team, since the team is one account.

### Monitoring (administrator)
- VPS: CPU, load, RAM, swap, disk per filesystem, uptime, clock synchronisation, pending system
  updates (security ones apart), reboot required. Debian and Ubuntu; "unknown" elsewhere.
- Containers of this stack only: state, health, restarts, image, newer image available.
- TAK Server: ports, version, its five processes, connected devices (new version: semi-manual
  check, tak.gov has no public API).
- Certificates: expiry of the root and intermediate CA, TAK Server's certificate, the platform's
  API certificate, Let's Encrypt, client certificates.
- The platform: reconciliation, drift, whether the event schedule is applied, e-mail failures.
- A history of CPU, memory, disk and connected devices (14 days).
- Connected devices: all of them for an administrator; those on their own team's accesses for a
  team leader; none for members.
- Actions from the web UI, administrator only, each confirmed and audited: restart one service of
  the stack, run a backup, hand the Let's Encrypt certificate over. The UI never applies system
  updates, reboots, or pulls images: it reports and shows the command to run over SSH.
- Alerts by e-mail to every administrator (in their language) and to an optional webhook; team
  leaders are told 30 and 7 days before a zip's certificate expires.
- Backups (daily, optional passphrase, retention), restore by script, off-site copy left to the
  administrator (example hook provided).
- Audit log with filters and paging.

## 5. Roadmap

Phases are sequential: each builds on the code and report of the previous one.

### Phase 0 — technical validation (folder `spike/`, report `docs/phase-0-report.md`) — done
Still to be done by the user: the checks on real ATAK and iTAK phones (procedure in the report). The
questions were:
1. Does the hardened ZIP build without an Iron Bank account (the Dockerfiles pull public images, the
   README says otherwise)?
2. A working OpenLDAP + `CoreConfig.xml` configuration (schema, object classes, service account).
3. Is a group change in the directory applied to an already-connected client, without reconnecting,
   and how long does it take?
4. Programmatic certificate enrollment (CSR, port 8446) and revocation; does the resulting certificate
   support channels?
5. Several simultaneous clients on the same certificate (shared identity).
6. Minimal content of a connection zip accepted by ATAK and iTAK; format of the ATAK enrollment QR.
7. Does TAK Server's "Manage LDAP Users" UI work with this OpenLDAP?
8. Which TAK Server APIs can be used for monitoring (connected clients, version)?

### Phase 1 — core (report `docs/phase-1-report.md`) — done
Still to be done by the user: the phone checks, a production install on the amd64 VPS with a domain
(Let's Encrypt, Brevo), listed in the report.

Repository skeleton (Rust workspace, `web/`, `deploy/`), full Docker Compose, install script working
from the ZIP, e-mail code login, team requests and approval, invitations, the three connection modes,
generation of QR codes/credentials/zips, revocation and regeneration, reconciliation with OpenLDAP,
i18n set up from the first screen (English and French), automated tests.

### Phase 2 — cross-team events (report `docs/phase-2-report.md`) — done
Still to be done by the user: how an event's channel appears and disappears on real ATAK and iTAK
phones (procedure in the report).

Creation, team invitations, acceptance, temporary TAK group, automatic activation and removal at the
scheduled dates.

### Phase 3 — monitoring (report `docs/phase-3-report.md`) — done
Still to be done by the user: a production install on the amd64 Debian or Ubuntu VPS, where the
parts that could not be exercised on the development Mac are checked (list and checklist in the
report): pending updates and reboot detection on a real host, Let's Encrypt, real SMTP, a TAK
Server upgrade.

Host agent, administrator dashboard, alerts, updates, backup and restore, audit log.

### Phase 4 — extensions (one at a time, as the user chooses them)
CloudTAK wired to the same accounts, MediaMTX video, per-team distribution of maps and plugins,
federation.

**MediaMTX video — done (2026-11-21), chosen first by the user.** Decisions:
- the video server is MediaMTX (MIT licence), run unmodified as its own service, on by default
  (`VIDEO=on|off`), RTSP over TCP 8554, RTMP 1935, SRT 8890/udp, no recording, no browser playback;
- **declared streams with their own keys**, not the TAK passwords (RTSP/RTMP/SRT carry credentials
  unencrypted, and a TAK password lets one enroll a certificate): a stream belongs to a team and to
  one channel, the team's or an event's; its path is `<group>/<name>`; one publish key and one view
  key, derived from `APP_SECRET`, the stream and a generation;
- **leaders and members declare streams**; a member manages the ones they declared, a leader all of
  the team's; an administrator sees that they exist, not their keys;
- a stream is valid while its channel exists (same rule as the TAK groups); the video server asks
  the platform about every device (HTTP authentication, internal port 8081, own Docker network);
- the reconciliation registers each valid stream in TAK Server's video manager for its group only
  (`POST /Marti/api/video?group=`, checked on 5.8: feeds are filtered by the caller's groups), so
  ATAK lists it without anything typed, and disconnects devices from streams no longer valid.

Still to check on real devices: ATAK and iTAK listing and playing the feed (`rtsp://view:<key>@…`,
RTSP over TCP), a DJI controller and Larix publishing over RTMP and SRT.

**Maps per team — done (2026-11-21), chosen second by the user ("tu peux l'ajouter").** Decisions:
- **A catalogue kept by the administrators.** ATAK map sources (`customMapSource` XML files) are
  uploaded one by one or as a zip; an ATAK data package of map sources works as it is. A file of the
  same name replaces the old one, on the phones too (a device keeps a map source by its file name).
  A file goes to phones as it is, so it is checked first: a `customMapSource` root, a name, an
  `http(s)` tile URL with `{$z}`, `{$x}`, `{$y}` (or `{$q}`), no DTD.
- **Providers' terms.** TeamTAK suggests only providers whose terms let a server hand their address
  to a few dozen phones: IGN's Géoplateforme (plan and aerial photographs, open data, no key) and
  OpenTopoMap (a volunteer server: no mass downloads). Not OpenStreetMap's own tile servers (no
  offline use, and an attribution on the map that ATAK does not show), never Google or Bing (their
  tiles only through their own applications and terms), as decided for CloudTAK's Google basemaps.
  Such a source can still be added; the catalogue and the leaders' picker flag it. The user's own
  zip of map sources (`mapsources-2026-11-16.zip`: IGN plan and photographs, OpenTopoMap, three
  Google layers) is not in the repository.
- **Who picks.** A team's leaders pick the maps of the team's channel; an event's organisers (the
  leaders of the host team, or the administrators for an event they organise) the maps of the
  event's channel, which reach the devices of every team taking part while it runs. Every member
  sees them and downloads them as a data package. At most 30 maps per channel.
- **Leaders add sources of their own** (asked by the user on 2026-11-21: "let the team admins add
  a new base map"): only their team sees them, they go on the team's channel at once, the
  administrators see and can remove them. A Google or Bing source added by a leader is accepted
  and flagged (the user's choice, over keeping such sources to the administrators).
- **Every source is checked before it is sent to anyone** (asked by the user: "so people are not
  sent maps that don't work"): the file is read, then one of its tiles is fetched from the server,
  at the lowest zoom level the source offers and a few levels deeper, over three points, until
  one is a PNG, JPEG, GIF or WebP image; otherwise the source is refused with the provider's
  answer. Only public addresses are fetched: private, local and reserved ranges are refused,
  through a resolver that drops them, after redirects too. Every source is checked again every six
  hours; one that fails twice in a row is held back from the profiles until a check finds it
  working (audit log: `map_source_broken`, `map_source_working`). Since a profile cannot take a map
  back from a phone, this only stops new devices getting a broken map.
- **The user's zip** was imported on the local stack (its Google layers flagged); the repository
  only suggests its three other sources, with the same file names.
- **Device profiles, kept by the reconciliation** like the video feeds: one connection profile per
  group that has maps and exists now, `teamtak-maps-<group>`, for that group only; and one
  enrollment profile, `teamtak-enrollment`, for every active team's group, whose only file turns on
  ATAK's "Apply TAK Server profile updates" (`deviceProfileEnableOnConnect`). That setting is off
  by default in ATAK (checked in ATAK-CIV's source), and ATAK then asks for no profile when it
  connects; the connection zips set it too. Neither sets callsign, team colour, role or groups.
  Profiles not named `teamtak-…` are left alone. An event's profile appearing at its start and
  leaving at its end is the schedule at work, not drift.
- **Established on TAK Server 5.8-RELEASE-103** (classes `ProfileAPI`, `ProfileAdminAPI`,
  `ProfileService` and `ProfileRepository` of `takserver.war`, then on the local stack with the
  platform's administrator certificate):
  - administration: `GET /Marti/api/device/profile`; `POST /Marti/api/device/profile/{name}?group=…`
    creates an active enrollment profile (answers 200 and changes nothing when the name exists);
    `PUT /Marti/api/device/profile/{name}` with a JSON profile sets its groups and, from `type`,
    whether it applies at enrollment or at connection, never both; `PUT …/{name}/file?filename=`
    adds a file; `DELETE …/{name}/file/{id}` and `DELETE …/{id}` remove; `GET …/{name}/files` and
    `GET …/{name}/missionpackage` read (file *i* at `file<i>/<name>`, with `onReceiveImport` and
    `onReceiveDelete`);
  - devices: `GET /Marti/api/tls/profile/enrollment?clientUid=` on 8446 (username and password),
    `GET /Marti/api/device/profile/connection?clientUid=&syncSecago=` on 8443 (certificate). A
    profile goes to a device whose groups share a bit with the profile's (for a connection, the
    groups of the streaming connection named by `clientUid`); with `syncSecago` only the profiles
    updated since are sent, and adding or removing a file updates the profile. With
    `x509useGroupCache`, TAK Server adds its own `enable-channels.pref` to every answer;
  - a group a profile names that TAK Server does not know yet is created.
- **What ATAK does**, read in ATAK-CIV's source (`CotMapServerListener`, `DeviceProfileOperation`,
  `MissionPackageEventHandler2`) and checked on a phone on 2026-11-22 (ATAK 5.6.0.12, Android 13,
  with `adb logcat`): ATAK asks a server for its connection profiles once per launch, the first
  time it connects after starting, with `syncSecago` counted from its last request to that host
  (everything, the first time). Reconnecting, or removing and adding the server again, asks for
  nothing, so new maps reach a running device at the next ATAK launch. ATAK imports the package
  without a prompt and copies each map source to `atak/imagery/` (not `imagery/mobile/mapsources`),
  where it shows among its maps. TAK Server logs `Returning connection profile for <device uid>`
  only when it sends files.
- **Limits**, stated in the docs and on the team page: a profile adds files to a device and never
  removes any; the guide names ATAK only, so the team page offers the maps as a data package for
  iTAK (or ATAK with the setting off); offline maps (MBTiles, SQLite) are not handed out, and an
  area is downloaded for offline use only where the provider allows it, for an event's zone.

Checked on a real device (2026-11-22): a connection zip of TeamTAK 1.2.0 turns "Apply TAK Server
profile updates" on, and ATAK then asks for the connection profile and lists the maps. Still to
check: the enrollment profile turning that setting on after a QR code or a username and password;
a device set up with a zip of TeamTAK 1.1.0 or older (the setting stays off until ticked or the
zip is imported again); what iTAK does with TAK Server's profiles and with the maps' data package.

**Team files — done (2026-11-22), the user's idea, built after a design checkpoint ("Yes, build
it").** Decisions:
- **What a team sees is what its devices would get now**: the data packages of Enterprise Sync
  and the Data Sync missions whose groups meet the team's group or a running event's. The
  platform's administrator certificate sees everything, so the platform filters each answer of
  TAK Server itself.
- **Nothing of a protected mission**: a mission with a password or on invitation is listed locked,
  without files, and its files and the archives of deleted missions are left out of the data
  packages. TeamTAK asks for no mission password.
- **Leaders and members** see, download and send; an administrator outside the team does not. A
  member removes what they sent through TeamTAK, a leader what the team sent (through TeamTAK or
  with its accesses), never another team's file.
- **Sending**: to the team's channel or a running event's, always for that group only; a plain
  file is wrapped in a data package so that ATAK imports it; into a mission when it is neither
  protected nor read-only. **No mission is created by TeamTAK** (the dropped automatic mission
  stays dropped).
- **Limits**: a setting, 100 MB per file by default, at most 400 MB (TAK Server's default
  `enterpriseSyncSizeLimitMB`); the body limit of the upload routes follows it.
- **Audit**: sent, downloaded, removed, added to and taken out of a mission.
- Established on TAK Server 5.8-RELEASE-103 (bytecode, then the local stack): an upload with the
  administrator's certificate and no `Groups` (capital G) is stored for every group; only
  `GET /Marti/api/files/metadata` gives the groups of an upload, and only `GET /Marti/sync/search`
  its key; several uploads can share a hash (`/Marti/sync/delete?Hash=` would remove them all;
  `PrimaryKey=` removes one, and the `DELETE` method is refused there); the administrator's
  certificate reads a protected mission's files without its password, and so does
  `files/metadata?mission=`; deleting a mission leaves an `ARCHIVED_MISSION` resource; a mission's
  default role is listed only when it is not the usual one (`MISSION_WRITE` decides whether files
  can be added); a mission shows a file under the name of the first upload of the same content,
  whichever mission or channel that upload was for.

Still to check on real devices: ATAK listing a data package sent from TeamTAK among the server's
and importing a wrapped PDF or KML; a file added to a mission from TeamTAK reaching ATAK's Data
Sync.

**Event groups and observers — planned (2026-11-30), the user's request; decisions settled with
the user the same day.** Finer control over who sees whom in an event: several named groups
(factions, "Blue force" and "Red force" for instance) and observers who see everyone without being
seen. Built on TAK Server's group directions:
- **The TAK mechanism**, read in the 5.8-RELEASE-103 bytecode
  (`com.bbn.marti.groups.LdapAuthenticator.groupNamesToGroups`, which `X509Authenticator` calls
  too, so it applies to certificate logins): an LDAP group `cn=X` gives the TAK group `X` IN and
  OUT; `cn=X_READ` gives `X` OUT only (the account receives what the group sends: it sees, and is
  not seen); `cn=X_WRITE` gives `X` IN only (it is seen, and sees nothing). These are TAK Server's
  default `readGroupSuffix` and `writeGroupSuffix`: no change to `CoreConfig.xml`, and channel
  names are lowercase, so no name can end in either suffix by accident. A message from A reaches B
  when A has a group IN and B has the same group OUT (`CommonGroupDirectedReachability.isReachable`,
  same bytecode). An access is never given both `X` and `X_READ`: it is a player or an observer of
  a channel, not both. TAK Server's `readOnlyGroup` (one LDAP group that takes IN away from every
  group of its members) was not used: it needs a change to `CoreConfig.xml` and is all or nothing.
- **Groups of an event.** An event has one group by default; its organisers (the leaders of the
  host team, or the administrators for an event they organise) add more at any time while the event
  is open, before or during it. A group has a display name, which can change, and a **channel** (its
  TAK group name), set for good when the group is created.
- **A channel name never changes and is never reused**, because Data Sync missions, points and
  files may already hang on it (a second group is often added after work has started on the first):
  - the first group's channel is the event's: `evt-<slug of the event's name>-<YYMMDD>`; an added
    group's is `evt-<slug of the event's name>-<YYMMDD>-<slug of the group's name>`. The date is
    the start entered when the event is created, in the organiser's time zone (an event that starts
    now: today), and stays when the dates move. Renaming a group changes its display name only. The
    form proposes the channel name and lets the organiser change the name parts before confirming;
    the `evt-` prefix and the date are always there. The browser sends that local date and the
    server accepts it within a day of the start it stores in UTC. The date makes a clash rare and
    the name readable; what forbids reuse is the registry below;
  - at most 48 characters for an event's channels (the event's part cut to 24, the group's to 12);
    team slugs stay at 32. Everything that assumes 32 must be checked (video paths, device profile
    names `teamtak-maps-<group>`, the UI), and how ATAK shows a longer name;
  - a registry table `channel_names` holds every channel name ever given, as `retired_usernames`
    does for TAK usernames: a name already in it is refused (`event_name_taken`), so a second event
    of the same name created the same day cannot get the same channel. The migration fills it with
    the channels of the existing events, which keep their names, without a date (distinct names:
    ended events may already share one). This replaces "unique among events that are not over" and
    the core test `a_name_freed_by_an_ended_event_can_serve_again`: reusing an ended event's
    channel would hand its missions and files to the new event's participants;
  - **team names too** (the user's decision, same day): a deleted team's slug is free again today,
    and a new team taking it would get the old team's missions and files. A team's slug enters the
    registry when the team first becomes active, which is when its TAK group starts to exist, and
    stays there when the team is deleted; a team request whose slug is in the registry is refused
    (`team_name_taken`). A rejected request still frees its name: it never existed in TAK Server.
    The migration registers the slugs of the teams that are or were active (active, suspended);
    teams deleted before it are unknown to the database and are not covered;
  - a group can be deleted only before the event starts, while nothing exists in TAK Server for it;
    from the start it stays until the end of the event.
- **Placements.** The organisers place each participating team, the host included, in a group or
  among the observers; a team not placed is in the first group. The group can be chosen when the
  team is invited or put in the event. They can also place a single access (individual or external)
  apart from its team: in another group, or as an observer. A shared access always follows its team
  (placing it would place the whole team). A supervisor is usually an external access ("Supervisor")
  the host's leader adds to the team, then places as an observer. The organisers can place the
  accesses of any participating team; that team's leaders see it on their page, and it goes to the
  audit log. Placements can change at any time while the event is open; the reconciliation applies
  them like any change of groups.
- **An observer**, while the event runs, is in `<channel>_READ` for the channel of every group of
  the event and in `<team slug>_READ` for its own team's: it sees everyone, and nobody sees it, its
  own team included. To be seen, the person connects with another access, placed as a player.
  Before and after the event the access is an ordinary access of its team. Its device's position and
  chat messages reach nobody (TAK Server drops them, having no IN group to route them to): the UI
  says so. An access that observes one running event and plays in another at the same time is
  hidden from its team and from the first event, and seen in the second. Two limits the UI states:
  the last position of an access just made an observer stays on the other devices until it goes
  stale, and devices on the same local network can still see each other without the server (ATAK's
  mesh networking).
- **What the web UI shows**: the organisers and the administrators see the whole composition,
  observers included; a participating team sees its own group and channel and the placement of its
  own accesses, and nothing about the teams of the other groups.
- **Video, maps, files**: an event's maps go to the channel of every group (one device profile per
  channel); a stream a team declares for the event goes to the channel of the team's group, and the
  organisers may send it to every group; a file sent for the event goes to the channel of the
  sender's group. Observers should receive all of it through their OUT groups (to be checked). A
  stream's addresses never change: its path is set when it is declared, and only the groups TAK
  Server lists it to follow the team when the team is moved to another group (a drone keeps
  publishing to the same address, and the group the team left stops seeing it).
- **A gap to close**: `parse_subscription` keeps only the names of a session's groups, so
  `plan_sessions` would not see a change of direction (a player made an observer keeps the same
  group name, and would stay visible until the device reconnects). Sessions must be compared on
  (name, direction).
- **Left out for now** (same mechanism, cheap to add later): a "beacon" role, seen by everyone and
  seeing nothing (`_WRITE`); visibility between groups that goes one way only (Blue sees Red, Red
  does not see Blue).

Steps, one session each, in this order, on the branch `claude/event-groups-management-14fa49`:
- **A. Check on TAK Server** (the `spike/` stack, with CoT clients as in phase 0): routing with
  `_READ` and `_WRITE`; an open session moved from IN and OUT to OUT only by a group refresh,
  without a cut, and what the other devices are told about its last position; the direction of each group in `subscriptions/all`; a video feed, a device profile
  and a file reaching an OUT-only member; a 48-character group name. Plus one check by the user on a
  real ATAK: how its Channels tool shows an OUT-only group and a long name. The findings go below;
  they decide whether the next steps start as written.
- **B. Database, core, reconciliation**: migration (groups, placements, channel registry, the first
  group of each existing event), the groups of each access with their suffixes (pure functions,
  tested over every case), channel names, directions in session comparison, the schedule's drift
  with the suffixes.
- **C. API**: groups, placements, the group chosen at invitation, policy, audit log, e-mails (an
  invitation names the channel of the team's group).
- **D. Web UI**: the groups panel of an event for its organisers (team and administration area),
  the participant's view, English and French.
- **E. Video, maps and files per group**; `architecture.md` and `testing.md`; version 1.4.0.

**Step A findings (2026-11-30).** Checked on TAK Server 5.8-RELEASE-103 with
`spike/tests/t9_group_directions.py` (63 checks, all passing; in `spike/tests/run-all.sh`), on the
`spike/` stack running beside the local TeamTAK stack: its host ports are now variables
(`TAK_COT_HOST_PORT`, `TAK_API_HOST_PORT`, `TAK_ENROLL_HOST_PORT` in `spike/work/.env`, 28089, 28443
and 28446 for this run), with the same `<auth>` attributes as `deploy/takserver/CoreConfig.tpl.xml`.
Simulated devices: `a` and `d` in `cn=X`, `b` in `cn=X_READ`, `c` in `cn=X_WRITE`, `y` in a
48-character group `Y`, `t` and `obs` in a team. **Step B can start as written**; two limits of
"seen by nobody" were found, which steps C and D must state (below).
- **Routing is as read in the bytecode.** `b` receives `a`, `c` and `d` and nobody receives `b`;
  `c` is received by `a`, `d` and `b` and receives nothing; the other groups stay apart. It holds at
  login (certificate) and on an open session.
- **A direction changes on an open session, without a cut**, by the LDAP write followed by
  `GET /Marti/api/groups/update/{username}` (the call the platform already makes; `POST` answers
  405): `a` moved from `cn=X` to `cn=X_READ` stops being received within 2 seconds, keeps receiving
  the others, and is seen again within 2 seconds once back in `cn=X`. An account in `cn=X` and
  `cn=X_READ` at once has both directions, so writing the new group before removing the old one
  leaves no moment without a group, and phase 0's "last group" exception does not arise (an observer
  always keeps LDAP groups). The other devices are told nothing when a member becomes OUT only: its
  last position stays on them until it goes stale. A device that connects afterwards is handed no
  remembered position of an OUT-only member (`latestSA`).
- **An observer works as planned**: `obs`, session open, moved from `cn=<team>` to
  `cn=<team>_READ`, `cn=X_READ` and `cn=Y_READ`, receives the members of X, of Y and of its team, and
  none of them receives it, within 2 seconds and without a cut; moved back, it is an ordinary member
  of its team again on the same session.
- **Chat**: what an OUT-only member writes, to everyone or to one callsign, is dropped and nothing
  comes back to it; it receives the chat of the groups it watches, and a message addressed to it by
  callsign. A message addressed to an IN-only member or to another group comes back to its sender as
  type `b-t-f-s`.
- **The JSON step B compares sessions on.** In `GET /Marti/api/subscriptions/all` (administrator
  certificate), `groups` holds one element per group and direction, with the name without suffix:
  `{"name": "evt-t9-blue", "direction": "IN", "active": true, "bitpos": 6, "created": "2026-11-30",
  "type": "SYSTEM"}`. A member in both directions has two elements of the same name (`IN`, `OUT`), a
  `_READ` member one (`OUT`), a `_WRITE` member one (`IN`); the session moved between directions
  keeps its `subscriptionUid` and shows the new elements at once. So `parse_subscription` must keep
  `(name, direction)` pairs, and the groups expected of an access are `{(X, IN), (X, OUT)}` for
  `cn=X` and `{(X, OUT)}` for `cn=X_READ`. `GET /Marti/api/groups/all?useCache=true` with a device's
  certificate (what ATAK's Channels tool reads) gives the same elements plus
  `"distinguishedName": "cn=evt-t9-blue"`; without `useCache` it lists the `OUT` elements only (an
  empty list for an IN-only member). The `active` flag (a channel switched off on the device) was
  not exercised.
- **A 48-character name passes everywhere on the server**: LDAP `cn` (48, and 53 with `_READ`), TAK
  group, `subscriptions/all`, `groups/all`, a device profile named `teamtak-maps-<channel>` (61
  characters) and its delivery, a file stored with `Groups=<channel>`. Nothing is cut.
- **Video, device profiles, files and missions ignore directions**: a feed registered with
  `POST /Marti/api/video?group=X`, a device profile of X (type Connection on 8443, type Enrollment
  on 8446), a file stored with `Groups=X` (listed and downloadable) and a Data Sync mission of X are
  given to every account that has X, whatever the direction: to the OUT-only members, so observers
  receive all of it as planned, and to an IN-only member too (a future "beacon" would get the group's
  files, video and missions, only not its positions). Accounts outside X get none of it.
- **Limit 1: an observer is hidden on the map, not from TAK Server's API.** Port 8443 is published
  for TAK clients, and with its own certificate any member of X can list the sessions that have X
  OUT, observers included: `GET /Marti/api/subscriptions/all` and `/Marti/api/contacts/all` give the
  observer's callsign, TAK username, client UID, IP address and all its groups (so the channel names
  of the other groups and its team's name). The same list leaves out an IN-only member. The
  observer's position is not readable (`GET /Marti/api/cot/xml/<uid>` answers 500 for an OUT-only
  member, 200 for a player). No TAK Server setting was found to close this; closing it would mean no
  longer publishing 8443, which ATAK needs for channels, profiles and files. The UI must say that an
  observer is invisible on the other devices' maps and chat, not to someone who queries the server.
  Whether ATAK itself shows such an account anywhere (contact or "send to" lists) is part of the
  check on a real device below.
- **Limit 2: what an observer sends over HTTP is not hidden, and reaches every group it watches.** A
  file a device uploads without naming groups (as ATAK does for a data package) is stored for all the
  groups of its account, directions ignored: the observer's file went to X, Y and its team, every
  member of the three lists it, and the listing names the observer's TAK username as the submitter.
  A file uploaded by a plain `_READ` member of X goes to X the same way. An observer that subscribes
  to a mission appears in the list of subscribers a player can read. A mission created from an
  observer's device was not tried; the same rule is expected. The UI must tell an observer to send
  nothing from the device (files, data packages, missions): it would show the observer and cross
  the groups. Files sent from TeamTAK are not concerned: the platform names the groups itself.
- **What changes in steps B to E**: nothing in B (the pairs above are what it needs). C and D: the
  observer's description states the two limits beside the two already written (last position until
  stale, mesh networking). E: the team and event files pages will meet files stored for several
  channels at once when an observer uploaded them; to handle when listing files per group.
- **Still to check by the user on a real ATAK** (`python3 tests/t9_group_directions.py --phone 1`
  keeps the scene running, `--phone 2` makes the phone an observer; `SPIKE_BIND_ADDR` publishes the
  stack on the LAN): how the Channels tool shows an OUT-only group and a 48-character name; whether
  an OUT-only account appears anywhere on a player's ATAK; what an observer's own ATAK shows.

**Step B report (2026-11-30).** Database, core and reconciliation are built; nothing new is offered
to users yet (no route, no page), and existing events and teams behave as before.
- **Database** (`crates/server/migrations/0016_event_groups.sql`):
  - `channel_names (name, registered_at)`: the registry of every TAK group name ever given;
  - `event_groups (id, event_id, name, channel, position, created_at)`: `name` is the display name,
    `channel` the TAK group, which references `channel_names`; the group with the lowest `position`
    is the first one, and `(event_id, position)` is unique (deferrable, for a reordering);
  - `event_placements (id, event_id, team_id | access_id, role, group_id, placed_by, placed_at)`:
    exactly one of `team_id` and `access_id`; `role` is `player` (with `group_id`, a group of the
    same event) or `observer` (without); one row at most per team and per access in an event.
    Deleting a group deletes the placements in it, which puts those teams back in the first group.
  - The migration gives each existing event its first group (the event's name, its `group_name`
    unchanged, position 0) and registers the distinct channels of the events and the slugs of the
    active and suspended teams. `events.group_name` stays, as the channel of the first group: video,
    maps and files still read it (step E).
- **Core.** `names.rs`: `event_channel(name, date)` gives `evt-<slug cut to 24>-<YYMMDD>`,
  `group_channel(event_channel, group_name)` adds `-<slug cut to 12>` (48 characters at most,
  `MAX_CHANNEL_LEN`; it also extends the undated channel of an older event),
  `is_valid_event_channel`, `channel_date_fits(date, starts_at)` (the browser's local date, within a
  day of the UTC start), `read_only_group(group)` and the two suffixes. `events.rs`:
  `ScheduledEvent` (dates, `groups` in order, `teams`, `team_placements`, `access_placements`)
  replaces `EventGroup`; `Placement::{Group(id), Observer}` with `role()` and `from_row()`;
  `ScheduledEvent::team_placement` and `access_placement` say where a team or an access stands (the
  rule the API must show, not recompute); `access_groups(access, events, now)` replaces
  `team_groups` and gives the LDAP groups of one access, suffixes included; `groups_due` gives every
  channel of the events that started or ended between two passes, and `memberships_due` the LDAP
  groups an access enters or leaves between them. A placement of a team that does not take part, of
  a shared access, or in a group the event no longer has, has no effect (the first group applies).
- **Reconciliation.** `tak::Direction`, `tak::DirectedGroups` and `tak::directed_groups(ldap groups)`;
  `Subscription.groups` now holds `(name, direction)` pairs (`group_names()` for the names alone, as
  the connected devices page shows them); `parse_subscription` reads the directions and
  `plan_sessions` compares them with what the account's LDAP groups give, so a player made an
  observer, or the reverse, is refreshed, never cut. `Reconciler::desired` reads groups and
  placements in one database snapshot. Drift: a membership change is the schedule at work only when
  it is one of `memberships_due` for that very account, which covers the suffixed groups and the
  observer's swap of `<team>` for `<team>_READ` at the start and at the end of an event; video
  streams and maps follow `groups_due`.
- **Wiring** (`crates/server/src/channels.rs`: `register`, `is_registered`). Creating an event, by
  a team or an administrator, takes its channel in the registry (`event_name_taken` when it was
  given before), stores it in `events.group_name` and creates the first group, named after the
  event. A team's slug is registered when the team becomes active (approval, or creation without
  approval), and a request for a registered slug is refused (`team_name_taken`). The advisory lock
  on event names is gone: the registry's primary key does that work. The two error texts were
  reworded in English and French.
- **Verified.**
  - Unit tests (`scripts/test-unit.sh`): 339 Rust tests and the web checks pass. The core tests
    cover a player, an observer, a whole team observing, an access placed apart from its team, a
    shared access, a team not placed, a team that does not take part, a placement in a group that
    is gone, observing one event while playing in another, an inactive team, before the start and
    after the end, the channel names and their limits, sessions compared on directions, and a
    player made an observer and back without a cut. `a_name_freed_by_an_ended_event_can_serve_again`
    became `a_name_used_by_an_ended_event_does_not_serve_again`.
  - The migration, on the local stack's database (163 events, 147 distinct channels, 291 active
    teams): 163 first groups, each with its event's name and channel, 438 names registered, and the
    first pass afterwards changed nothing in OpenLDAP or TAK Server.
  - Integration tests, on the local stack with this branch's build of `app`: all 52 pass (`e2e` 26,
    `events` 6, `files` 2, `maps` 2, `monitoring` 10, `tak_admin` 1, `video` 5). The backup test of
    `monitoring` first failed for a reason of the test setup (the tests ran from a worktree that had
    no link to the stack's `deploy/backups`), then once on its last line (the list of archives after
    its own clean-up), then passed twice; the cause of the second failure was not looked for.
  - A new integration test, `the_groups_of_an_event_keep_teams_apart_and_an_observer_sees_them_all`,
    writes a second group and the placements in SQL, there being no route yet, and proves on TAK
    Server, on connections opened before the event: two teams of the first group see each other and
    not the team of the second; an external access placed as an observer receives the three teams
    and none receives it, its own team included; all of it comes with the scheduled start and goes
    with the end; the observer made a player of the second group, then an observer again, follows
    within seconds on the same connection; a pass run afterwards finds nothing to refresh; and the
    journal counts none of it as drift, the observer's `<team>` and `<team>_READ` included. Two
    other tests now check that an event's name refused the same day stays refused once the event is
    cancelled, and that the name of a deleted team is refused, with and without team approval.
  - Afterwards the migration was undone on the local stack (the three tables dropped, version 16
    removed from `_sqlx_migrations`) and `app` put back on the build it ran (1.3.2); its first pass
    reported no error and changed nothing. The events the tests created keep their dated channels
    in `events.group_name`, which that build reads like any other.
  - Not verified: anything on a real ATAK (step A's open check), and the web UI, which this step
    does not touch beyond two error texts.
- **Deviations and choices not written above.**
  - The date of a new event's channel is the UTC day of its start: the browser's local date comes
    with the creation form (steps C and D), `channel_date_fits` is ready for it.
  - A new event's channel is longer than 32 characters at once (35 at most with one group), so
    `is_valid_event_channel`, which the video paths use, accepts 48. Nothing else in video, maps or
    files assumed 32; the UI was not looked at (step D).
  - `cargo fmt` is not applied: `rustfmt.toml` exists, but the workspace was not formatted with it
    before this step (it rewrites 51 files of the previous commit). The new code is formatted, the
    rest is left as it was. `cargo clippy --workspace --all-targets` gives one warning, which was
    there before (`crates/agent/src/api.rs`).
  - Section 4 ("The group") now states the dated name and the registry. `docs/architecture.md`
    still describes `evt-<event name>` (step E).
- **What step C must know.**
  - Everything about a channel goes through `channels::register` in the transaction that creates
    the group (insert into `channel_names` first: `event_groups.channel` references it). Display
    names are not constrained in the database (uniqueness within an event, length: to decide).
  - The first group is the one with the lowest `position`; the reconciliation falls back on it, so
    it must not be deletable. Placements are not removed when a team leaves or is removed: they have
    no effect, but come back if the team returns; delete them there if that is not wanted. An
    access's placement goes with the access (cascade); refuse one for a shared access (it is ignored).
  - A placement takes effect at the next pass: every route that writes groups or placements ends
    with `apply_change`, as the others do. A change of direction is applied to open sessions within
    two seconds, without a cut.
  - `event_view` and the e-mails still read `events.group_name`; the invitation must name the
    channel of the team's group once a group can be chosen.
  - The connected devices page lists group names only; an observer's session shows the channels
    it watches like any other.

**Step C report (2026-11-30).** The API of groups and placements is built, with its policy, its
audit entries and its e-mails; no page uses it yet (step D), and video, maps and files still read
`events.group_name` (step E). Below, `E` stands for `/api/teams/{id}/events/{event_id}` (the host
team's leaders) and for `/api/admin/events/{id}` (the administrators, for the events they
organise): every route exists under both, with the same body and the same answer.
- **Creating an event** (`POST /api/teams/{id}/events`, `POST /api/admin/events`) takes two more
  optional fields: `channel_name`, the name part between `evt-` and the date as the organiser left
  it (lowercase letters, digits, single dashes, 2 to 24 characters), and `channel_date`, the
  browser's local day `YYYY-MM-DD`, accepted within a day of the start in UTC. Without them: the
  slug of the event's name and the UTC day, as before. The answer is unchanged (`group_name` is
  the channel). A name part that is not already a slug is refused, never folded or cut: the channel
  created is the one the organiser read, or none.
- **Groups.**
  - `POST E/groups` `{name, channel_name?}` → 201 `{id, name, channel, position, synced}`. The
    channel is `<event's channel>-<channel_name>` (1 to 12 characters), or
    `group_channel(event's channel, name)` without it; it is registered through
    `channels::register` and never changes.
  - `PATCH E/groups/{group_id}` `{name}` → `{id, name, channel, synced}`: the display name only,
    of the first group too (it starts as the event's name).
  - `DELETE E/groups/{group_id}` → `{synced}`: before the start only, never the first group
    (`events::group_deletion`). The placements in it go with it.
  - Display names: 1 to 40 characters, spaces tidied, unique within the event whatever the case;
    10 groups at most (`events::MAX_EVENT_GROUPS`).
- **Placements**, at any time while the event is open. A placement is `{"role": "player",
  "group_id": …}` or `{"role": "observer"}`.
  - `PUT E/placements/teams/{team_id}` → `{team_id, placement, synced}`: the host, a team that
    accepted, or an invited team (it is told where it would stand).
  - `PUT E/placements/accesses/{access_id}` → `{access_id, placement, synced}`, and `DELETE` on
    the same path puts the access back with its team (`placement: null`): an individual or
    external access of the host or of a team that accepted.
  - The group chosen with the invitation: `POST E/teams` takes `{team_id, placement?}` and answers
    with the `placement` stored (`null` without one). Not in `POST /api/admin/events`: only the
    first group exists then.
  - A team that declines, leaves or is removed loses its placement and those of its accesses in
    that event (`forget_placements`, in the transaction that changes its participation): invited
    again, it is in the first group.
- **What each viewer gets.** The event views (`GET /api/teams/{id}/events`, `GET
  /api/admin/events`) carry four more things, the same shape for everyone:
  - `groups`: `[{id, name, channel, position, deletable}]`, in order, the first one first;
  - `placement`: where the team the event is looked at from stands (`null` in the administration
    area);
  - `teams[].placement`: where each listed team stands (`null` for one that declined, left or was
    removed);
  - `access_placements`: `[{id, kind, name, username, placement}]`, the accesses of that same team
    placed apart from it.

  The organisers (`Action::ViewEventComposition`: the leaders of the host team) and the
  administrators get every group and every team. Anyone else gets the group of their own team, the
  teams that play in that same group, and the accesses of their team they may use (`UseAccess`: a
  leader all of them, a member their own); the group one of those accesses plays in is added to
  `groups`, without its teams. A team that observes is listed to no other team and is shown no
  group. With a single group this is what the views gave before. `GET E/placements` gives the
  organisers the whole composition: `{groups, teams: [{team_id, name, status, placement, accesses:
  [{id, kind, name, username, placement}]}], permissions: {manage, add_group}}`, with the individual
  and external accesses of the host and of the teams that accepted (none for an invited team),
  `name` being the label of an external access or the member's display name, never an e-mail
  address, and an access's `placement` being `null` while it follows its team. In the
  administration area it answers for any event, read-only for those a team hosts.
- **Error codes** (English and French): `invalid_channel_name` 400, `invalid_channel_date` 400,
  `channel_name_taken` 409 (a channel given before: another group of the event, or the name part
  an organiser chose for a new event; an event whose channel was left as proposed still answers
  `event_name_taken`), `invalid_group_name` 400, `group_name_taken` 409, `too_many_event_groups`
  409, `event_started` 409 (deleting a group once the event runs), `first_event_group` 409,
  `shared_access_follows_team` 409. Already there: `event_closed` 409 for anything on an event that
  is over, `invalid_input` 400 for a placement that is neither form, `not_found` 404 for a group of
  another event, a team that does not take part and an access of such a team, `forbidden` 403 for
  whoever does not run the event.
- **Policy.** `ManageEvent` and `OrganizeEvent` now cover groups and placements;
  `ViewEventComposition` is new (administrators, and the leaders of the host team).
- **Audit log**: `event_group_created`, `event_group_renamed`, `event_group_deleted` and
  `event_team_placed` on the event, in its host team, with the details `group`, `channel`,
  `placement` (`player`, `observer`) and `other_team`; `event_access_placed` on the team of the
  access, with its TAK username as the object and the details `event` and `placement` (`with_team`
  when it follows its team again). `event_team_invited` and `event_team_assigned` carry the
  placement chosen with them. An access placed where it already stood writes nothing.
- **E-mails.** A message that names a channel names the one of the team it is written to: the
  channel of its group, or every channel of the event for a team that observes
  (`event_visibility`, which also tells such a team that nobody will see it, in the invitation and
  in the message of a team an administrator added). The organisers are told where a team that
  accepted stands (`event_standing`). New: `event_access_placed`, to the leaders of a team one of
  whose accesses was made an observer, moved to a group or put back with the team, by anyone but
  themselves.
- **Verified.**
  - Unit tests (`scripts/test-unit.sh`): 354 Rust tests and the web checks pass. New ones cover the
    name parts and the day of a channel, the names of groups, when a group can be deleted, the new
    action, what each viewer is shown (organisers, administrators, a team of another group, a team
    that observes, an invited team, a member and their own access), the channel an e-mail names,
    and the e-mail texts in both languages.
  - Integration tests, on the local stack with this branch's build of `app`: all 53 pass (`e2e`
    26, `events` 7, `files` 2, `maps` 2, `monitoring` 10, `tak_admin` 1, `video` 5), the two about
    groups run once more on the final build.
  - `the_groups_of_an_event_keep_teams_apart_and_an_observer_sees_them_all` now goes through the
    routes instead of SQL: the group, the team placed in it and the observer before the start;
    the observer made a player and an observer again while the event runs, written to the
    directory when the call returns; a group added during the event, which the observer watches at
    once, and a team moved into it on its open connection; no group deleted once it runs
    (`event_started`).
  - A new test, `groups_and_placements_follow_their_rules`, covers the rest without a TAK client:
    the channel an organiser confirms and its refusals; the names of groups, ten at most, the
    first one kept, a channel freed by a deletion and given again; who may call each route (a
    member, a leader of another team, an administrator on a team's event, a leader on the
    administrators' event); what the organisers, the administrators, a team of another group, a
    team that observes and an invited team are shown; the composition without a shared access or an
    e-mail address; the refusals asked for (a shared access, a registered channel, a team and an
    access that do not take part, a group of another event, everything on an event that is over);
    a team that leaves or is removed and comes back without its placements; the audit entries
    with their details; the e-mails, the one to a team that observes and the three about an
    access included.
  - Afterwards the migration was undone on the local stack (the three tables dropped, version 16
    removed from `_sqlx_migrations`) and `app` put back on the build it ran (1.3.2); its first
    pass reported no error and changed nothing. The stack holds 405 TAK accesses, fixtures of the
    test runs.
  - Not verified: anything on a real ATAK (step A's open check), and the web UI, which this step
    does not touch.
- **Deviations and choices not written above.**
  - Reordering groups is not built: they stay in the order they were added. It would have brought
    a route, an audit entry and a drag-and-drop for a list of ten at most; the `position` column
    and its deferrable constraint are ready for it.
  - The channel of a group deleted before the start is given back to the registry
    (`channels::release`): nothing ever existed in TAK Server under it, and deleting is the only
    way to correct a channel typed wrong. A cancelled event still keeps its channels, as step B
    left it.
  - A team observes "every team of the event" in the e-mails, and the web views tell it nothing of
    who plays where: the decision gives the whole composition to the organisers only.
  - A team moved to another group after it joined is not e-mailed: its page shows it. Only the
    placement of a single access is announced, as planned.
  - The existing e-mails that named "the channel" were reworded so that they hold for a team in
    another group than the host and for a team that observes.
  - The translations added beyond the error codes are those the unit tests require: the five audit
    actions and the three audit details. No other UI text.
  - `cargo fmt`: the new code is formatted, the code this step did not touch is left as it was.
- **What step D must know.**
  - The creation form sends `channel_name` and `channel_date` (the local day of the start it
    shows, today for an event that starts now); the proposal needs `slugify` of `names.rs` on the
    browser's side, cut to 24 characters for an event and 12 for a group, with the vectors of its
    unit tests. The server refuses what is not a slug (`invalid_channel_name`), so a difference
    shows as an error, never as another channel.
  - A participant's page must show the channel of `placement.group_id` found in `groups`, not
    `group_name`, which stays the channel of the first group. A team that observes has no group
    there: its channels are every channel of the event, which only the organisers' views list.
  - `groups[].deletable` and `permissions.manage` / `add_group` say what the panel may offer; the
    limits are in the error texts.
  - The four limits of an observer (last position until stale, mesh networking, visible through
    TAK Server's API, send nothing from the device) have no text yet: they are the UI's to state
    wherever an observer is chosen and on the page of the team whose access observes.
  - `GET E/placements` is the only place that lists the accesses of other teams; an access's
    `name` can be empty (a member who gave no display name): show the username.

**Step D report (2026-11-30).** The web UI of groups and observers is built, in English and French,
on the team page and in the administration area; the API was not changed. Video, maps and files
still show the channel of the first group (step E).
- **Channel names in the browser** (`web/src/lib/names.ts`): `slugify`, a copy of the one in
  `crates/core/src/names.rs`, with `typedChannelPart` (what the field holds while a name part is
  typed in: the slug, plus the dash a separator typed last will become), `isChannelPart` (what the
  server takes as it is) and `channelDay` (`YYMMDD` of a local day). `web/tests/names.test.ts`
  holds the vectors of the Rust unit tests (slugs, event and group channels, the name parts
  accepted and refused, the direction suffixes) and those of the typing. They are the first unit
  tests of the web side: Node runs them with its own type stripping (`pnpm test:unit`, Node 22.6 or
  later, no new dependency), `pnpm test` ends with them, so `scripts/test-unit.sh` runs them.
- **Creating an event** (`CreateEventDialog`, team page and administration area): under the name,
  the channel as it will be, `evt-` and `-YYMMDD` fixed around a field that holds the name part.
  The part follows the name (cut to 24) until the organiser writes their own; emptied, the field
  proposes again. The day is the local day of the start shown, today for an event that starts
  now, and it follows the start. The text says the channel is definitive. The form sends
  `channel_name` and `channel_date`.
- **The panel "Groups and observers"** (`web/src/components/event-groups.tsx`,
  `EventGroupsPanel`), one component for both pages, in every open event its viewer runs and, in
  the administration area, in every open event (read-only, with a sentence that says why, where
  `permissions.manage` of `GET E/placements` is false):
  - the groups in order with their channel, the first one marked; "Add a group" (name, channel
    proposed as `<event's channel>-` and a field for the part cut to 12, the warning that it is
    definitive and that a group is only deleted before the start); rename (the name alone, the
    channel shown as unchangeable); delete where `deletable`, after a confirmation;
  - each team with its status and a list "a group / Observers"; under it, its individual and
    external accesses (label or member name, TAK username, the username alone when the name is
    empty) with a list "With its team / a group / Observer". A change is sent at once and
    confirmed by a message; the list of a team's accesses folds beyond six accesses;
  - the form that invites or adds a team has a second list, "Placed in" (the first group by
    default), which sends `placement`.
- **A participant** (`EventStanding`, in the event's line and in the invitation): the group of
  the team (looked up in `groups` by `placement.group_id`, never `group_name`) and its channel;
  "Observers: your team's devices receive every channel of the event" for a team that observes;
  the accesses of the team placed apart, each with its group and channel or "observer: every
  channel of the event". An invitation to a team placed among the observers says that it will see
  every team and that none will see it, instead of "your members and theirs see each other".
- **The limits of an observer** (`ObserverLimits`): one sentence (sees every group, invisible on
  the other devices' maps and chat, its own team included, while the event runs) and, behind
  "More", the six points: connect with another access to be seen; position and chat reach nobody;
  the last position stays until it goes stale; devices on the same local network still see each
  other (ATAK's mesh networking); who queries TAK Server's API directly can list its session; send
  nothing from the device. It is shown in the panel, under the invitation form once "Observers" is
  chosen, in the event of a team that observes or one of whose accesses observes, and in the
  invitation of a team invited as observers.
- **Error codes.** In the forms, a refusal is written under the field it is about:
  `event_name_taken` and `invalid_event_name` under the event's name, `channel_name_taken`,
  `invalid_channel_name` and `invalid_channel_date` under the channel, `group_name_taken` and
  `invalid_group_name` under the group's name. The others come as the usual message at the top of
  the page (`event_started`, `first_event_group`, `event_closed`), and
  `too_many_event_groups` is written beside the "Add a group" button, disabled once
  `permissions.add_group` is false. `shared_access_follows_team` cannot arise from the page: no
  shared access is listed (the API lists none), and the panel says that a shared access always
  follows its team. `event_name_taken` was reworded in both languages, now that the form shows
  the channel: "this name gives a channel that was already given… choose another name, or change
  the channel".
- **Verified.**
  - `scripts/test-unit.sh` passes: 354 Rust tests, the translation check (1331 texts, every key
    used and present in both languages), ESLint, the type check and the 8 web unit tests.
  - Walked through in the app's browser on the local stack running this branch's build of `app`
    (the pages served by Vite from this worktree, proxied to that build, then the last pass on the
    built image itself), with the demo accounts, at 1280 and 375 pixels wide:
    - a leader of Alpine Rescue, in English: an event created with the channel part changed
      (`evt-mont-blanc-26-261205`, the date following the start entered); a group added with its
      part changed (`…-red`), renamed twice; another team invited as observers, then moved to a
      group; one access placed in a group, another made an observer, put back with its team and
      made an observer again; the same in an event that was running (the journal shows the access
      written to `<team>_READ` and to `<channel>_READ` of both groups at once, and back to its
      team's group when the event was cancelled);
    - the refusals: a group's name taken (under the field), an event whose name gives a channel
      already given (under the name), a channel part already given (under the channel), a group
      deleted from a confirmation left open while the event started (`event_started`, and the
      delete button gone afterwards), a shared access placed by calling the route from the page
      (409 `shared_access_follows_team`; the page offers no such choice);
    - the same leader in French, desktop and phone width: the panel, the limits unfolded, the
      creation form with a 24-character part, the form of a group (its channel wraps at a dash);
    - a leader of the invited team: the invitation as observers, the event once accepted (as
      observers, in English; in a group, in English at phone width and in French);
    - a member of the host team: his own access placed apart, nothing of the external access
      that observes, no panel;
    - an administrator: the event of a team read-only, an event of their own created with its
      channel and two teams, a group added, a team placed in it, an access made an observer, a
      third team added as observers; the same pages in French at phone width.
  - Afterwards: the three events of the walk were cancelled, the accounts' languages put back,
    migration 0016 undone on the local stack (the three tables dropped, version 16 removed from
    `_sqlx_migrations`), `app` put back on the build it ran (1.3.2), whose first pass reported no
    error and changed nothing, and the branch's image removed. No screenshot is committed.
  - Not walked through in the browser: the refusals the forms prevent (`invalid_channel_name`,
    `invalid_channel_date`, `invalid_group_name`, `first_event_group`) and the tenth group
    (`too_many_event_groups`), whose texts only the translation check covers; the refusals in
    French; a member whose own access observes (seen for a leader); a team that takes part in an
    event of the administrators and observes it; the dark theme. Nothing on a real ATAK (step A's
    open check).
- **Deviations and choices not written above.**
  - The panel is folded by default and opens by itself once the event has more than its first
    group or a team that observes: an event with a single group looks as it did.
  - A participant is not told the name of its group while it is the event's name (the first
    group, never renamed): the channel alone is shown, as before.
  - The panel is offered for open events only; an event that is over shows nothing of its groups.
    On a team's page, an administrator who is not a member of the host team has no panel: the
    administration area gives it.
  - The badges of the teams of an event are unchanged (no group on them): the panel says who is
    where.
  - The channel field never shows an error for the dash that waits for a letter while typing, and
    the part is sent without it.
  - Seen and left as it was: at phone width with a scrollbar that takes room (354 pixels), the
    account button of the header overflows by some 20 pixels; it did before this step.
- **What step E must know.**
  - `docs/testing.md` does not mention `web/tests` yet (only the comment of
    `scripts/test-unit.sh` does), and `docs/architecture.md` nothing of this UI.
  - The video, maps and files sections of the team page still name an event's channel by
    `group_name`, and the dialog "Maps" of an event speaks of one channel: with several groups
    they must follow the group of the team, and `EventStanding` is where a participant reads its
    channel today. `ObserverLimits` is there for the files page ("send nothing from the device").
  - `api.eventGroups(teamId, eventId)` and `api.adminEventGroups(eventId)` give the calls of
    groups and placements for both scopes; `EventActions.groups` carries them to an event's line.
  - Section 4 still says of groups and observers "being built".

CloudTAK, checked 2026-11-20 on v13.124.0 (licence, then accounts). Licence: AGPL-3.0-only,
standard text with no added terms. Its production dependencies (MIT, Apache-2.0, BSD, ISC,
LGPL-3.0, MPL-2.0, AGPL) and its side services (media-infra and Garage under AGPL-3.0, PostGIS under
GPL-2.0) are all compatible. It holds no TAK Server code and only talks to it over the network, so
the tak.gov licence is not involved. What follows for TeamTAK:
- **Run it unmodified, as its own service**: its own containers, built on the server from an
  official CloudTAK release tag, the way the install already builds the platform's images. TeamTAK
  talks to it over the network only. This is an aggregate in the AGPL's sense: no obligation on
  TeamTAK's code or licence, and TeamTAK does not redistribute CloudTAK.
- **Never copy CloudTAK code into TeamTAK** (`web/`, the crates): TeamTAK would become a derivative
  work and would have to be released entirely under AGPL-3.0.
- **If a CloudTAK image is published** (ghcr.io or elsewhere): ship the licence, keep the copyright
  notices and point to the exact corresponding source (the upstream tag, if unmodified).
- **If CloudTAK is modified** (a fork): the fork stays under AGPL-3.0, and every install running it
  must offer the modified source to all its users (section 13): a "Source" link in the UI to the
  public fork.
- **Same accounts**: CloudTAK checks the username and password with TAK Server (its OAuth endpoint),
  and TAK Server reads OpenLDAP, so an unmodified CloudTAK already accepts TeamTAK accesses that
  have a password, then enrolls its own certificate for that username. One CloudTAK profile per
  person needs the "one account per member" mode: CloudTAK keys profiles by TAK username, so a
  shared identity means one shared profile. The reconciliation leaves CloudTAK's certificate alone
  (it only revokes certificates of usernames with no access, or those asked for), and
  *Regenerate* or *Remove* revoke it too, which cuts CloudTAK off as well.
- **CloudTAK's admin certificate**: if TAK Server issues it under a username that is not an access,
  the reconciliation revokes it as an orphan. Its username must join the protected ones (today the
  platform's certificate and the administration pages' one, in `crates/server/src/state.rs`).
- **No real SSO yet** ("Sign in with TeamTAK" in CloudTAK), as of v13.124.0:
  - CloudTAK's OIDC is half there: admin settings (discovery URL, client ID and secret, redirect,
    scopes) marked "Beta", and a login button to `/api/login/oidc`, but no route in the public code
    handles that URL or the callback.
  - CloudTAK only obtains a user's TAK certificate with that user's TAK password, at first login
    (its SCIM provisioning says so too), and an SSO login carries no password.
  - TeamTAK is not an identity provider: the e-mail code login exposes no OIDC.

  Real SSO would take TeamTAK acting as an OIDC provider (the e-mail code login unchanged), and in
  CloudTAK the OIDC route and callback plus a way to issue the TAK certificate without the user's
  password (with its admin certificate, say). The CloudTAK part is a modification under the AGPL:
  better contributed upstream, which has started the feature, than kept as a fork.
- **Not covered by the licence**: CloudTAK's name and logo (no trademark grant: say "includes
  CloudTAK", never present a fork as the official one), and the Google basemaps shipped in its data,
  which call Google's tile servers directly and may break Google's terms: leave them off by default.

Dropped: a Data Sync mission created automatically for each event. Users create their own missions
(decided by the user).

## 6. Working rules

- **Everything is written in English**: code, identifiers, comments, commit messages, documentation,
  reports, scripts and their output. Conversation with the user stays in French.
- **The web UI is internationalised** with react-i18next:
  - English is the default and the fallback language; French is available and switchable from the UI.
  - No user-facing string is hard-coded in components: all go through translation keys, with one
    resource file per language (`web/src/locales/en/`, `web/src/locales/fr/`). Every key exists in both.
  - Language choice: the user's saved preference, else the browser language if supported, else English.
  - The API returns stable error codes, not sentences; the UI translates them.
  - E-mails (login codes, invitations, alerts) are sent in the recipient's saved language, English by
    default. When the recipient has no account yet: a login code uses the language of the page it
    was requested from, and an invitation the language the inviter picks (their own by default).
  - E-mail texts live next to the UI texts (`web/src/locales/<lang>/email.json`) and are compiled
    into the server.
  - Dates, times and numbers are formatted through the locale, not by hand.
  - Adding a third language must require only a new resource file and one entry in the language list.
- The TAK Server ZIP is under the tak.gov licence: never version or redistribute it, or its contents.
- No secrets in the repository (passwords, keys, generated certificates): `.env` files and certificate
  folders are git-ignored.
- One local commit at the end of each phase, once the report is written (agreed with the user). No
  other commit and no push without an explicit request.
- The development machine is an arm64 Mac with Docker; the target VPS is amd64 Linux.
- Each phase ends with its report: what works and was verified, what was not, and any deviation from
  this document.
