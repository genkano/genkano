#!/bin/sh
# Compile Genkano et l'assemble en une archive prête à installer.
set -eu

usage="Usage : installer/package.sh [options]

  --output DOSSIER     où écrire l'archive (target/paquet par défaut)
  --target TRIPLET     compile pour une autre machine, avec cargo-zigbuild
  --release            numérote la version sans l'identifiant du commit
  --version-only       affiche la version sans compiler"

root=$(cd "$(dirname "$0")/.." && pwd)
out=$root/target/paquet
target=
release=
version_only=
while [ $# -gt 0 ]; do
    case $1 in
        --output) out=${2:?"$usage"}; shift ;;
        --target) target=${2:?"$usage"}; shift ;;
        --release) release=1 ;;
        --version-only) version_only=1 ;;
        *) echo "$usage" >&2; exit 2 ;;
    esac
    shift
done
cd "$root"

version=$(awk -F'"' '/^version = / { print $2; exit }' Cargo.toml)
if [ -z "$release" ]; then
    version=$version+$(git rev-parse --short=10 HEAD 2>/dev/null || echo local)
    [ -z "$(git status --porcelain 2>/dev/null)" ] || version=$version.modifie
fi
if [ -n "$version_only" ]; then
    echo "$version"
    exit
fi

case ${target:-$(uname -s)-$(uname -m)} in
    x86_64-unknown-linux-* | Linux-x86_64) platform=linux-x64 ;;
    aarch64-unknown-linux-* | Linux-aarch64 | Linux-arm64) platform=linux-arm64 ;;
    aarch64-apple-darwin | Darwin-arm64) platform=macos-arm64 ;;
    x86_64-apple-darwin | Darwin-x86_64) platform=macos-x64 ;;
    *) echo "Erreur : machine non prise en charge : ${target:-$(uname -s) $(uname -m)}" >&2; exit 1 ;;
esac

echo "Compilation de l'interface"
npm --prefix ui ci --no-audit --no-fund
npm --prefix ui run build

echo "Compilation du serveur"
if [ -n "$target" ]; then
    cargo zigbuild --release --locked -p genkano-server --target "$target"
else
    cargo build --release --locked -p genkano-server
fi

echo "Compilation des extensions livrées"
# Une extension ajoutée ici s'ajoute aussi à SHIPPED dans notices.mjs.
extensions="zigbee matter esphome automation energy history cloudflare"
[ -d "$(rustc --print sysroot)/lib/rustlib/wasm32-wasip2" ] || rustup target add wasm32-wasip2
# shellcheck disable=SC2046,SC2086 # Un argument par extension.
cargo build --release --locked $(printf -- '-p %s ' $extensions) --target wasm32-wasip2 --manifest-path extensions/Cargo.toml

mkdir -p "$out"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
package=$work/genkano
mkdir "$package"
cp "target/${target:+$target/}release/genkano" "$package/genkano"
cp -R ui/build "$package/ui"
mkdir "$package/extensions"
for extension in $extensions; do
    cp "extensions/target/wasm32-wasip2/release/$extension.wasm" "$package/extensions/"
done
for program in zigbee2mqtt matter-server; do
    cp -R "installer/$program" "$package/$program"
    rm -rf "$package/$program/node_modules"
done
cp LICENSE-MIT LICENSE-APACHE "$package/"
node installer/notices.mjs "${target:-$(rustc -vV | sed -n 's/^host: //p')}" >"$package/NOTICES.txt"
cp installer/install.sh "$package/install.sh"
chmod 755 "$package/install.sh" "$package/genkano"
echo "$version" >"$package/VERSION"
# Une maison installée sous le nom de Rusty Home cherche ces deux noms pour se mettre à jour.
ln -s genkano "$package/rusty-home"
ln -s genkano "$work/rusty-home"
tar -czf "$out/genkano-$platform.tar.gz" -C "$work" genkano rusty-home
echo "Archive prête : $out/genkano-$platform.tar.gz ($version)"
