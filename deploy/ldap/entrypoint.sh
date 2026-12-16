#!/bin/bash
# Starts the directory.
#
#   teamtak-directory serve         what the container runs
#   teamtak-directory load <ldif>   replaces the content with an export (deploy/scripts/restore.sh);
#                                   the directory must be stopped
#
# The volume holds the data and nothing else. The configuration (schema, rights, overlays,
# limits) is written again from config.ldif at every start, so that all installations have the
# one of their release whatever they were first installed with. The data is only created when
# there is none: an existing data.mdb is opened as it is.
set -euo pipefail
umask 077

readonly TEMPLATES=/usr/local/share/teamtak
readonly CONFIG=/etc/ldap/slapd.d
readonly DATA=/var/lib/ldap

say() { printf 'teamtak-directory: %s\n' "$*"; }
die() { say "ERROR: $*" >&2; exit 1; }
as_openldap() { setpriv --reuid openldap --regid openldap --clear-groups "$@"; }
# Through a pipe: a password given as an argument shows in the list of processes.
hash_password() { slappasswd -o module-load=argon2 -h '{ARGON2}' -T <(printf '%s' "$1"); }

# Writes the configuration of a directory whose data is in $2 into the folder $1.
write_config() {
  local text
  text="$(cat "$TEMPLATES/config.ldif")"
  text="${text//@BASE_DN@/"$LDAP_BASE_DN"}"
  text="${text//@DATA_DIR@/"$2"}"
  text="${text//@ROOT_PW@/"$(hash_password "$LDAP_ROOT_PW")"}"
  rm -rf "$1"
  install -d -o openldap -g openldap -m 0700 "$1"
  as_openldap slapadd -n 0 -F "$1" <<< "$text" || die "the configuration is not valid"
}

# Puts a database made of the LDIF file $1 in place of the current one, if any. Built aside and
# moved at the end: interrupted, it leaves the current one (or none) and not half of the new one.
# The other arguments go to slapadd: -q loads thousands of entries at once instead of one by one,
# and leaves a sparse file that Docker counts as 1 GB (olcDbMaxSize).
load_data() {
  local ldif="$1" new="$DATA/.new" config
  shift
  config="$(mktemp -d)"
  chmod 711 "$config"
  rm -rf "$new"
  install -d -o openldap -g openldap -m 0700 "$new"
  write_config "$config/slapd.d" "$new"
  as_openldap slapadd -n 1 "$@" -F "$config/slapd.d" < "$ldif" || { rm -rf "$new" "$config"; die "the entries could not be loaded"; }
  sync "$new/data.mdb"
  rm -f "$DATA/lock.mdb"
  mv -f "$new/data.mdb" "$DATA/data.mdb"
  rm -rf "$new" "$config"
}

# The entries of an empty directory.
first_entries() {
  local text name
  # dc=teamtak,dc=internal: the top entry carries the attribute dc "teamtak".
  [[ $LDAP_BASE_DN =~ ^[dD][cC]=([^,]+) ]] || die "LDAP_BASE_DN must start with dc="
  name="${BASH_REMATCH[1]}"
  text="$(cat "$TEMPLATES/tree.ldif")"
  text="${text//@BASE_DN@/"$LDAP_BASE_DN"}"
  text="${text//@DC@/"$name"}"
  text="${text//@TAKSERVER_PW@/"$(hash_password "$LDAP_TAKSERVER_PW")"}"
  text="${text//@MANAGER_PW@/"$(hash_password "$LDAP_MANAGER_PW")"}"
  printf '%s\n' "$text"
}

for name in LDAP_BASE_DN LDAP_ROOT_PW LDAP_TAKSERVER_PW LDAP_MANAGER_PW; do
  [ -n "${!name:-}" ] || die "$name is not set"
done
# Only when a file is not the directory's: nothing to do in a volume that is already right.
[ -z "$(find "$DATA" ! \( -user openldap -group openldap \) -print -quit)" ] || chown -R openldap:openldap "$DATA"
install -d -o openldap -g openldap -m 0755 /run/slapd

case "${1:-serve}" in
  load)
    [ -f "${2:-}" ] || die "usage: load <ldif file>"
    load_data "$2" -q
    say "$(grep -c '^dn:' "$2") entries loaded"
    ;;
  serve)
    if [ ! -f "$DATA/data.mdb" ]; then
      say "no data yet: creating the directory $LDAP_BASE_DN"
      entries="$(mktemp)"
      first_entries > "$entries"
      load_data "$entries"
      rm -f "$entries"
    fi
    write_config "$CONFIG" "$DATA"
    unset LDAP_ROOT_PW LDAP_TAKSERVER_PW LDAP_MANAGER_PW
    # slapd reserves memory for every file it may open: without a limit, Docker's default
    # (a million) costs hundreds of MB.
    ulimit -n 1024
    say "starting $(dpkg-query -W -f '${Package} ${Version}' slapd)"
    # -d keeps it in the foreground and logs the connections and the operations.
    exec slapd -d stats -h 'ldap:/// ldapi:///' -u openldap -g openldap -F "$CONFIG"
    ;;
  *) die "unknown command: $1" ;;
esac
