#!/bin/bash
# Restarts coreaudiod, so everything playing or recording cuts out for a moment.
set -euo pipefail

as_root() { sudo ${SUDO_ASKPASS:+-A} "$@"; }

label=dev.lucasbarake.straightwire
as_root launchctl bootout "system/$label" 2>/dev/null || true
as_root rm -f "/Library/LaunchDaemons/$label.plist" /Library/Logs/straightwire.log
as_root rm -rf /Library/Audio/Plug-Ins/HAL/Straightwire.driver
as_root rm -f /usr/local/bin/straightwire
as_root killall coreaudiod
echo "Straightwire is removed."
