#!/bin/sh
# Installe, met à jour et retire le paquet. Il efface la maison du paquet :
# le lancer en root sur une machine jetable, avec systemd.
set -eu
export DEBIAN_FRONTEND=noninteractive

package=${1:?"Usage : installer/debian/test.sh PAQUET.deb"}
case $package in /* | ./*) ;; *) package=./$package ;; esac
fail() {
    echo "Échec : $1" >&2
    journalctl -u rusty-home --no-pager -n 50 >&2 || true
    exit 1
}
[ ! -e /usr/bin/rusty-home ] && [ ! -e /opt/rusty-home ] || fail "Rusty Home est déjà installé ici"
answers() {
    tries=0
    until curl -sfk --noproxy 127.0.0.1 -o /dev/null "$1/api/v1/session"; do
        tries=$((tries + 1))
        [ "$tries" -lt 60 ] || fail "pas de réponse sur $1"
        sleep 0.5
    done
}
install() { apt-get install -yq "$@" "$package" >/dev/null || fail "installation refusée"; }

echo "Installation"
install
answers http://127.0.0.1:8420
systemctl is-enabled -q rusty-home || fail "le service ne démarrera pas avec la machine"
[ "$(stat -c %a /etc/default/rusty-home)" = 600 ] || fail "les réglages sont lisibles par tous"

echo "Une vraie maison"
sed -i 's/^OPTIONS=.*/OPTIONS="--address 0.0.0.0:8420 --zigbee2mqtt 127.0.0.1:1"/' /etc/default/rusty-home
systemctl restart rusty-home
answers https://127.0.0.1:8420
[ -s /var/lib/rusty-home/code ] || fail "pas de code pour le premier compte"
process=$(systemctl show -P MainPID rusty-home)
[ "$(stat -c %u "/proc/$process")" != 0 ] || fail "le service tourne en root"

echo "Mise à jour"
home=$(cksum </var/lib/rusty-home/rusty-home.pem)
install --reinstall
answers https://127.0.0.1:8420
grep -q "0.0.0.0:8420" /etc/default/rusty-home || fail "les réglages sont perdus"
[ "$(cksum </var/lib/rusty-home/rusty-home.pem)" = "$home" ] || fail "la maison est perdue"

systemctl stop rusty-home
install --reinstall
! systemctl is-active -q rusty-home || fail "une mise à jour relance un service arrêté"
systemctl start rusty-home

echo "Retrait"
apt-get remove -yq rusty-home >/dev/null
! systemctl is-active -q rusty-home || fail "le service tourne encore"
[ -f /var/lib/private/rusty-home/rusty-home.db ] || fail "la maison est effacée"
install
answers https://127.0.0.1:8420
apt-get purge -yq rusty-home >/dev/null
[ ! -e /var/lib/private/rusty-home ] && [ ! -e /etc/default/rusty-home ] || fail "il reste des fichiers"

echo "Refus à côté de rusty-homectl"
mkdir -p /opt/rusty-home/current
! apt-get install -yq "$package" >/dev/null 2>&1 || fail "deux installations se mélangent"
rmdir /opt/rusty-home/current /opt/rusty-home
echo "Paquet vérifié"
