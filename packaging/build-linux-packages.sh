#!/usr/bin/env bash
# Build the .deb and .rpm packages for one architecture with nfpm.
#
# Usage: packaging/build-linux-packages.sh <binary> <amd64|arm64> <outdir>
#
# The binary must be runnable on this host (CI builds natively per
# arch): the man page and shell completions are generated from it
# via the hidden `generate` subcommand, so they always match the
# shipped CLI. Version comes from Cargo.toml and is cross-checked
# against the binary's own `version` output. nfpm must be on PATH
# (CI installs a pinned, checksum-verified release).
set -euo pipefail

binary=$1
arch=$2
outdir=$3
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
binary_version=$("$binary" version | awk '{print $2}')
if [[ "$version" != "$binary_version" ]]; then
  echo "version mismatch: Cargo.toml $version vs binary $binary_version" >&2
  exit 1
fi

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
mkdir -p "$stage/completions" "$outdir"

"$binary" generate man | gzip -9n >"$stage/poker-clock.1.gz"
"$binary" generate completions bash >"$stage/completions/poker-clock.bash"
"$binary" generate completions zsh >"$stage/completions/_poker-clock"
"$binary" generate completions fish >"$stage/completions/poker-clock.fish"

# nfpm resolves content sources relative to the working directory;
# absolute paths for the binary/stage keep that unambiguous.
binary_abs=$(cd "$(dirname "$binary")" && pwd)/$(basename "$binary")
sed -e "s|@VERSION@|$version|g" \
    -e "s|@ARCH@|$arch|g" \
    -e "s|@BINARY@|$binary_abs|g" \
    -e "s|@STAGE@|$stage|g" \
    packaging/linux/nfpm.yaml.tmpl >"$stage/nfpm.yaml"

# nfpm's default file names (poker-clock_<version>_<arch>.deb,
# poker-clock-<version>-1.<arch>.rpm) already match release naming.
nfpm package --config "$stage/nfpm.yaml" --packager deb --target "$outdir/"
nfpm package --config "$stage/nfpm.yaml" --packager rpm --target "$outdir/"

ls -lh "$outdir"
