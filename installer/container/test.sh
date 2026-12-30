#!/bin/sh
# Essaie l'exemple compose.yaml avec l'image locale ghcr.io/vtalbot/rusty-home:essai.
# Tout se passe dans le projet Docker « rusty-home-essai », effacé à la fin.
set -eu

export COMPOSE_PROJECT_NAME=rusty-home-essai COORDINATOR=/dev/null ADAPTER=ember VERSION=essai
jar=$(mktemp)
compose() { docker compose --file "$(dirname "$0")/compose.yaml" "$@"; }
finish() {
    result=$?
    [ "$result" = 0 ] || compose logs || true
    compose down --volumes >/dev/null 2>&1 || true
    rm -f "$jar"
    exit "$result"
}
trap finish EXIT
fail() { echo "Échec : $1" >&2; exit 1; }
call() {
    method=$1 path=$2
    shift 2
    curl -sSk --noproxy localhost --fail-with-body -b "$jar" -c "$jar" -X "$method" "https://localhost:8420/api/v1/$path" \
        -H 'Content-Type: application/json' "$@"
}
wait_for() {
    tries=0
    until "$@" >/dev/null 2>&1; do
        tries=$((tries + 1))
        [ "$tries" -lt 60 ] || fail "toujours pas : $*"
        sleep 0.5
    done
}

echo "Premier démarrage"
compose up --detach --wait rusty-home >/dev/null 2>&1 || fail "la maison ne démarre pas"
connected() { compose logs rusty-home | grep -q "connecté au courtier MQTT"; }
wait_for connected
code=$(compose logs rusty-home | sed -n "s/.*ce code dans l'interface : //p")
account='"name":"Essai","password":"une phrase d essai"'
call POST setup -d "{\"code\":\"$code\",$account}" >/dev/null

echo "Sauvegarde, puis restauration"
call PUT place -d '{"latitude":45.5,"longitude":-73.6,"time_zone":"America/Toronto"}' >/dev/null
call POST backups >/dev/null
backup=$(call GET backups | sed 's/.*"id":"\([^"]*\)".*/\1/')
call PUT place -d '{"latitude":10,"longitude":10,"time_zone":"UTC"}' >/dev/null
call POST "backups/$backup/restore" >/dev/null
restored() { call GET place | grep -q '45.5'; }
# La copie ne contient pas la session ouverte.
log_in() { rm -f "$jar" && call POST session -d "{$account}"; }
back() { log_in && restored; }
wait_for back

echo "Nouvelle version"
compose up --detach --wait --force-recreate rusty-home >/dev/null 2>&1 || fail "la maison ne redémarre pas"
log_in >/dev/null || fail "le compte est perdu"
restored || fail "le lieu est perdu"

echo "Arrêt"
start=$(date +%s)
compose stop rusty-home >/dev/null 2>&1
[ $(($(date +%s) - start)) -lt 5 ] || fail "l'arrêt est trop lent"
echo "Image vérifiée"
