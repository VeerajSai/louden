use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use louden_core::post::Post;

const N: usize = 1024;

fn pink(n: usize, level: f32) -> Vec<f32> {
    let (mut s, mut b) = (12345u32, [0f32; 3]);
    (0..n)
        .map(|_| {
            s = s.wrapping_mul(1664525).wrapping_add(1013904223);
            let w = ((s >> 8) as f32 / 16777216.0 - 0.5) * 3.46;
            b = [
                0.99765 * b[0] + w * 0.099046,
                0.963 * b[1] + w * 0.2965164,
                0.57 * b[2] + w * 1.0526913,
            ];
            (b[0] + b[1] + b[2] + w * 0.1848) * 0.25 * level
        })
        .collect()
}

fn bench_post(c: &mut Criterion) {
    let mut g = c.benchmark_group("post");
    g.throughput(Throughput::Elements(N as u64));
    for (name, level, sets) in [
        ("reg+tp pink -30 dBFS", 0.0316, vec![]),
        ("reg+tp pink -10 dBFS", 0.316, vec![]),
        ("reg+tp silence", 0.0, vec![]),
        ("reg only pink -30", 0.0316, vec![(21, 1.0)]),
        ("tp only pink -30", 0.0316, vec![(0, 1.0)]),
    ] {
        let mut p = Post::new(48000.0);
        p.params[0] = 0.0;
        p.params[9..17].fill(-36.0);
        for (i, v) in sets {
            p.params[i] = v;
        }
        let l = pink(48000 * 4, level);
        let r = pink(48000 * 4 + 7, level)[7..].to_vec();
        let (mut ol, mut or) = (vec![0f32; N], vec![0f32; N]);
        let mut pos = 0;
        g.bench_function(name, |b| {
            b.iter(|| {
                if pos + N > l.len() {
                    pos = 0;
                }
                p.process(&l[pos..pos + N], &r[pos..pos + N], &mut ol, &mut or);
                pos += N;
            })
        });
    }
    g.finish();
}

criterion_group!(benches, bench_post);
criterion_main!(benches);
