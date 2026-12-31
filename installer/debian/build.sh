#!/bin/sh
# Fait un paquet Debian avec une archive de installer/package.sh.
set -eu

usage="Usage : installer/debian/build.sh ARCHIVE...

Chaque paquet est écrit à côté de son archive."
[ $# -gt 0 ] || { echo "$usage" >&2; exit 2; }

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
umask 022

for archive in "$@"; do
    case $archive in
        *-linux-x64.tar.gz) architecture=amd64 ;;
        *-linux-arm64.tar.gz) architecture=arm64 ;;
        *) echo "Erreur : ce n'est pas une archive Linux : $archive" >&2; exit 1 ;;
    esac
    rm -rf "$work/archive" "$work/tree"
    mkdir -p "$work/archive" "$work/tree/DEBIAN" "$work/tree/usr/bin" "$work/tree/usr/lib/rusty-home" \
        "$work/tree/usr/lib/systemd/system" "$work/tree/etc/default"
    tar -xzf "$archive" -C "$work/archive"
    for part in rusty-home ui extensions; do
        cp -R "$work/archive/rusty-home/$part" "$work/tree/usr/lib/rusty-home/"
    done
    mkdir -p "$work/tree/usr/share/doc/rusty-home"
    for text in LICENSE-MIT LICENSE-APACHE NOTICES.txt; do
        cp "$work/archive/rusty-home/$text" "$work/tree/usr/share/doc/rusty-home/"
    done
    version=$(cat "$work/archive/rusty-home/VERSION")
    ln -s ../lib/rusty-home/rusty-home "$work/tree/usr/bin/rusty-home"
    cp "$here/rusty-home.service" "$work/tree/usr/lib/systemd/system/"
    # Il peut contenir le mot de passe du courtier.
    install -m 600 "$here/default" "$work/tree/etc/default/rusty-home"
    for script in preinst postinst prerm postrm; do
        install -m 755 "$here/$script" "$work/tree/DEBIAN/$script"
    done
    echo /etc/default/rusty-home >"$work/tree/DEBIAN/conffiles"
    cat >"$work/tree/DEBIAN/control" <<EOF
Package: rusty-home
Version: $version
Architecture: $architecture
Maintainer: Rusty Home <https://github.com/vtalbot/rusty-home>
Installed-Size: $(du -sk "$work/tree" | cut -f1)
Section: net
Priority: optional
Homepage: https://github.com/vtalbot/rusty-home
Description: Maison connectée, rapide et locale
 Le serveur de Rusty Home et son interface. Il relie les appareils d'un
 Zigbee2MQTT ou d'un serveur Matter déjà en marche. Pour installer aussi
 Zigbee2MQTT et son courtier, préférer l'installateur du projet.
EOF
    package=$(dirname "$archive")/rusty-home-linux-$architecture.deb
    dpkg-deb --root-owner-group --build "$work/tree" "$package" >/dev/null
    echo "Paquet prêt : $package ($version)"
done
