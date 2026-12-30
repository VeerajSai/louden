# Settings

Put settings in `~/.config/pipewire/louden/controls.conf`, one `name = value` per line, and run `install.sh` again. An
import overwrites this file.

These are the settings of the 8-band limiter and the peak limiter. The auto volume has no settings here. Its values are
in [pre.rs](../crates/core/src/pre.rs).

| Name | Default | What it does |
|---|---|---|
| `reg_bypass` | 1 | 1 turns the 8-band limiter off. An import sets it to 0 |
| `reg_in_gain_db` | 0 | Gain before the 8-band limiter |
| `reg_split1` to `reg_split7` | 100 to 6400 | Hz between the bands |
| `reg_thr0_db` to `reg_thr7_db` | 0 | Limit of each band. 60 means never |
| `reg_attack_ms`, `reg_release_ms` | 20, 50 | How fast a band is turned down and back up |
| `reg_ratio`, `reg_knee_db` | 100, 6 | How hard the limit is, and how softly it starts |
| `out_gain_db` | 0 | Gain between the two limiters |
| `tp_bypass` | 0 | 1 turns the peak limiter off. Don't |
| `tp_ceiling_db` | -1 | Highest peak |
| `tp_release_ms` | 5 | How fast the peak limiter lets go |
| `tp_alr`, `tp_alr_...` | 1 | Slower level control inside the peak limiter, as in LSP Limiter |
| `over_tighten` | 0 | Above 100% volume, lower the band limits by this share of the extra gain in dB |
| `over_from_hz`, `over_to_hz` | 20, 20000 | Only for bands inside this range |

`over_tighten` is for speakers that are clean at 100% but buzz at 150%. The slider is steep up there: 150% is 10.6 dB
more gain. With 0.25, the limits drop by a quarter of that, 2.6 dB. I use 0.25 on my laptop, for the bands that buzz.
