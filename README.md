<div align="center">

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset=".github/assets/social-preview.png">
  <source type="image/avif" srcset=".github/assets/intro.avif">
  <img src=".github/assets/hero.webp" alt="Louden. Louder, more even laptop speakers on Linux." width="100%">
</picture>

[![build](https://img.shields.io/github/actions/workflow/status/VeerajSai/louden/build.yml?branch=main&style=flat-square&labelColor=0B0B0C&color=FF6A00)](https://github.com/VeerajSai/louden/actions/workflows/build.yml)
[![release](https://img.shields.io/github/v/release/VeerajSai/louden?style=flat-square&labelColor=0B0B0C&color=FF6A00)](https://github.com/VeerajSai/louden/releases/latest)
[![license](https://img.shields.io/badge/license-LGPL--3.0--or--later-FF6A00?style=flat-square&labelColor=0B0B0C)](LICENSE)

**[Louden and Dolby](#louden-and-dolby)** · **[Install](#install)** · **[Import a tuning](#import-your-laptops-tuning)** · **[How it works](#how-it-works)** · **[Benchmarks](#benchmarks)** · **[Tested laptops](#tested-laptops)**

</div>

Louden is a small PipeWire filter for Linux laptop speakers that sound quiet or tinny. It evens out the volume, and with your laptop's own tuning it also corrects the sound and holds back buzz.

<!-- VIDEO: on GitHub, edit this file and drop louden-intro.mp4 on this line -->

<p align="center"><img src=".github/assets/dolby.webp" alt="57 times smaller than the Dolby code on the same laptop. Louden is 0.1 MB with no background service. Dolby on Windows is 5.8 MB plus a service that is always running." width="100%"></p>

<p align="center"><img src=".github/assets/levels.webp" alt="Loudness of a test signal with a quiet, a normal and a loud part. The gap between quiet and loud is 18 dB without Louden and 2 dB with it." width="100%"></p>

<p align="center"><sub>Louden's auto volume on a test signal.</sub></p>

| While playing | When idle | RAM | On disk | Delay |
|:---:|:---:|:---:|:---:|:---:|
| **1.1%** of one P-core | **0%** | **3 to 5 MB** | **0.1 MB** | **8.3 ms** |

It works for every app, with no window and no extra process. [How I measured](docs/benchmarks.md).

## Louden and Dolby

My laptop has Dolby built in on Windows, but Linux has nothing like it out of the box. I measured both on that same laptop.

| | Louden on Linux | Dolby on Windows |
|---|:---:|:---:|
| Audio code on disk | **0.1 MB** | 5.8 MB |
| Background service | **None** | 2 processes, always running |
| CPU while playing, of one core | 1.1% | 1.7% (0.3 to 3.5% between runs) |
| Works on Linux | **Yes** | No |
| Auto volume, EQ, band limits | Yes | Yes |
| Surround, dialogue boost, headphones | No | **Yes** |

The size and the missing service are clear differences. The CPU numbers are too close and too noisy to call, and they come from two different systems. I have not compared the sound with instruments. [How I measured](docs/dolby.md).

## Install

You need an x86-64 laptop with PipeWire 1.0, WirePlumber 0.5 and `pactl`, or newer.

```sh
curl -LO https://github.com/VeerajSai/louden/releases/latest/download/louden-x86_64.tar.gz
tar xf louden-x86_64.tar.gz
./louden/install.sh
```

It asks which output is your speaker, restarts the sound system and starts at 40% volume or less. To remove everything, run `./louden/uninstall.sh`.

> [!WARNING]
> Too much volume can damage small speakers. Start low, and use it at your own risk.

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

<p align="center"><img src=".github/assets/chain.webp" alt="Sound passes through auto volume, EQ, the 8-band limiter and the peak limiter." width="100%"></p>

- **Auto volume** measures loudness the way broadcasters do (ITU-R BS.1770) and moves it toward -14 LUFS, with at most 12 dB of boost. After a short bang, quiet sound is back within 2 seconds.
- **EQ** turns your tuning into one short impulse response, played by PipeWire's own convolver.
- **8-band limiter** turns each band down only when it gets too loud for the speaker. It follows the design of the LSP multiband compressor.
- **Peak limiter** looks 1 ms ahead and stops peaks at about -1 dB. The volume slider sits before both limiters, so they also hold above 100%.

## Benchmarks

<p align="center"><img src=".github/assets/benchmark.webp" alt="Time per stereo frame on an i5-12500H P-core, lower is better. Louden 29 ns, LSP Plugins 570 ns. Louden is 19.7 times faster." width="100%"></p>

This is the 8-band limiter alone against LSP Plugins 1.2.38, in Balanced mode, with the same settings and output within 0.2 dB. On an E-core it is 91 ns against 1368 ns. To repeat it on CPUs 2 and 12:

```sh
./build.sh && python3 bench/vs_lsp.py 2 12
```

## When not to use this

- Tested on one laptop.
- No surround, no voice boost.
- After a loud scene, quiet sound takes about 5 to 13 seconds to come back up.
- The 8-band limiter listens to left and right together. Sound on one side only, or in opposite phase, is not fully held.
- Peaks between samples can go slightly over -1 dB.
- If your headphone jack shares an output with the speakers, headphones go through Louden too.

## Tested laptops

| Laptop | System | Result | Reported by |
|---|---|---|---|
| ASUS Zenbook UX5401ZAS | Garuda Linux, PipeWire 1.6.12 | Speakers work, headphones not tested | [VeerajSai](https://github.com/VeerajSai) |

**Got another laptop?** [Tell me how it went](https://github.com/VeerajSai/louden/issues/new?template=laptop.yml), also if it doesn't work.

## Credits

[LSP Plugins](https://github.com/lsp-plugins) for the limiter designs, and [speaker-tuning-to-easyeffects](https://github.com/antoinecellerier/speaker-tuning-to-easyeffects) for reading the tunings.

I built this with AI help.

License: [LGPL-3.0-or-later](LICENSE).
