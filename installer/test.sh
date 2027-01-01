#!/bin/sh
# Essaie l'installateur de bout en bout : installation, mise à jour, retour en arrière, retrait.
# À lancer en root sur une machine jetable : tout Genkano y est effacé à la fin.
set -eu

[ $# -eq 1 ] || { echo "Usage : installer/test.sh ARCHIVE" >&2; exit 2; }
[ ! -e /opt/genkano ] && [ ! -e /opt/rusty-home ] || { echo "Genkano est déjà installé sur cette machine." >&2; exit 1; }
archive=$1
control=/usr/local/bin/genkanoctl
url=https://127.0.0.1:8420/api/v1
OLD_RELEASE=vtalbot/rusty-home/releases/download/v0.1.3
case $(uname -s) in
    Darwin) data=/usr/local/var/genkano ;;
    *) data=/var/lib/genkano ;;
esac
work=$(mktemp -d)
# Sous macOS, Homebrew lit les archives avec un autre compte que root.
chmod 755 "$work"
fake=
trap 'rm -rf "$work"; [ -z "$fake" ] || kill "$fake"' EXIT

title() { printf '\n######## %s\n' "$*"; }
fail() { echo "ÉCHEC : $*" >&2; exit 1; }
api() { curl -ks --noproxy '*' --max-time 10 "$@"; }
expect() { case $2 in *"$1"*) ;; *) fail "« $1 » attendu, reçu : $2" ;; esac; }
# repack VERSION : prépare une autre archive à partir du dossier « genkano ».
repack() {
    echo "$1" >"$work/genkano/VERSION"
    tar -czf "$work/$1.tar.gz" -C "$work" genkano rusty-home
}

tar -xzf "$archive" -C "$work"
install=$work/genkano/install.sh

title "Vérification sans rien changer"
sh "$install" check --archive "$archive"
[ ! -e /opt/genkano ] || fail "« check » a changé la machine"

title "Script lu dans un tube"
expect "Usage : genkanoctl" "$(sh -s -- --help <"$install")"
expect "par un tube" "$(sh -s -- stop <"$install" 2>&1 || true)"

title "Installation"
sh "$install" install --archive "$archive" --yes
[ -x "$control" ] || fail "commande genkanoctl absente"
status=$("$control" status)
expect "genkano en marche" "$status"
expect "genkano-mqtt en marche" "$status"
expect "genkano-zigbee arrêté" "$status"

title "Courtier et premier compte"
tries=0
until "$control" logs | grep -q "connecté au courtier MQTT"; do
    tries=$((tries + 1))
    [ "$tries" -lt 20 ] || fail "le serveur ne joint pas le courtier"
    sleep 1
done
code=$("$control" code)
[ -n "$code" ] || fail "code absent"
! "$control" logs | grep -q "$code" || fail "le code est dans le journal"
expect setup "$(api "$url/session")"
answer=$(api -o /dev/null -w '%{http_code}' -H 'Content-Type: application/json' \
    -d "{\"code\":\"$code\",\"name\":\"Essai\",\"password\":\"mot de passe\"}" "$url/setup")
expect 20 "$answer"
expect signed_out "$(api "$url/session")"

title "Copie et restauration"
api -o /dev/null -c "$work/cookies" -H 'Content-Type: application/json' \
    -d '{"name":"Essai","password":"mot de passe"}' "$url/session"
expect 201 "$(api -o /dev/null -w '%{http_code}' -b "$work/cookies" -X POST "$url/backups")"
id=$(api -b "$work/cookies" "$url/backups" | sed 's/.*"id":"\([^"]*\)".*/\1/')
[ -f "$data/copies/$id.db" ] || fail "copie absente"
expect 202 "$(api -o /dev/null -w '%{http_code}' -b "$work/cookies" -X POST "$url/backups/$id/restore")"
tries=0
# Les sessions sont fermées quand la copie est en place.
until api -b "$work/cookies" "$url/session" | grep -q signed_out; do
    tries=$((tries + 1))
    [ "$tries" -lt 20 ] || fail "le serveur ne revient pas après une restauration"
    sleep 1
done
expect "genkano en marche" "$("$control" status)"
for copy in "$data"/copies/*-before.db; do [ -f "$copy" ] || fail "l'état d'avant n'est pas gardé"; done

title "Journaux de l'interface"
log_in() {
    api -o /dev/null -c "$work/cookies" -H 'Content-Type: application/json' \
        -d '{"name":"Essai","password":"mot de passe"}' "$url/session"
}
log_in
logs() { api -b "$work/cookies" "$url/logs?service=$1"; }
expect "connecté au courtier MQTT" "$(logs home)"
if [ -d /run/systemd/system ]; then
    expect '"services":["home","mqtt","zigbee","update"]' "$(logs home)"
    expect '"since_start":false' "$(logs home)"
    expect "mosquitto" "$(logs mqtt)"
    # Le serveur ne lit toujours pas le journal de la machine, et la prise n'est qu'à lui.
    [ "$(stat -c '%U %a' /run/genkano-journal)" = "genkano 600" ] || fail "la prise des journaux est ouverte"
    ! id -nG genkano | grep -q systemd-journal || fail "le serveur lit tout le journal"
fi

title "Clé Zigbee"
if [ "$(uname -s)" = Linux ]; then
    # /dev/null passe pour une copie de la ZBDongle-E : même puce USB, sans le nom.
    mkdir -p "$work/sys/usb/1-1/1-1:1.0" "$work/sys/class/tty/null"
    echo 1a86 >"$work/sys/usb/1-1/idVendor"
    echo 55d4 >"$work/sys/usb/1-1/idProduct"
    ln -s "$work/sys/usb/1-1/1-1:1.0" "$work/sys/class/tty/null/device"
    answer=$(GENKANO_SYSFS=$work/sys "$control" coordinator /dev/null)
    expect "de type ember" "$answer"
    expect "la clé Zigbee ne répond pas" "$answer"

    # Une ZBDongle-E à puce CP2102N, désignée par son nom permanent : Zigbee2MQTT doit la reconnaître seul.
    name=usb-Itead_Sonoff_Zigbee_3.0_USB_Dongle_Plus_V2_0123456789abcdef-if00-port0
    mkdir -p /dev/serial/by-id
    mknod -m 666 /dev/ttyUSB99 c 1 3
    ln -s ../../ttyUSB99 "/dev/serial/by-id/$name"
    cat >/usr/local/bin/udevadm <<EOF
#!/bin/sh
echo "P: /devices/essai/ttyUSB99"
echo "N: ttyUSB99"
echo "E: DEVNAME=/dev/ttyUSB99"
echo "E: ID_VENDOR_ENC=Itead"
echo "E: ID_VENDOR_ID=10c4"
echo "E: ID_MODEL_ID=ea60"
echo "E: DEVLINKS=/dev/serial/by-id/$name"
EOF
    chmod 755 /usr/local/bin/udevadm
    expect "la clé Zigbee ne répond pas" "$("$control" coordinator "/dev/serial/by-id/$name")"
    expect "Matched adapter=ember" "$("$control" logs genkano-zigbee)"
    rm /usr/local/bin/udevadm "/dev/serial/by-id/$name" /dev/ttyUSB99
fi
answer=$("$control" coordinator /dev/null)
expect "ne reconnaît pas cette clé" "$answer"
/opt/genkano/current/node "$(dirname "$0")/test-coordinator.cjs" 18831 &
fake=$!
answer=$("$control" coordinator tcp://127.0.0.1:18831 --adapter ember)
expect "micrologiciel est trop ancien" "$answer"
! "$control" logs genkano-mqtt | grep -iE "warning|error" || fail "le courtier se plaint"
tries=0
until "$control" logs genkano-zigbee | grep -q "Starting Zigbee2MQTT" &&
    ! grep -q "network_key: GENERATE" "$data/zigbee/configuration.yaml"; do
    tries=$((tries + 1))
    [ "$tries" -lt 40 ] || { "$control" logs genkano-zigbee; fail "Zigbee2MQTT ne démarre pas"; }
    sleep 1
done

# Un port qui n'est pas une clé, pour la suite.
"$control" coordinator /dev/null --adapter zstack

title "Serveur Matter"
answer=$("$control" install --matter)
if [ "$(uname -s)" = Darwin ] || [ -e /proc/net/if_inet6 ]; then
    expect "le serveur Matter répond" "$answer"
    expect "le serveur Matter répond" "$("$control" status)"
    tries=0
    until "$control" logs | grep -q "connecté au serveur Matter"; do
        tries=$((tries + 1))
        [ "$tries" -lt 20 ] || { "$control" logs; fail "Genkano ne joint pas le serveur Matter"; }
        sleep 1
    done
else
    expect "il lui faut IPv6" "$answer"
fi
# Les mises à jour suivantes ne doivent pas l'arrêter pour rien.
rm -rf "$data"/sauvegardes/[0-9]*

title "Mise à jour"
repack 9.0.0
"$control" update --archive "$work/9.0.0.tar.gz"
expect "Genkano 9.0.0" "$("$control" status)"
expect signed_out "$(api "$url/session")"
# Zigbee2MQTT n'est copié que s'il a fallu l'arrêter.
for copy in "$data"/sauvegardes/*; do
    [ -d "$copy/serveur" ] || fail "sauvegarde absente"
    [ ! -d "$copy/zigbee" ] || fail "Zigbee2MQTT a été arrêté pour rien"
    [ ! -d "$copy/matter" ] || fail "le serveur Matter a été arrêté pour rien"
done

title "Mise à jour qui échoue"
cat >"$work/genkano/genkano" <<'EOF'
#!/bin/sh
[ "$1" != --version ] || exit 0
echo abîmé >"$PWD/genkano.db"
exit 1
EOF
repack 9.9.9
! "$control" update --archive "$work/9.9.9.tar.gz" || fail "la version abîmée est acceptée"
expect "Genkano 9.0.0" "$("$control" status)"
expect signed_out "$(api "$url/session")"
[ -f "$data/copies/$id.db" ] || fail "les copies ont disparu"

title "Retour à la version d'avant"
"$control" rollback --yes
expect "Genkano $(tar -xzOf "$archive" genkano/VERSION)" "$("$control" status)"
expect signed_out "$(api "$url/session")"
! "$control" rollback --yes || fail "un second retour est accepté"

title "Retour quand les données ont changé de format"
tar -xzf "$archive" -C "$work"
repack 9.1.0
place() {
    api -o /dev/null -b "$work/cookies" -X PUT -H 'Content-Type: application/json' \
        -d "{\"latitude\":$1,\"longitude\":0,\"time_zone\":\"UTC\"}" "$url/place"
}
log_in
place 11
"$control" update --archive "$work/9.1.0.tar.gz"
log_in
place 22
sed 's/restores=0/restores=1/' "$data/mises-a-jour/previous" >"$work/previous"
cat "$work/previous" >"$data/mises-a-jour/previous"
"$control" rollback --yes
log_in
expect '"latitude":11' "$(api -b "$work/cookies" "$url/place")"

if [ -f /etc/systemd/system/genkano-update.path ]; then
    title "Demande de l'interface"
    "$control" update --archive "$work/9.1.0.tar.gz"
    log_in
    expect 202 "$(api -o /dev/null -w '%{http_code}' -b "$work/cookies" -H 'Content-Type: application/json' \
        -d '{"wanted":"rollback"}' "$url/updates")"
    tries=0
    until api -b "$work/cookies" "$url/updates" | grep -q '"state":"done"'; do
        tries=$((tries + 1))
        [ "$tries" -lt 60 ] || { journalctl -u genkano-update --no-pager; fail "la demande n'est pas traitée"; }
        sleep 1
    done
    ! "$control" status | grep -q 9.1.0 || fail "la version n'a pas changé"
fi

title "Nouveaux réglages"
"$control" install --address 127.0.0.1:8421
expect signed_out "$(api http://127.0.0.1:8421/api/v1/session)"
"$control" restart

title "Matter sans Zigbee, puis Zigbee sans Matter"
"$control" install --no-zigbee
status=$("$control" status)
expect genkano-matter "$status"
case $status in *genkano-zigbee* | *genkano-mqtt*) fail "Zigbee est encore là : $status" ;; esac
! "$control" install --no-matter || fail "une maison sans rien à relier est acceptée"
"$control" install --esphome
cat /etc/genkano/genkano.sh /usr/local/etc/genkano/genkano.sh 2>/dev/null | grep -q -- "--esphome" || fail "la maison ESPHome est restée simulée"
"$control" install --coordinator /dev/null --adapter zstack --no-matter
status=$("$control" status)
expect genkano-zigbee "$status"
case $status in *atter*) fail "Matter est encore là : $status" ;; esac
[ -d "$data/matter" ] || fail "le réseau Matter a disparu"

title "Retrait, retour, puis effacement"
"$control" uninstall --yes
[ ! -e /opt/genkano ] && [ ! -e "$control" ] || fail "il reste des fichiers"
[ ! -e /etc/systemd/system/genkano-journal.socket ] || fail "le lecteur des journaux est resté"
[ -f "$data/serveur/genkano.db" ] || fail "les données ont disparu"
sh "$install" install --archive "$archive" --yes
expect signed_out "$(api http://127.0.0.1:8421/api/v1/session)"
"$control" uninstall --purge --yes
[ ! -e "$data" ] || fail "il reste des données"

title "Maison installée sous le nom de Rusty Home"
# La dernière version de ce nom, telle qu'elle est publiée : c'est elle qui lance la mise à jour.
case $(uname -s)-$(uname -m) in
    Darwin-*) machine=macos-arm64 ;;
    *-aarch64) machine=linux-arm64 ;;
    *) machine=linux-x64 ;;
esac
old=rusty-home-$machine.tar.gz
curl -fsSL -o "$work/$old" "https://github.com/$OLD_RELEASE/$old"
mkdir "$work/old"
tar -xzf "$work/$old" -C "$work/old"
old_control=/usr/local/bin/rusty-homectl
old_data=$(dirname "$data")/rusty-home
sh "$work/old/rusty-home/install.sh" install --package "$work/old/rusty-home" --yes
answer=$(api -o /dev/null -w '%{http_code}' -H 'Content-Type: application/json' \
    -d "{\"code\":\"$("$old_control" code)\",\"name\":\"Essai\",\"password\":\"mot de passe\"}" "$url/setup")
expect 20 "$answer"
log_in
place 33
cp "$archive" "$work/rusty-home-new.tar.gz"
"$old_control" update --archive "$work/rusty-home-new.tar.gz"
[ ! -e /opt/genkano ] || fail "la maison a été dédoublée"
status=$("$control" status)
expect "Genkano $(tar -xzOf "$archive" genkano/VERSION)" "$status"
expect "rusty-home en marche" "$status"
expect "rusty-home-mqtt en marche" "$status"
expect '"latitude":33' "$(api -b "$work/cookies" "$url/place")"
"$old_control" logs genkano-mqtt >/dev/null
"$control" rollback --yes
expect "Rusty Home $(cat "$work/old/rusty-home/VERSION")" "$("$old_control" status)"
log_in
expect '"latitude":33' "$(api -b "$work/cookies" "$url/place")"
"$old_control" update --archive "$work/rusty-home-new.tar.gz"
"$control" uninstall --yes
[ ! -e /opt/rusty-home ] && [ ! -e "$control" ] && [ ! -e "$old_control" ] || fail "il reste des fichiers"
# Réinstallée après un retrait, elle retrouve ses données.
sh "$install" install --archive "$archive" --yes
log_in
expect '"latitude":33' "$(api -b "$work/cookies" "$url/place")"
"$control" uninstall --purge --yes
[ ! -e "$old_data" ] || fail "il reste des données"

title "Tout fonctionne"
