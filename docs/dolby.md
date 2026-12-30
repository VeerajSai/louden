# Louden and Dolby, measured on one laptop

ASUS Zenbook UX5401ZAS, i5-12500H, dual boot. Measured in December 2026, plugged in, Balanced mode, playing looped pink noise. Dolby was on its Dynamic profile (DAX3 3.30705.750.0). Louden's CPU was measured with my imported tuning.

## Size

| | Bytes | What is counted |
|---|---|---|
| Louden | 101,448 | Everything installed: plugin, EQ, settings and scripts |
| Dolby | 5,815,864 | Only the 3 Dolby driver DLLs that were loaded while playing |

That is 57 times. The Dolby number leaves out its service (2,732,536 bytes), its tuning file (101,315 bytes) and the Dolby Access app, so it is the low end.

## Background service

Dolby runs `DAX3API.exe` as two processes that start with Windows. They used about 4.5 MB of private memory and close to 0% CPU. Louden is a plugin inside PipeWire and has no process of its own.

## CPU while playing

60-second windows, on and off in turn, three rounds each. The number is the difference between on and off, as a share of one core.

| | Median on minus median off | Difference in each round |
|---|---|---|
| Louden | 1.1% | 1.1 to 1.5% |
| Dolby | 1.7% | 0.25 / 3.06 / 3.48% |

Don't read this as a win. The Dolby rounds vary a lot, the two systems count CPU time differently, and I did not record the clock speed on Windows. More on the Louden numbers is in [benchmarks.md](benchmarks.md).

## Memory

Not comparable. For Dolby I could only switch the processing off while its code stayed loaded, which gave 3.3 MiB. For Louden I compared PipeWire with and without the whole engine, which gave 2.8 MiB.

## What this does not say

- Nothing here measures sound quality. I like how Louden sounds on my laptop, but I have no side-by-side recording.
- The Windows volume was 26%. I did not match loudness between the two systems.
- I did not measure battery use.
- Dolby does more: virtual surround, dialogue boost, headphone modes, and tunings for many laptops.

Dolby is a trademark of Dolby Laboratories. Louden is not connected to Dolby or ASUS, and contains no Dolby code or tuning data.
