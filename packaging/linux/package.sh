#!/bin/sh
# Packs a release build into dist/Qucord-<version>-linux-<arch>.tar.gz with
# its .sha256. Run from the repository root after
# `cargo build --release -p qucord`.
set -eu

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
arch=$(uname -m)
case "$arch" in
    x86_64|aarch64) ;;
    *) echo "Unsupported architecture: $arch" >&2; exit 1 ;;
esac
name="Qucord-$version-linux-$arch"
stage="dist/$name"

rm -rf "$stage"
mkdir -p "$stage"
install -m 755 target/release/qucord "$stage/qucord"
install -m 644 apps/qucord/assets/icon-256.png "$stage/qucord.png"
install -m 644 packaging/linux/qucord.desktop "$stage/qucord.desktop"
install -m 755 packaging/linux/install.sh "$stage/install.sh"
install -m 644 LICENSE "$stage/LICENSE"
install -m 644 THIRD_PARTY_NOTICES.md "$stage/THIRD_PARTY_NOTICES.md"

tar -C dist -czf "dist/$name.tar.gz" "$name"
(cd dist && sha256sum "$name.tar.gz" > "$name.tar.gz.sha256")
rm -rf "$stage"
echo "dist/$name.tar.gz"
