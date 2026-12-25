#!/bin/bash
# usage: scripts/install.sh [--follow <device uid>] [--default-input]
#
# Restarts coreaudiod, so everything playing or recording cuts out for a moment.
set -euo pipefail
umask 022
cd "$(dirname "$0")/.."

follow=
default_input=
while [[ $# -gt 0 ]]; do
    case "$1" in
        --follow) follow=${2:?--follow needs a device UID}; shift 2 ;;
        --default-input) default_input=yes; shift ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
done

scripts/build.sh

if [[ -z "$follow" ]]; then
    follow=$(build/straightwire devices | sed -n $'s/^\\* \\([^\t]*\\)\t.*$/\\1/p')
    if [[ -z "$follow" || "$follow" == Straightwire_UID ]]; then
        echo "Say which microphone to keep in step with, using --follow:" >&2
        build/straightwire devices >&2
        exit 2
    fi
fi
if [[ "$follow" == Straightwire_UID || "$follow" == -* ]]; then
    echo "--follow needs the UID of a real device, not $follow" >&2
    exit 2
fi
build/straightwire devices | cut -c3- | cut -f1 | grep -Fx -- "$follow" >/dev/null ||
    echo "warning: $follow is not connected, so its clock is not followed until it is" >&2

# Lets a script supply the password through SUDO_ASKPASS.
as_root() { sudo ${SUDO_ASKPASS:+-A} "$@"; }

as_root launchctl bootout system/dev.lucasbarake.straightwire 2>/dev/null || true

driver=/Library/Audio/Plug-Ins/HAL/Straightwire.driver
as_root rm -rf "$driver"
as_root cp -R build/Straightwire.driver "$driver"
as_root chown -R root:wheel "$driver"
as_root chmod -R u=rwX,go=rX "$driver"
as_root mkdir -p /usr/local/bin
as_root install -o root -g wheel -m 755 build/straightwire /usr/local/bin/straightwire
old=$(pgrep -x coreaudiod || true)
as_root killall coreaudiod

for _ in $(seq 1 30); do
    [[ "$(pgrep -x coreaudiod)" != "$old" ]] && /usr/local/bin/straightwire status >/dev/null 2>&1 && break
    sleep 0.5
done
/usr/local/bin/straightwire status >/dev/null

# A service, not a login item: macOS asks for microphone permission when a
# program in someone's session starts a device that has a microphone, even only
# to read its clock, and every app's audio waits until the question is answered.
label=dev.lucasbarake.straightwire
service=$(mktemp)
trap 'rm -f "$service"' EXIT
cp "bundle/$label.plist" "$service"
plutil -insert ProgramArguments -string "$follow" -append "$service"
[[ -z "$default_input" ]] || plutil -insert ProgramArguments -string --default-input -append "$service"
as_root install -o nobody -g wheel -m 644 /dev/null /Library/Logs/straightwire.log
as_root install -o root -g wheel -m 644 "$service" "/Library/LaunchDaemons/$label.plist"
as_root launchctl bootstrap system "/Library/LaunchDaemons/$label.plist"

echo "Straightwire is installed and follows $follow."
