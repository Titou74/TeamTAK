#!/usr/bin/env bash
# Tries the directory's image (deploy/ldap) on throwaway containers, without a running stack.
#
#   scripts/test-directory.sh                a new directory, its rights, a crash, an export
#   scripts/test-directory.sh --from-stack   the same, and first a COPY of the running stack's
#                                            directory: every entry must be read as before
#
# The running stack is only read. The containers and volumes made here are named
# teamtak-dirtest-* and removed at the end.
set -euo pipefail
cd "$(dirname "$0")/.."

IMAGE=teamtak/openldap:dirtest NAME=teamtak-dirtest-$$ FROM_STACK=0 FAILED=0
case "${1:-}" in --from-stack) FROM_STACK=1 ;; "") ;; *) sed -n '2,10p' "$0"; exit 1 ;; esac
WORK="$(mktemp -d "${TMPDIR:-/tmp}/teamtak-dirtest.XXXXXX")"
cleanup() {
  docker rm -f "$NAME" > /dev/null 2>&1 || true
  docker volume rm "$NAME" > /dev/null 2>&1 || true
  docker image rm "$IMAGE" > /dev/null 2>&1 || true
  rm -rf "$WORK"
}
trap cleanup EXIT

setting() { sed -n "s/^$1=//p" deploy/.env | tail -n 1; }
export LDAP_BASE_DN=dc=example,dc=test LDAP_ROOT_PW=root-try-0001 LDAP_TAKSERVER_PW=tak-try-00001 LDAP_MANAGER_PW=manager-try-01
if [ "$FROM_STACK" = 1 ]; then
  [ -f deploy/.env ] || { echo "deploy/.env is missing" >&2; exit 1; }
  for name in LDAP_BASE_DN LDAP_ROOT_PW LDAP_TAKSERVER_PW LDAP_MANAGER_PW; do export "$name=$(setting $name)"; done
fi
BASE="$LDAP_BASE_DN" PLATFORM="cn=teamtak,ou=Services,$LDAP_BASE_DN" TAKSERVER="cn=takserver,ou=Services,$LDAP_BASE_DN"

check() { # what, got, wanted
  if [ "$2" = "$3" ]; then echo "ok      $1"; else echo "FAILED  $1: got \"$2\", wanted \"$3\""; FAILED=1; fi
}
same() { # what, file, file
  if cmp -s "$2" "$3"; then echo "ok      $1 ($(wc -l < "$3" | tr -d ' ') lines)"
  else echo "FAILED  $1"; diff "$2" "$3" | cut -c1-160 | head -n 10 || true; FAILED=1; fi
}
OPTIONS="-e LDAP_BASE_DN -e LDAP_ROOT_PW -e LDAP_TAKSERVER_PW -e LDAP_MANAGER_PW -v $NAME:/var/lib/ldap"
wait_up() {
  for _ in $(seq 60); do
    docker exec "$NAME" ldapsearch -x -H ldap://localhost:389 -b '' -s base namingContexts > /dev/null 2>&1 && return 0
    sleep 0.5
  done
  docker logs --tail 20 "$NAME" >&2; echo "the directory does not start" >&2; exit 1
}
# shellcheck disable=SC2086
start() { docker run -d --name "$NAME" $OPTIONS "$IMAGE" > /dev/null; wait_up; }
stop() { docker stop "$NAME" > /dev/null; docker rm "$NAME" > /dev/null; }
# shellcheck disable=SC2086
load() { docker run --rm $OPTIONS -v "$1:/export.ldif:ro" "$IMAGE" load /export.ldif; }
search_in() { local in="$1" who="$2" pw="$3"; shift 3; docker exec "$in" ldapsearch -LLL -o ldif-wrap=no -x -H ldap://localhost:389 -D "$who" -w "$pw" "$@"; }
search() { search_in "$NAME" "$@"; }
write_as() { docker exec -i "$NAME" ldapmodify -x -H ldap://localhost:389 -D "$1" -w "$2" > /dev/null 2>&1; }
code() { "$@" > /dev/null 2>&1 && echo 0 || echo $?; }
entries() { grep -c '^dn:' || true; }
export_of() { docker exec "$1" slapcat -n 1 -s "$BASE" -o ldif-wrap=no 2> /dev/null; }
# Everything the platform and TAK Server read, and searches through the indexes.
view() { # container, folder
  local name
  mkdir -p "$2"
  export_of "$1" > "$2/export"
  search_in "$1" "$PLATFORM" "$LDAP_MANAGER_PW" -b "ou=People,$BASE" '(uid=*)' '*' '+' > "$2/people"
  search_in "$1" "$PLATFORM" "$LDAP_MANAGER_PW" -b "ou=Group,$BASE" '(objectClass=groupOfNames)' '*' '+' > "$2/groups"
  search_in "$1" "$TAKSERVER" "$LDAP_TAKSERVER_PW" -b "ou=People,$BASE" '(uid=*)' uid memberOf > "$2/takserver"
  : > "$2/indexed"
  for name in $(sed -n 's/^uid: //p' "$2/takserver" | awk 'NR % 50 == 1'); do
    search_in "$1" "$PLATFORM" "$LDAP_MANAGER_PW" -b "$BASE" "(|(uid=$name)(member=uid=$name,ou=People,$BASE))" 1.1 >> "$2/indexed"
  done
}

echo "Building the image"
docker build -q -t "$IMAGE" deploy/ldap > /dev/null

if [ "$FROM_STACK" = 1 ]; then
  echo "A copy of the running stack's directory"
  live="$(cd deploy && docker compose ps -q openldap)"
  [ -n "$live" ] || { echo "the stack's openldap is not running" >&2; exit 1; }
  volume="$(docker inspect --format '{{range .Mounts}}{{if eq .Destination "/var/lib/ldap"}}{{.Name}}{{end}}{{end}}' "$live")"
  view "$live" "$WORK/live"
  docker run --rm -v "$volume:/from:ro" -v "$NAME:/to" --entrypoint bash "$IMAGE" -c 'cp -a /from/. /to/'
  start
  view "$NAME" "$WORK/copy"
  for part in export people groups takserver indexed; do same "$part as in the running directory" "$WORK/live/$part" "$WORK/copy/$part"; done
  check "every entry is valid (slapschema)" "$(docker exec "$NAME" slapschema -n 1 2>&1 | grep -c . || true)" 0
  stop
  docker volume rm "$NAME" > /dev/null
fi

echo "A new directory"
start
check "its entries" "$(export_of "$NAME" | entries)" 8
user="uid=try,ou=People,$BASE" other="uid=other,ou=People,$BASE" group="cn=try-group,ou=Group,$BASE"
check "the platform adds two users and a group" "$(printf 'dn: %s\nchangetype: add\nobjectClass: inetOrgPerson\nuid: try\ncn: try\nsn: t\nuserPassword: first-password\n\ndn: %s\nchangetype: add\nobjectClass: inetOrgPerson\nuid: other\ncn: other\nsn: t\nuserPassword: other-password\n\ndn: %s\nchangetype: add\nobjectClass: groupOfNames\ncn: try-group\nmember: %s\nmember: %s\n' "$user" "$other" "$group" "$user" "$other" | code write_as "$PLATFORM" "$LDAP_MANAGER_PW")" 0
check "TAK Server reads a user's groups" "$(search "$TAKSERVER" "$LDAP_TAKSERVER_PW" -b "$user" memberOf | sed -n 's/^memberOf: //p')" "$group"
check "TAK Server cannot write" "$(printf 'dn: %s\nchangetype: delete\n' "$user" | code write_as "$TAKSERVER" "$LDAP_TAKSERVER_PW")" 50
check "a user reads their own entry" "$(search "$user" first-password -b "$user" 1.1 | entries)" 1
check "and no other" "$(search "$user" first-password -b "$other" 1.1 2> /dev/null | entries)" 0
check "a wrong password is refused" "$(code search "$user" wrong-password -b "$user" 1.1)" 49
check "passwords are hashed" "$(export_of "$NAME" | sed -n '/^dn: uid=try,/,/^$/s/^userPassword:: //p' | openssl base64 -d -A | cut -c1-17)" '{ARGON2}$argon2id'
check "the platform changes a password" "$(printf 'dn: %s\nchangetype: modify\nreplace: userPassword\nuserPassword: second-password\n' "$user" | code write_as "$PLATFORM" "$LDAP_MANAGER_PW")" 0
check "the former one is refused" "$(code search "$user" first-password -b "$user" 1.1)" 49
check "the new one is accepted" "$(code search "$user" second-password -b "$user" 1.1)" 0
docker kill -s KILL "$NAME" > /dev/null
docker start "$NAME" > /dev/null
wait_up
check "nothing is lost in a crash" "$(export_of "$NAME" | entries)" 11
check "a deleted user leaves the groups" "$(printf 'dn: %s\nchangetype: delete\n' "$user" | code write_as "$PLATFORM" "$LDAP_MANAGER_PW") $(search "$PLATFORM" "$LDAP_MANAGER_PW" -b "$group" member | grep -c '^member:' || true)" "0 1"

echo "An export loaded in its place"
export_of "$NAME" > "$WORK/before.ldif"
printf 'dn: not-an-entry\n' > "$WORK/broken.ldif"
chmod 755 "$WORK"
chmod 644 "$WORK"/*.ldif
stop
check "a broken export is refused" "$(code load "$WORK/broken.ldif")" 1
start
export_of "$NAME" > "$WORK/kept.ldif"
same "and leaves the directory as it was" "$WORK/before.ldif" "$WORK/kept.ldif"
stop
docker volume rm "$NAME" > /dev/null
load "$WORK/before.ldif" > /dev/null
start
export_of "$NAME" > "$WORK/loaded.ldif"
same "a good one is loaded whole in an empty volume" "$WORK/before.ldif" "$WORK/loaded.ldif"
stop

[ "$FAILED" = 0 ] && echo "All good." || { echo "Some checks failed." >&2; exit 1; }
