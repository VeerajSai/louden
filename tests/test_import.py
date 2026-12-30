"""Run: python3 tests/test_import.py. Made-up tuning values, in the format speaker-tuning-to-easyeffects writes."""

import json
import subprocess
import sys
import tempfile
from pathlib import Path

import numpy as np
from scipy.io import wavfile

SCRIPT = Path(__file__).resolve().parent.parent / "import-tuning.py"
LSP = "http://lsp-plug.in/plugins/lv2/"


def config(folder, bands=3, **changes):
    eq = {"mode": 0, "g_in": 1, "g_out": 1}
    for side in "lr":
        eq |= {f"ft{side}_{i}": 0 for i in range(16)} | {f"xm{side}_{i}": 0 for i in range(16)}
        eq |= {f"ft{side}_0": 1, f"fm{side}_0": 0, f"s{side}_0": 0, f"f{side}_0": 1000, f"g{side}_0": 0.5}
        eq |= {f"q{side}_0": 1, f"xs{side}_0": 0}
    reg = {"mode": 1, "g_in": 2, "g_out": 1, "g_dry": 1e-4, "g_wet": 1, "envb": 0}
    for i in range(8):
        reg |= {f"cbe_{i}": int(i < bands), f"sf_{i}": 300.0 * max(i, 1), f"ce_{i}": int(i < bands), f"al_{i}": 0.1}
        reg |= {f"at_{i}": 20, f"rt_{i}": 50, f"cr_{i}": 100, f"kn_{i}": 0.5, f"mk_{i}": 1, f"scm_{i}": 0, f"cm_{i}": 0}
        reg |= {f"sla_{i}": 1, f"scp_{i}": 1, f"rrl_{i}": 1e-4, f"sclc_{i}": 0, f"schc_{i}": 0}
    lim = {"mode": 0, "g_in": 1, "g_out": 1, "th": 0.8912509381, "lk": 1, "at": 1, "rt": 5, "slink": 100, "alr": 1}
    lim |= {"alr_at": 10, "alr_rt": 200, "knee": 2, "smooth": -5, "boost": 0}
    reg |= changes
    wavfile.write(folder / "ir.irs", 48000, np.eye(256, 1, dtype=np.float32))
    conv = [{"type": "builtin", "name": f"conv_{c}", "label": "convolver",
             "config": {"filename": "/moved/ir.irs", "channel": 0, "gain": 1}} for c in "lr"]  # fmt: skip
    lv2 = [{"type": "lv2", "name": n, "plugin": LSP + p, "control": c}
           for n, p, c in (("peq", "para_equalizer_x16_lr", eq), ("reg", "mb_compressor_stereo", reg),
                           ("limiter", "limiter_stereo", lim))]  # fmt: skip
    return conv + lv2


def run(nodes, folder):
    module = {"name": "libpipewire-module-filter-chain", "args": {"filter.graph": {"nodes": nodes}}}
    # the converter writes bare keys, "=" and no commas; plain JSON is valid there too, so mix both
    text = "# comment\ncontext.modules = " + json.dumps([module]).replace(", ", " ").replace('"name":', "name =")
    (folder / "tuning.conf").write_text(text)
    out = folder / "out"
    r = subprocess.run([sys.executable, SCRIPT, folder / "tuning.conf", out], capture_output=True, text=True)
    return r.returncode, r.stdout + r.stderr, out


def main():
    with tempfile.TemporaryDirectory() as t:
        t = Path(t)
        code, text, out = run(config(t), t)
        assert code == 0, text
        got = dict(line.split(" = ") for line in (out / "controls.conf").read_text().splitlines()[1:])
        got = {k: float(v) for k, v in got.items()}
        assert got["reg_bypass"] == 0 and got["reg_split1"] == 300 and got["reg_split2"] == 600
        assert got["reg_split3"] == 20000 and got["reg_thr2_db"] == -20 and got["reg_thr3_db"] == 60
        assert abs(got["reg_in_gain_db"] - 6.02) < 0.01 and abs(got["reg_knee_db"] - 6.02) < 0.01
        fs, eq = wavfile.read(out / "eq.wav")
        gain = np.abs(np.fft.rfft(eq[:, 0], 48000))
        assert fs == 48000 and abs(gain[1000] - 0.5) < 0.01 and abs(gain[20] - 1) < 0.01, gain[[20, 1000]]

    extra = {"type": "lv2", "name": "bass", "plugin": "http://calf.sourceforge.net/plugins/BassEnhancer", "control": {}}
    for change, reason in (
        ({"scm_1": 1}, "average level"),
        ({"at_2": 5}, "different attack"),
        ({"mk_0": 2}, "gain per band"),
        ({"g_in": 100}, "outside"),
        ({"sf_2": 200.0}, "not in order"),
        (extra, "BassEnhancer"),
    ):
        with tempfile.TemporaryDirectory() as t:
            t = Path(t)
            nodes = [*config(t), extra] if change is extra else config(t, **change)
            code, text, out = run(nodes, t)
            assert code and "does not fit" in text and reason in text and not out.exists(), (change, text)
    print("ok")


if __name__ == "__main__":
    main()
