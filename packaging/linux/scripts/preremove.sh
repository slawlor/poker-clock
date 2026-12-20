#!/bin/sh
# Shared .deb prerm / .rpm %preun. On uninstall (not upgrade),
# stop and disable the service: the binary is going away.
# Config and data are preserved (deb purge / manual removal
# deletes them; see postremove).
set -e

uninstall=0
case "$1" in
    remove) uninstall=1 ;; # deb
    0) uninstall=1 ;;      # rpm last instance removed
esac

if [ "$uninstall" = 1 ] && [ -d /run/systemd/system ] \
    && command -v systemctl >/dev/null 2>&1; then
    systemctl stop poker-clock.service >/dev/null 2>&1 || true
    systemctl disable poker-clock.service >/dev/null 2>&1 || true
fi

exit 0
