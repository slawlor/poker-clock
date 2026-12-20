#!/usr/bin/env bash
# Build the unsigned macOS .pkg from the two per-arch binaries.
#
# Usage: packaging/build-macos-pkg.sh <arm64-binary> <x86_64-binary> <outdir>
#
# Produces a universal (arm64 + x86_64, via lipo) binary in a
# component package installing to /usr/local/bin, with man page,
# shell completions and docs. Unsigned and un-notarized (free-only
# constraint): README documents the Gatekeeper click-through.
# The postinstall script does not register a service.
set -euo pipefail

arm64_binary=$1
x86_64_binary=$2
outdir=$3
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
mkdir -p "$outdir" \
  "$stage/root/usr/local/bin" \
  "$stage/root/usr/local/share/man/man1" \
  "$stage/root/usr/local/share/zsh/site-functions" \
  "$stage/root/usr/local/share/fish/vendor_completions.d" \
  "$stage/root/usr/local/share/bash-completion/completions" \
  "$stage/root/usr/local/share/doc/poker-clock" \
  "$stage/scripts"

universal="$stage/root/usr/local/bin/poker-clock"
lipo -create "$arm64_binary" "$x86_64_binary" -output "$universal"
chmod 755 "$universal"
# Verify both slices really made it in; a single-arch pkg would
# silently fail half the Macs out there.
archs=$(lipo -archs "$universal")
echo "universal binary archs: $archs"
[[ "$archs" == *arm64* && "$archs" == *x86_64* ]]

# Man page + completions generated from the binary itself (the
# universal binary runs natively on the build host either way).
"$universal" generate man >"$stage/root/usr/local/share/man/man1/poker-clock.1"
"$universal" generate completions zsh \
  >"$stage/root/usr/local/share/zsh/site-functions/_poker-clock"
"$universal" generate completions fish \
  >"$stage/root/usr/local/share/fish/vendor_completions.d/poker-clock.fish"
"$universal" generate completions bash \
  >"$stage/root/usr/local/share/bash-completion/completions/poker-clock"

cp README.md LICENSE docs/poker-clock.example.toml \
  "$stage/root/usr/local/share/doc/poker-clock/"
cp packaging/macos/uninstall.sh \
  "$stage/root/usr/local/share/doc/poker-clock/uninstall.sh"
chmod 755 "$stage/root/usr/local/share/doc/poker-clock/uninstall.sh"

cp packaging/macos/scripts/postinstall "$stage/scripts/postinstall"
sed "s/@VERSION@/$version/" packaging/macos/scripts/preinstall \
  >"$stage/scripts/preinstall"
chmod 755 "$stage/scripts/postinstall" "$stage/scripts/preinstall"

pkg="$outdir/poker-clock-$version-macos-universal.pkg"
# --ownership recommended: payload files land root-owned with
# sane modes regardless of the build host's staged-tree owners
# (a user-writable /usr/local/bin/poker-clock would be a
# privilege-escalation path for the LaunchDaemon).
pkgbuild \
  --ownership recommended \
  --root "$stage/root" \
  --scripts "$stage/scripts" \
  --identifier com.pokerclock.pkg \
  --version "$version" \
  --install-location / \
  "$pkg"

# Fail loudly if the payload is not what we think it is.
pkgutil --payload-files "$pkg" | grep -qx './usr/local/bin/poker-clock'
ls -lh "$pkg"
