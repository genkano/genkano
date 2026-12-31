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
    mkdir -p "$work/archive" "$work/tree/DEBIAN" "$work/tree/usr/bin" "$work/tree/usr/lib/genkano" \
        "$work/tree/usr/lib/systemd/system" "$work/tree/etc/default"
    tar -xzf "$archive" -C "$work/archive"
    for part in genkano ui extensions; do
        cp -R "$work/archive/genkano/$part" "$work/tree/usr/lib/genkano/"
    done
    mkdir -p "$work/tree/usr/share/doc/genkano"
    for text in LICENSE-MIT LICENSE-APACHE NOTICES.txt; do
        cp "$work/archive/genkano/$text" "$work/tree/usr/share/doc/genkano/"
    done
    version=$(cat "$work/archive/genkano/VERSION")
    ln -s ../lib/genkano/genkano "$work/tree/usr/bin/genkano"
    cp "$here/genkano.service" "$work/tree/usr/lib/systemd/system/"
    # Il peut contenir le mot de passe du courtier.
    install -m 600 "$here/default" "$work/tree/etc/default/genkano"
    for script in preinst postinst prerm postrm; do
        install -m 755 "$here/$script" "$work/tree/DEBIAN/$script"
    done
    echo /etc/default/genkano >"$work/tree/DEBIAN/conffiles"
    cat >"$work/tree/DEBIAN/control" <<EOF
Package: genkano
Version: $version
Architecture: $architecture
Maintainer: Genkano <https://github.com/Genkano/genkano>
Installed-Size: $(du -sk "$work/tree" | cut -f1)
Section: net
Conflicts: rusty-home
Replaces: rusty-home
Priority: optional
Homepage: https://github.com/Genkano/genkano
Description: Maison connectée, rapide et locale
 Le serveur de Genkano et son interface. Il relie les appareils d'un
 Zigbee2MQTT ou d'un serveur Matter déjà en marche. Pour installer aussi
 Zigbee2MQTT et son courtier, préférer l'installateur du projet.
EOF
    package=$(dirname "$archive")/genkano-linux-$architecture.deb
    dpkg-deb --root-owner-group --build "$work/tree" "$package" >/dev/null
    echo "Paquet prêt : $package ($version)"
done
