#!/usr/bin/env bash
# Real .deb install cycle on the runner: install (service must
# NOT auto-enable), enable + healthcheck, remove (config/data
# preserved), reinstall (conffile edit preserved), purge (all
# gone). Usage: test-installer-linux.sh <dist-dir>
set -euo pipefail

dist=$1
deb=$(ls "$dist"/poker-clock_*_*.deb)
echo "testing $deb"

sudo dpkg -i "$deb"

# Files landed, service did not auto-enable.
test -x /usr/bin/poker-clock
test -f /usr/lib/systemd/system/poker-clock.service
test -f /etc/poker-clock/config.toml
test -f /usr/share/man/man1/poker-clock.1.gz
test -f /usr/share/bash-completion/completions/poker-clock
test -f /usr/share/zsh/vendor-completions/_poker-clock
test -f /usr/share/fish/vendor_completions.d/poker-clock.fish
poker-clock version
if systemctl is-enabled poker-clock.service >/dev/null 2>&1; then
  echo "service was auto-enabled by package install; it must not be" >&2
  exit 1
fi

# Mark the conffile; upgrades/reinstalls must preserve the edit.
echo "# ci-marker" | sudo tee -a /etc/poker-clock/config.toml >/dev/null

sudo systemctl enable --now poker-clock.service
for _ in $(seq 1 30); do
  if poker-clock healthcheck; then break; fi
  sleep 1
done
poker-clock healthcheck
systemctl is-active poker-clock.service
# Database created under the state directory.
sudo test -f /var/lib/poker-clock/poker-clock.db

# Remove: binary + unit gone, service stopped/disabled, config
# and data preserved.
sudo dpkg -r poker-clock
test ! -e /usr/bin/poker-clock
test ! -e /usr/lib/systemd/system/poker-clock.service
if systemctl is-active poker-clock.service >/dev/null 2>&1; then
  echo "service still active after package remove" >&2
  exit 1
fi
grep -q ci-marker /etc/poker-clock/config.toml
sudo test -f /var/lib/poker-clock/poker-clock.db

# Reinstall over the preserved state: conffile edit survives,
# service starts against the existing database.
sudo dpkg -i "$deb"
grep -q ci-marker /etc/poker-clock/config.toml
sudo systemctl enable --now poker-clock.service
for _ in $(seq 1 30); do
  if poker-clock healthcheck; then break; fi
  sleep 1
done
poker-clock healthcheck

# Purge: everything goes, including config and data.
sudo dpkg -P poker-clock
test ! -e /usr/bin/poker-clock
test ! -e /etc/poker-clock
sudo test ! -e /var/lib/poker-clock
echo "deb install/remove/reinstall/purge cycle OK"
