#!/bin/bash
# usage: scripts/install.sh [--follow <device uid>] [--default-input]
#
# Restarts coreaudiod, so everything playing or recording cuts out for a moment.
set -euo pipefail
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

[[ -d build/Straightwire.driver && -x build/straightwire ]] || scripts/build.sh

if [[ -z "$follow" ]]; then
    follow=$(build/straightwire devices | sed -n 's/^\* \(.*\)  .*$/\1/p')
    if [[ -z "$follow" || "$follow" == Straightwire_UID ]]; then
        echo "Say which microphone to keep in step with, using --follow:" >&2
        build/straightwire devices >&2
        exit 2
    fi
fi

# Lets a script supply the password through SUDO_ASKPASS.
as_root() { sudo ${SUDO_ASKPASS:+-A} "$@"; }

driver=/Library/Audio/Plug-Ins/HAL/Straightwire.driver
as_root rm -rf "$driver"
as_root cp -R build/Straightwire.driver "$driver"
as_root chown -R root:wheel "$driver"
as_root mkdir -p /usr/local/bin
as_root install -o root -g wheel -m 755 build/straightwire /usr/local/bin/straightwire
as_root killall coreaudiod

for _ in $(seq 1 30); do
    /usr/local/bin/straightwire status >/dev/null 2>&1 && break
    sleep 0.5
done
/usr/local/bin/straightwire status >/dev/null

label=dev.lucasbarake.straightwire
agent=~/Library/LaunchAgents/$label.plist
mkdir -p ~/Library/LaunchAgents
cp "bundle/$label.plist" "$agent"
plutil -insert ProgramArguments -string "$follow" -append "$agent"
[[ -z "$default_input" ]] || plutil -insert ProgramArguments -string --default-input -append "$agent"
plutil -insert StandardErrorPath -string ~/Library/Logs/straightwire.log "$agent"
launchctl bootout "gui/$(id -u)/$label" 2>/dev/null || true
launchctl bootstrap "gui/$(id -u)" "$agent"

echo "Straightwire is installed and follows $follow."
