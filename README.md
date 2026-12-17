# TeamTAK

**Install an official TAK Server, keep watch over it and keep it up to date, then share it with a
community of teams.**

TeamTAK sets up an official [TAK Server](https://tak.gov), the Docker release published on tak.gov,
on one Linux server. One script does the whole install, TAK Server included: it asks a few
questions, shows a summary, and does the rest. Afterwards, TeamTAK keeps watch over the server,
warns the administrator when something goes wrong, and says when an update is waiting, for TAK
Server as for the rest, with the command that applies it.

On top of that server, TeamTAK adds what a community needs (an association, a network of volunteer
teams, a group of clubs or units): people sign in with their e-mail, teams form and run themselves,
connection files are generated ready to import into ATAK and iTAK, and events bring teams together
for a time. Without ATAK or iTAK, a browser is enough: as an option, TeamTAK also installs
[CloudTAK](https://github.com/dfpc-coe/CloudTAK), a TAK client made by another project, and links each
team's accesses to it.

## Install, watch, update

For whoever runs the server, this is the heart of TeamTAK: getting TAK Server running without
reading its whole installation guide, and keeping it healthy and current afterwards.

- **A guided install.** One script, questions with a default for each, and nothing written before
  you confirm the summary. It builds the TAK Server images from the ZIP you downloaded from tak.gov
  (the version is read from the ZIP), creates the certificate authority, TAK Server's certificates
  and its configuration, puts HTTPS in front with Let's Encrypt, adds the video server and CloudTAK if
  you want them, starts everything with Docker Compose and creates the first administrator. If a step
  fails, it says which and resumes from there on the next run.
- **Guided TAK Server upgrades.** Put the ZIP of a newer version next to the installed one and run
  `sudo ./install.sh --upgrade-tak`: it takes a backup, builds the new images, checks that the
  database can follow before changing anything, restarts and checks that TAK Server answers.
- **Told when an update is waiting.** The monitoring page lists what can be updated (TeamTAK, TAK
  Server, the other images, the server's packages) with the command for each, and an e-mail goes
  out when a new TeamTAK release is out. One thing is updated from the web UI, when an
  administrator asks for it: the image of a service pulled from a registry (Caddy, PostgreSQL,
  the mail catcher, the video server, CloudTAK's database). Everything else is a command, on purpose.
- **Monitoring and alerts**: the machine, the services, TAK Server, the certificates and the
  connected devices, with e-mail alerts and an optional webhook.
- **Daily backups**, optionally encrypted, and a tested restore.
- **Always in line**: the platform's database is the reference; the directory and TAK Server are
  corrected to match it, and any drift is reported.
- **TAK Server's own administration pages** stay within reach of the platform's administrators,
  behind their sign-in.
- **Audit log** of every action that changes something.

![The monitoring overview: the updates to be made first, then the server, TAK Server with its ports, processes and version, and the services](docs/images/monitoring.png)

## Built for a community of teams

This is what sets TeamTAK apart from a plain TAK Server: the server is shared by many teams, and
each team runs itself. The administrator approves new teams; everything else happens without them.
Or, if they prefer, they open the server to everyone, with teams created at once, or keep sign-ups
to invited addresses: two switches in the settings.

1. **Sign in with an e-mail address.** No password to remember: a six-digit code arrives by e-mail.
   Anyone can sign in (unless sign-ups are by invitation only), but an account gets no TAK access
   until it belongs to a team. An invisible anti-bot check and a countdown between two codes keep
   scripts from flooding the mail server. Everyone accepts the server's terms of use when signing
   in: they put on whoever adds a map source, a video or a file the responsibility for it.
2. **Ask for a team.** A future leader asks for one and an administrator approves it, with a cap on
   its members. It is the only step that needs an administrator, and it can be turned off.
3. **Bring the team in.** The leader invites the members by e-mail, removes them, and chooses how
   the team connects: one shared identity, one account per member, or named accesses for people
   outside the platform.

   ![A team's page for its leader: one TAK access per member, a named access for a guest crew, and the devices connected](docs/images/team.png)

4. **Connect without setting anything up.** TeamTAK generates each access ready to use: a QR code
   to scan, a zip (data package) to import into ATAK or iTAK, with or without a client
   certificate, or a username and password. The leader creates, regenerates or withdraws them, and
   sees which devices are connected. In ATAK and iTAK the team is one channel, private to it.

   <img src="docs/images/access-dialog.png" width="560" alt="Connecting a device: QR codes for ATAK and iTAK, with the choice of the server port; the zip file, the username and password, and CloudTAK are on the other tabs">

5. **Work together at events.** A leader creates an event and invites other teams; each team
   accepts or declines. An administrator who organises a gathering can also create the event and
   put the teams in it directly, and create virtual teams for people who have no account: each
   holds a single TAK access the administrator hands out. From the start of the event to its end,
   a shared channel appears on every device, then goes away, without anyone reconnecting.

   ![Cross-team events: an invitation to answer, one under way with two other teams, one coming later](docs/images/events.png)

6. **Share video.** A member declares a stream (a drone, a camera, a phone) for the team's channel
   or an event's, and gets the address to give the device. ATAK lists the stream by itself, to the
   members of that channel and to nobody else. Each stream has its own keys, never a TAK password.

7. **Hand out maps.** An administrator keeps a catalogue of map sources, sorted by area (free maps of
   the world and of a dozen countries are suggested, and any ATAK map source file can be added), and a leader can add the team's own; the leader picks the team's maps,
   and an event's organisers the event's. Each source is checked before anyone gets it, and again
   every few hours. TAK Server hands the maps to the devices of that channel when ATAK starts and
   connects, and ATAK lists them among its maps. For iTAK, the team page offers them as a data
   package.

8. **Share files.** The team page lists the data packages and the Data Sync missions of the
   team's channels, as the team's devices see them in TAK Server: members download them, send a
   file to the team (it shows up in ATAK) or add one to a mission. Nothing of a password-protected
   mission is shown. The organisers of an event give each of its groups its own data packages,
   and its observers theirs, from the event's page.

9. **Open the map in the browser.** With [CloudTAK](https://github.com/dfpc-coe/CloudTAK), an
   optional service, people see the team's map in the browser, with nothing to install: each access on
   the team page links to it, with the username and password to sign in with ([CloudTAK](docs/configuration.md#cloudtak)).

The UI and the e-mails are in English and French; other languages are two files away. The UI is
light or dark like the device it is opened on, and each user can force one in their profile.

If you are the one installing TeamTAK, the [Installation](#installation) and
[Updating](#updating) guides below are all you need.

## Requirements

- A Linux server, amd64, with **8 GB of RAM** and about **12 GB of disk** for the images. CloudTAK,
  if you install it, takes about 1 GB of RAM and 7 GB of disk more.
  **Ubuntu Server LTS (24.04)** is the recommended system.
- **Docker with Compose v2**, plus `git`, `unzip`, `bash` and `openssl`.
- **The TAK Server Docker ZIP**, `takserver-docker-hardened-<version>.zip`, from
  [tak.gov](https://tak.gov) (a free account is needed to download it). No version is fixed: the
  install reads it from the ZIP, so take the latest one (TeamTAK has been tested with
  `5.8-RELEASE-103` and `5.9-RELEASE-24`). It is under the tak.gov licence, so it is not in this
  repository and must never be committed (`.gitignore` excludes it). No Iron Bank account and no
  `docker login` are needed.
- For production: a **domain name** pointing to the server, and an **SMTP account** to send the
  login codes (Brevo, for example).

## Installation

### Production

**1. Prepare the server.** On Ubuntu Server 24.04 LTS, install Docker Engine and its Compose
plugin by following [Docker's instructions for Ubuntu](https://docs.docker.com/engine/install/ubuntu/),
then the tools the scripts use:

```bash
sudo apt update && sudo apt install -y git unzip openssl
```

**2. Point the domain and open the ports.** Create a DNS record for the domain (for example
`tak.example.org`) that points to the server, and open these ports in the firewall: 80/tcp,
443/tcp and 443/udp (web), 8089/tcp (TAK clients, plus any other client port you choose at step 5),
8443/tcp (TAK Server's API: TAK clients read their channels there), 8446/tcp (enrollment),
8444/tcp (TAK Server's administration pages, for the platform's administrators:
[TAK Server's administration](docs/configuration.md#tak-servers-administration)), and 8554/tcp,
1935/tcp and 8890/udp for the video server, unless you leave it out at step 5
([Video server](docs/configuration.md#video-server)). CloudTAK, which the install offers too, needs
no port of its own but a second DNS record pointing to the server, `cloudtak.tak.example.org` for
example ([CloudTAK](docs/configuration.md#cloudtak)).
The domain must
resolve before the install runs, because Caddy asks Let's Encrypt for the certificate as soon as it
starts.

**3. Get the code.**

```bash
git clone https://github.com/Titou74/teamtak.git
```

```bash
cd teamtak
```

The clone holds `main`, where development goes on. You do not have to pick a version: the install
moves the checkout to the latest release by itself (step 5).

**4. Add the TAK Server ZIP.** Download the latest `takserver-docker-hardened-<version>.zip` from
tak.gov and put it at the root of the repository. From your own computer, for example:

```bash
scp takserver-docker-hardened-*.zip user@tak.example.org:teamtak/
```

If several ZIPs are there, the install asks which one to use (the newest by default). Without a
ZIP at the root, it asks for the path of one.

**5. Run the install**, as root:

```bash
sudo ./install.sh
```

It asks its questions one by one, with the default in brackets (Enter keeps it):

| Question | Answer |
|---|---|
| Mode | `1`, production |
| Domain name | `tak.example.org` |
| Install the video server | `y` by default: drones, cameras and phones stream to the teams' channels ([Video server](docs/configuration.md#video-server)) |
| Install CloudTAK | `n` by default: a TAK client in the browser, linked from the team pages ([CloudTAK](docs/configuration.md#cloudtak)). If yes, the name it answers on, `cloudtak.tak.example.org` by default. Can be added later |
| Ports for TAK clients | `8089` by default; add others, separated by commas, for networks that block 8089, or replace it if another program uses it ([Client ports](docs/configuration.md#client-ports)) |
| E-mail address of the first administrator | your address |
| Contact address given to Let's Encrypt | the administrator's by default |
| Validity of TAK client certificates | 365 days by default |
| Let's Encrypt certificate on port 8446 | `y` if phones will enroll by QR code ([QR codes and port 8446](docs/architecture.md#qr-codes-and-port-8446)) |
| SMTP server, port, encryption, username, password, sender | your SMTP account, `smtp-relay.brevo.com`, 587 and starttls for Brevo |

It then shows a summary and writes nothing before you answer yes. The script builds the two TAK
Server images from the ZIP, generates the secrets (`deploy/.env`), a certificate authority and
TAK Server's certificates (`deploy/data/`), builds the platform and agent images, starts
everything, declares the platform's certificate as TAK Server administrator, and creates the first
administrator. Allow ten minutes the first time, one minute afterwards.

Every answer can be given in advance as an option ([Install options](#install-options)); the
script then only asks for the others. To install with no question at all, from a script for
example, add `--non-interactive`:

```bash
sudo ./install.sh --non-interactive --domain tak.example.org --admin-email you@example.org --smtp-host smtp-relay.brevo.com --smtp-port 587 --smtp-username 'SMTP_LOGIN' --smtp-password 'SMTP_KEY' --mail-from 'TeamTAK <no-reply@example.org>'
```

**6. Sign in.** The script ends by printing the address of the UI and a one-time login code for
the administrator. Open `https://tak.example.org`, type the administrator's address, choose
"I already have a code" and enter it. TAK clients connect to `tak.example.org:8089`.

**7. Protect what was generated.** Three paths now hold everything that cannot be rebuilt. None is
versioned, and none should ever be shared:

| Path | Holds |
|---|---|
| `deploy/.env` | Settings and every secret, `APP_SECRET` among them |
| `deploy/data/` | The certificate authority, TAK Server's certificates and configuration, Caddy's certificates |
| `deploy/backups/` | The daily archives, which contain the two above and the databases |

In **Monitoring, Settings**, set a backup passphrase, then arrange for the archives to leave the
server ([Copying the archives elsewhere](docs/backups.md#copying-the-archives-elsewhere)).

**8. Welcome the first teams.** Share the address of the UI with the community: each future team
leader signs in and asks for their team, and you approve it from the administration area. In
**Monitoring, Settings**, you can instead let teams be created without approval, or accept new
accounts by invitation only (you then invite the future leaders from **Administration, Accounts**).

### Local mode (development, tests, first look)

With Docker running and the ZIP at the repository root:

```bash
./install.sh --local
```

It asks for the address TAK clients use, whether to install the video server and CloudTAK, the TAK
clients' ports, the administrator's address and the certificate validity.
Keep `localhost` for this computer only; to let phones on the same network reach TAK Server, give
the machine's LAN address (the script shows it): the server certificate then carries it and the
ports listen on all interfaces.

It ends by printing the address of the UI (`http://localhost:8480`) and a one-time login code for
the administrator. Other login codes arrive in the mail catcher at `http://localhost:8025`. On
Linux, run it with `sudo`.

Local mode installs the code of the checkout as it is, `main` or the branch being worked on; add
`--release latest` to install the latest release instead.

Without questions:

```bash
./install.sh --local --host 192.168.1.20 --admin-email you@example.org --non-interactive
```

### Install options

| Option | Meaning | Default |
|---|---|---|
| `--local` / `--domain <name>` | Mode: local, or production for this domain | local |
| `--host <name-or-ip>` | Local mode: address TAK clients use | `localhost` |
| `--admin-email <address>` | First administrator | none |
| `--cert-validity-days <n>` | Validity of TAK client certificates | 365 |
| `--tak-client-ports <list>` | Ports TAK clients connect to, separated by commas; the first goes into the zips and QR codes ([Client ports](docs/configuration.md#client-ports)) | `8089` |
| `--tak-admin-port <port\|off>` | Port where the platform's administrators open TAK Server's own administration pages, after signing in; not 8443, which TAK clients need ([TAK Server's administration](docs/configuration.md#tak-servers-administration)) | `8444` |
| `--tak-enroll-letsencrypt` | Production: Let's Encrypt certificate on port 8446 | off |
| `--video <on\|off>` | The video server (MediaMTX), on ports 8554/tcp, 1935/tcp and 8890/udp ([Video server](docs/configuration.md#video-server)) | `on` |
| `--cloudtak <on\|off>` | CloudTAK, a TAK client in the browser. The one setting also read on an installation already in place: `sudo ./install.sh --release current --cloudtak on` adds it ([CloudTAK](docs/configuration.md#cloudtak)) | `off` |
| `--cloudtak-host <name>` | Production: the name CloudTAK answers on; needs a DNS record | `cloudtak.<domain>` |
| `--smtp-host`, `--smtp-port`, `--smtp-username`, `--smtp-password`, `--smtp-tls`, `--mail-from` | Outgoing e-mail | mail catcher in local mode |
| `--acme-email <address>` | Contact given to Let's Encrypt | the administrator's |
| `--zip <path>` | TAK Server ZIP, of any version | the one at the repository root; the newest if there are several (asked in a terminal) |
| `--upgrade-tak` | Move the installation to a newer TAK Server ([Upgrading TAK Server](#upgrading-tak-server)) | |
| `--release <version\|latest\|current>` | TeamTAK release to install (`1.0.4`), moving the checkout to its tag first. `latest`: the newest release, pre-releases left out; `current`: the code as it is ([Updating TeamTAK](#updating-teamtak)) | `latest` in production, `current` in local mode |
| `--non-interactive` | Ask nothing: options not given take their default | on when the script does not run in a terminal |
| `--no-start` | Prepare everything without starting | |

The settings are asked, or read from the options, on the **first run only** (CloudTAK's excepted). Afterwards they live
in `deploy/.env` ([configuration](docs/configuration.md)): edit that file and run `./install.sh`
again to apply a change (in production, that run also moves TeamTAK to its latest release; add
`--release current` to apply the change alone). The script is safe to run again; it asks nothing
and keeps existing settings, certificates and images. The platform and agent images are
only built again when the code changed. The ZIP is only read again when the TAK Server images have to
be rebuilt.

### If the install stops

The script says which step failed and prints the end of the relevant log. Fix the cause and run the
same command again: it resumes from what already exists. The administrator and their one-time login
code are only created by the first run, when it goes to its end. If it stopped before, if you missed
the code or if login codes do not arrive, the rescue command creates the administrator and prints a
code without e-mail:

```bash
cd deploy && docker compose exec app teamtak grant-admin you@example.org
```

## Updating

There are four things to keep up to date. The monitoring page tells when each of them has
something waiting. Nothing is updated by itself, and only the second line of this table can be
done from the web UI, by an administrator; the rest is a command, on purpose.

| What | How | Said by the monitoring page |
|---|---|---|
| TeamTAK itself, with the directory (OpenLDAP) | `sudo ./install.sh`, which gets the latest release ([below](#updating-teamtak)) | "TeamTAK … is available", and an alert e-mail |
| Caddy, PostgreSQL, the mail catcher, the video server, CloudTAK's database | On the monitoring page, **Update** next to the service: it pulls the image and re-creates that service alone, its data kept. Or all of them at once: `cd deploy && docker compose pull && docker compose up -d && docker image prune -f` (the last command removes the images the pull replaced) | "Newer image available" |
| The server's packages | `sudo apt update && sudo apt full-upgrade`, then `sudo reboot` if asked | pending updates, security updates, restart required |
| TAK Server | [Upgrading TAK Server](#upgrading-tak-server) | "TAK Server … is available", or a ZIP of a newer version at the repository root |

### Updating TeamTAK

TeamTAK's versions are published as [releases on GitHub](https://github.com/Titou74/TeamTAK/releases),
with what each one changes. The platform asks GitHub twice a day: when a newer release is out, the
**Monitoring** page says so, with the update command, and the administrators get an alert e-mail.
The installed version is on the same page, and in the output of `teamtak status` and of the install.

Run from the root of the repository, on the server.

**1. Take a backup.** It is the way back if the new version does not suit you.

```bash
sudo deploy/scripts/backup.sh
```

**2. Install the new version.**

```bash
sudo ./install.sh
```

The script first fetches the releases from GitHub and moves the checkout to the latest one (its
tag, `v1.0.4` for example; pre-releases are left out), then runs as that version. An installation
made from `main` moves to the release the same way. To install a given release instead, the one the
**Monitoring** page names for example:

```bash
sudo ./install.sh --release 1.0.4
```

No other option is needed: the script reads `deploy/.env`. It keeps the settings, the secrets, the
certificate authority and the TAK Server images, adds to `deploy/.env` the settings a new version
introduces, rebuilds the platform, agent and directory images, tagged with the new version taken from git
(`teamtak/app:<version>`), and restarts the services that changed. At the end, once everything is
healthy, it removes the images the stack no longer runs: the platform, agent and directory of the previous
version, and those of Caddy, PostgreSQL, the video server or CloudTAK that the new version no longer names.
The images of the previous TAK Server version are kept ([Upgrading TAK Server](#upgrading-tak-server)).
In production it also empties Docker's build cache ([Disk space](docs/operations.md#disk-space)). The
platform applies its database migrations by itself when it starts. The script then runs the same
checks as a first install and stops with an error if the platform cannot reach the directory or
TAK Server.

**From 1.0.7 or older.** TAK clients now reach TAK Server's API on 8443, where they read their
channels: without it, a device shows no channel at all. The script publishes it and moves TAK
Server's administration pages from 8443 to 8444 (it says so). Keep 8443/tcp open in the firewall
and open 8444/tcp. Devices see their team's channel once they reconnect; a device that still shows
no Channels tool in ATAK needs its zip again, or its access scanned or entered again.

**From 1.0.8 or older.** The update adds the video server, on (`VIDEO=on` in `deploy/.env`)
unless one of its ports is already a TAK client port or taken by another program (it says so).
Open 8554/tcp, 1935/tcp and 8890/udp in the firewall, or set `VIDEO=off` and run the script again
([Video server](docs/configuration.md#video-server)).

**From 1.1.0 or older.** Maps come with the update: nothing to set. Devices set up with a zip of
1.1.0 or older do not ask TAK Server for the maps: tick "Apply TAK Server profile updates" in
ATAK's network settings, or import the access's zip again ([Maps](docs/architecture.md#maps)).

**From 1.11.1 or older.** CloudTAK is new and optional: the update does not add it. The **Monitoring**
page says so and gives the command that does ([CloudTAK](docs/configuration.md#cloudtak)).

If files of the repository were changed by hand, the script stops and lists them rather than
overwrite them. Without access to GitHub it says so and installs from the releases the checkout
already knows. An installation ahead of the latest release (from `main` between two releases) is
left where it is.

**3. Check.** The **Monitoring** page should show every service running, and:

```bash
cd deploy && docker compose exec app teamtak status
```

**Going back.** Database migrations are not undone by returning to older code. Install the previous
release (`sudo ./install.sh --release 1.0.2`, for example), then restore the archive of step 1
([Restoring](docs/backups.md#restoring)).

**In local mode** the install keeps the code as it is, since it is usually the code being
developed: update with `./install.sh --release latest`.

### Upgrading TAK Server

The monitoring page and an alert say when tak.gov has a newer version than the installed one.
tak.gov cannot be asked automatically: the latest version is read from `tak-server-version.txt` in
this repository, on GitHub ([how it works](docs/monitoring.md#the-monitoring-page)). The page also
notices by itself a ZIP of a newer version at the repository root.

1. Download `takserver-docker-hardened-<new version>.zip` from tak.gov and put it at the root of
   the repository, next to the installed one. `./install.sh` points it out on its next run.
2. Read the release notes of that version for changes to `CoreConfig.xml`.
3. Run the upgrade:

```bash
sudo ./install.sh --upgrade-tak
```

It picks the ZIP newer than the installed version (if there are several, it asks which one; from
a script, give it with `--zip <path>`), shows both versions and waits for a yes. A ZIP of an older
version is refused. It then takes a backup, builds the two images of the new version, checks
that the new database image runs the same major version of PostgreSQL as the installed one (it
stops before changing anything otherwise), writes the new version in `deploy/.env`, and restarts
the stack; TAK Server's database image upgrades its own schema when it starts. It then checks that
the platform reaches TAK Server, as a normal install does.

The images of the old version stay, to go back without rebuilding them (about 6 GB); those of
older versions are removed, so only the installed version and the previous one are kept. The ZIP
of the old version can then be deleted: a ZIP is only read to build missing images. Keep it,
though, if you may go back past the previous version.

To go back, restore the backup taken at step 3 ([Restoring](docs/backups.md#restoring)): the old
version comes back with its database, and what was done since the upgrade is lost. To keep what was
done since, put `TAK_VERSION`, `TAK_IMAGE` and `TAK_DB_IMAGE` back to the old version in
`deploy/.env` and run `sudo ./install.sh` instead: the old version then runs on the database the
new one changed, which not every version may accept (5.8 works on the one of 5.9).

If the PostgreSQL versions differ, the data volume cannot be reused as it is: take a backup, remove
the volume `teamtak_tak-db-data`, start the new version on an empty database, and load
`takserver.dump` of the backup into it with `pg_restore`.

**From 5.8 to 5.9.** This upgrade was tested from `5.8-RELEASE-103` to `5.9-RELEASE-24`, with both
ways of going back. Nothing is to be changed by hand: the connection zips already handed out, the
channels, the running events, the missions, the files and the video streams stay as they were.
Devices are disconnected for about a minute.

Update TeamTAK first. With 1.10.0 or older the upgrade works too, but on 5.9 a map item of a Data
Sync mission can then be sent to the whole team or to another mission, which 5.8 refuses, and TAK
Server logs an error each time an access is regenerated or removed (its certificate is revoked all
the same).

## Documentation

Everything else is in [`docs/`](docs/README.md):

- [Architecture](docs/architecture.md): services, ports, how teams, accesses, events and
  reconciliation work
- [Configuration](docs/configuration.md) of `deploy/.env`
- [Day-to-day commands](docs/operations.md)
- [Monitoring, alerts and audit log](docs/monitoring.md), webhook format included
- [Backups and restore](docs/backups.md)
- [Development](docs/development.md) and [testing](docs/testing.md)
- The [specification](docs/PLAN.md) and the reports of each development phase

## Licence

TeamTAK is free software under the [GNU Affero General Public License v3.0](LICENSE)
(AGPL-3.0-only), with the additional terms of [`NOTICE`](NOTICE):

- **Credit**: every copy, modified or not, keeps the `NOTICE` file and a visible "Powered by
  TeamTAK" link to this repository in its web interface. A modified version says that it is
  modified, and by whom.
- **Source code**: whoever runs a modified version that users reach over a network must
  give those users its complete source code, under the same licence. This applies to paid
  and commercial deployments too.

TAK Server is not part of TeamTAK: its ZIP comes from tak.gov under its own licence.
