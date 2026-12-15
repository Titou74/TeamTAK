#!/usr/bin/env bash
# Installs TeamTAK from nothing: builds TAK Server from the tak.gov ZIP, generates the
# secrets and certificates, and starts the whole stack with Docker Compose.
#
# The first run, in a terminal, asks for every setting not given as an option, shows a
# summary and waits for a yes before writing anything. Later runs reuse deploy/.env and ask
# nothing.
#
# Safe to run again: whatever already exists (settings, certificates, images) is kept, the
# configuration is rendered again and the stack is brought up to date.
#
#   sudo ./install.sh                                         (asks the questions)
#   ./install.sh --local --admin-email you@example.org --non-interactive
#   ./install.sh --domain tak.example.org --admin-email you@example.org \
#                --smtp-host smtp-relay.brevo.com --smtp-username ... --smtp-password ... \
#                --mail-from "TeamTAK <no-reply@example.org>" --non-interactive
#
# See README.md for every option.
. "$(dirname "$0")/deploy/scripts/lib.sh"

usage() {
  cat <<'EOF'
Usage: ./install.sh [options]

On the first run, in a terminal, the script asks for each setting below that is not given
as an option, then shows a summary before writing anything. Later runs reuse deploy/.env
and ask nothing.

Mode (first run only):
  --local                    Local mode: plain HTTP on localhost, mail catcher, private CA.
  --domain <name>            Production mode: HTTPS with Let's Encrypt for this domain, which
                             must already point to this machine. Also TAK Server's public name.
  --host <name-or-ip>        Local mode only: address TAK clients use to reach this machine
                             (default: localhost). With a LAN address, ports listen on all
                             interfaces so phones can connect.

Settings (first run only):
  --admin-email <address>    First platform administrator.
  --acme-email <address>     Contact address given to Let's Encrypt (default: the admin's).
  --cert-validity-days <n>   Validity of TAK client certificates (default: 365).
  --tak-client-ports <list>  Ports of this machine TAK clients connect to, separated by
                             commas (default: 8089). The first goes into the zips and QR
                             codes; the others are alternatives for networks that block it.
  --tak-admin-port <port|off>
                             Port of this machine where the platform's administrators open
                             TAK Server's own administration pages, after signing in to the
                             platform (default: 8444). off: not published. Not 8443, which
                             TAK clients need for TAK Server's API (their channels).
  --tak-enroll-letsencrypt   Production: also give the Let's Encrypt certificate to TAK
                             Server's enrollment port (8446), which QR-code enrollment needs.
  --video <on|off>           The video server (MediaMTX): drones, cameras and phones stream
                             to the teams' channels, and ATAK lists the streams by itself
                             (default: on). Ports 8554/tcp, 1935/tcp and 8890/udp.
  --cloudtak <on|off>        CloudTAK, a TAK client in the browser, linked from the team pages
                             (default: off). See "CloudTAK" below.
  --cloudtak-host <name>     The name CloudTAK answers on (production; default:
                             cloudtak.<domain>). Needs a DNS record pointing to this machine.
  --smtp-host <host> --smtp-port <port> --smtp-username <u> --smtp-password <p>
  --smtp-tls <starttls|tls|none> --mail-from <address>
                             Outgoing e-mail (production). Local mode uses the mail catcher.

TAK Server:
  --zip <path>               TAK Server ZIP from tak.gov, any version (it is read from the
                             ZIP). Default: the takserver-docker-hardened-<version>.zip at the
                             repository root; the newest when there are several (asked in a
                             terminal). Later runs only need it to rebuild missing images.
  --upgrade-tak              Move an installed platform to a newer TAK Server: the ZIP given
                             with --zip, or a newer one at the repository root (asked when
                             there are several). Backup, new images, restart. See README,
                             "Upgrading TAK Server".

CloudTAK (at any time):
  --cloudtak on              Adds CloudTAK to an installation already in place, which keeps its
                             other settings: new images, then a restart of TAK Server. An update
                             never adds it by itself. Safe to run again.
                             Needs about 1 GB of memory and 7 GB of disk more.
  --cloudtak off             Stops it. Its data stays, for the day it is turned on again.
  --cloudtak-host <name>     As above; changes the name of an installed CloudTAK too.

TeamTAK:
  --release <version|latest|current>
                             TeamTAK release to install: this checkout moves to its tag
                             (v1.0.4) before anything else. latest: the newest release on
                             GitHub, pre-releases left out. current: the code as it is.
                             Default: latest in production, current in local mode (the code
                             being developed). An installation ahead of the latest release
                             is not moved back unless a version is given.

Other:
  --non-interactive          Ask nothing: options not given take their default. Implied when
                             the script does not run in a terminal.
  --no-start                 Prepare everything but do not start the stack.
  -h, --help
EOF
}

MODE_ARG="" DOMAIN_ARG="" HOST_ARG="" ADMIN_EMAIL_ARG="" ACME_EMAIL_ARG="" VALIDITY_ARG=""
ENROLL_LE_ARG="" ZIP_ARG="" NO_START=0 UPGRADE_TAK=0 NON_INTERACTIVE=0 TAK_PORTS_ARG="" TAK_ADMIN_PORT_ARG=""
SMTP_HOST_ARG="" SMTP_PORT_ARG="" SMTP_USERNAME_ARG="" SMTP_PASSWORD_ARG="" SMTP_TLS_ARG="" MAIL_FROM_ARG=""
RELEASE_ARG="" VIDEO_ARG="" CLOUDTAK_ARG="" CLOUDTAK_HOST_ARG=""
# Options given on the command line, between spaces: they are not asked.
GIVEN=" "
# The options but --release, for this script run again from the release it moved to, which
# may be one that does not know --release.
RERUN_ARGS=()
while [ $# -gt 0 ]; do
  case "$1" in
    --domain|--host|--admin-email|--acme-email|--cert-validity-days|--tak-client-ports|--tak-admin-port|--video|--cloudtak|--cloudtak-host|--smtp-*|--mail-from|--zip|--release)
      [ $# -ge 2 ] || { usage >&2; die "$1 needs a value"; }
      [ "$1" = --release ] || RERUN_ARGS+=("$1" "$2") ;;
    *) RERUN_ARGS+=("$1") ;;
  esac
  GIVEN="$GIVEN${1#--} "
  case "$1" in
    --local) MODE_ARG=local ;;
    --domain) MODE_ARG=production; DOMAIN_ARG="$2"; shift ;;
    --host) HOST_ARG="$2"; shift ;;
    --admin-email) ADMIN_EMAIL_ARG="$2"; shift ;;
    --acme-email) ACME_EMAIL_ARG="$2"; shift ;;
    --cert-validity-days) VALIDITY_ARG="$2"; shift ;;
    --tak-enroll-letsencrypt) ENROLL_LE_ARG=true ;;
    --tak-client-ports) TAK_PORTS_ARG="$2"; shift ;;
    --tak-admin-port) TAK_ADMIN_PORT_ARG="$2"; shift ;;
    --video) VIDEO_ARG="$2"; shift ;;
    --cloudtak) CLOUDTAK_ARG="$2"; shift ;;
    --cloudtak-host) CLOUDTAK_HOST_ARG="$2"; shift ;;
    --smtp-host) SMTP_HOST_ARG="$2"; shift ;;
    --smtp-port) SMTP_PORT_ARG="$2"; shift ;;
    --smtp-username) SMTP_USERNAME_ARG="$2"; shift ;;
    --smtp-password) SMTP_PASSWORD_ARG="$2"; shift ;;
    --smtp-tls) SMTP_TLS_ARG="$2"; shift ;;
    --mail-from) MAIL_FROM_ARG="$2"; shift ;;
    --zip) ZIP_ARG="$2"; shift ;;
    --upgrade-tak) UPGRADE_TAK=1 ;;
    --release) RELEASE_ARG="$2"; shift ;;
    --non-interactive) NON_INTERACTIVE=1 ;;
    --no-start) NO_START=1 ;;
    -h|--help) usage; exit 0 ;;
    *) usage >&2; die "unknown option: $1" ;;
  esac
  shift
done
given() { case "$GIVEN" in *" $1 "*) return 0 ;; esac; return 1; }

# Questions are written to stderr and answered on stdin, so only when both are a terminal:
# never from a script, a pipe or a log redirection (restore.sh runs this script that way).
INTERACTIVE=0
if [ "$NON_INTERACTIVE" = 0 ] && [ -t 0 ] && [ -t 2 ]; then INTERACTIVE=1; fi

# ----------------------------------------------------------------------------- questions

say() { printf '   %s\n' "$*" >&2; }
trim() { local s="$1"; s="${s#"${s%%[![:space:]]*}"}"; s="${s%"${s##*[![:space:]]}"}"; printf '%s' "$s"; }

# ask <variable> <question> <default> [check]: sets the variable to the answer, or to the
# default when the answer is empty. Asks again while the check (a command given the answer)
# fails; it prints why.
ask() {
  local __var="$1" __question="$2" __default="$3" __check="${4:-}" __answer __why
  while :; do
    if [ -n "$__default" ]; then printf '   %s [%s]: ' "$__question" "$__default" >&2
    else printf '   %s: ' "$__question" >&2; fi
    IFS= read -r __answer || { printf '\n' >&2; die "no answer: stopped, nothing was written"; }
    __answer="$(trim "$__answer")"
    [ -n "$__answer" ] || __answer="$__default"
    if [ -n "$__check" ] && ! __why="$($__check "$__answer")"; then
      printf '   \033[33m%s\033[0m\n' "$__why" >&2
      continue
    fi
    printf -v "$__var" '%s' "$__answer"
    return 0
  done
}

# ask_secret <variable> <question>: like ask, without echoing the answer.
ask_secret() {
  local __var="$1" __answer
  printf '   %s: ' "$2" >&2
  IFS= read -r -s __answer || { printf '\n' >&2; die "no answer: stopped, nothing was written"; }
  printf ' (hidden)\n' >&2
  printf -v "$__var" '%s' "$__answer"
}

# ask_yes_no <variable> <question> <y|n>: sets the variable to true or false.
ask_yes_no() {
  local __yn
  ask __yn "$2 (y/n)" "$3" check_yes_no
  case "$__yn" in [yYoO]*) printf -v "$1" true ;; *) printf -v "$1" false ;; esac
}

check_yes_no() {
  case "$1" in [yY]|[yY][eE][sS]|[oO]|[oO][uU][iI]|[nN]|[nN][oO]|[nN][oO][nN]) return 0 ;; esac
  echo "answer y or n"; return 1
}
check_choice() { # <max> <answer>
  case "$2" in ''|*[!0-9]*) ;; *) [ "$2" -ge 1 ] && [ "$2" -le "$1" ] && return 0 ;; esac
  echo "answer a number from 1 to $1"; return 1
}
check_mode() {
  case "$1" in 1|2|production|local) return 0 ;; esac
  echo "answer 1 (production) or 2 (local)"; return 1
}
check_email() {
  case "$1" in
    *[[:space:]]*|*@*@*|*'<'*|*'>'*) ;;
    ?*@?*.?*) return 0 ;;
  esac
  echo "an e-mail address is needed, like you@example.org"; return 1
}
check_domain() {
  printf '%s' "$1" | grep -Eq '^([A-Za-z0-9]([A-Za-z0-9-]*[A-Za-z0-9])?\.)+[A-Za-z][A-Za-z0-9-]*[A-Za-z0-9]$' && return 0
  echo "a domain name is needed, like tak.example.org"; return 1
}
check_host() {
  printf '%s' "$1" | grep -Eq '^[A-Za-z0-9]([A-Za-z0-9.-]*[A-Za-z0-9])?$' && return 0
  echo "a host name or an IPv4 address is needed, like localhost or 192.168.1.20"; return 1
}
check_days() {
  case "$1" in ''|*[!0-9]*|0*) echo "a number of days is needed, like 365"; return 1 ;; esac
}
check_port() {
  case "$1" in ''|*[!0-9]*) ;; *) [ "$1" -ge 1 ] && [ "$1" -le 65535 ] && return 0 ;; esac
  echo "a port number is needed, like 587"; return 1
}
# "tak.example.org:8089, also 8443": where TAK clients connect.
client_ports_text() {
  local others
  others="$(port_list "$1" | sed 1d | paste -s -d , - | sed 's/,/, /g')"
  printf '%s:%s%s' "$PUBLIC_HOST" "$(port_list "$1" | sed -n 1p)" "${others:+, also $others}"
}

# Address of TAK Server's administration pages: the web UI's host, on TAK_ADMIN_PORT.
admin_url() {
  local base="${PUBLIC_URL%/}"
  case "$base" in *://*:*) base="${base%:*}" ;; esac
  printf '%s:%s' "$base" "$1"
}
admin_text() {
  if [ -n "$(admin_port "$1")" ]; then printf '%s (administrators, after signing in)' "$(admin_url "$1")"
  else printf 'not published (TAK_ADMIN_PORT=off)'; fi
}

# Valid for the mode, and free: no other program of this machine listens on them.
check_client_ports() {
  local taken
  client_ports_problem "$1" "$MODE" || return 1
  taken="$(client_ports_taken "$1")"
  [ -n "$taken" ] || return 0
  echo "already used on this machine by another program: $taken; choose other ports"; return 1
}
check_video() {
  case "$1" in on|off) return 0 ;; esac
  echo "answer on or off"; return 1
}
# A name of CloudTAK's own: the web interface and TAK Server already answer on the domain.
check_cloudtak_host() {
  check_domain "$1" || return 1
  [ "$1" != "$PUBLIC_HOST" ] || { echo "CloudTAK needs a name of its own, like $(cloudtak_default_host production "$PUBLIC_HOST")"; return 1; }
}
check_tls() {
  case "$1" in starttls|tls|none) return 0 ;; esac
  echo "answer starttls, tls or none"; return 1
}
check_mail_from() {
  case "$1" in *@*) return 0 ;; esac
  echo "an address is needed, like TeamTAK <no-reply@example.org>"; return 1
}
check_zip_path() {
  [ -f "$(expand_path "$1")" ] && return 0
  echo "no such file: $1"; return 1
}

# What CloudTAK is and needs, before asking whether to install it.
explain_cloudtak() {
  local memory
  memory="$(docker info --format '{{.MemTotal}}' 2>/dev/null || echo 0)"
  say "CloudTAK: a TAK client in the browser. Each access on the team pages links to it, with the"
  say "username and password to sign in with. It needs about 1 GB of memory (here: $((memory / 1000000000)) GB in"
  say "all, TAK Server alone takes 3 to 4) and 7 GB of disk more$([ "$1" != production ] || printf ', and a name of its own')."
}
# Asks for the name CloudTAK answers on, in production, into CLOUDTAK_HOST.
ask_cloudtak_host() {
  say "Name CloudTAK answers on. Add a DNS record for it, pointing to this server like $PUBLIC_HOST:"
  say "its Let's Encrypt certificate is asked for as soon as the record works."
  ask CLOUDTAK_HOST "Name of CloudTAK" "$(cloudtak_default_host production "$PUBLIC_HOST")" check_cloudtak_host
}

# A path as typed or dropped into a terminal: quotes, "\ " and a leading ~ are undone.
expand_path() {
  local p="$1"
  case "$p" in \'*\'|\"*\") p="${p#?}"; p="${p%?}" ;; esac
  p="$(printf '%s' "$p" | sed 's/\\\(.\)/\1/g')"
  case "$p" in "~"|"~/"*) p="$HOME${p#\~}" ;; esac
  printf '%s' "$p"
}

# This machine's address on its local network, empty when unknown. A hint only.
lan_address() {
  { hostname -I 2>/dev/null | awk '{print $1}' || true
    ipconfig getifaddr en0 2>/dev/null || true
    ipconfig getifaddr en1 2>/dev/null || true
  } | grep -E '^[0-9]+(\.[0-9]+){3}$' | head -n 1 || true
}

# Lists "<version> <path>" lines as a numbered menu, newest last, and sets ZIP to the one
# chosen (the newest by default).
choose_zip_from() {
  local list="$1" n=0 newest v zip mark
  newest="$(printf '%s\n' "$list" | grep -c .)"
  say "$2"
  while read -r v zip; do
    n=$((n + 1)) mark=""
    [ "$n" != "$newest" ] || mark="   (newest)"
    say "  $n) TAK Server $v   $(basename "$zip")$mark"
  done <<EOF
$list
EOF
  ask ZIP_CHOICE "Which one" "$newest" "check_choice $newest"
  ZIP="$(printf '%s\n' "$list" | sed -n "${ZIP_CHOICE}p" | cut -d' ' -f2-)"
}

# The TAK Server ZIP of a first install, in ZIP, and its version, in TAK_VERSION: --zip;
# else the one at the repository root, the newest when there are several (asked in a
# terminal); else, in a terminal, a path asked for.
choose_first_zip() {
  local list count
  if [ -n "$ZIP_ARG" ]; then
    ZIP="$ZIP_ARG"
  else
    list="$(tak_zips)"
    count="$(printf '%s\n' "$list" | grep -c . || true)"
    if [ "$count" = 0 ]; then
      [ "$INTERACTIVE" = 1 ] || die "TAK Server ZIP not found: put takserver-docker-hardened-<version>.zip (from tak.gov) at the repository root, or pass --zip <path>"
      say "No TAK Server ZIP at the repository root. Download takserver-docker-hardened-<version>.zip"
      say "from tak.gov (a free account is needed), then give its path, or drop the file here."
      ask ZIP "Path of the ZIP" "" check_zip_path
      ZIP="$(expand_path "$ZIP")"
    elif [ "$count" = 1 ] || [ "$INTERACTIVE" = 0 ]; then
      ZIP="$(printf '%s\n' "$list" | tail -n 1 | cut -d' ' -f2-)"
    else
      choose_zip_from "$list" "Several TAK Server ZIPs are at the repository root:"
    fi
  fi
  [ -f "$ZIP" ] || die "TAK Server ZIP not found: $ZIP"
  TAK_VERSION="$(tak_zip_version "$ZIP")" || die "cannot tell the TAK Server version of $ZIP: tak/version.txt is missing and the name is not takserver-docker-hardened-<version>.zip"
}

# ----------------------------------------------------------------------------- TeamTAK release

# Moves this checkout to the release asked for (--release; by default the latest in
# production, the code as it is in local mode), then runs the script again from there: the
# script is part of the release. Database migrations are never undone, so an installation
# ahead of the latest release stays where it is unless a version is given.
choose_release() {
  local wanted="$RELEASE_ARG" mode tag target head changed installed=0
  # Run again by itself, from the release it moved to.
  [ -z "${TM_RELEASE_CHOSEN:-}" ] || return 0
  if [ -z "$wanted" ]; then
    mode="$MODE_ARG"
    [ -n "$mode" ] || mode="$(env_get MODE)"
    if [ "$mode" = local ]; then wanted=current; else wanted=latest; fi
  fi
  [ "$wanted" != current ] || return 0
  [ ! -f "$ENV_FILE" ] || installed=1

  log "Choosing the TeamTAK release"
  if ! command -v git > /dev/null || ! repo_git rev-parse --git-dir > /dev/null 2>&1; then
    [ "$wanted" = latest ] || die "--release needs git and a git checkout of TeamTAK (git clone)"
    info "not a git checkout: TeamTAK is installed from these files as they are"
    return 0
  fi
  repo_git fetch --quiet --tags \
    || info "the releases could not be fetched (see above): only those this checkout already knows are used"
  if [ "$wanted" = latest ]; then
    tag="$(release_tags | sed -n 1p)"
    if [ -z "$tag" ]; then
      info "no release known: TeamTAK is installed from this checkout as it is"
      return 0
    fi
  else
    tag="v${wanted#[vV]}"
    case "$tag" in v[0-9]*) ;; *) die "--release takes a version (1.0.4), latest or current, not: $wanted" ;; esac
    case "$tag" in *[!A-Za-z0-9.-]*) die "--release takes a version (1.0.4), latest or current, not: $wanted" ;; esac
    repo_git rev-parse --quiet --verify "refs/tags/$tag^{commit}" > /dev/null \
      || die "no release $tag; the latest ones: $(release_tags | sed -n 1,5p | paste -s -d ' ' -)"
  fi
  target="$(repo_git rev-parse "refs/tags/$tag^{commit}")"
  head="$(repo_git rev-parse HEAD)"
  if [ "$target" = "$head" ]; then
    info "TeamTAK ${tag#v}: this checkout is on it"
    return 0
  fi
  if repo_git merge-base --is-ancestor "$target" HEAD && [ "$wanted" = latest ] && [ "$installed" = 1 ]; then
    info "this checkout ($(teamtak_version)) is ahead of the latest release, ${tag#v}: kept as it is"
    return 0
  fi
  changed="$(repo_git status --porcelain --untracked-files=no)"
  [ -z "$changed" ] || die "files of this checkout were changed, so it cannot move to ${tag#v}:
$changed
Undo the changes (git checkout -- <file>), or keep this code as it is with --release current"
  if [ "$installed" = 1 ] && repo_git merge-base --is-ancestor "$target" HEAD; then
    info "going back to ${tag#v}: the database migrations of the newer code are not undone; restore a backup taken before them (README, \"Going back\")"
  fi
  info "TeamTAK $(teamtak_version) -> ${tag#v}"
  repo_git -c advice.detachedHead=false checkout --quiet --detach "refs/tags/$tag" || die "could not check out $tag"
  export TM_RELEASE_CHOSEN=1
  exec bash "$REPO_DIR/install.sh" ${RERUN_ARGS[@]+"${RERUN_ARGS[@]}"}
}
choose_release

# ----------------------------------------------------------------------------- preflight

# The version of this checkout, from git (teamtak_version in deploy/scripts/lib.sh).
TEAMTAK_VERSION="$(teamtak_version)"

log "Checking the machine"
command -v docker > /dev/null || die "Docker is required"
docker compose version > /dev/null 2>&1 || die "Docker Compose v2 is required (docker compose)"
docker info > /dev/null 2>&1 || die "Docker is not running, or this user cannot use it"
if [ "$(uname -s)" = Linux ] && [ "$(id -u)" != 0 ]; then
  die "on Linux, run this script as root (sudo ./install.sh ...): it sets the ownership of files mounted into the containers"
fi
info "TeamTAK ${TEAMTAK_VERSION:-of an unknown version}, Docker $(docker version --format '{{.Server.Version}}'), $(docker compose version --short), $(uname -s) $(uname -m)"

# ----------------------------------------------------------------------------- settings

mkdir -p "$DATA_DIR"
ZIP=""
if [ ! -f "$ENV_FILE" ]; then
  if [ "$INTERACTIVE" = 1 ]; then
    log "Settings"
    say "First installation: a few questions. Press Enter to keep the value in brackets."
    say "Nothing is written before the summary at the end. (--non-interactive asks nothing.)"
    echo >&2
  fi

  choose_first_zip
  info "TAK Server $TAK_VERSION, from $(basename "$ZIP")"
  [ "$INTERACTIVE" = 0 ] || echo >&2

  MODE="$MODE_ARG"
  [ -n "$MODE" ] || [ -z "$HOST_ARG" ] || MODE=local
  if [ -z "$MODE" ] && [ "$INTERACTIVE" = 1 ]; then
    say "How will this installation be used?"
    say "  1) production: on a server, with a domain name pointing to it, HTTPS from Let's Encrypt"
    say "     and login codes sent through your SMTP account"
    say "  2) local: on this computer or its local network, plain HTTP, e-mails kept by a mail"
    say "     catcher (first look, development, tests)"
    ask MODE "Mode (1 or 2)" "" check_mode
    case "$MODE" in 1) MODE=production ;; 2) MODE=local ;; esac
    echo >&2
  fi
  MODE="${MODE:-local}"

  DOMAIN="$DOMAIN_ARG" CLIENT_HOST="$HOST_ARG"
  ADMIN_EMAIL="$ADMIN_EMAIL_ARG" ACME_EMAIL="$ACME_EMAIL_ARG" VALIDITY="$VALIDITY_ARG"
  ENROLL_LE="${ENROLL_LE_ARG:-false}" TAK_PORTS="$TAK_PORTS_ARG"
  # Not asked: refused as a client port while the questions run.
  TAK_ADMIN_PORT="${TAK_ADMIN_PORT_ARG:-$TAK_ADMIN_PORT_DEFAULT}"
  if [ -n "$VIDEO_ARG" ]; then
    check_video "$VIDEO_ARG" > /dev/null || die "--video takes on or off, not: $VIDEO_ARG"
  fi
  # Asked before the client ports, which must then leave the video server's alone.
  VIDEO="${VIDEO_ARG:-on}"
  VIDEO_TAKEN="$(client_ports_taken "$VIDEO_RTSP_PORT_DEFAULT $VIDEO_RTMP_PORT_DEFAULT")"
  if [ -n "$CLOUDTAK_ARG" ]; then
    check_video "$CLOUDTAK_ARG" > /dev/null || die "--cloudtak takes on or off, not: $CLOUDTAK_ARG"
  fi
  CLOUDTAK="${CLOUDTAK_ARG:-off}" CLOUDTAK_HOST="$CLOUDTAK_HOST_ARG" CLOUDTAK_PORT="$CLOUDTAK_PORT_DEFAULT"
  SMTP_HOST="$SMTP_HOST_ARG" SMTP_PORT="$SMTP_PORT_ARG" SMTP_TLS="$SMTP_TLS_ARG"
  SMTP_USERNAME="$SMTP_USERNAME_ARG" SMTP_PASSWORD="$SMTP_PASSWORD_ARG" MAIL_FROM="$MAIL_FROM_ARG"

  if [ "$INTERACTIVE" = 1 ]; then
    if [ "$MODE" = production ]; then
      if [ -z "$DOMAIN" ]; then
        say "Domain name of this server. Its DNS record must already point here: Let's Encrypt"
        say "checks it as soon as the stack starts. TAK clients connect to it too."
        ask DOMAIN "Domain name" "" check_domain
      fi
    elif ! given host; then
      lan="$(lan_address)"
      say "Address TAK clients use to reach this machine. localhost: this computer only. To let"
      say "phones on the local network connect, give this machine's LAN address${lan:+ (here: $lan)}."
      ask CLIENT_HOST "Address" localhost check_host
    fi
    if ! given video; then
      echo >&2
      say "Video server (MediaMTX): drones, cameras and phones stream to a team's channel, and ATAK"
      say "lists the streams by itself, to that channel only. It uses ports $VIDEO_RTSP_PORT_DEFAULT/tcp (RTSP),"
      say "$VIDEO_RTMP_PORT_DEFAULT/tcp (RTMP) and $VIDEO_SRT_PORT_DEFAULT/udp (SRT). Can be changed later in deploy/.env."
      video_default=y
      if [ -n "$VIDEO_TAKEN" ]; then
        say "Another program of this machine already uses port(s) $VIDEO_TAKEN: answer n, or free them first."
        video_default=n
      fi
      ask_yes_no VIDEO_YES "Install the video server" "$video_default"
      if [ "$VIDEO_YES" = true ]; then VIDEO=on; else VIDEO=off; fi
    fi
    if ! given cloudtak; then
      echo >&2
      explain_cloudtak "$MODE"
      say "Can be added later: sudo ./install.sh --cloudtak on."
      ask_yes_no CLOUDTAK_YES "Install CloudTAK" n
      if [ "$CLOUDTAK_YES" = true ]; then CLOUDTAK=on; else CLOUDTAK=off; fi
    fi
    if [ "$MODE" = production ] && cloudtak_on "$CLOUDTAK" && ! given cloudtak-host; then
      PUBLIC_HOST="$DOMAIN" ask_cloudtak_host
    fi
    if ! given tak-client-ports; then
      echo >&2
      say "Ports TAK clients connect to. 8089 is the usual one. Add others, separated by commas,"
      say "for networks that block 8089, or give another one if a program of this machine already"
      say "uses it. The first goes into the zips and QR codes; the others can be chosen per device."
      [ "$MODE" != production ] || say "Port 443 is not available: the web interface uses it."
      ask TAK_PORTS "Ports for TAK clients" 8089 check_client_ports
      echo >&2
    fi
    given admin-email || ask ADMIN_EMAIL "E-mail address of the first administrator" "" check_email
    if [ "$MODE" = production ] && ! given acme-email; then
      ask ACME_EMAIL "Contact address given to Let's Encrypt" "$ADMIN_EMAIL" check_email
    fi
    given cert-validity-days || ask VALIDITY "Validity of TAK client certificates, in days" 365 check_days
    if [ "$MODE" = production ]; then
      if ! given tak-enroll-letsencrypt; then
        echo >&2
        say "Enrollment port 8446: QR-code enrollment needs the Let's Encrypt certificate there;"
        say "data packages (zips) work either way. Can be changed later in deploy/.env."
        ask_yes_no ENROLL_LE "Present the Let's Encrypt certificate on port 8446" n
      fi
      echo >&2
      say "Outgoing e-mail, for the login codes and the alerts: an SMTP account (Brevo, for"
      say "example: smtp-relay.brevo.com). Leave the server empty to set it later in deploy/.env."
      given smtp-host || ask SMTP_HOST "SMTP server" "" ""
      if [ -n "$SMTP_HOST" ]; then
        given smtp-port || ask SMTP_PORT "SMTP port" 587 check_port
        if ! given smtp-tls; then
          tls_default=starttls
          [ "${SMTP_PORT:-587}" != 465 ] || tls_default=tls
          ask SMTP_TLS "Encryption: starttls, tls or none" "$tls_default" check_tls
        fi
        given smtp-username || ask SMTP_USERNAME "SMTP username (empty if none)" "" ""
        if [ -n "$SMTP_USERNAME" ] && ! given smtp-password; then
          ask_secret SMTP_PASSWORD "SMTP password or key"
        fi
        given mail-from || ask MAIL_FROM "Sender of the e-mails (an address your SMTP account may send from)" "TeamTAK <no-reply@$DOMAIN>" check_mail_from
      fi
    fi
  fi

  # Options given on the command line are checked here; answers were checked when typed.
  VALIDITY="${VALIDITY:-365}"
  check_days "$VALIDITY" > /dev/null || die "--cert-validity-days must be a number of days"
  [ -z "$ADMIN_EMAIL" ] || check_email "$ADMIN_EMAIL" > /dev/null || die "--admin-email: not an e-mail address: $ADMIN_EMAIL"
  ACME_EMAIL="${ACME_EMAIL:-$ADMIN_EMAIL}"
  [ "$ENROLL_LE" != true ] || [ "$MODE" = production ] || die "--tak-enroll-letsencrypt needs --domain"

  if [ "$MODE" = production ]; then
    [ -n "$DOMAIN" ] || die "--domain needs a domain name"
    check_domain "$DOMAIN" > /dev/null || die "--domain: not a domain name: $DOMAIN"
    PUBLIC_HOST="$DOMAIN"
    PUBLIC_URL="https://$DOMAIN"
    BIND_ADDRESS=0.0.0.0
    COOKIE_SECURE=true
    COMPOSE_FILES="docker-compose.yml:docker-compose.production.yml:$PORTS_COMPOSE_FILE"
    # Inside the Docker network the public name resolves to the takserver container, so the
    # platform can verify whichever certificate 8446 presents (private CA or Let's Encrypt).
    TAK_ENROLL_URL="https://$DOMAIN:8446"
    TAK_NETWORK_ALIAS="$DOMAIN"
    SMTP_PORT="${SMTP_PORT:-587}" SMTP_TLS="${SMTP_TLS:-starttls}"
    MAIL_FROM="${MAIL_FROM:-TeamTAK <no-reply@$DOMAIN>}"
    LOGIN_MAX_CODES_PER_IP=30
    LOGIN_MAX_FAILURES_PER_IP=30
    LOGIN_RESEND_COOLDOWN_SECONDS=60
    MONITOR_INTERVAL_SECONDS=60
  else
    PUBLIC_HOST="${CLIENT_HOST:-localhost}"
    check_host "$PUBLIC_HOST" > /dev/null || die "--host: not a host name or an IPv4 address: $PUBLIC_HOST"
    PUBLIC_URL="http://$PUBLIC_HOST:8480"
    if [ "$PUBLIC_HOST" = localhost ] || [ "$PUBLIC_HOST" = 127.0.0.1 ]; then BIND_ADDRESS=127.0.0.1; else BIND_ADDRESS=0.0.0.0; fi
    COOKIE_SECURE=false
    COMPOSE_FILES="docker-compose.yml:docker-compose.local.yml:$PORTS_COMPOSE_FILE"
    TAK_ENROLL_URL="https://takserver:8446"
    TAK_NETWORK_ALIAS="takserver.internal"
    SMTP_HOST="${SMTP_HOST:-mailpit}" SMTP_PORT="${SMTP_PORT:-1025}" SMTP_TLS="${SMTP_TLS:-none}"
    MAIL_FROM="${MAIL_FROM:-TeamTAK <teamtak@localhost>}"
    # The integration tests sign in many accounts, and submit wrong codes, from one address;
    # replaying them must not lock that address out. The per-address limit stays as in
    # production, and is tested; the wait between two codes to one address is shortened.
    LOGIN_MAX_CODES_PER_IP=1000
    LOGIN_MAX_FAILURES_PER_IP=1000
    LOGIN_RESEND_COOLDOWN_SECONDS=5
    # The integration tests wait for alerts to be raised and resolved.
    MONITOR_INTERVAL_SECONDS=10
  fi
  check_port "$SMTP_PORT" > /dev/null || die "--smtp-port: not a port number: $SMTP_PORT"
  check_tls "$SMTP_TLS" > /dev/null || die "--smtp-tls must be starttls, tls or none"
  why="$(admin_port_problem "$TAK_ADMIN_PORT" "$MODE")" || die "--tak-admin-port: $why"
  TAK_PORTS="$(normalize_ports "${TAK_PORTS:-8089}")"
  # Without a terminal, a video server whose ports another program holds is left off,
  # unless it was asked for.
  if [ "$VIDEO" = on ] && [ -n "$VIDEO_TAKEN" ] && ! given video; then
    info "the video server is left off: another program of this machine uses port(s) $VIDEO_TAKEN (VIDEO in deploy/.env, later)"
    VIDEO=off
  fi
  why="$(client_ports_problem "$TAK_PORTS" "$MODE")" || die "--tak-client-ports: $why"
  why="$(TAK_CLIENT_PORTS="$TAK_PORTS" video_ports_problem "$MODE")" || die "the video server's ports: $why"
  COMPOSE_FILES="$(compose_files_with "$COMPOSE_FILES" "$VIDEO_COMPOSE_FILE" "$VIDEO")"
  COMPOSE_FILES="$(compose_files_with "$COMPOSE_FILES" "$CLOUDTAK_COMPOSE_FILE" "$CLOUDTAK")"
  [ "$MODE" = production ] && [ -n "$CLOUDTAK_HOST" ] || CLOUDTAK_HOST="$(cloudtak_default_host "$MODE" "$PUBLIC_HOST")"
  if [ "$MODE" = production ]; then
    why="$(check_cloudtak_host "$CLOUDTAK_HOST")" || die "--cloudtak-host: $why"
  fi
  CLOUDTAK_URL="$(cloudtak_url "$MODE" "$CLOUDTAK_HOST" "$CLOUDTAK_PORT")"

  if [ "$INTERACTIVE" = 1 ]; then
    log "Summary"
    info "Mode:                  $MODE"
    info "Web:                   $PUBLIC_URL"
    info "TAK clients:           $(client_ports_text "$TAK_PORTS"), enrollment $PUBLIC_HOST:8446, API $PUBLIC_HOST:$TAK_API_PORT"
    info "TAK Server admin:      $(admin_text "$TAK_ADMIN_PORT")"
    info "Video server:          $(video_text)"
    info "CloudTAK:              $(cloudtak_text)"
    info "Administrator:         ${ADMIN_EMAIL:-none (later: docker compose exec app teamtak grant-admin <email>)}"
    if [ "$MODE" = production ]; then
      info "Let's Encrypt contact: ${ACME_EMAIL:-none}"
      if [ "$ENROLL_LE" = true ]; then info "Port 8446:             Let's Encrypt certificate"
      else info "Port 8446:             private CA's certificate"; fi
      if [ -z "$SMTP_HOST" ]; then info "E-mail:                not set: login codes cannot be e-mailed yet"
      else
        info "E-mail:                $SMTP_HOST:$SMTP_PORT ($SMTP_TLS), ${SMTP_USERNAME:+user $SMTP_USERNAME, }${SMTP_PASSWORD:+password given, }from $MAIL_FROM"
      fi
    else
      info "E-mail:                mail catcher, http://localhost:${MAILPIT_PORT:-8025}"
    fi
    info "TAK Server:            $TAK_VERSION ($(basename "$ZIP"))"
    info "Client certificates:   valid $VALIDITY days"
    echo >&2
    ask_yes_no GO "Write deploy/.env and install with these settings" y
    [ "$GO" = true ] || { info "Stopped: nothing was written. Run ./install.sh again to answer again."; exit 1; }
  fi

  log "Creating $ENV_FILE"
  cat > "$ENV_FILE" <<ENVEOF
# Generated by install.sh on $(date -u +%Y-%m-%dT%H:%M:%SZ). Holds secrets: never version or share this file.
# After editing it, run ./install.sh again to apply the change.

# --- TeamTAK
# Version of this checkout, from git, set by install.sh at every run: the tag of the
# platform and agent images (teamtak/app, teamtak/agent)
TEAMTAK_VERSION=$TEAMTAK_VERSION

# --- Mode and addresses
MODE=$MODE
COMPOSE_FILE=$COMPOSE_FILES
# Name or address users and TAK clients reach this machine by
PUBLIC_HOST=$PUBLIC_HOST
PUBLIC_URL=$PUBLIC_URL
# Interface the published ports listen on
BIND_ADDRESS=$BIND_ADDRESS
# Ports of this machine TAK clients connect to, separated by commas. The first goes into the
# zips and QR codes; the others are alternatives for networks that block it.
TAK_CLIENT_PORTS=$TAK_PORTS
# Port of this machine where the platform's administrators open TAK Server's own
# administration pages, after signing in to the platform; off: not published
TAK_ADMIN_PORT=$TAK_ADMIN_PORT
COOKIE_SECURE=$COOKIE_SECURE
ADMIN_EMAIL=$ADMIN_EMAIL
ACME_EMAIL=$ACME_EMAIL

# --- Video server (MediaMTX): drones, cameras and phones stream to the teams' channels.
# on: started with the stack; off: not run. The ports of this machine devices reach it on
# (RTSP and RTMP over TCP, SRT over UDP).
VIDEO=$VIDEO
VIDEO_RTSP_PORT=$VIDEO_RTSP_PORT_DEFAULT
VIDEO_RTMP_PORT=$VIDEO_RTMP_PORT_DEFAULT
VIDEO_SRT_PORT=$VIDEO_SRT_PORT_DEFAULT

# --- CloudTAK, a TAK client in the browser, linked from the team pages.
# on: started with the stack; off: not run. Turned on and off with ./install.sh --cloudtak on
# (or off), at any time.
CLOUDTAK=$CLOUDTAK
# The name it answers on: a DNS record of its own in production
CLOUDTAK_HOST=$CLOUDTAK_HOST
# The port of this machine it answers on, in local mode only
CLOUDTAK_PORT=$CLOUDTAK_PORT

# --- TAK Server
TAK_VERSION=$TAK_VERSION
TAK_IMAGE=teamtak/takserver:$TAK_VERSION
TAK_DB_IMAGE=teamtak/takserver-db:$TAK_VERSION
# Validity of the client certificates issued by enrollment, in days
CERT_VALIDITY_DAYS=$VALIDITY
# Safety net only: the platform pushes group changes itself. Seconds.
LDAP_UPDATE_INTERVAL=60
ROOT_CA_NAME=teamtak-root-ca
INT_CA_NAME=teamtak-ca
SERVER_CERT_NAME=takserver
TAK_API_CERT_NAME=teamtak-api
# Certificate Caddy presents to TAK Server for its administration pages
TAK_ADMIN_UI_CERT_NAME=teamtak-admin-ui
# true: port 8446 presents the Let's Encrypt certificate (needed by QR-code enrollment)
TAK_ENROLL_LETSENCRYPT=$ENROLL_LE
TAK_ENROLL_URL=$TAK_ENROLL_URL
TAK_NETWORK_ALIAS=$TAK_NETWORK_ALIAS
# Name of the connection in the phones' server list
TAK_CONNECTION_NAME=TeamTAK
# PKCS#12 format of the certificates in zips: modern (AES-256) or legacy (Android 12 and older)
P12_FORMAT=modern
# Java heap sizes in MB; empty lets TAK Server size them from the machine's RAM
TAK_API_MAX_HEAP=
TAK_MESSAGING_MAX_HEAP=
TAK_CONFIG_MAX_HEAP=
TAK_PLUGIN_MANAGER_MAX_HEAP=
TAK_RETENTION_MAX_HEAP=

# --- E-mail
SMTP_HOST=$SMTP_HOST
SMTP_PORT=$SMTP_PORT
SMTP_USERNAME=$SMTP_USERNAME
SMTP_PASSWORD=$SMTP_PASSWORD
# starttls, tls or none
SMTP_TLS=$SMTP_TLS
MAIL_FROM=$MAIL_FROM

# --- Limits
DEFAULT_MEMBER_CAP=10
LOGIN_MAX_CODES_PER_EMAIL=5
LOGIN_MAX_CODES_PER_IP=$LOGIN_MAX_CODES_PER_IP
LOGIN_MAX_FAILURES_PER_IP=$LOGIN_MAX_FAILURES_PER_IP
# Seconds before another login code can be sent to the same address
LOGIN_RESEND_COOLDOWN_SECONDS=$LOGIN_RESEND_COOLDOWN_SECONDS
RECONCILE_INTERVAL_SECONDS=60
# How often the platform looks at the machine, the services and TAK Server, and evaluates
# the alerts. Seconds.
MONITOR_INTERVAL_SECONDS=$MONITOR_INTERVAL_SECONDS

# --- Directory
LDAP_BASE_DN=dc=teamtak,dc=internal

# --- Secrets (generated)
APP_SECRET=$(rand 48)
# Shared by the platform and the host agent
AGENT_TOKEN=$(rand 48)
POSTGRES_PASSWORD=$(rand)
LDAP_ROOT_PW=$(rand)
LDAP_TAKSERVER_PW=$(rand)
LDAP_MANAGER_PW=$(rand)
TAK_DB_PASSWORD=$(rand)
# Password of TAK Server's keystores and CA keys
TAK_CERT_PASSWORD=$(rand)
ENVEOF
  chmod 600 "$ENV_FILE"
else
  info "keeping existing settings: $ENV_FILE"
  # --cloudtak and --cloudtak-host are the exception: read further down, at every run.
  for option in local domain host admin-email acme-email cert-validity-days tak-client-ports tak-admin-port video tak-enroll-letsencrypt smtp-host smtp-port smtp-username smtp-password smtp-tls mail-from; do
    if given "$option"; then
      info "note: --$option and the other settings options are only read on the first run; edit $ENV_FILE to change them"
      break
    fi
  done
fi
# The version of this checkout follows git: rewritten in place when it changed (checkout of another release).
if [ -z "$(env_get TEAMTAK_VERSION)" ]; then
  printf '\n# Version of this checkout, from git, set by install.sh at every run: the tag of the\n# platform and agent images (teamtak/app, teamtak/agent)\nTEAMTAK_VERSION=%s\n' "$TEAMTAK_VERSION" >> "$ENV_FILE"
elif [ "$(env_get TEAMTAK_VERSION)" != "$TEAMTAK_VERSION" ]; then
  tmp="$(mktemp)"
  sed "s/^TEAMTAK_VERSION=.*/TEAMTAK_VERSION=$TEAMTAK_VERSION/" "$ENV_FILE" > "$tmp"
  cat "$tmp" > "$ENV_FILE"
  rm -f "$tmp"
fi
# Settings added since this file was generated (an installation made before phase 3).
if [ -z "$(env_get AGENT_TOKEN)" ]; then
  env_set AGENT_TOKEN "$(rand 48)"
  info "added to $ENV_FILE: AGENT_TOKEN (secret shared with the host agent)"
fi
if [ -z "$(env_get MONITOR_INTERVAL_SECONDS)" ]; then
  if [ "$(env_get MODE)" = local ]; then env_set MONITOR_INTERVAL_SECONDS 10; else env_set MONITOR_INTERVAL_SECONDS 60; fi
fi
# Wait between two login codes to one address (an installation made before it existed, 1.0.4 and older).
if [ -z "$(env_get LOGIN_RESEND_COOLDOWN_SECONDS)" ]; then
  if [ "$(env_get MODE)" = local ]; then env_set LOGIN_RESEND_COOLDOWN_SECONDS 5; else env_set LOGIN_RESEND_COOLDOWN_SECONDS 60; fi
fi
# Ports of TAK clients: 8089 until now, published through a generated Compose file.
if [ -z "$(env_get TAK_CLIENT_PORTS)" ]; then
  env_set TAK_CLIENT_PORTS 8089
  info "added to $ENV_FILE: TAK_CLIENT_PORTS=8089 (ports TAK clients connect to; add others there)"
fi
# TAK Server's API, 8443 of the machine: TAK clients read their channels there. Until 1.0.7 it
# was not published, and 8443 could be a client port.
if port_list "$(env_get TAK_CLIENT_PORTS)" | grep -qx "$TAK_API_PORT"; then
  die "TAK_CLIENT_PORTS in $ENV_FILE lists $TAK_API_PORT, which TAK clients now need for TAK Server's API (ATAK and iTAK read their channels there). Take $TAK_API_PORT out of TAK_CLIENT_PORTS, put another port in its place if a network needs one, and hand the devices that used it a zip for another port; then run ./install.sh again. TeamTAK was not updated"
fi
# TAK Server's administration pages, through Caddy: 8444 (8443 until 1.0.7, which TAK Server's
# API now needs), unless a TAK client port or another program of this machine already has it.
if [ -z "$(env_get TAK_ADMIN_UI_CERT_NAME)" ]; then
  env_set TAK_ADMIN_UI_CERT_NAME teamtak-admin-ui
fi
previous_admin_port="$(env_get TAK_ADMIN_PORT)"
if [ -z "$previous_admin_port" ] || [ "$previous_admin_port" = "$TAK_API_PORT" ]; then
  if [ -n "$previous_admin_port" ]; then
    why="TAK Server's administration pages leave $TAK_API_PORT, which TAK clients now need for TAK Server's API, where they read their channels"
  else
    why="TAK Server's administration pages, for the platform's administrators"
  fi
  if port_list "$(env_get TAK_CLIENT_PORTS)" | grep -qx "$TAK_ADMIN_PORT_DEFAULT"; then
    env_set TAK_ADMIN_PORT off
    info "$ENV_FILE: TAK_ADMIN_PORT=off ($why; $TAK_ADMIN_PORT_DEFAULT is a TAK client port here: give another free port to open them)"
  elif [ -n "$(client_ports_taken "$TAK_ADMIN_PORT_DEFAULT")" ]; then
    env_set TAK_ADMIN_PORT off
    info "$ENV_FILE: TAK_ADMIN_PORT=off ($why; another program of this machine uses $TAK_ADMIN_PORT_DEFAULT: give another free port to open them)"
  else
    env_set TAK_ADMIN_PORT "$TAK_ADMIN_PORT_DEFAULT"
    info "$ENV_FILE: TAK_ADMIN_PORT=$TAK_ADMIN_PORT_DEFAULT ($why)"
    if [ -n "$previous_admin_port" ] && [ "$(env_get MODE)" = production ]; then
      info "open $TAK_ADMIN_PORT_DEFAULT/tcp in the firewall for the administration pages; keep $TAK_API_PORT/tcp open for TAK clients"
    fi
  fi
fi
compose_files="$(env_get COMPOSE_FILE)"
case ":$compose_files:" in
  *":$PORTS_COMPOSE_FILE:"*) ;;
  *) env_set COMPOSE_FILE "${compose_files:+$compose_files:}$PORTS_COMPOSE_FILE" ;;
esac
# The video server, new after 1.0.8: on, unless one of its ports is a TAK client port or another
# program of this machine already uses it.
if [ -z "$(env_get VIDEO)" ]; then
  for setting in RTSP:$VIDEO_RTSP_PORT_DEFAULT RTMP:$VIDEO_RTMP_PORT_DEFAULT SRT:$VIDEO_SRT_PORT_DEFAULT; do
    [ -n "$(env_get "VIDEO_${setting%%:*}_PORT")" ] || env_set "VIDEO_${setting%%:*}_PORT" "${setting#*:}"
  done
  video_tcp="$(env_get VIDEO_RTSP_PORT) $(env_get VIDEO_RTMP_PORT)"
  clash=""
  for port in $video_tcp; do
    if port_list "$(env_get TAK_CLIENT_PORTS)" | grep -qx "$port" || [ "$port" = "$(admin_port "$(env_get TAK_ADMIN_PORT)")" ]; then
      clash="$clash${clash:+ }$port"
    fi
  done
  taken="$(client_ports_taken "$video_tcp")"
  if [ -n "$clash" ]; then
    env_set VIDEO off
    info "$ENV_FILE: VIDEO=off (the video server is new; port(s) $clash of it are already TAK ports here: set other VIDEO_*_PORT values, then VIDEO=on)"
  elif [ -n "$taken" ]; then
    env_set VIDEO off
    info "$ENV_FILE: VIDEO=off (the video server is new; another program of this machine uses port(s) $taken: set other VIDEO_*_PORT values, then VIDEO=on)"
  else
    env_set VIDEO on
    info "$ENV_FILE: VIDEO=on (the video server is new: drones, cameras and phones stream to the teams' channels)"
    if [ "$(env_get MODE)" = production ]; then
      info "open $(env_get VIDEO_RTSP_PORT)/tcp, $(env_get VIDEO_RTMP_PORT)/tcp and $(env_get VIDEO_SRT_PORT)/udp in the firewall for it, or set VIDEO=off"
    fi
  fi
fi
# CloudTAK: an update never adds it. Only --cloudtak does, or a yes to the first installation's
# question; both leave the same settings here.
if [ -z "$(env_get CLOUDTAK)" ]; then
  env_set CLOUDTAK off
  [ -n "$CLOUDTAK_ARG" ] || info "CloudTAK, a TAK client in the browser, can be added to this installation: ./install.sh --cloudtak on"
fi
if [ -n "$CLOUDTAK_ARG" ]; then
  check_video "$CLOUDTAK_ARG" > /dev/null || die "--cloudtak takes on or off, not: $CLOUDTAK_ARG"
  if cloudtak_on "$CLOUDTAK_ARG" && ! cloudtak_on "$(env_get CLOUDTAK)"; then
    PUBLIC_HOST="$(env_get PUBLIC_HOST)"
    if [ "$INTERACTIVE" = 1 ]; then
      log "Adding CloudTAK"
      explain_cloudtak "$(env_get MODE)"
      if [ "$(env_get MODE)" = production ] && [ -z "$CLOUDTAK_HOST_ARG" ]; then
        ask_cloudtak_host
        CLOUDTAK_HOST_ARG="$CLOUDTAK_HOST"
      fi
      say "TAK Server restarts once: its clients are disconnected for about a minute."
      ask_yes_no GO "Add CloudTAK now" y
      [ "$GO" = true ] || { info "Stopped: nothing was changed."; exit 1; }
    fi
    # Until the stack is started with it, a run that stops (its images cannot be had or do not run
    # here, a port is taken, Ctrl-C) leaves the installation as it was.
    trap 'turn_cloudtak_off; printf "   CloudTAK was not added: the installation is as it was.\n" >&2' EXIT
  fi
fi
if [ -n "$CLOUDTAK_HOST_ARG" ]; then
  [ "$(env_get MODE)" = production ] || die "--cloudtak-host is for production: in local mode CloudTAK answers on $(cloudtak_default_host local "$(env_get PUBLIC_HOST)")"
  why="$(PUBLIC_HOST="$(env_get PUBLIC_HOST)" check_cloudtak_host "$CLOUDTAK_HOST_ARG")" || die "--cloudtak-host: $why"
  env_set CLOUDTAK_HOST "$CLOUDTAK_HOST_ARG"
fi
[ -z "$CLOUDTAK_ARG" ] || env_set CLOUDTAK "$CLOUDTAK_ARG"
if cloudtak_on "$(env_get CLOUDTAK)"; then
  [ -n "$(env_get CLOUDTAK_HOST)" ] || env_set CLOUDTAK_HOST "$(cloudtak_default_host "$(env_get MODE)" "$(env_get PUBLIC_HOST)")"
  [ -n "$(env_get CLOUDTAK_PORT)" ] || env_set CLOUDTAK_PORT "$CLOUDTAK_PORT_DEFAULT"
  # Its address, made of the two lines above; its secrets, kept from one run to the next.
  url="$(cloudtak_url "$(env_get MODE)" "$(env_get CLOUDTAK_HOST)" "$(env_get CLOUDTAK_PORT)")"
  [ "$(env_get CLOUDTAK_URL)" = "$url" ] || env_set CLOUDTAK_URL "$url"
  for secret in CLOUDTAK_SIGNING_SECRET CLOUDTAK_DB_PASSWORD CLOUDTAK_STORE_SECRET; do
    [ -n "$(env_get "$secret")" ] || env_set "$secret" "$(rand 48)"
  done
  # 32 bytes in hexadecimal: its file store takes no other form.
  [ -n "$(env_get CLOUDTAK_STORE_RPC_SECRET)" ] || env_set CLOUDTAK_STORE_RPC_SECRET "$(od -An -N32 -tx1 /dev/urandom | tr -d ' \n')"
fi
list_optional_compose_files
load_env
why="$(admin_port_problem "$TAK_ADMIN_PORT" "$MODE")" || die "TAK_ADMIN_PORT in $ENV_FILE: $why"
why="$(client_ports_problem "$TAK_CLIENT_PORTS" "$MODE")" || die "TAK_CLIENT_PORTS in $ENV_FILE: $why"
case "${VIDEO:-off}" in on|off|ON|OFF|true|false|yes|no) ;; *) die "VIDEO in $ENV_FILE must be on or off, not: $VIDEO" ;; esac
why="$(video_ports_problem "$MODE")" || die "VIDEO_*_PORT in $ENV_FILE: $why"
case "${CLOUDTAK:-off}" in on|off|ON|OFF|true|false|yes|no) ;; *) die "CLOUDTAK in $ENV_FILE must be on or off, not: $CLOUDTAK" ;; esac
if cloudtak_on "$CLOUDTAK" && [ "$MODE" = production ]; then
  why="$(check_cloudtak_host "$CLOUDTAK_HOST")" || die "CLOUDTAK_HOST in $ENV_FILE: $why"
fi
if cloudtak_on "$CLOUDTAK" && [ "$MODE" = local ]; then
  why="$(CLOUDTAK=off admin_port_problem "$CLOUDTAK_PORT" "$MODE")" || die "CLOUDTAK_PORT in $ENV_FILE: $why"
fi
render_ports_compose
# Backup archives are written here by the host agent. They hold every secret.
mkdir -p "$DEPLOY_DIR/backups"
chmod 700 "$DEPLOY_DIR/backups"

# ----------------------------------------------------------------------------- TAK Server upgrade

# Moves the installation to the TAK Server version of another ZIP. Everything it changes
# before the restart can be undone by putting the three TAK_ lines of deploy/.env back.
if [ "$UPGRADE_TAK" = 1 ]; then
  log "Upgrading TAK Server"
  if [ -n "$ZIP_ARG" ]; then
    [ -f "$ZIP_ARG" ] || die "TAK Server ZIP not found: $ZIP_ARG"
    ZIP="$ZIP_ARG"
  else
    # The ZIPs at the repository root of a newer version than the installed one.
    candidates="$(tak_zips | while read -r v zip; do
      if version_newer "$v" "$TAK_VERSION"; then printf '%s %s\n' "$v" "$zip"; fi
    done)"
    count="$(printf '%s\n' "$candidates" | grep -c . || true)"
    if [ "$count" = 0 ]; then
      die "no ZIP of a version newer than $TAK_VERSION at the repository root: put takserver-docker-hardened-<new version>.zip there, or pass --zip <path>"
    elif [ "$count" = 1 ]; then
      ZIP="$(printf '%s\n' "$candidates" | cut -d' ' -f2-)"
    elif [ "$INTERACTIVE" = 1 ]; then
      choose_zip_from "$candidates" "Several newer TAK Server ZIPs are at the repository root:"
    else
      die "several ZIPs newer than $TAK_VERSION at the repository root ($(printf '%s\n' "$candidates" | cut -d' ' -f1 | tr '\n' ' ')): give the one to install with --zip <path>"
    fi
  fi
  NEW_VERSION="$(tak_zip_version "$ZIP")" || die "cannot tell the TAK Server version of $ZIP"
  [ "$NEW_VERSION" != "$TAK_VERSION" ] || die "TAK Server $TAK_VERSION is already the installed version"
  version_newer "$NEW_VERSION" "$TAK_VERSION" || die "$(basename "$ZIP") holds TAK Server $NEW_VERSION, older than the installed $TAK_VERSION. Going back is done with the backup taken by the upgrade: see README, \"Upgrading TAK Server\"."
  OLD_VERSION="$TAK_VERSION" OLD_DB_IMAGE="$TAK_DB_IMAGE"
  NEW_IMAGE="teamtak/takserver:$NEW_VERSION" NEW_DB_IMAGE="teamtak/takserver-db:$NEW_VERSION"
  info "installed: $OLD_VERSION — new: $NEW_VERSION ($(basename "$ZIP"))"
  [ -n "$(svc_container takserver-db)" ] || die "the stack must be running for an upgrade (the backup is taken from it)"
  if [ "$INTERACTIVE" = 1 ]; then
    ask_yes_no GO "Take a backup, build TAK Server $NEW_VERSION and restart the stack on it" y
    [ "$GO" = true ] || { info "Stopped: nothing was changed."; exit 1; }
  fi

  info "backup first"
  "$DEPLOY_DIR/scripts/backup.sh" > "$DATA_DIR/upgrade-backup.log" 2>&1 || { tail -n 20 "$DATA_DIR/upgrade-backup.log" >&2; die "the backup failed: nothing was changed"; }
  info "$(sed -n 's/^BACKUP_RESULT file=\([^ ]*\).*/archive: deploy\/backups\/\1/p' "$DATA_DIR/upgrade-backup.log")"
  rm -f "$DATA_DIR/upgrade-backup.log"

  "$DEPLOY_DIR/scripts/build-tak-images.sh" "$ZIP" "$NEW_IMAGE" "$NEW_DB_IMAGE"

  # TAK Server's database lives in a Docker volume written by the old image's PostgreSQL.
  # A new major version of PostgreSQL cannot open it: stop before anything is switched.
  pg_major() { docker run --rm --entrypoint postgres "$1" --version 2>/dev/null | sed -n 's/.* \([0-9][0-9]*\)\..*/\1/p'; }
  old_pg="$(pg_major "$OLD_DB_IMAGE")" new_pg="$(pg_major "$NEW_DB_IMAGE")"
  if [ -z "$old_pg" ] || [ -z "$new_pg" ] || [ "$old_pg" != "$new_pg" ]; then
    die "the new database image runs PostgreSQL ${new_pg:-?}, the installed one ${old_pg:-?}: the data volume cannot be reused as it is. Nothing was changed. See README, \"Upgrading TAK Server\"."
  fi

  env_set TAK_VERSION "$NEW_VERSION"
  env_set TAK_IMAGE "$NEW_IMAGE"
  env_set TAK_DB_IMAGE "$NEW_DB_IMAGE"
  load_env
  info "deploy/.env now names TAK Server $NEW_VERSION (to go back: TAK_VERSION, TAK_IMAGE and TAK_DB_IMAGE to $OLD_VERSION, then ./install.sh; the database is in the backup above)"
fi

# The ZIP of the installed version, which build-tak-images.sh reads only when an image is
# missing. A first install and an upgrade have already chosen it.
if [ -z "$ZIP" ]; then
  if [ -n "$ZIP_ARG" ]; then
    [ -f "$ZIP_ARG" ] || die "TAK Server ZIP not found: $ZIP_ARG"
    zip_version="$(tak_zip_version "$ZIP_ARG" || true)"
    [ "$zip_version" = "$TAK_VERSION" ] || die "$ZIP_ARG holds TAK Server ${zip_version:-of an unknown version}, and $TAK_VERSION is installed: to move to it, add --upgrade-tak"
    ZIP="$ZIP_ARG"
  else
    ZIP="$(tak_zip_for_version "$TAK_VERSION")"
    newest="$(tak_zips | tail -n 1 | cut -d' ' -f1)"
    if [ -n "$newest" ] && version_newer "$newest" "$TAK_VERSION"; then
      info "TAK Server $newest is at the repository root (installed: $TAK_VERSION); to move to it: sudo ./install.sh --upgrade-tak"
    fi
  fi
fi
info "mode: $MODE — public host: $PUBLIC_HOST — web: $PUBLIC_URL — client certificates: $CERT_VALIDITY_DAYS days"
info "TAK clients: $(client_ports_text "$TAK_CLIENT_PORTS"), API (channels) $PUBLIC_HOST:$TAK_API_PORT"
info "TAK Server admin: $(admin_text "$TAK_ADMIN_PORT")"
info "video server: $(video_text)"
info "CloudTAK: $(cloudtak_text)"
if [ "$NO_START" = 0 ]; then
  # Docker cannot publish a port another program holds, and would only say so once
  # everything is built.
  taken="$(client_ports_taken "$TAK_CLIENT_PORTS")"
  [ -z "$taken" ] || die "TAK clients' port(s) $taken already used on this machine by another program. Choose other ports in TAK_CLIENT_PORTS ($ENV_FILE), then run ./install.sh again"
  taken="$(client_ports_taken "$(admin_port "$TAK_ADMIN_PORT")")"
  [ -z "$taken" ] || die "port $taken of TAK Server's administration already used on this machine by another program. Choose another port in TAK_ADMIN_PORT ($ENV_FILE), or off, then run ./install.sh again"
  taken="$(client_ports_taken "$TAK_API_PORT")"
  [ -z "$taken" ] || die "port $TAK_API_PORT already used on this machine by another program. TAK clients need it to reach TAK Server's API, where they read their channels: free it, then run ./install.sh again"
  taken="$(client_ports_taken "$(video_tcp_ports)")"
  [ -z "$taken" ] || die "the video server's port(s) $taken already used on this machine by another program. Choose other ports in VIDEO_RTSP_PORT and VIDEO_RTMP_PORT ($ENV_FILE), or VIDEO=off, then run ./install.sh again"
  if cloudtak_on "$CLOUDTAK" && [ "$MODE" = local ]; then
    taken="$(client_ports_taken "$CLOUDTAK_PORT")"
    [ -z "$taken" ] || die "CloudTAK's port $taken is already used on this machine by another program. Choose another port in CLOUDTAK_PORT ($ENV_FILE), then run ./install.sh again"
  fi
fi
if [ "$MODE" = production ] && [ -z "$SMTP_HOST" ]; then
  info "WARNING: SMTP_HOST is empty in $ENV_FILE: login codes cannot be e-mailed until it is set."
fi

# ----------------------------------------------------------------------------- TAK Server images

log "TAK Server images"
"$DEPLOY_DIR/scripts/build-tak-images.sh" "$ZIP" "$TAK_IMAGE" "$TAK_DB_IMAGE"

# ----------------------------------------------------------------------------- CloudTAK's images

# Before anything is changed or stopped: they are large (2 GB to download), and an installation
# that cannot run them must stay as it was.
if cloudtak_on "$CLOUDTAK"; then
  log "CloudTAK's images (2 GB to download the first time)"
  why="$(pull_cloudtak_images)" || die "$why. To go on without CloudTAK: ./install.sh --cloudtak off"
  info "ready: $(cloudtak_images | sed 's|.*/||' | paste -s -d ' ' -)"
fi

# ----------------------------------------------------------------------------- certificates

mkdir -p "$DATA_DIR/tak/certs" "$DATA_DIR/tak/logs" "$DATA_DIR/app/tak" "$DATA_DIR/caddy/data" "$DATA_DIR/caddy/config"

if [ ! -f "$DATA_DIR/tak/certs/$SERVER_CERT_NAME.jks" ]; then
  log "Generating the certificate authority and TAK Server's certificates"
  # Names the server certificate must carry besides "takserver": it is reached by its
  # public name from phones and by a Docker network name from the platform.
  alt="DNS.2 = localhost"
  dns_n=3 ip_n=1
  for name in "$PUBLIC_HOST" "$TAK_NETWORK_ALIAS" 127.0.0.1; do
    case "$alt" in *"= $name"*) continue ;; esac
    if echo "$name" | grep -Eq '^[0-9]{1,3}(\.[0-9]{1,3}){3}$'; then
      alt="$alt
IP.$ip_n = $name"; ip_n=$((ip_n + 1))
    else
      alt="$alt
DNS.$dns_n = $name"; dns_n=$((dns_n + 1))
    fi
  done
  # Generated inside a container and copied out with `docker cp`, as the ZIP's README does:
  # no bind mount, so no question of who may write where (phase 0 report, section 11).
  cid="$(docker create -i --entrypoint bash -w /opt/tak/certs \
    -e ROOT_CA_NAME="$ROOT_CA_NAME" -e INT_CA_NAME="$INT_CA_NAME" \
    -e SERVER_CERT_NAME="$SERVER_CERT_NAME" -e API_CERT_NAME="$TAK_API_CERT_NAME" \
    -e EXTRA_ALT_NAMES="$alt" \
    -e INT_CA_DAYS=3650 -e SERVER_CERT_DAYS=730 -e API_CERT_DAYS=730 \
    -e CAPASS="$TAK_CERT_PASSWORD" -e PASS="$TAK_CERT_PASSWORD" \
    -e STATE=XX -e CITY=TAK -e ORGANIZATIONAL_UNIT=TeamTAK \
    "$TAK_IMAGE" -s)"
  if ! docker start -a -i "$cid" < "$DEPLOY_DIR/takserver/make-certs.sh" > "$DATA_DIR/certs.log" 2>&1; then
    tail -n 30 "$DATA_DIR/certs.log" >&2
    docker rm "$cid" > /dev/null
    die "certificate generation failed"
  fi
  sed -n '/^--- certificates/,$p' "$DATA_DIR/certs.log" | sed 's/^/   /'
  docker cp "$cid:/opt/tak/certs/files/." "$DATA_DIR/tak/certs/"
  docker rm "$cid" > /dev/null
  rm -f "$DATA_DIR/certs.log"
else
  info "certificates already present in $DATA_DIR/tak/certs"
fi

# What the platform needs to call TAK Server: the CA chain (intermediate and root), and its
# own certificate and key.
cp "$DATA_DIR/tak/certs/$INT_CA_NAME.pem" "$DATA_DIR/app/tak/ca-chain.pem"
cp "$DATA_DIR/tak/certs/$TAK_API_CERT_NAME.pem" "$DATA_DIR/app/tak/api-cert.pem"
cp "$DATA_DIR/tak/certs/$TAK_API_CERT_NAME-plain.key" "$DATA_DIR/app/tak/api-key.pem"

# Makes a client certificate and its key without passphrase (<name>.pem, <name>-plain.key), unless
# they exist: apart from the others, with TAK Server's own script and CA, so an installation made
# before this certificate existed gets it too. Usage: make_client_cert <name> <what it is for>
make_client_cert() {
  [ ! -f "$DATA_DIR/tak/certs/$1-plain.key" ] || return 0
  log "Generating $2"
  if ! docker run --rm -i -u 0 --entrypoint bash -w /opt/tak/certs \
      -v "$DATA_DIR/tak/certs:/opt/tak/certs/files" \
      -e NAME="$1" -e CAPASS="$TAK_CERT_PASSWORD" -e PASS="$TAK_CERT_PASSWORD" \
      -e STATE=XX -e CITY=TAK -e ORGANIZATIONAL_UNIT=TeamTAK \
      "$TAK_IMAGE" -s > "$DATA_DIR/certs.log" 2>&1 <<'CERTEOF'
set -euo pipefail
./makeCert.sh client "$NAME"
cd files
openssl pkcs8 -topk8 -nocrypt -in "$NAME.key" -passin "pass:$PASS" -out "$NAME-plain.key"
openssl x509 -in "$NAME.pem" -noout -subject -enddate | tr '\n' ' '
CERTEOF
  then
    tail -n 30 "$DATA_DIR/certs.log" >&2
    die "certificate generation failed"
  fi
  info "$(tail -n 1 "$DATA_DIR/certs.log")"
  rm -f "$DATA_DIR/certs.log"
}

# The certificate Caddy presents to TAK Server for the administration pages.
make_client_cert "$TAK_ADMIN_UI_CERT_NAME" "the certificate of TAK Server's administration pages"
# The platform watches its expiry: the certificate alone, never the key.
cp "$DATA_DIR/tak/certs/$TAK_ADMIN_UI_CERT_NAME.pem" "$DATA_DIR/app/tak/admin-ui-cert.pem"
# Read by Caddy only: its own copy, like the platform's above.
mkdir -p "$DEPLOY_DIR/$ADMIN_UI_CADDY_DIR"
chmod 700 "$DEPLOY_DIR/$ADMIN_UI_CADDY_DIR"
cp "$DATA_DIR/tak/certs/$INT_CA_NAME.pem" "$DEPLOY_DIR/$ADMIN_UI_CADDY_DIR/ca-chain.pem"
cp "$DATA_DIR/tak/certs/$TAK_ADMIN_UI_CERT_NAME.pem" "$DEPLOY_DIR/$ADMIN_UI_CADDY_DIR/cert.pem"
cp "$DATA_DIR/tak/certs/$TAK_ADMIN_UI_CERT_NAME-plain.key" "$DEPLOY_DIR/$ADMIN_UI_CADDY_DIR/key.pem"
chmod 600 "$DEPLOY_DIR/$ADMIN_UI_CADDY_DIR/key.pem"
if cloudtak_on "$CLOUDTAK"; then
  # The certificate CloudTAK presents to TAK Server: the platform gives it to CloudTAK with the
  # rest of its configuration. And the CA, for CloudTAK to check TAK Server's own.
  make_client_cert "$CLOUDTAK_CERT_NAME" "CloudTAK's certificate for TAK Server"
  cp "$DATA_DIR/tak/certs/$CLOUDTAK_CERT_NAME.pem" "$DATA_DIR/app/tak/cloudtak-cert.pem"
  cp "$DATA_DIR/tak/certs/$CLOUDTAK_CERT_NAME-plain.key" "$DATA_DIR/app/tak/cloudtak-key.pem"
  mkdir -p "$DATA_DIR/cloudtak"
  cp "$DATA_DIR/tak/certs/$INT_CA_NAME.pem" "$DATA_DIR/cloudtak/ca-chain.pem"
  chmod 644 "$DATA_DIR/cloudtak/ca-chain.pem"
fi

# ----------------------------------------------------------------------------- TAK Server configuration

log "TAK Server configuration"
# Provided before the first start: three of TAK Server's processes each create it when it
# is missing, and the one that loses the race dies (phase 0 report, section 11).
if [ ! -f "$DATA_DIR/tak/TAKIgniteConfig.xml" ]; then
  docker run --rm --entrypoint cat "$TAK_IMAGE" /opt/tak/TAKIgniteConfig.example.xml > "$DATA_DIR/tak/TAKIgniteConfig.xml"
fi
# Starts empty; grant_admin_certificates fills it. Kept here so the administrator role of the
# platform's certificate survives a re-creation of the container.
if [ ! -f "$DATA_DIR/tak/UserAuthenticationFile.xml" ]; then
  printf '%s\n' '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>' \
    '<UserAuthenticationFile xmlns="http://bbn.com/marti/xml/bindings"/>' > "$DATA_DIR/tak/UserAuthenticationFile.xml"
fi
render_core_config
fix_ownership
info "CoreConfig.xml rendered (client certificates valid $CERT_VALIDITY_DAYS days)"

# ----------------------------------------------------------------------------- platform image

# In production the build cache is emptied at the end: a build starts from nothing, and takes
# several minutes. A run that only applies a setting must not pay for it, so images already built
# from this very commit are kept. Both carry the commit as a label (docker-compose.yml).
export BUILD_REVISION="$(build_revision)"
if [ -n "$BUILD_REVISION" ] \
  && [ "$(image_revision "teamtak/app:$TEAMTAK_VERSION")" = "$BUILD_REVISION" ] \
  && [ "$(image_revision "teamtak/agent:$TEAMTAK_VERSION")" = "$BUILD_REVISION" ]; then
  log "Platform and agent images"
  info "already built: teamtak/app:$TEAMTAK_VERSION, teamtak/agent:$TEAMTAK_VERSION"
else
  log "Building the platform and agent images (several minutes)"
  compose build app agent > "$DATA_DIR/build-app.log" 2>&1 || { tail -n 40 "$DATA_DIR/build-app.log" >&2; die "could not build the platform images"; }
  rm -f "$DATA_DIR/build-app.log"
  info "teamtak/app:$TEAMTAK_VERSION and teamtak/agent:$TEAMTAK_VERSION built"
fi

# TAK Server reads CoreConfig.xml only when it starts. Compose re-creates its container when
# the image or the environment changed, not when that file did: a TAK Server already running,
# and left as it is by Compose, must be restarted to load a new CoreConfig.xml.
tak_running=""
if [ "$CORE_CONFIG_CHANGED" = true ]; then
  tak_id="$(svc_container takserver)"
  if [ -n "$tak_id" ] && [ "$(docker inspect -f '{{.State.Running}}' "$tak_id" 2>/dev/null)" = true ]; then
    tak_running="$tak_id"
  fi
fi

# Caddy, the video server and CloudTAK's file store read settings mounted as single files: one put
# in its place by an update stays unseen by a running container, which Compose leaves as it is
# (same image, same settings). It is restarted when it has not read this checkout's file.
#
# On Linux, what it sees is read through its own file system, /proc/<pid>/root. docker cp does not
# say: it follows the mount to the file of the machine, the new one, and finds no difference (1.5.2
# did that, and left the video server on its previous settings).
#
# Elsewhere (Docker Desktop or OrbStack on a Mac) the container is not a process of this machine:
# the dates tell. Its service read the file when the container started, so a file written since is
# one it has not read. At worst, one written again as it was costs a restart of a few seconds.
reads_current_file() { # <container> <path of the file in it> <the file of this checkout>
  if [ "$(uname -s)" = Linux ]; then
    cat "/proc/$(docker inspect -f '{{.State.Pid}}' "$1")/root$2" 2>/dev/null | cmp -s - "$3"
  else
    local started mark newer=0
    # 2026-12-15T11:16:09.617762402Z, as touch -t takes it: 202612151116.09
    started="$(docker inspect -f '{{.State.StartedAt}}' "$1" | sed -E 's/^(.{4})-(..)-(..)T(..):(..):(..).*$/\1\2\3\4\5.\6/')"
    mark="$(mktemp)"
    TZ=UTC0 touch -t "$started" "$mark" && [ ! "$3" -nt "$mark" ] || newer=1
    rm -f "$mark"
    return "$newer"
  fi
}
# The running container of a service that reads an older version of one of its files; empty when
# there is none. A file the container does not have at all comes with its next creation, by
# Compose. Usage: outdated_container <service> <path in the container>=<file under deploy/>...
outdated_container() {
  local id pair
  id="$(svc_container "$1")"
  [ -n "$id" ] && [ "$(docker inspect -f '{{.State.Running}}' "$id" 2>/dev/null)" = true ] || return 0
  shift
  for pair in "$@"; do
    docker inspect -f '{{range .Mounts}}{{.Destination}} {{end}}' "$id" | tr ' ' '\n' | grep -qx "${pair%%=*}" || continue
    if ! reads_current_file "$id" "${pair%%=*}" "$DEPLOY_DIR/${pair#*=}"; then
      printf '%s' "$id"
      return 0
    fi
  done
}
mediamtx_running="$(outdated_container mediamtx /mediamtx.yml=mediamtx/mediamtx.yml)"
caddy_running="$(outdated_container caddy "/etc/caddy/Caddyfile=caddy/Caddyfile.$MODE" \
  /etc/caddy/tak-admin.caddy=caddy/tak-admin.caddy /etc/caddy/cloudtak.caddy=caddy/cloudtak.caddy)"
cloudtak_store_running="$(outdated_container cloudtak-store /etc/garage.toml=cloudtak/garage.toml)"

# From here on, CloudTAK added by this run stays.
trap - EXIT

if [ "$NO_START" = 1 ]; then
  log "Prepared. Start with: cd deploy && docker compose up -d"
  [ -z "$tak_running" ] || info "TAK Server still runs the previous CoreConfig.xml: also run docker compose restart takserver"
  [ -z "$mediamtx_running" ] || info "The video server still runs the previous mediamtx.yml: also run docker compose restart mediamtx"
  [ -z "$caddy_running" ] || info "Caddy still runs its previous settings: also run docker compose restart caddy"
  [ -z "$cloudtak_store_running" ] || info "CloudTAK's file store still runs its previous settings: also run docker compose restart cloudtak-store"
  exit 0
fi

# ----------------------------------------------------------------------------- start

log "Starting the stack"
# The images the stack runs before it is brought up to date: those it runs no longer are
# removed at the end.
images_before="$(stack_image_ids)"
# 8443 of the machine passes from Caddy (TAK Server's administration pages, 1.0.7 and older) to
# TAK Server's API. Compose re-creates both, in no set order: Caddy lets the port go first, so
# that Docker does not refuse it to TAK Server.
caddy_id="$(svc_container caddy)"
if [ -n "$caddy_id" ] && docker port "$caddy_id" 2>/dev/null | grep -q ":$TAK_API_PORT\$"; then
  info "port $TAK_API_PORT goes from TAK Server's administration pages to TAK Server's API (TAK clients' channels)"
  compose up -d --no-deps caddy 2>&1 | grep -v -E '^\s*$' | sed 's/^/   /' || true
fi
compose up -d --remove-orphans 2>&1 | grep -v -E '^\s*$' | sed 's/^/   /' || true
if [ -n "$tak_running" ] && [ "$(svc_container takserver)" = "$tak_running" ]; then
  info "CoreConfig.xml changed: restarting TAK Server to load it (clients disconnected for about a minute)"
  docker restart --time 30 "$tak_running" > /dev/null
fi
if [ -n "$mediamtx_running" ] && [ "$(svc_container mediamtx)" = "$mediamtx_running" ]; then
  info "mediamtx.yml changed: restarting the video server to load it (video devices reconnect)"
  docker restart --time 10 "$mediamtx_running" > /dev/null
fi
if [ -n "$caddy_running" ] && [ "$(svc_container caddy)" = "$caddy_running" ]; then
  info "Caddy's settings changed: restarting it to load them (a few seconds)"
  docker restart --time 10 "$caddy_running" > /dev/null
fi
if [ -n "$cloudtak_store_running" ] && [ "$(svc_container cloudtak-store)" = "$cloudtak_store_running" ]; then
  info "the settings of CloudTAK's file store changed: restarting it to load them"
  docker restart --time 10 "$cloudtak_store_running" > /dev/null
fi

# At every start, existing installations included: the directory's image applies its own files
# only when its volumes are first created.
info "lifting the directory's 500-entry search limit for the platform and TAK Server"
wait_healthy openldap 120 || { compose logs --tail 40 openldap >&2; die "the directory did not become healthy"; }
sed "s|\${LDAP_INIT_ORG_DN}|$LDAP_BASE_DN|g" "$DEPLOY_DIR/ldap/service_limits.ldif" \
  | svc_exec openldap ldapmodify -Q -Y EXTERNAL -H ldapi:/// > "$DATA_DIR/ldap-limits.log" 2>&1 \
  || { sed 's/^/   /' "$DATA_DIR/ldap-limits.log" >&2; die "could not set the directory's search limits"; }
rm -f "$DATA_DIR/ldap-limits.log"

info "waiting for TAK Server (about a minute)"
wait_healthy takserver 420 || { compose logs --tail 40 takserver >&2; die "TAK Server did not become healthy"; }
log "Declaring the platform's certificates as TAK Server administrators"
grant_admin_certificates

info "waiting for the platform"
wait_healthy app 120 || { compose logs --tail 40 app >&2; die "the platform did not become healthy"; }
# The platform works without the agent, with a dashboard that says so: a warning, not a failure.
wait_healthy agent 60 || info "WARNING: the host agent is not healthy; monitoring, backups and restarts from the web UI need it. See: cd deploy && docker compose logs agent"

if [ "${TAK_ENROLL_LETSENCRYPT:-false}" = true ]; then
  log "Let's Encrypt certificate for the enrollment port (8446)"
  "$DEPLOY_DIR/scripts/sync-letsencrypt.sh" --wait 180 || info "WARNING: not done yet; the platform asks the agent again every day, or use \"Hand over now\" in the administration once Caddy has its certificate"
  # Installations made before phase 3 had a cron job for this; the agent does it now.
  rm -f /etc/cron.d/teamtak-letsencrypt 2>/dev/null || true
fi

log "Checking that the platform reaches the directory and TAK Server"
# TAK Server's API can take a little longer than its healthcheck to accept the platform's
# certificate: try for two minutes before giving up.
ready=0
for _ in $(seq 1 24); do
  if compose exec -T app teamtak status > "$DATA_DIR/status.log" 2>&1; then ready=1; break; fi
  sleep 5
done
sed 's/^/   /' "$DATA_DIR/status.log"; rm -f "$DATA_DIR/status.log"
[ "$ready" = 1 ] || die "the platform cannot reach the directory or TAK Server; see: cd deploy && docker compose logs app takserver"

# CloudTAK is an extra: TeamTAK works without it, and the platform goes on trying. Warnings only.
if cloudtak_on "$CLOUDTAK"; then
  log "CloudTAK"
  info "waiting for CloudTAK, which the platform configures by itself"
  ready=0
  if wait_healthy cloudtak 300; then
    for _ in $(seq 1 36); do
      # Read whole before it is searched: grep -q would stop reading, and break the command.
      state="$(compose exec -T app teamtak status 2>/dev/null || true)"
      if printf '%s\n' "$state" | grep '^CloudTAK: *ok' > /dev/null; then ready=1; break; fi
      sleep 5
    done
  fi
  if [ "$ready" = 1 ]; then info "configured: $CLOUDTAK_URL"
  else info "WARNING: not ready yet; the administration (monitoring) says why. See: cd deploy && docker compose logs app cloudtak"; fi
  # Browsers must find it: a name of its own, which somebody has to declare.
  if [ "$MODE" = production ] && command -v getent > /dev/null; then
    addresses="$(getent ahosts "$CLOUDTAK_HOST" | awk '{print $1}' | sort -u || true)"
    if [ -z "$addresses" ]; then
      info "WARNING: $CLOUDTAK_HOST does not exist yet: add a DNS record for it, pointing to this server like $PUBLIC_HOST. Caddy then gets its certificate by itself, within a few minutes."
    elif [ -z "$(getent ahosts "$PUBLIC_HOST" | awk '{print $1}' | sort -u | grep -Fx "$addresses" || true)" ]; then
      info "WARNING: $CLOUDTAK_HOST ($(printf '%s' "$addresses" | paste -s -d ' ' -)) does not point where $PUBLIC_HOST does: check its DNS record."
    fi
  fi
fi

if [ -n "${ADMIN_EMAIL:-}" ]; then
  log "Administrator"
  compose exec -T app teamtak grant-admin "$ADMIN_EMAIL"
fi

# What the update left behind, now that the containers were replaced and are healthy: the
# platform and agent images of other versions (and the "local" tag of installations made
# before the images carried the version), TAK Server's except the previous version, and the
# images the stack ran before and runs no longer (deploy/scripts/lib.sh).
remove_old_images "$images_before"
# The build cache goes after them, with the layers only they still held. Not in local mode, where
# the code being developed is built again and again, next to other projects.
[ "$MODE" != production ] || empty_build_cache

log "TeamTAK $TEAMTAK_VERSION is running"
info "Web:               $PUBLIC_URL"
info "TAK clients:       $(client_ports_text "$TAK_CLIENT_PORTS") (TLS)   enrollment: $PUBLIC_HOST:8446   API (channels): $PUBLIC_HOST:$TAK_API_PORT"
info "TAK Server admin:  $(admin_text "$TAK_ADMIN_PORT")"
info "Video server:      $(video_text)"
info "CloudTAK:          $(cloudtak_text)"
if [ "$MODE" = local ]; then
  info "Mail catcher:      http://localhost:${MAILPIT_PORT:-8025} (login codes arrive here)"
fi
info "Backups:           deploy/backups/ (daily, set in the administration); restore: deploy/scripts/restore.sh"
info "Stop:              cd deploy && docker compose down      (start again: docker compose up -d)"
info "Rescue admin code: cd deploy && docker compose exec app teamtak grant-admin <email>"
