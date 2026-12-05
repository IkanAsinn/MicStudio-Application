//! Alat pengembang: ukur biaya operasi inti DFN3-LL (bukan tes).
use std::time::Instant;

use dfn::nn::{self, Kernels, Mat};

fn main() {
    let k = Kernels::detect();
    let (rows, cols) = (1536, 512);
    let mk = |seed: u32| -> Vec<f32> {
        let mut s = seed.max(1);
        (0..rows * cols)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 17;
                s ^= s << 5;
                (s as f32 / u32::MAX as f32 - 0.5) * 0.2
            })
            .collect()
    };
    let x: Vec<f32> = (0..cols).map(|i| (i as f32 * 0.37).sin()).collect();
    let mut out = vec![0.0f32; rows];
    let n = 2000;
    // 12 matriks berbeda (6 GRU x W,R) = keadaan sebenarnya; vs 1 matriks (di cache).
    for (label, count) in [
        ("12 matriks (seperti model)", 12usize),
        ("1 matriks (cache)", 1),
    ] {
        let mats: Vec<Mat> = (0..count)
            .map(|i| Mat::quantize_i8(&mk(i as u32 + 1), cols))
            .collect();
        let t = Instant::now();
        for _ in 0..n {
            for j in 0..12 {
                k.matvec(&mats[j % count], &x, &mut out);
            }
        }
        let per = t.elapsed().as_secs_f64() / n as f64;
        println!(
            "i8 matvec x12 {label}: {:.3} ms/bingkai = {:.1}% satu core",
            per * 1e3,
            per * 1e4 * 10.0
        );
    }
    // Nonlinearitas gerbang GRU: 6 lapisan x 512 x (2 sigmoid + 1 tanh).
    let mut v: Vec<f32> = (0..512).map(|i| (i as f32 - 256.0) * 0.01).collect();
    let t = Instant::now();
    for _ in 0..n {
        for _ in 0..6 {
            for x in v.iter_mut() {
                let z = nn::sigmoid(*x);
                let r = nn::sigmoid(-*x);
                *x = (z * r + *x * 1e-3).tanh() * 0.5;
            }
        }
    }
    let per = t.elapsed().as_secs_f64() / n as f64;
    println!(
        "nonlinear GRU: {:.3} ms/bingkai = {:.1}% satu core ({})",
        per * 1e3,
        per * 1e4 * 10.0,
        v[3]
    );

    // Konvolusi encoder dengan ukuran sebenarnya.
    let pw: Vec<f32> = (0..64 * 64)
        .map(|i| (i as f32 * 0.01).sin() * 0.1)
        .collect();
    let b = vec![0.01f32; 64];
    for f in [96usize, 48, 32, 16, 8] {
        let xin: Vec<f32> = (0..64 * f).map(|i| (i as f32 * 0.02).cos()).collect();
        let mut y = vec![0.0f32; 64 * f];
        let t = Instant::now();
        for _ in 0..n {
            nn::pointwise_relu(&pw, &b, &xin, 64, &mut y, 64);
        }
        let per = t.elapsed().as_secs_f64() / n as f64;
        println!(
            "pointwise 64x64 F={f}: {:.4} ms = {:.2}%",
            per * 1e3,
            per * 1e4
        );
    }
    for (kt, cin, f_in, stride) in [
        (3usize, 2usize, 96usize, 1usize),
        (2, 64, 96, 2),
        (3, 1, 32, 1),
        (2, 64, 32, 2),
    ] {
        let mut h = nn::History::new(kt, cin * f_in);
        let fr: Vec<f32> = (0..cin * f_in).map(|i| (i as f32 * 0.03).sin()).collect();
        for _ in 0..kt {
            h.push(&fr);
        }
        let w: Vec<f32> = (0..64 * kt * 3).map(|i| (i as f32 * 0.07).cos()).collect();
        let mut y = vec![0.0f32; 64 * (f_in / stride)];
        let t = Instant::now();
        for _ in 0..n {
            nn::conv_t3(&h, kt, cin, f_in, &w, stride, &mut y, 64);
        }
        let per = t.elapsed().as_secs_f64() / n as f64;
        println!(
            "conv_t3 kt={kt} cin={cin} F={f_in} s={stride}: {:.4} ms = {:.2}%",
            per * 1e3,
            per * 1e4
        );
    }
    let w: Vec<f32> = (0..16 * 192 * 32)
        .map(|i| (i as f32 * 0.001).sin() * 0.05)
        .collect();
    let xin: Vec<f32> = (0..3072).map(|i| (i as f32 * 0.02).cos()).collect();
    let mut y = vec![0.0f32; 512];
    let t = Instant::now();
    for _ in 0..n {
        nn::grouped_linear(&w, 16, &xin, &mut y);
    }
    let per = t.elapsed().as_secs_f64() / n as f64;
    println!(
        "grouped_linear df_fc_emb: {:.4} ms = {:.2}%",
        per * 1e3,
        per * 1e4
    );
}

#[allow(dead_code)]
fn conv_bench() {}
