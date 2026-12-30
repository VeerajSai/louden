# Tuning

## Importing

`import-tuning.py` reads one PipeWire config made by
[speaker-tuning-to-easyeffects](https://github.com/antoinecellerier/speaker-tuning-to-easyeffects). It needs Python
with NumPy and SciPy, the same as that project.

The options in the README matter:

- `--pipewire-confd-dir ~/tuning` only writes files. Without it, the converter also activates its own filter, and your
  tuning would be applied twice. `install.sh` stops if it finds that filter active.
- `--speaker-port-hook off` leaves out a script that only the converter's own filter needs.
- `--no-validate` skips the check for LSP and Calf plugins. Louden doesn't use them.

If the converter doesn't find your tuning by itself, give it the driver file or the XML as the first argument. If your
config has another name than `Dolby_Balanced.conf`, import that one.

The import writes two files to `~/.config/pipewire/louden/`:

- `eq.wav`: the converter's impulse response and EQ, folded into one. It is as short as possible while staying within
  0.5 dB from 20 Hz to 20 kHz.
- `controls.conf`: the band splits, limits and gains. See [settings.md](settings.md).

## What fits

Louden can import a tuning with an impulse response, any number of LSP equalizers, one LSP band compressor used as a
limiter, and one LSP peak limiter.

It stops if the tuning has anything else: a second band compressor, a bass enhancer, stereo tools, limits that react to
the average level, or different attack and release times per band. Then keep using the converter's own filter, which
supports all of these. A volume leveler in the tuning is left out, because Louden has its own.

## If it still buzzes

On my Zenbook the converted limits still let some loud notes buzz. I lowered the limits of the bands where that happened
until it stopped. To do the same, lower `reg_thr0_db` to `reg_thr7_db` in `controls.conf` a few dB at a time and run
`install.sh` again.

## Going back

To go back to no tuning, delete `eq.wav` and `controls.conf` and run `install.sh` again.

If you use Easy Effects, turn off its preset for the speakers. Otherwise both will process the sound.
