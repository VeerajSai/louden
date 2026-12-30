#!/usr/bin/env python3
"""Louden's 8-band limiter against the LSP multiband compressor at the same settings: output match and speed.

Usage: python3 bench/vs_lsp.py [CPU...]   (CPU numbers to run the speed test on, default: the first one)
Loads both plugins directly, no audio device involved. Needs ./build.sh, NumPy and lsp-plugins-lv2.
"""

import ctypes as C
import os
import re
import sys
import time
from pathlib import Path

import numpy as np

ROOT = Path(__file__).resolve().parent.parent
OURS = ROOT / "target/release/liblouden.so"
LSP = Path("/usr/lib/lv2/lsp-plugins.lv2")
URI = b"http://lsp-plug.in/plugins/lv2/mb_compressor_stereo"
FS, BLOCK = 48000, 1024
P, S = C.c_void_p, C.c_char_p


class Ladspa(C.Structure):
    _fields_ = [
        ("id", C.c_ulong), ("label", S), ("props", C.c_int), ("name", S), ("maker", S), ("copyright", S),
        ("nports", C.c_ulong), ("kinds", P), ("names", C.POINTER(S)), ("hints", P), ("impl", P),
        ("instantiate", C.CFUNCTYPE(P, P, C.c_ulong)), ("connect", C.CFUNCTYPE(None, P, C.c_ulong, P)),
        ("activate", C.CFUNCTYPE(None, P)), ("run", C.CFUNCTYPE(None, P, C.c_ulong)),
    ]  # fmt: skip


class Lv2(C.Structure):
    _fields_ = [
        ("uri", S), ("instantiate", C.CFUNCTYPE(P, P, C.c_double, S, P)),
        ("connect", C.CFUNCTYPE(None, P, C.c_uint32, P)), ("activate", C.CFUNCTYPE(None, P)),
        ("run", C.CFUNCTYPE(None, P, C.c_uint32)),
    ]  # fmt: skip


class Feature(C.Structure):
    _fields_ = [("uri", S), ("data", P)]


MapFn = C.CFUNCTYPE(C.c_uint32, P, S)


class UridMap(C.Structure):
    _fields_ = [("handle", P), ("map", MapFn)]


urids: dict[bytes, int] = {}
urid_map = UridMap(None, MapFn(lambda _, uri: urids.setdefault(uri, len(urids) + 1)))
features = (C.POINTER(Feature) * 2)(C.pointer(Feature(b"http://lv2plug.in/ns/ext/urid#map", C.addressof(urid_map))))


def descriptor(path, symbol, kind, match):
    get = getattr(C.CDLL(str(path)), symbol)
    get.restype, get.argtypes = C.POINTER(kind), [C.c_ulong]
    i = 0
    while d := get(i):
        if match(d.contents):
            return d.contents
        i += 1
    raise SystemExit(f"plugin not found in {path}")


def db(x):
    return 10 ** (x / 20)


# Louden's own port table gives the defaults. The limits are neutral: eight bands about an octave wide with the same
# threshold, low enough that every band is limiting at the level of the speed test.
ports = {
    n: float(v)
    for n, v in re.findall(
        r'(?:port|toggle)\("(\w+)",(?: [-\d.]+, [-\w.]+,)? ([-\d.]+)\)', (ROOT / "crates/core/src/post.rs").read_text()
    )
}
ports |= {f"reg_thr{b}_db": -36.0 for b in range(8)}
ours_set = ports | {"reg_bypass": 0.0, "tp_bypass": 1.0}  # band limiter only
lsp_set = {"mode": 1, "g_in": db(ports["reg_in_gain_db"]), "g_out": 1, "g_dry": 0, "g_wet": 1, "envb": 0}
lsp_set |= {"ife_l": 0, "ife_r": 0, "ofe_l": 0, "ofe_r": 0}  # its spectrum display would only slow it down
for b in range(8):
    if b:
        lsp_set |= {f"cbe_{b}": 1, f"sf_{b}": ports[f"reg_split{b}"]}
    lsp_set |= {
        f"ce_{b}": 1, f"al_{b}": db(ports[f"reg_thr{b}_db"]), f"at_{b}": ports["reg_attack_ms"], f"rrl_{b}": 0,
        f"rt_{b}": ports["reg_release_ms"], f"cr_{b}": ports["reg_ratio"], f"kn_{b}": db(-ports["reg_knee_db"]),
        f"mk_{b}": 1, f"scm_{b}": 0, f"sla_{b}": 1, f"scp_{b}": 1, f"cm_{b}": 0, f"sclc_{b}": 0, f"schc_{b}": 0,
    }  # fmt: skip


class Plugin:
    def __init__(self, d, handle, names, values):
        assert handle, "instantiate failed"
        assert not (missing := values.keys() - set(names)), f"unknown ports {missing}"
        self.d, self.h = d, handle
        self.io = np.zeros((4, BLOCK), np.float32)
        self.ctl = np.array([values.get(n) or 0 for n in names], np.float32)
        audio = {n: i for i, n in enumerate(("in_l", "in_r", "out_l", "out_r"))}
        assert audio.keys() <= set(names), "audio port missing"
        for i, n in enumerate(names):
            if n is not None:
                d.connect(handle, i, self.io[audio[n]].ctypes.data if n in audio else self.ctl[i:].ctypes.data)
        d.activate(handle)

    def run(self, x):
        y, spent = np.empty_like(x), 0
        for i in range(0, x.shape[1], BLOCK):
            self.io[:2] = x[:, i : i + BLOCK]
            t = time.thread_time_ns()
            self.d.run(self.h, BLOCK)
            spent += time.thread_time_ns() - t
            y[:, i : i + BLOCK] = self.io[2:]
        return y, spent / x.shape[1]


def ours():
    d = descriptor(OURS, "ladspa_descriptor", Ladspa, lambda d: d.label == b"louden_post")
    names = [d.names[i].decode() for i in range(d.nports)]
    return Plugin(d, d.instantiate(C.addressof(d), FS), names, ours_set)


def lsp():
    d = descriptor(LSP / "lsp-plugins-lv2.so", "lv2_descriptor", Lv2, lambda d: d.uri == URI)
    names, values = {}, {}
    ttl = (LSP / "mb_compressor_stereo.ttl").read_text()
    for p in ttl[ttl.index("lv2:port [") :].split("\n\t] , ["):
        i, s = re.search(r"lv2:index (\d+)", p), re.search(r'lv2:symbol "(\w+)"', p)
        if "lv2:AudioPort" in p or "lv2:ControlPort" in p:
            names[int(i[1])] = s[1]
            if v := re.search(r"lv2:default (\S+)", p):
                values[s[1]] = float(v[1])
    names = [names.get(i) for i in range(max(names) + 1)]
    return Plugin(d, d.instantiate(C.addressof(d), FS, f"{LSP}/".encode(), features), names, values | lsp_set)


def pink(secs):
    n = FS * secs // BLOCK * BLOCK
    f = np.fft.rfft(np.random.default_rng(7).standard_normal((2, n)))
    x = np.fft.irfft(f / np.sqrt(np.maximum(np.arange(f.shape[1]), 20 * secs)), n)
    return (x / x.std()).astype(np.float32)


def align(a, b):
    n = 1 << 16
    c = np.fft.irfft(np.fft.rfft(a[0, FS : FS + n]) * np.conj(np.fft.rfft(b[0, FS : FS + n])))
    lag = (int(c.argmax()) + n // 2) % n - n // 2
    a, b = (a[:, lag:], b) if lag >= 0 else (a, b[:, -lag:])
    m = min(a.shape[1], b.shape[1])
    return a[:, 2 * FS : m], b[:, 2 * FS : m], lag


def third_octaves(x):
    f, s = np.fft.rfftfreq(x.shape[1], 1 / FS), (np.abs(np.fft.rfft(x)) ** 2).sum(0)
    return np.array([10 * np.log10(s[(f >= c / 2 ** (1 / 6)) & (f < c * 2 ** (1 / 6))].sum()) for c in 50 * 2 ** (np.arange(26) / 3)])


def main():
    cpus = [int(c) for c in sys.argv[1:]] or [min(os.sched_getaffinity(0))]
    print(re.search(r"model name\s*: (.*)", Path("/proc/cpuinfo").read_text())[1])
    x = pink(10)
    print("output match, pink noise, 1/3-octave bands 50 Hz to 16 kHz, Louden minus LSP")
    for level in (-40, -30, -20, -10):
        a, _ = ours().run(x * db(level))
        b, _ = lsp().run(x * db(level))
        a, b, _ = align(a, b)
        d = third_octaves(a) - third_octaves(b)
        cut = 20 * np.log10(b.std()) - level
        print(f"  {level} dBFS: max {np.abs(d).max():.2f} dB, mean {d.mean():+.2f} dB (LSP lowers it by {-cut:.1f} dB)")
    print("time per stereo frame, 48 kHz, pink noise -20 dBFS, median of 5 runs of 10 s")
    for cpu in cpus:
        os.sched_setaffinity(0, {cpu})
        plugins = ours(), lsp()
        # alternate the two so clock changes hit both
        o, l = np.median([[p.run(x * db(-20))[1] for p in plugins] for _ in range(5)], axis=0)
        print(f"  CPU {cpu}: Louden {o:.0f} ns, LSP {l:.0f} ns, {l / o:.1f}x")


if __name__ == "__main__":
    main()
