# Benchmarks

Everything here was measured in December 2026 on one laptop: ASUS Zenbook UX5401ZAS, i5-12500H, Balanced power mode,
plugged in, PipeWire 1.6.12. The CPU and RAM tests ran with my imported tuning, on the same engine before I renamed it
to Louden.

## 8-band limiter against LSP Plugins

`bench/vs_lsp.py` loads Louden and the LSP multiband compressor (1.2.38) directly, without PipeWire, and gives both the
same settings and the same pink noise. All eight bands are limiting. A frame is one left and one right sample. The times
are the median of 5 runs of 10 seconds, alternating between the two.

| | Louden | LSP Plugins | |
|---|---|---|---|
| P-core (CPU 2) | 29 ns | 570 ns | 19.7x |
| E-core (CPU 12) | 91 ns | 1368 ns | 15.0x |

With my own tuning instead of these neutral settings, Louden needs 33 ns on the P-core, so 17x.

The biggest difference between the two outputs, in 1/3-octave bands from 50 Hz to 16 kHz:

| Noise level | How much LSP turns it down | Biggest difference |
|---|---|---|
| -30 dBFS | 0.3 dB | 0.00 dB |
| -20 dBFS (speed test) | 3.6 dB | 0.16 dB |
| -10 dBFS | 12.5 dB | 0.89 dB |

Louden updates the band gains every 16 samples instead of every sample, which saves time. Under heavy limiting the two
outputs differ more, as the table shows. LSP's compressor can also do much more than this one job.

## Auto volume

I ran a 23-second test signal through the auto volume offline: 9 s quiet, 7 s normal, 7 s loud. It is a test signal, not
music. The gap between the quiet and the loud part went from 17.8 dB to 1.6 dB, in BS.1770 loudness of each whole part.

The result depends on the level: with pink noise and the same gap, I measured 2.4 to 8.2 dB, because the boost stops at
12 dB.

## CPU while playing: about 1.1% of one P-core

Looped pink noise at a 1024-sample buffer, in 60-second windows. I read the CPU time of PipeWire, pipewire-pulse and
WirePlumber with sound going through the engine, then straight to the speaker, three times each in turn. The medians were
2.88% and 1.76%, so the engine costs 1.1%. That includes PipeWire's own work for the filter. The core ran at about 1.1 GHz,
so it is a share of a slow clock. With nothing playing, all three used 0%.

## RAM: 3 to 5 MB

I started a fresh, separate PipeWire with and without the engine and read its private memory while noise was playing, 8
rounds each. The difference was 2.8 MiB on my laptop and about 5 MiB on a second test machine. Most of it is PipeWire's
own filter code: on my laptop, the plugin and the EQ were 0.8 MiB of the 2.8.

## Delay: 8.3 ms

This is the sum of the delays in the code: 5 ms to look ahead for the auto volume, 2.2 ms for the 8-band limiter and
1.1 ms for the peak limiter. That makes 398 samples at 48 kHz.

## Disk: about 0.1 MB

The installed files with a tuning add up to 101,448 bytes. The plugin itself is 87,344.

Louden and Dolby on the same laptop: [dolby.md](dolby.md).
