#!/usr/bin/env bash
# Real launchd smoke test for `poker-clock service …`:
# LaunchAgent install -> healthcheck -> stop -> start ->
# uninstall against the runner's GUI domain, with a throwaway
# HOME so config/data/logs/plist are isolated and assertable.
set -u

BIN="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
HEALTH_URL="http://127.0.0.1:3000/health"
export HOME="$(mktemp -d)"
CONFIG="$HOME/Library/Application Support/Poker Clock/config.toml"
DATA_DIR="$HOME/Library/Application Support/Poker Clock"
LOG_FILE="$HOME/Library/Logs/Poker Clock/poker-clock.log"
PLIST="$HOME/Library/LaunchAgents/com.pokerclock.server.plist"

fail() {
    echo "FAIL: $*" >&2
    echo "--- launchctl print gui/$(id -u)/com.pokerclock.server ---" >&2
    launchctl print "gui/$(id -u)/com.pokerclock.server" >&2 || true
    echo "--- log file ---" >&2
    cat "$LOG_FILE" >&2 || true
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

note "launchd domain: gui/$(id -u)"
launchctl print "gui/$(id -u)" >/dev/null 2>&1 \
    || fail "no GUI launchd domain for this user; LaunchAgent cannot run here"

expect_exit 4 "status before install" "$BIN" service status
expect_exit 0 "install" "$BIN" service install
[ -f "$PLIST" ] || fail "plist not written: $PLIST"
plutil -lint "$PLIST" || fail "plutil rejected the plist"
wait_healthy
expect_exit 0 "status running" "$BIN" service status
launchctl print "gui/$(id -u)/com.pokerclock.server" | grep -q "state = running" \
    || fail "launchctl does not report the agent running"
[ -f "$LOG_FILE" ] || fail "log file not created: $LOG_FILE"
grep -q "config:" "$LOG_FILE" || fail "log file has no startup lines"

note "reinstall preserves an edited config"
echo "# smoke marker" >>"$CONFIG"
expect_exit 0 "reinstall" "$BIN" service install
grep -q "smoke marker" "$CONFIG" || fail "reinstall overwrote the config"
wait_healthy

note "second instance on the same DB is refused"
# No GNU timeout on macOS: background + watchdog.
"$BIN" serve --config "$CONFIG" >/tmp/service-smoke.out 2>&1 &
second_pid=$!
( sleep 10; kill "$second_pid" 2>/dev/null ) &
watchdog_pid=$!
if wait "$second_pid"; then
    kill "$watchdog_pid" 2>/dev/null
    fail "second instance unexpectedly started"
fi
kill "$watchdog_pid" 2>/dev/null
grep -q "already using" /tmp/service-smoke.out \
    || fail "second-instance error unclear: $(cat /tmp/service-smoke.out)"

expect_exit 0 "stop" "$BIN" service stop
expect_exit 3 "status stopped" "$BIN" service status
expect_exit 0 "start" "$BIN" service start
wait_healthy
expect_exit 0 "status running again" "$BIN" service status

expect_exit 0 "uninstall" "$BIN" service uninstall
expect_exit 4 "status after uninstall" "$BIN" service status
[ ! -e "$PLIST" ] || fail "uninstall left the plist"
[ -f "$CONFIG" ] || fail "uninstall deleted the config without --purge"
[ -f "$DATA_DIR/poker-clock.db" ] || fail "uninstall deleted the database without --purge"

note "install --no-start registers without starting"
expect_exit 0 "install --no-start" "$BIN" service install --no-start
expect_exit 3 "status installed-not-running" "$BIN" service status
expect_exit 0 "start after --no-start" "$BIN" service start
wait_healthy

expect_exit 0 "uninstall --purge" "$BIN" service uninstall --purge
[ ! -e "$DATA_DIR" ] || fail "--purge left the data/config dir"
[ ! -e "$HOME/Library/Logs/Poker Clock" ] || fail "--purge left the log dir"

note "macOS LaunchAgent smoke test passed"

# ---- LaunchDaemon (--system) cycle -------------------------------------
# Real system-domain registration via sudo: plist in
# /Library/LaunchDaemons, config/data in
# /Library/Application Support/Poker Clock, logs in /Library/Logs.
note "LaunchDaemon cycle (sudo, system domain)"
sudo "$BIN" service uninstall --system --purge >/dev/null 2>&1 || true
# The daemon refuses to run as root: create the hidden
# _pokerclock account (free UID below 500) first.
if ! id _pokerclock >/dev/null 2>&1; then
    uid=499
    while dscl . -search /Users UniqueID "$uid" 2>/dev/null | grep -q .; do
        uid=$((uid - 1))
    done
    echo "creating _pokerclock with uid $uid"
    sudo dscl . -create /Users/_pokerclock
    sudo dscl . -create /Users/_pokerclock RealName "Poker Clock"
    sudo dscl . -create /Users/_pokerclock UniqueID "$uid"
    sudo dscl . -create /Users/_pokerclock PrimaryGroupID 20
    sudo dscl . -create /Users/_pokerclock UserShell /usr/bin/false
    sudo dscl . -create /Users/_pokerclock NFSHomeDirectory /var/empty
    sudo dscl . -create /Users/_pokerclock IsHidden 1
fi
# System registration requires a root-owned binary.
sudo install -m 0755 "$BIN" /usr/local/bin/poker-clock
SBIN=/usr/local/bin/poker-clock
expect_exit 4 "daemon status before install" sudo "$SBIN" service status --system
expect_exit 0 "daemon install" sudo "$SBIN" service install --system
grep -q "<key>UserName</key>" /Library/LaunchDaemons/com.pokerclock.server.plist \
    || fail "daemon plist has no UserName (would run as root)"
grep -A1 "<key>UserName</key>" /Library/LaunchDaemons/com.pokerclock.server.plist \
    | grep -q "_pokerclock" || fail "daemon UserName is not _pokerclock"
[ -f /Library/LaunchDaemons/com.pokerclock.server.plist ] \
    || fail "daemon plist not written"
plutil -lint /Library/LaunchDaemons/com.pokerclock.server.plist \
    || fail "plutil rejected the daemon plist"
wait_healthy
expect_exit 0 "daemon status running" sudo "$SBIN" service status --system
launchctl print system/com.pokerclock.server | grep -q "state = running" \
    || fail "launchctl does not report the daemon running"
sudo test -f "/Library/Logs/Poker Clock/poker-clock.log" \
    || fail "daemon log file not created"
expect_exit 0 "daemon stop" sudo "$SBIN" service stop --system
expect_exit 3 "daemon status stopped" sudo "$SBIN" service status --system
expect_exit 0 "daemon start" sudo "$SBIN" service start --system
wait_healthy
expect_exit 0 "daemon uninstall" sudo "$SBIN" service uninstall --system
expect_exit 4 "daemon status after uninstall" sudo "$SBIN" service status --system
[ ! -e /Library/LaunchDaemons/com.pokerclock.server.plist ] \
    || fail "daemon uninstall left the plist"
sudo test -f "/Library/Application Support/Poker Clock/config.toml" \
    || fail "daemon uninstall deleted the config without --purge"
expect_exit 0 "daemon uninstall --purge" sudo "$SBIN" service uninstall --system --purge
sudo rm -f /usr/local/bin/poker-clock
sudo test ! -e "/Library/Application Support/Poker Clock" \
    || fail "daemon --purge left the data/config dir"
sudo test ! -e "/Library/Logs/Poker Clock" \
    || fail "daemon --purge left the log dir"
note "macOS LaunchDaemon smoke test passed"
