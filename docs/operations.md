# Day-to-day commands

All commands are run from `deploy/` on the server.

```bash
cd deploy
```

## The stack

```bash
docker compose ps
```

```bash
docker compose logs -f app
```

```bash
docker compose down
```

```bash
docker compose up -d
```

`docker compose down` keeps the data (Docker volumes and `deploy/data/`). After `up -d`, TAK Server
takes about a minute to become healthy.

## Disk space

```bash
docker system df
```

What grows on the server, and what limits it:

| What | Limit |
|---|---|
| Images of previous versions | Removed by `install.sh` at the end of an update. TAK Server's previous version is kept, to go back to it (about 6 GB) |
| Docker's build cache: TeamTAK is compiled on the server, which leaves several GB | In production, emptied by `install.sh` once the stack is healthy. The images are not built again until the code changes |
| What the containers print (`docker compose logs`) | 5 files of 20 MB per container, the oldest dropped first (`logging` in the Compose files) |
| TAK Server's own logs, `deploy/data/tak/logs` | Tidied every day; the number of days kept is a setting (30 by default) |
| Backup archives, `deploy/backups/` | The number kept is a setting ([backups](backups.md)) |
| TAK Server ZIPs at the root of the repository (about 650 MB each) | None: delete those of versions you no longer need |

Docker has one build cache for the whole machine. On a server that also builds other projects, theirs
is emptied too: their next build takes longer, nothing else. In local mode the cache is kept, for the
next build of the code being developed; to empty it by hand:

```bash
docker builder prune
```

Do not use `docker system prune -a` or `docker volume prune -a`: the first removes the TAK Server images
kept to go back, and all of them when the stack is stopped; the second deletes the databases after a
`docker compose down`.

## Commands of the platform

```bash
docker compose exec app teamtak status
```

Prints the version of TeamTAK, checks that the database, the directory and TAK Server are
reachable, says whether CloudTAK can be opened (when it is installed) and whether the host agent answers, what GitHub last said about the latest release, and
whether tak.gov has a newer TAK Server.

```bash
docker compose exec app teamtak send-test-mail you@example.org
```

Sends a test e-mail through the mail server of `deploy/.env` and prints the server's answer in
full when it refuses. Use it right after the install or after changing the `SMTP_*` settings:
it works before anyone can sign in. `--language fr` writes it in French. Once signed in, an
administrator can do the same from **Monitoring, Settings, Send me a test e-mail**.

```bash
docker compose exec app teamtak grant-admin you@example.org
```

**Rescue command.** Makes the account a platform administrator (creating it if needed) and prints
a one-time login code. It works when e-mail is down: on the sign-in page, type that address, choose
"I already have a code" and enter it. That link is only there while a code from this command waits
to be used (reload the page if it was open before), so users never see it otherwise. The first run
of `install.sh` uses this command for the first administrator; later runs, updates included, never
do. Each use is in the audit log.

```bash
docker compose exec app teamtak reconcile
```

Runs one reconciliation pass and prints what it changed.

```bash
docker compose exec agent teamtak-agent report
```

Prints what the host agent sees, as JSON: the machine, this stack's containers, TAK Server's
processes, the backup archives.

## CloudTAK

```bash
sudo ./install.sh --release current --cloudtak on
```

Run from the root of the repository: adds CloudTAK to this installation, or brings it back.
`--cloudtak off` stops it and keeps its data ([CloudTAK](configuration.md#cloudtak)).

```bash
docker compose logs app cloudtak
```

Where to look when the monitoring says that it is not ready: the platform's log says what it tried,
CloudTAK's what it answered.

## Start again from nothing

```bash
deploy/scripts/clean.sh
```

Removes the containers, the volumes, `deploy/.env` and `deploy/data/`: every account, team and
certificate is lost, including the certificate authority. `--images` also removes the
`teamtak/*` images. The backup archives in `deploy/backups/` are kept.
