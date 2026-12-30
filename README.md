# Louden

Louden is a small PipeWire filter for Linux laptop speakers that sound quiet or tinny. It evens out the volume, and with your laptop's own tuning it also corrects the sound and holds back buzz.

[![build](https://github.com/VeerajSai/louden/actions/workflows/build.yml/badge.svg)](https://github.com/VeerajSai/louden/actions/workflows/build.yml)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/chart-dark.svg">
  <img alt="8-band limiter, time per frame, lower is better. LSP Plugins 570 ns, Louden 29 ns. Intel Core i5-12500H." src="docs/images/chart-light.svg">
</picture>

- Quiet scenes come up by as much as 12 dB, loud ones come down.
- With your laptop's tuning, eight limiters hold back the notes that make small speakers buzz.
- It works for every app, with no window and no extra process.
- It costs about 1.1% of one P-core while playing and 0% when idle, 3 to 5 MB of RAM, 0.1 MB of disk and 8.3 ms of delay ([how I measured](docs/benchmarks.md)).

## Install

You need an x86-64 laptop with PipeWire 1.0, WirePlumber 0.5 and `pactl`, or newer.

```sh
curl -LO https://github.com/VeerajSai/louden/releases/latest/download/louden-x86_64.tar.gz
tar xf louden-x86_64.tar.gz
./louden/install.sh
```

It asks which output is your speaker, restarts the sound system and starts at 40% volume or less. To remove everything, run `./louden/uninstall.sh`.

## Import your laptop's tuning

Without a tuning, only the auto volume and the peak limiter run. [speaker-tuning-to-easyeffects](https://github.com/antoinecellerier/speaker-tuning-to-easyeffects) can read the Dolby tuning from a mounted Windows partition or a driver download. In its folder, run:

```sh
python3 dolby_to_pipewire.py --pipewire-confd-dir ~/tuning --speaker-port-hook off --no-validate
```

Then, next to the `louden` folder:

```sh
./louden/import-tuning.py ~/tuning/Dolby_Balanced.conf
./louden/install.sh
```

If Louden can't reproduce the tuning, the import says why and changes nothing. More in [docs/tuning.md](docs/tuning.md).

## How it works

**Auto volume.** It measures loudness the way broadcasters do (ITU-R BS.1770) and moves it toward -14 LUFS. After a short bang, quiet sound is back within 2 seconds.

**EQ.** Your tuning becomes one short impulse response, played by PipeWire's own convolver.

**8-band limiter.** Each band is turned down only when it gets too loud for the speaker. It follows the design of the LSP multiband compressor.

**Peak limiter.** It looks 1 ms ahead and stops peaks at about -1 dB. The volume slider sits before both limiters, so they also hold above 100%.

## Benchmarks

| Time per stereo frame | Louden | LSP Plugins 1.2.38 |
|---|---|---|
| P-core | 29 ns | 570 ns |
| E-core | 91 ns | 1368 ns |

The 8-band limiter alone, on an i5-12500H in Balanced mode. Both had the same settings, and their output was within 0.2 dB. To repeat it on CPUs 2 and 12:

```sh
./build.sh && python3 bench/vs_lsp.py 2 12
```

## When not to use this

- Tested on one laptop.
- No surround, no voice boost.
- After a loud scene, quiet sound takes about 5 to 10 seconds to come back up.
- The 8-band limiter listens to left and right together. Sound on one side only, or in opposite phase, is not fully held.
- Peaks stop at about -1 dB. Peaks between samples can go slightly over.
- If your headphone jack shares an output with the speakers, headphones go through Louden too.

Too much volume can damage small speakers. Start low, and use it at your own risk.

## Tested laptops

| Laptop | System | Result | Reported by |
|---|---|---|---|
| ASUS Zenbook UX5401ZAS | Garuda Linux, PipeWire 1.6.12 | Works, imported tuning with lower limits | [VeerajSai](docs/benchmarks.md) |

To add yours, [fill in this form](https://github.com/VeerajSai/louden/issues/new?template=laptop.yml), also if it doesn't work.

## Credits

[LSP Plugins](https://github.com/lsp-plugins) for the limiter designs, and [speaker-tuning-to-easyeffects](https://github.com/antoinecellerier/speaker-tuning-to-easyeffects) for reading the tunings.

I built this with AI help.

License: [LGPL-3.0-or-later](LICENSE).
