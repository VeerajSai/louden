#!/bin/bash
# install.sh must check versions before it changes anything. Uses fake commands and an empty home folder.
# shellcheck disable=SC2016 # the fake commands expand their own variables
set -euo pipefail
R="$(cd "$(dirname "$0")/.." && pwd)"
T=$(mktemp -d)
trap 'rm -rf "$T"' EXIT
mkdir "$T/bin" "$T/home"
printf '#!/bin/sh\necho "$ARCH"\n' >"$T/bin/uname"
printf '#!/bin/sh\nprintf "pipewire\\nCompiled with libpipewire 9.9.9\\nLinked with libpipewire %%s\\n" "$PW"\n' >"$T/bin/pipewire"
printf '#!/bin/sh\nprintf "wireplumber\\nCompiled with libwireplumber 9.9.9\\nLinked with libwireplumber %%s\\n" "$WP"\n' >"$T/bin/wireplumber"
printf '#!/bin/sh\nexit 0\n' >"$T/bin/pactl" # lists no outputs, so install.sh always stops before it changes anything
printf '#!/bin/sh\necho "systemctl was called"\n' >"$T/bin/systemctl"
chmod +x "$T"/bin/*

# check NAME ARCH PIPEWIRE WIREPLUMBER WANTED_PATTERN [UNWANTED_TEXT]
check() {
    out=$(env -u XDG_CONFIG_HOME -u XDG_DATA_HOME HOME="$T/home" PATH="$T/bin:$PATH" ARCH="$2" PW="$3" WP="$4" \
        "$R/install.sh" 2>&1 </dev/null) && { echo "FAIL $1: did not stop"; exit 1; }
    if [[ "$out" != *$5* ]] || { [ -n "${6:-}" ] && [[ "$out" == *"$6"* ]]; } || [ -n "$(ls -A "$T/home")" ]; then
        printf 'FAIL %s:\n%s\n' "$1" "$out"
        exit 1
    fi
    echo "ok   $1: ${out%%$'\n'*}"
}
GOES_ON="louden: *no*found" # the next stop: no plugin built yet, or no sound outputs
check "old PipeWire" x86_64 0.3.65 0.5.2 "PipeWire 0.3.65 is too old, Louden needs 1.0 or newer."
check "old WirePlumber" x86_64 1.0.5 0.4.17 "WirePlumber 0.4.17 is too old, Louden needs 0.5 or newer."
check "oldest that works" x86_64 1.0.0 0.5.0 "$GOES_ON" needs
check "new" x86_64 1.10.2 0.10.1 "$GOES_ON" needs
check "next major" x86_64 2.0 1.0 "$GOES_ON" needs
check "unreadable PipeWire" x86_64 "" 0.5.2 "Warning: could not read the PipeWire version*$GOES_ON" "too old"
check "unreadable WirePlumber" x86_64 1.0.5 git "Warning: could not read the WirePlumber version*$GOES_ON" "too old"
check "not x86-64" aarch64 1.0.5 0.5.2 "this machine is aarch64, and Louden only works on x86-64."
