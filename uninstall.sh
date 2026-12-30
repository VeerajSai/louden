#!/bin/bash
# Remove everything install.sh and import-tuning.py added, and go back to the plain speaker output.
set -euo pipefail
R="$(cd "$(dirname "$0")" && pwd)"
. "$R/common.sh"
speaker=$(installed_speaker)
vol=40
if has_sink "$LOUDEN"; then vol=$(volume "$LOUDEN"); fi
rm -f "${FILES[@]}"
rm -rf "$DIR"
if [ -n "$speaker" ]; then
    restart_audio
    if wait_sink "$speaker"; then
        plain_volume "$speaker" "$vol"
        pactl set-default-sink "$speaker"
    else
        echo "The speaker output is not there right now. Check its volume when it is back, it may be at 100%."
    fi
fi
echo "Louden is removed."
