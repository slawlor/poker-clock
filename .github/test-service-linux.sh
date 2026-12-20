#!/usr/bin/env bash
# Real systemd smoke test for `poker-clock service …`.
#
# Two real routes are attempted, in order:
#   1. Per-user unit via `systemctl --user` (needs a user manager;
#      GitHub-hosted runners usually have one, headless boxes may
#      not — then we fall back to verifying the generated unit
#      with systemd-analyze and say so loudly).
#   2. System unit via sudo (needs systemd as PID 1; the
#      GitHub-hosted Ubuntu runner qualifies). The binary is
#      installed to /usr/local/bin first, as the docs recommend
#      for system services (a dynamic user often cannot traverse
#      a home directory to execute a binary inside it).
#
# The job fails unless at least one route completes a real
# install -> healthcheck -> stop -> start -> uninstall cycle.
set -u

BIN="$(realpath "$1")"
HEALTH_URL="http://127.0.0.1:3000/health"
REAL_CYCLE_OK=0

fail() {
    echo "FAIL: $*" >&2
    echo "--- systemctl --user status poker-clock.service ---" >&2
    systemctl --user status poker-clock.service --no-pager >&2 || true
    echo "--- journalctl --user -u poker-clock.service ---" >&2
    journalctl --user -u poker-clock.service -n 30 --no-pager >&2 || true
    echo "--- sudo journalctl -u poker-clock.service ---" >&2
    sudo journalctl -u poker-clock.service -n 30 --no-pager >&2 || true
    exit 1
}
note() { echo "== $*"; }

expect_exit() { # expect_exit <wanted> <description> <cmd...>
    local wanted="$1" desc="$2"; shift 2
    "$@" >/tmp/service-smoke.out 2>&1
    local got=$?
    cat /tmp/service-smoke.out
    [ "$got" -eq "$wanted" ] || fail "$desc: exit $got, wanted $wanted"
}

wait_healthy() {
    for _ in $(seq 1 60); do
        if "$BIN" healthcheck --url "$HEALTH_URL" >/dev/null 2>&1; then
            echo "healthy: $HEALTH_URL"
            return 0
        fi
        sleep 0.5
    done
    fail "service never became healthy at $HEALTH_URL"
}

# Idempotent start: clear any leftovers from a previous run.
"$BIN" service uninstall --purge >/dev/null 2>&1 || true
sudo "$BIN" service uninstall --system --purge >/dev/null 2>&1 || true

note "status before install (user) must be exit 4"
expect_exit 4 "user status before install" "$BIN" service status

# ---- Route 1: systemd user unit -------------------------------------------
if systemctl --user show-environment >/dev/null 2>&1; then
    note "systemd user manager reachable: real user-unit cycle"
    expect_exit 0 "user install" "$BIN" service install
    wait_healthy
    expect_exit 0 "user status running" "$BIN" service status

    note "reinstall preserves an edited config"
    echo "# smoke marker" >>"$HOME/.config/poker-clock/config.toml"
    expect_exit 0 "user reinstall" "$BIN" service install
    grep -q "smoke marker" "$HOME/.config/poker-clock/config.toml" \
        || fail "reinstall overwrote the config"
    wait_healthy

    note "second instance on the same DB is refused"
    if timeout 10 "$BIN" serve --config "$HOME/.config/poker-clock/config.toml" \
            >/tmp/service-smoke.out 2>&1; then
        fail "second instance unexpectedly started"
    fi
    grep -q "already using" /tmp/service-smoke.out \
        || fail "second-instance error unclear: $(cat /tmp/service-smoke.out)"

    systemd-analyze verify "$HOME/.config/systemd/user/poker-clock.service" \
        || fail "systemd-analyze verify rejected the user unit"
    grep -q 'ReadWritePaths="-' "$HOME/.config/systemd/user/poker-clock.service" \
        || fail "unit ReadWritePaths is not optional-prefixed"
    [ -f "$HOME/.config/poker-clock/poker-clock.env" ] \
        || fail "secrets env file stub not created"
    env_mode=$(stat -c %a "$HOME/.config/poker-clock/poker-clock.env")
    [ "$env_mode" = 600 ] || fail "env file mode $env_mode, wanted 600"

    expect_exit 0 "user stop" "$BIN" service stop
    expect_exit 3 "user status stopped" "$BIN" service status
    expect_exit 0 "user start" "$BIN" service start
    wait_healthy
    expect_exit 0 "user uninstall" "$BIN" service uninstall
    expect_exit 4 "user status after uninstall" "$BIN" service status
    [ -f "$HOME/.config/poker-clock/config.toml" ] \
        || fail "uninstall deleted the config without --purge"
    note "install --no-start registers without starting (user)"
    expect_exit 0 "user install --no-start" "$BIN" service install --no-start
    expect_exit 3 "user status installed-not-running" "$BIN" service status
    expect_exit 0 "user start after --no-start" "$BIN" service start
    wait_healthy
    expect_exit 0 "user uninstall --purge" "$BIN" service uninstall --purge
    [ ! -e "$HOME/.config/poker-clock" ] || fail "--purge left the config dir"
    [ ! -e "$HOME/.local/state/poker-clock" ] || fail "--purge left the data dir"
    REAL_CYCLE_OK=1
    note "user-unit cycle OK"
else
    note "FALLBACK: no systemd user session in this runner"
    systemctl --user is-system-running || true
    # Install must fail clearly, but still write config + unit,
    # and the unit must verify.
    TMPHOME="$(mktemp -d)"
    if HOME="$TMPHOME" XDG_CONFIG_HOME="$TMPHOME/.config" \
       XDG_STATE_HOME="$TMPHOME/.local/state" \
       "$BIN" service install >/tmp/service-smoke.out 2>&1; then
        fail "install claimed success without a user session"
    fi
    cat /tmp/service-smoke.out
    grep -q "user session" /tmp/service-smoke.out \
        || fail "install error did not explain the missing user session"
    [ -f "$TMPHOME/.config/systemd/user/poker-clock.service" ] \
        || fail "unit file was not written"
    systemd-analyze verify "$TMPHOME/.config/systemd/user/poker-clock.service" \
        || fail "systemd-analyze verify rejected the user unit"
    note "generated user unit verified with systemd-analyze"
fi

# ---- Route 2: systemd system unit -----------------------------------------
if [ "$(ps -p 1 -o comm=)" = "systemd" ] && sudo -n true 2>/dev/null; then
    note "systemd is PID 1 and sudo works: real system-unit cycle"
    sudo install -m 0755 "$BIN" /usr/local/bin/poker-clock
    SBIN=/usr/local/bin/poker-clock
    expect_exit 4 "system status before install" sudo "$SBIN" service status --system
    expect_exit 0 "system install" sudo "$SBIN" service install --system
    wait_healthy
    expect_exit 0 "system status running" sudo "$SBIN" service status --system
    systemd-analyze verify /etc/systemd/system/poker-clock.service \
        || fail "systemd-analyze verify rejected the system unit"
    # The hardened unit really runs as a dynamic user.
    systemctl show poker-clock.service -p DynamicUser -p User
    systemctl show poker-clock.service -p DynamicUser | grep -q "DynamicUser=yes" \
        || fail "system unit is not using DynamicUser"

    echo "# smoke marker" | sudo tee -a /etc/poker-clock/config.toml >/dev/null
    expect_exit 0 "system reinstall" sudo "$SBIN" service install --system
    sudo grep -q "smoke marker" /etc/poker-clock/config.toml \
        || fail "reinstall overwrote the system config"
    wait_healthy

    if timeout 10 sudo "$SBIN" serve --config /etc/poker-clock/config.toml \
            >/tmp/service-smoke.out 2>&1; then
        fail "second instance unexpectedly started (system)"
    fi
    grep -q "already using" /tmp/service-smoke.out \
        || fail "second-instance error unclear (system)"

    expect_exit 0 "system stop" sudo "$SBIN" service stop --system
    expect_exit 3 "system status stopped" sudo "$SBIN" service status --system
    expect_exit 0 "system start" sudo "$SBIN" service start --system
    wait_healthy
    journalctl -u poker-clock.service -n 5 --no-pager || true
    expect_exit 0 "system uninstall" sudo "$SBIN" service uninstall --system
    expect_exit 4 "system status after uninstall" sudo "$SBIN" service status --system
    sudo test -f /etc/poker-clock/config.toml \
        || fail "uninstall deleted the system config without --purge"
    sudo test -f /var/lib/poker-clock/poker-clock.db \
        || fail "uninstall deleted the database without --purge"
    expect_exit 0 "system uninstall --purge" sudo "$SBIN" service uninstall --system --purge
    sudo test ! -e /etc/poker-clock || fail "--purge left /etc/poker-clock"
    sudo test ! -e /var/lib/poker-clock || fail "--purge left /var/lib/poker-clock"
    sudo test ! -e /var/lib/private/poker-clock \
        || fail "--purge left the DynamicUser private dir"
    sudo rm -f /usr/local/bin/poker-clock
    REAL_CYCLE_OK=1
    note "system-unit cycle OK"
else
    note "FALLBACK: systemd is not PID 1 here (PID 1: $(ps -p 1 -o comm=)) or no sudo"
fi

[ "$REAL_CYCLE_OK" -eq 1 ] \
    || fail "no real systemd route completed; see FALLBACK notes above"
note "Linux service smoke test passed"
