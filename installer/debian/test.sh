#!/bin/sh
# Installe, met à jour et retire le paquet. Il efface la maison du paquet :
# le lancer en root sur une machine jetable, avec systemd.
set -eu
export DEBIAN_FRONTEND=noninteractive

package=${1:?"Usage : installer/debian/test.sh PAQUET.deb"}
case $package in /* | ./*) ;; *) package=./$package ;; esac
fail() {
    echo "Échec : $1" >&2
    journalctl -u genkano --no-pager -n 50 >&2 || true
    exit 1
}
[ ! -e /usr/bin/genkano ] && [ ! -e /opt/genkano ] || fail "Genkano est déjà installé ici"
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
systemctl is-enabled -q genkano || fail "le service ne démarrera pas avec la machine"
[ "$(stat -c %a /etc/default/genkano)" = 600 ] || fail "les réglages sont lisibles par tous"

echo "Une vraie maison"
sed -i 's/^OPTIONS=.*/OPTIONS="--address 0.0.0.0:8420 --zigbee2mqtt 127.0.0.1:1"/' /etc/default/genkano
systemctl restart genkano
answers https://127.0.0.1:8420
[ -s /var/lib/genkano/code ] || fail "pas de code pour le premier compte"
process=$(systemctl show -P MainPID genkano)
[ "$(stat -c %u "/proc/$process")" != 0 ] || fail "le service tourne en root"

echo "Mise à jour"
home=$(cksum </var/lib/genkano/genkano.pem)
install --reinstall
answers https://127.0.0.1:8420
grep -q "0.0.0.0:8420" /etc/default/genkano || fail "les réglages sont perdus"
[ "$(cksum </var/lib/genkano/genkano.pem)" = "$home" ] || fail "la maison est perdue"

systemctl stop genkano
install --reinstall
! systemctl is-active -q genkano || fail "une mise à jour relance un service arrêté"
systemctl start genkano

echo "Retrait"
apt-get remove -yq genkano >/dev/null
! systemctl is-active -q genkano || fail "le service tourne encore"
[ -f /var/lib/private/genkano/genkano.db ] || fail "la maison est effacée"
install
answers https://127.0.0.1:8420
apt-get purge -yq genkano >/dev/null
[ ! -e /var/lib/private/genkano ] && [ ! -e /etc/default/genkano ] || fail "il reste des fichiers"

echo "Refus à côté de genkanoctl"
mkdir -p /opt/genkano/current
! apt-get install -yq "$package" >/dev/null 2>&1 || fail "deux installations se mélangent"
rmdir /opt/genkano/current /opt/genkano

echo "À la place du paquet rusty-home"
old=$(mktemp -d)/rusty-home.deb
curl -fsSL -o "$old" "https://github.com/vtalbot/rusty-home/releases/download/v0.1.3/rusty-home-linux-$(dpkg --print-architecture).deb"
chmod 755 "$(dirname "$old")"
apt-get install -yq "$old" >/dev/null || fail "l'ancien paquet ne s'installe pas"
sed -i 's/^OPTIONS=.*/OPTIONS="--address 0.0.0.0:8420 --zigbee2mqtt 127.0.0.1:1"/' /etc/default/rusty-home
systemctl restart rusty-home
answers https://127.0.0.1:8420
home=$(cksum </var/lib/rusty-home/rusty-home.pem)
install
answers https://127.0.0.1:8420
! systemctl is-active -q rusty-home || fail "l'ancien service tourne encore"
[ "$(cksum </var/lib/genkano/genkano.pem)" = "$home" ] || fail "la maison n'est pas reprise"
[ ! -e /var/lib/private/rusty-home ] || fail "la maison est dédoublée"
apt-get purge -yq genkano rusty-home >/dev/null
echo "Paquet vérifié"
