#!/usr/bin/env bash
# Real .pkg install cycle on the macOS runner: install, verify
# universal binary + files, run + healthcheck, verify no service
# was auto-registered, uninstall (data preserved), purge.
# Usage: test-installer-macos.sh <dist-dir>
set -euo pipefail

dist=$1
pkg=$(ls "$dist"/poker-clock-*-macos-universal.pkg)
echo "testing $pkg"

sudo installer -pkg "$pkg" -target /

test -x /usr/local/bin/poker-clock
# Payload ownership/mode: root-owned, not user-writable
# (pkgbuild --ownership recommended).
owner=$(stat -f %Su /usr/local/bin/poker-clock)
mode=$(stat -f %Lp /usr/local/bin/poker-clock)
echo "installed binary owner=$owner mode=$mode"
[ "$owner" = root ] || { echo "binary not root-owned: $owner" >&2; exit 1; }
[ "$mode" = 755 ] || { echo "binary mode not 755: $mode" >&2; exit 1; }
archs=$(lipo -archs /usr/local/bin/poker-clock)
echo "installed archs: $archs"
[[ "$archs" == *arm64* && "$archs" == *x86_64* ]]
/usr/local/bin/poker-clock version
test -f /usr/local/share/man/man1/poker-clock.1
test -f /usr/local/share/zsh/site-functions/_poker-clock
test -f /usr/local/share/doc/poker-clock/README.md
test -x /usr/local/share/doc/poker-clock/uninstall.sh

# Postinstall must not register a service.
test ! -e "$HOME/Library/LaunchAgents/com.pokerclock.server.plist"
if launchctl list | grep -q pokerclock; then
  echo "a launchd service was auto-registered by the pkg" >&2
  exit 1
fi

# Run it and healthcheck against a throwaway database.
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
/usr/local/bin/poker-clock serve --no-config --port 3199 \
  --database-path "$tmp/test.db" >"$tmp/server.log" 2>&1 &
server_pid=$!
for _ in $(seq 1 30); do
  if /usr/local/bin/poker-clock healthcheck --url http://127.0.0.1:3199/health; then
    break
  fi
  sleep 1
done
/usr/local/bin/poker-clock healthcheck --url http://127.0.0.1:3199/health
kill "$server_pid"
wait "$server_pid" 2>/dev/null || true

# Uninstall preserves data; --purge deletes it. Keep a copy of
# the uninstaller: the first run deletes the installed one.
cp /usr/local/share/doc/poker-clock/uninstall.sh "$tmp/uninstall.sh"
data_dir="$HOME/Library/Application Support/Poker Clock"
mkdir -p "$data_dir"
echo marker >"$data_dir/ci-marker"
sudo "$tmp/uninstall.sh"
test ! -e /usr/local/bin/poker-clock
test -f "$data_dir/ci-marker"
sudo "$tmp/uninstall.sh" --purge
test ! -e "$data_dir"
echo "pkg install/run/uninstall/purge cycle OK"
