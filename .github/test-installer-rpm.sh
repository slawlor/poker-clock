#!/usr/bin/env bash
# .rpm cycle, run inside a Fedora container (no systemd: the
# maintainer scripts must tolerate that). Usage:
# test-installer-rpm.sh <dist-dir>
set -euo pipefail

dist=$1
rpm_file=$(ls "$dist"/poker-clock-*.rpm)
echo "testing $rpm_file"

rpm -qpi "$rpm_file"
rpm -qpl "$rpm_file" | grep -qx /usr/bin/poker-clock
rpm -qpl "$rpm_file" | grep -qx /usr/lib/systemd/system/poker-clock.service
rpm -qpl "$rpm_file" | grep -qx /etc/poker-clock/config.toml

rpm --nosignature -i "$rpm_file"
test -x /usr/bin/poker-clock
poker-clock version
echo "# ci-marker" >>/etc/poker-clock/config.toml

# Erase: binary gone; the modified conffile is preserved as
# config.toml.rpmsave (rpm convention).
rpm -e poker-clock
test ! -e /usr/bin/poker-clock
grep -q ci-marker /etc/poker-clock/config.toml.rpmsave

# Reinstall with the saved config restored: %config(noreplace)
# keeps the local edit.
mv /etc/poker-clock/config.toml.rpmsave /etc/poker-clock/config.toml
rpm --nosignature -i "$rpm_file"
grep -q ci-marker /etc/poker-clock/config.toml
poker-clock version
rpm -e poker-clock
echo "rpm install/erase/reinstall cycle OK"
