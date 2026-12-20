#!/bin/sh
# Shared .deb postrm / .rpm %postun.
# - deb remove / rpm uninstall: config and data are preserved.
# - deb purge: delete the database/state and any remaining
#   config (dpkg has already removed the conffile itself).
# - upgrade: nothing (postinstall handles daemon-reload/restart).
set -e

case "$1" in
    purge) # deb only
        rm -rf /var/lib/poker-clock /etc/poker-clock
        ;;
    remove|0) # deb remove / rpm uninstall
        echo "Poker Clock removed. Config (/etc/poker-clock) and data" \
             "(/var/lib/poker-clock) were kept; delete them manually" \
             "for a clean slate."
        ;;
esac

if [ -d /run/systemd/system ] && command -v systemctl >/dev/null 2>&1; then
    systemctl daemon-reload >/dev/null 2>&1 || true
fi

exit 0
