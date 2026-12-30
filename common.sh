# shellcheck shell=bash
# shellcheck disable=SC2034 # used by install.sh and uninstall.sh
LOUDEN=effect_input.louden
CONF="${XDG_CONFIG_HOME:-$HOME/.config}"
DIR="$CONF/pipewire/louden"
FILES=("$CONF/pipewire/pipewire.conf.d/60-louden.conf"
       "$CONF/wireplumber/wireplumber.conf.d/60-louden.conf"
       "${XDG_DATA_HOME:-$HOME/.local/share}/wireplumber/scripts/louden-default.lua")

die() { echo "louden: $*" >&2; exit 1; }
command -v pactl >/dev/null || die "pactl not found, install it first (package pulseaudio-utils or libpulse)"

volume() { LC_ALL=C pactl get-sink-volume "$1" | awk -F/ 'NR==1{gsub(/[ %]/,"",$2);print $2}'; }
# the plain speaker output has no protection: never leave it louder than the given volume or 100%
plain_volume() { pactl set-sink-volume "$1" "$(($2 > 100 ? 100 : $2))%"; }
has_sink() { pactl list short sinks | awk -v s="$1" '$2==s{f=1} END{exit !f}'; }
wait_sink() { for _ in $(seq 20); do has_sink "$1" && return 0; sleep 0.5; done; return 1; }
installed_speaker() { sed -n 's/.*target\.object = "\(.*\)"/\1/p' "${FILES[0]}" 2>/dev/null || true; }
restart_audio() { systemctl --user restart pipewire pipewire-pulse wireplumber; }
