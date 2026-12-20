#!/bin/sh
# Remove the files the Poker Clock .pkg installed. Run with sudo.
# Config, database and logs are preserved unless --purge is given
# (same convention as `poker-clock service uninstall`).
set -e
set -f # no glob expansion in safe_rm_rf path splitting

if [ "$(id -u)" != 0 ]; then
    echo "run with sudo: sudo $0 [--purge]" >&2
    exit 1
fi

# Recursive delete as root must not follow symlinks planted in
# user-controlled path components: refuse if any component of
# the target (below the given trusted prefix) is a symlink.
# Usage: safe_rm_rf <trusted-prefix> <target>
safe_rm_rf() {
    prefix=$1
    target=$2
    case "$target" in
        "$prefix"/*) ;;
        *)
            echo "refusing to delete $target (outside $prefix)" >&2
            return 0
            ;;
    esac
    rest=${target#"$prefix"/}
    current=$prefix
    old_ifs=$IFS
    IFS=/
    # shellcheck disable=SC2086
    set -- $rest
    IFS=$old_ifs
    for component in "$@"; do
        current="$current/$component"
        if [ -L "$current" ]; then
            echo "refusing to delete $target: $current is a symlink" >&2
            return 0
        fi
    done
    rm -rf "$target"
}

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
safe_rm_rf /usr/local/share/doc /usr/local/share/doc/poker-clock
pkgutil --forget com.pokerclock.pkg >/dev/null 2>&1 || true

if [ "$1" = "--purge" ]; then
    # Per-user data lives in the console user's home; system data
    # in /Library. Remove both.
    if [ -n "$console_user" ] && [ "$console_user" != root ]; then
        # Parse the full value (homes may contain spaces).
        home=$(dscl . -read "/Users/$console_user" NFSHomeDirectory 2>/dev/null \
            | sed -n 's/^NFSHomeDirectory: //p' | head -1)
        case "$home" in
            /Users/*)
                safe_rm_rf "$home" "$home/Library/Application Support/Poker Clock"
                safe_rm_rf "$home" "$home/Library/Logs/Poker Clock"
                ;;
            *)
                echo "refusing to purge under unexpected home: $home" >&2
                ;;
        esac
    fi
    safe_rm_rf /Library "/Library/Application Support/Poker Clock"
    safe_rm_rf /Library "/Library/Logs/Poker Clock"
    echo "Poker Clock removed, including config, database and logs."
else
    echo "Poker Clock removed. Config, database and logs were kept" \
         "(~/Library/Application Support/Poker Clock, or /Library" \
         "for the system daemon); re-run with --purge to delete them."
fi
