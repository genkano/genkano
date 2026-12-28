#!/bin/sh
# Essaie l'installateur de bout en bout : installation, mise à jour, retour en arrière, retrait.
# À lancer en root sur une machine jetable : tout Rusty Home y est effacé à la fin.
set -eu

[ $# -eq 1 ] || { echo "Usage : installer/test.sh ARCHIVE" >&2; exit 2; }
[ ! -e /opt/rusty-home ] || { echo "Rusty Home est déjà installé sur cette machine." >&2; exit 1; }
archive=$1
control=/usr/local/bin/rusty-homectl
url=https://127.0.0.1:8420/api/v1
case $(uname -s) in
    Darwin) data=/usr/local/var/rusty-home ;;
    *) data=/var/lib/rusty-home ;;
esac
work=$(mktemp -d)
# Sous macOS, Homebrew lit les archives avec un autre compte que root.
chmod 755 "$work"
trap 'rm -rf "$work"' EXIT

title() { printf '\n######## %s\n' "$*"; }
fail() { echo "ÉCHEC : $*" >&2; exit 1; }
api() { curl -ks --noproxy '*' --max-time 10 "$@"; }
expect() { case $2 in *"$1"*) ;; *) fail "« $1 » attendu, reçu : $2" ;; esac; }
# repack VERSION : prépare une autre archive à partir du dossier « rusty-home ».
repack() {
    echo "$1" >"$work/rusty-home/VERSION"
    tar -czf "$work/$1.tar.gz" -C "$work" rusty-home
}

tar -xzf "$archive" -C "$work"
install=$work/rusty-home/install.sh

title "Vérification sans rien changer"
sh "$install" verifier --archive "$archive"
[ ! -e /opt/rusty-home ] || fail "« verifier » a changé la machine"

title "Installation"
sh "$install" installer --archive "$archive" --oui
[ -x "$control" ] || fail "commande rusty-homectl absente"
status=$("$control" etat)
expect "rusty-home en marche" "$status"
expect "rusty-home-mqtt en marche" "$status"
expect "rusty-home-zigbee arrêté" "$status"

title "Courtier et premier compte"
tries=0
until "$control" journal | grep -q "connecté au courtier MQTT"; do
    tries=$((tries + 1))
    [ "$tries" -lt 20 ] || fail "le serveur ne joint pas le courtier"
    sleep 1
done
code=$("$control" code)
[ -n "$code" ] || fail "code absent"
! "$control" journal | grep -q "$code" || fail "le code est dans le journal"
expect setup "$(api "$url/session")"
answer=$(api -o /dev/null -w '%{http_code}' -H 'Content-Type: application/json' \
    -d "{\"code\":\"$code\",\"name\":\"Essai\",\"password\":\"mot de passe\"}" "$url/setup")
expect 20 "$answer"
expect signed_out "$(api "$url/session")"

title "Clé Zigbee"
# Un port qui n'est pas une clé : Zigbee2MQTT doit démarrer et le dire.
"$control" coordinateur /dev/null --adaptateur zstack
! "$control" journal rusty-home-mqtt | grep -iE "warning|error" || fail "le courtier se plaint"
tries=0
until "$control" journal rusty-home-zigbee | grep -q "Starting Zigbee2MQTT" &&
    ! grep -q "network_key: GENERATE" "$data/zigbee/configuration.yaml"; do
    tries=$((tries + 1))
    [ "$tries" -lt 40 ] || { "$control" journal rusty-home-zigbee; fail "Zigbee2MQTT ne démarre pas"; }
    sleep 1
done

title "Mise à jour"
repack 9.0.0
"$control" mettre-a-jour --archive "$work/9.0.0.tar.gz"
expect "Rusty Home 9.0.0" "$("$control" etat)"
expect signed_out "$(api "$url/session")"
# Zigbee2MQTT n'est copié que s'il a fallu l'arrêter.
for copy in "$data"/sauvegardes/*; do
    [ -d "$copy/serveur" ] || fail "sauvegarde absente"
    [ ! -d "$copy/zigbee" ] || fail "Zigbee2MQTT a été arrêté pour rien"
done

title "Mise à jour qui échoue"
cat >"$work/rusty-home/rusty-home" <<'EOF'
#!/bin/sh
[ "$1" != --version ] || exit 0
echo abîmé >"$PWD/rusty-home.db"
exit 1
EOF
repack 9.9.9
! "$control" mettre-a-jour --archive "$work/9.9.9.tar.gz" || fail "la version abîmée est acceptée"
expect "Rusty Home 9.0.0" "$("$control" etat)"
expect signed_out "$(api "$url/session")"

title "Nouveaux réglages"
"$control" installer --adresse 127.0.0.1:8421
expect signed_out "$(api http://127.0.0.1:8421/api/v1/session)"
"$control" redemarrer

title "Retrait, retour, puis effacement"
"$control" desinstaller --oui
[ ! -e /opt/rusty-home ] && [ ! -e "$control" ] || fail "il reste des fichiers"
[ -f "$data/serveur/rusty-home.db" ] || fail "les données ont disparu"
sh "$install" installer --archive "$archive" --oui
expect signed_out "$(api http://127.0.0.1:8421/api/v1/session)"
"$control" desinstaller --purger --oui
[ ! -e "$data" ] || fail "il reste des données"

title "Tout fonctionne"
