#!/bin/sh
# Remove the files the Poker Clock .pkg installed. Run with sudo.
# Config, database and logs are preserved unless --purge is given
# (same convention as `poker-clock service uninstall`).
set -e

if [ "$(id -u)" != 0 ]; then
    echo "run with sudo: sudo $0 [--purge]" >&2
    exit 1
fi

# Deregister services first so launchd does not respawn a binary
# that is about to disappear. Best effort: they may not exist.
console_user=$(stat -f %Su /dev/console 2>/dev/null || echo "")
if [ -x /usr/local/bin/poker-clock ]; then
    if [ -n "$console_user" ] && [ "$console_user" != root ]; then
        sudo -u "$console_user" /usr/local/bin/poker-clock service uninstall \
            >/dev/null 2>&1 || true
    fi
    /usr/local/bin/poker-clock service uninstall --system >/dev/null 2>&1 || true
fi

rm -f /usr/local/bin/poker-clock
rm -f /usr/local/share/man/man1/poker-clock.1
rm -f /usr/local/share/zsh/site-functions/_poker-clock
rm -f /usr/local/share/fish/vendor_completions.d/poker-clock.fish
rm -f /usr/local/share/bash-completion/completions/poker-clock
rm -rf /usr/local/share/doc/poker-clock
pkgutil --forget com.pokerclock.pkg >/dev/null 2>&1 || true

if [ "$1" = "--purge" ]; then
    # Per-user data lives in the console user's home; system data
    # in /Library. Remove both.
    if [ -n "$console_user" ] && [ "$console_user" != root ]; then
        home=$(dscl . -read "/Users/$console_user" NFSHomeDirectory 2>/dev/null | awk '{print $2}')
        if [ -n "$home" ]; then
            rm -rf "$home/Library/Application Support/Poker Clock" \
                   "$home/Library/Logs/Poker Clock"
        fi
    fi
    rm -rf "/Library/Application Support/Poker Clock" \
           "/Library/Logs/Poker Clock"
    echo "Poker Clock removed, including config, database and logs."
else
    echo "Poker Clock removed. Config, database and logs were kept" \
         "(~/Library/Application Support/Poker Clock, or /Library" \
         "for the system daemon); re-run with --purge to delete them."
fi
