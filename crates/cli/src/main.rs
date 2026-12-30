//! Offline processor: louden pre|post IN.wav OUT.wav [--set name=value]... [--trace trace.csv] [--block N]
//! `pre` = leveler, `post` = 8-band limiter + true-peak limiter. Output is 32-bit float WAV with the stage
//! delay included. The trace CSV has one row per block.

use std::io::Write;

use louden_core::params::{Spec, find};
use louden_core::post::{self, Post};
use louden_core::pre::{self, Pre};

#[allow(clippy::large_enum_variant)] // one instance per run
enum Stage {
    Pre(Pre),
    Post(Post),
}

impl Stage {
    fn params(&mut self) -> (&mut [f32], &'static [Spec]) {
        match self {
            Stage::Pre(s) => (&mut s.params, &pre::PORTS),
            Stage::Post(s) => (&mut s.params, &post::PORTS),
        }
    }

    fn process(&mut self, a: &[f32], b: &[f32], c: &mut [f32], d: &mut [f32]) {
        match self {
            Stage::Pre(s) => s.process(a, b, c, d),
            Stage::Post(s) => s.process(a, b, c, d),
        }
    }

    fn header(&self) -> String {
        match self {
            Stage::Pre(_) => "t,gain_db,gated".into(),
            Stage::Post(_) => format!("t,{},tp_db", (0..8).map(|b| format!("band{b}_db")).collect::<Vec<_>>().join(",")),
        }
    }

    fn row(&self) -> String {
        match self {
            Stage::Pre(s) => format!("{:.3},{}", s.gain_db(), s.gated() as u8),
            Stage::Post(s) => {
                let g: Vec<String> = s.band_gains().iter().map(|g| format!("{:.3}", 20.0 * g.log10())).collect();
                format!("{},{:.3}", g.join(","), 20.0 * s.tp_gain().log10())
            }
        }
    }

    fn latency(&self) -> usize {
        match self {
            Stage::Pre(s) => s.latency(),
            Stage::Post(s) => s.latency(),
        }
    }
}

fn die(msg: &str) -> ! {
    eprintln!("louden: {msg}");
    std::process::exit(2)
}

fn set(params: &mut [f32], specs: &[Spec], kv: &str) {
    let (k, v) = kv.split_once('=').unwrap_or_else(|| die("--set wants name=value"));
    let i = find(specs, k).unwrap_or_else(|| die(&format!("unknown port {k}; ports: {}", specs.iter().map(|s| s.name).collect::<Vec<_>>().join(" "))));
    params[i] = v.parse().unwrap_or_else(|_| die("bad value"));
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 3 {
        die("usage: louden pre|post IN.wav OUT.wav [--set name=value]... [--trace trace.csv] [--block N]");
    }
    let mut rd = hound::WavReader::open(&a[1]).unwrap_or_else(|e| die(&e.to_string()));
    let spec = rd.spec();
    if spec.channels != 2 {
        die("input must be stereo");
    }
    let fs = spec.sample_rate as f32;
    let x: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => rd.samples::<f32>().map(Result::unwrap).collect(),
        hound::SampleFormat::Int => {
            let s = 1.0 / (1u64 << (spec.bits_per_sample - 1)) as f32;
            rd.samples::<i32>().map(|v| v.unwrap() as f32 * s).collect()
        }
    };
    let mut st = match a[0].as_str() {
        "pre" => Stage::Pre(Pre::new(fs)),
        "post" => Stage::Post(Post::new(fs)),
        _ => die("unknown stage"),
    };
    let (mut block, mut trace) = (256usize, None);
    let mut i = 3;
    while i + 1 < a.len() {
        match a[i].as_str() {
            "--set" => {
                let (p, specs) = st.params();
                set(p, specs, &a[i + 1])
            }
            "--trace" => trace = Some(std::fs::File::create(&a[i + 1]).unwrap_or_else(|e| die(&e.to_string()))),
            "--block" => block = a[i + 1].parse().unwrap_or_else(|_| die("bad block")),
            o => die(&format!("unknown option {o}")),
        }
        i += 2;
    }
    let n = x.len() / 2;
    let (l, r): (Vec<f32>, Vec<f32>) = (0..n).map(|i| (x[2 * i], x[2 * i + 1])).unzip();
    let (mut ol, mut or) = (vec![0f32; n], vec![0f32; n]);
    if let Some(t) = trace.as_mut() {
        writeln!(t, "{}", st.header()).unwrap();
    }
    let mut p = 0;
    while p < n {
        let e = (p + block).min(n);
        st.process(&l[p..e], &r[p..e], &mut ol[p..e], &mut or[p..e]);
        if let Some(t) = trace.as_mut() {
            writeln!(t, "{:.4},{}", e as f32 / fs, st.row()).unwrap();
        }
        p = e;
    }
    let os = hound::WavSpec { channels: 2, sample_rate: spec.sample_rate, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut w = hound::WavWriter::create(&a[2], os).unwrap_or_else(|e| die(&e.to_string()));
    for i in 0..n {
        w.write_sample(ol[i]).unwrap();
        w.write_sample(or[i]).unwrap();
    }
    w.finalize().unwrap();
    eprintln!("latency {} samples", st.latency());
}
