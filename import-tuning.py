#!/usr/bin/env python3
"""Import EQ and limits from a PipeWire config made by speaker-tuning-to-easyeffects, then run ./install.sh.

Usage: ./import-tuning.py CONFIG.conf [OUTPUT_FOLDER]. Needs NumPy and SciPy, like the converter itself.
Writes eq.wav and controls.conf. If Louden cannot reproduce the tuning, it says why and writes nothing.
"""

import json
import math
import os
import re
import sys
import warnings
from pathlib import Path

import numpy as np
from scipy.io import wavfile
from scipy.signal import sosfilt

LSP = "http://lsp-plug.in/plugins/lv2/"
BANDS, OFF_DB, TOP_HZ = 8, 60.0, 20000.0
TOKEN = re.compile(r'\s+|#[^\n]*|[=:,]|("(?:\\.|[^"\\])*"|[{}\[\]]|[^\s"{}\[\]=:,#]+)')


class NoFit(Exception):
    pass


def need(ok, why):
    if not ok:
        raise NoFit(why)


def parse(text):
    """PipeWire's relaxed JSON: bare words, = or :, optional commas, # comments."""
    tokens = [t for t in TOKEN.findall(text) if t]
    pos = 0

    def take():
        nonlocal pos
        need(pos < len(tokens), "the file ends too early")
        pos += 1
        return tokens[pos - 1]

    def peek():
        need(pos < len(tokens), "the file ends too early")
        return tokens[pos]

    def value():
        t = take()
        if t == "{":
            d = {}
            while peek() != "}":
                k = take().strip('"')
                d[k] = value()
            take()
            return d
        if t == "[":
            a = []
            while peek() != "]":
                a.append(value())
            take()
            return a
        if t[0] == '"':
            return json.loads(t)
        try:
            return float(t)
        except ValueError:
            return t

    top = {}
    while pos < len(tokens):
        k = take()
        top[k] = value()
    return top


def db(x):
    return 20 * math.log10(max(x, 1e-9))


def eq_sections(c, side, fs):
    """One channel of LSP's para_equalizer_x16 (IIR, "RLC (BT)" filters) as second-order sections."""
    need(c["mode"] == 0, "its EQ is not in IIR mode")
    out = [[c["g_in"] * c["g_out"], 0, 0, 1, 0, 0]]
    for i in range(16):
        kind = c[f"ft{side}_{i}"]
        if kind == 0 or c[f"xm{side}_{i}"]:
            continue
        need(c[f"fm{side}_{i}"] == 0 and not c[f"xs{side}_{i}"], "its EQ uses a filter mode Louden does not know")
        need(1 <= kind <= 5, f"its EQ uses filter type {kind:g}, which Louden does not know")
        n, f, g, q = int(c[f"s{side}_{i}"]) + 1, c[f"f{side}_{i}"], c[f"g{side}_{i}"], c[f"q{side}_{i}"]
        k = 2 / (1 + q)
        gain = 1.0
        if kind == 1:  # bell
            fg = g ** (1 / n)
            k = 2 * (1 / fg + fg) / (1 + 2 * q / n)
            top, bottom = (1, k * math.sin(math.atan(fg)), 1), (1, k * math.cos(math.atan(fg)), 1)
        elif kind in (2, 4):  # high-pass, low-pass: twice the slope
            top, bottom = (0, 0, 1) if kind == 2 else (1, 0, 0), (1, k, 1)
        else:  # shelves
            gain, fg = math.sqrt(g), g ** (1 / (4 * n))
            top, bottom = (fg, k, 1 / fg), (1 / fg, k, fg)
            if kind == 3:
                top, bottom = bottom, top
        w = 1 / math.tan(math.pi * f / fs)
        poly = lambda p: (p[0] + p[1] * w + p[2] * w * w, 2 * (p[0] - p[2] * w * w), p[0] - p[1] * w + p[2] * w * w)
        (b0, b1, b2), (a0, a1, a2) = poly(top), poly(bottom)
        for j in range(n):
            m = (gain if j == 0 else 1) / a0
            out.append([b0 * m, b1 * m, b2 * m, 1, a1 / a0, a2 / a0])
    return np.array(out)


def band_levels(h, fs):
    """Level in 1/12-octave bands from 20 Hz to 20 kHz."""
    p, f = np.abs(np.fft.rfft(h, 1 << 16)) ** 2, np.fft.rfftfreq(1 << 16, 1 / fs)
    c = 20 * 2.0 ** (np.arange(120) / 12)
    e = 2 ** (1 / 24)
    return np.array([10 * np.log10(p[(f >= a / e) & (f < a * e)].mean() + 1e-20) for a in c if a * e < fs / 2])


def build_eq(convolvers, equalizers, folder):
    """Fold the convolver and the EQ into one impulse response, as short as 0.5 dB accuracy allows."""
    fs, columns = 48000, []
    for ch, side in enumerate("lr"):
        h = np.zeros(1 << 16)
        h[0] = 1
        if convolvers:
            conf = convolvers[ch]["config"]
            path = Path(conf["filename"])
            path = path if path.is_file() else folder / path.name
            need(path.is_file(), f"its impulse response is missing: {path}")
            with warnings.catch_warnings():
                warnings.simplefilter("ignore", wavfile.WavFileWarning)
                fs, ir = wavfile.read(path)
            need(ir.dtype.kind == "f", "its impulse response is not a 32-bit float file")
            ir = ir.reshape(len(ir), -1)
            need(conf["channel"] < ir.shape[1] and len(ir) <= len(h), "its impulse response has an unexpected shape")
            h[: len(ir)] = ir[:, int(conf["channel"])] * conf.get("gain", 1)
            h[len(ir) :] = 0
        for c in equalizers:
            h = sosfilt(eq_sections(c, side, fs), h)
        columns.append(h)
    full = np.stack(columns, 1)
    want = [band_levels(h, fs) for h in columns]
    for taps in (1024, 2048, 4096, 8192, 16384):
        h = full[:taps].copy()
        fade = taps // 8
        h[-fade:] *= 0.5 * (1 + np.cos(np.linspace(0, np.pi, fade)))[:, None]
        error = max(np.abs(band_levels(h[:, c], fs) - want[c]).max() for c in range(2))
        if error <= 0.5:
            return fs, h.astype(np.float32), error
    raise NoFit("its EQ is too long")


def limits(c):
    """LSP multiband compressor used as a limiter -> Louden's 8-band limiter."""
    need(c["mode"] == 1 and c["envb"] == 0 and not c.get("ssplit"), "its band limiter runs in another mode")
    need(c["g_dry"] < 2e-4 and abs(c["g_wet"] - 1) < 1e-3, "its band limiter mixes in the dry signal")
    used = [0] + [i for i in range(1, BANDS) if c[f"cbe_{i}"]]
    splits = [c[f"sf_{i}"] for i in used[1:]]
    need(splits == sorted(set(splits)), "its bands are not in order")
    on = [i for i in used if c[f"ce_{i}"]]
    for i in on:
        need(c[f"scm_{i}"] == 0, "its band limiter reacts to the average level, Louden's to peaks")
        need(c[f"cm_{i}"] == 0 and c[f"sclc_{i}"] == 0 and c[f"schc_{i}"] == 0, "its band limiter has extra stages")
        need(abs(c[f"mk_{i}"] - 1) < 1e-3 and abs(c[f"scp_{i}"] - 1) < 1e-3, "its band limiter has a gain per band")
        need(c[f"sla_{i}"] == 1 and c[f"rrl_{i}"] < 2e-4, "its band limiter has another lookahead or release threshold")
    out = {}
    if on:
        for key, name in (("at", "attack"), ("rt", "release"), ("cr", "ratio"), ("kn", "knee")):
            need(len({c[f"{key}_{i}"] for i in on}) == 1, f"its bands have different {name} values, Louden has one for all")
        first = on[0]
        out = {
            "reg_attack_ms": c[f"at_{first}"], "reg_release_ms": c[f"rt_{first}"],
            "reg_ratio": c[f"cr_{first}"], "reg_knee_db": abs(db(c[f"kn_{first}"])),
        }  # fmt: skip
    # bands that are not used sit at the top, without a limit
    splits += [TOP_HZ] * (BANDS - 1 - len(splits))
    thresholds = [db(c[f"al_{i}"]) if i in on else OFF_DB for i in used] + [OFF_DB] * (BANDS - len(used))
    out |= {f"reg_split{i + 1}": f for i, f in enumerate(splits)}
    out |= {f"reg_thr{i}_db": t for i, t in enumerate(thresholds)}
    return out, bool(on), db(c["g_in"]), db(c["g_out"])


def peaks(c):
    need(c["mode"] == 0 and c["lk"] == 1 and c["at"] == 1 and c["slink"] == 100 and not c["boost"] and c["g_out"] == 1,
         "its peak limiter runs in another mode")  # fmt: skip
    return {
        "tp_ceiling_db": db(c["th"]), "tp_release_ms": c["rt"], "tp_alr": c["alr"], "tp_alr_attack_ms": c["alr_at"],
        "tp_alr_release_ms": c["alr_rt"], "tp_alr_knee_db": db(c["knee"]), "tp_alr_smooth_db": c["smooth"],
    }, db(c["g_in"])  # fmt: skip


RANGES = {"reg_in_gain_db": (-24, 24), "out_gain_db": (-24, 24), "tp_ceiling_db": (-12, 0), "tp_alr_knee_db": (0, 12),
          "tp_alr_smooth_db": (-12, 0), "reg_knee_db": (0, 24), "reg_ratio": (1, 100)}  # fmt: skip


def convert(text, folder):
    modules = parse(text).get("context.modules", [])
    graphs = [m["args"]["filter.graph"] for m in modules if m.get("name") == "libpipewire-module-filter-chain"]
    need(len(graphs) == 1, "it is not a PipeWire config with one filter chain")
    convolvers, equalizers, control, notes = [], [], {"reg_bypass": 1}, []
    out_gain, stage = 0.0, 0  # stage: 0 EQ, 1 band limiter, 2 peak limiter
    for node in graphs[0]["nodes"]:
        kind, c = node.get("plugin", node.get("label", "")).removeprefix(LSP), node.get("control", {})
        if kind == "convolver" or kind == "para_equalizer_x16_lr":
            need(stage == 0, "it has an EQ after the limiter")
            (convolvers if kind == "convolver" else equalizers).append(node if kind == "convolver" else c)
        elif kind == "autogain_stereo":
            notes.append("Its volume leveler is left out, Louden has its own.")
        elif kind == "mb_compressor_stereo":
            need(stage == 0, "it has two band compressors, Louden has one")
            stage = 1
            values, active, gain, out_gain = limits(c)
            control |= values
            if active:
                control |= {"reg_bypass": 0, "reg_in_gain_db": gain}
            else:
                out_gain += gain
        elif kind == "limiter_stereo":
            need(stage < 2, "it has two peak limiters")
            stage = 2
            values, gain = peaks(c)
            control |= values
            out_gain += gain
        else:
            raise NoFit(f'it uses "{node.get("name", kind)}" ({kind}), which Louden does not have')
    need(len(convolvers) in (0, 2), "it does not have one EQ per channel")
    need(convolvers or equalizers or stage, "there is nothing to import")
    control["out_gain_db"] = out_gain
    for k, (lo, hi) in RANGES.items():
        need(lo - 1e-3 <= control.get(k, lo) <= hi + 1e-3, f"{k} would be {control.get(k):g}, outside {lo} to {hi}")
    return control, build_eq(convolvers, equalizers, folder), notes


def main():
    if len(sys.argv) not in (2, 3) or sys.argv[1].startswith("-"):
        sys.exit(__doc__.strip())
    source = Path(sys.argv[1])
    config = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config")
    out = Path(sys.argv[2]) if len(sys.argv) == 3 else config / "pipewire/louden"
    try:
        control, (fs, eq, error), notes = convert(source.read_text(), source.parent)
    except OSError as e:
        sys.exit(f"Cannot read {source}: {e.strerror}")
    except NoFit as e:
        sys.exit(f"This tuning does not fit Louden: {e}.\nNothing was changed.")
    except (KeyError, TypeError, ValueError, AttributeError) as e:
        sys.exit(f"This config does not look as expected ({type(e).__name__}: {e}).\nNothing was changed.")
    out.mkdir(parents=True, exist_ok=True)
    wavfile.write(out / "eq.wav", fs, eq)
    lines = [f"# imported from {source.name}, all settings are in docs/settings.md"]
    (out / "controls.conf").write_text("\n".join(lines + [f"{k} = {round(v, 4):g}" for k, v in control.items()]) + "\n")
    bands = sum(control[f"reg_thr{i}_db"] < OFF_DB for i in range(BANDS)) if not control["reg_bypass"] else 0
    print(f"EQ: {len(eq)} taps, within {error:.2f} dB. Limits: {bands} of {BANDS} bands.")
    for n in notes:
        print(n)
    print(f"Written to {out}. Now run ./install.sh")


if __name__ == "__main__":
    main()
