#!/bin/sh
# Shared .deb postinst / .rpm %post. The service is deliberately
# NOT enabled or started by package installation; the admin opts
# in. On upgrade, an already-running service is restarted so it
# picks up the new binary.
set -e

fresh=0
upgrade=0
case "$1" in
    configure) # deb: $2 is the previously configured version
        if [ -z "$2" ]; then fresh=1; else upgrade=1; fi
        ;;
    1) fresh=1 ;;   # rpm first install
    2) upgrade=1 ;; # rpm upgrade
esac

if [ -d /run/systemd/system ] && command -v systemctl >/dev/null 2>&1; then
    systemctl daemon-reload >/dev/null 2>&1 || true
    if [ "$upgrade" = 1 ]; then
        # Restarts only if currently active; a stopped/disabled
        # service stays that way.
        systemctl try-restart poker-clock.service >/dev/null 2>&1 || true
    fi
fi

if [ "$fresh" = 1 ]; then
    if [ "$(systemctl is-enabled poker-clock.service 2>/dev/null)" = masked ]; then
        echo "note: poker-clock.service is masked; unmask it first:" \
             "sudo systemctl unmask poker-clock"
    fi
    cat <<'EOF'
Poker Clock installed. The service is not enabled yet; to run it
at boot:

    sudo systemctl enable --now poker-clock

Then open http://<this-host>:3000 (config: /etc/poker-clock/config.toml,
database: /var/lib/poker-clock/). For a per-user service instead:
poker-clock service install
EOF
fi

exit 0
