#![allow(dead_code)]

#[path = "../ml_quant.rs"]
mod ml_quant;

use ml_quant::{compute_cross_sectional_heatmap, extract_scalp_features, MlBar};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::time::Instant;

const CACHE_DIR: &str =
    "/home/tomang/.gemini/antigravity-cli/brain/28f2bf94-8f82-41ee-9320-a63236391315/scratch/tick_cache";

const COINS: &[&str] = &[
    "ICNTUSDT", "ERAUSDT", "JELLYJELLYUSDT", "WOOUSDT", "BULLAUSDT", "JCTUSDT",
    "PIEVERSEUSDT", "XMRUSDT", "AVAAIUSDT", "ESPORTSUSDT", "BCHUSDT", "AAVEUSDT",
    "APTUSDT", "EVAAUSDT", "DOGEUSDT", "INJUSDT", "STRKUSDT", "ZKUSDT",
    "MUBARAKUSDT", "RIVERUSDT",
];

// ============================================================
// LINEAR + DEEP LEARNING MODELS
// ============================================================
struct EwRidge { mu: Vec<f64>, sd: Vec<f64>, w: Vec<f64>, b: f64 }
impl EwRidge {
    fn fit(xs: &[Vec<f64>], ys: &[f64], weights: &[f64], l2_fac: f64) -> Self {
        let (n, d) = (xs.len(), xs[0].len());
        let w_sum: f64 = weights.iter().sum::<f64>().max(1e-9);
        let mut mu = vec![0.0; d];
        for (i, x) in xs.iter().enumerate() { let wi = weights[i] / w_sum; for j in 0..d { mu[j] += wi * x[j]; } }
        let mut sd = vec![0.0; d];
        for (i, x) in xs.iter().enumerate() { let wi = weights[i] / w_sum; for j in 0..d { sd[j] += wi * (x[j] - mu[j]).powi(2); } }
        for s in &mut sd { *s = s.max(1e-12).sqrt(); }
        let my: f64 = xs.iter().enumerate().map(|(i, _)| (weights[i] / w_sum) * ys[i]).sum();
        let (mut xtx, mut xty) = (vec![vec![0.0; d]; d], vec![0.0; d]);
        for i in 0..n {
            let wi = weights[i];
            let z: Vec<f64> = (0..d).map(|j| ((xs[i][j] - mu[j]) / sd[j]).clamp(-6.0, 6.0)).collect();
            let dy = ys[i] - my;
            for a in 0..d { xty[a] += wi * z[a] * dy; for b in a..d { xtx[a][b] += wi * z[a] * z[b]; } }
        }
        for a in 0..d { for b in 0..a { xtx[a][b] = xtx[b][a]; } xtx[a][a] += l2_fac * w_sum; }
        let w = solve_linear(&xtx, &xty).unwrap_or_else(|| vec![0.0; d]);
        Self { mu, sd, w, b: my }
    }
    fn predict(&self, x: &[f64]) -> f64 {
        let mut s = self.b;
        for j in 0..self.w.len() { s += self.w[j] * ((x[j] - self.mu[j]) / self.sd[j]).clamp(-6.0, 6.0); }
        s
    }
}

fn solve_linear(a_in: &[Vec<f64>], b_in: &[f64]) -> Option<Vec<f64>> {
    let n = b_in.len();
    let (mut a, mut b) = (a_in.to_vec(), b_in.to_vec());
    for i in 0..n {
        let (mut piv, mut max_v) = (i, a[i][i].abs());
        for r in (i + 1)..n { if a[r][i].abs() > max_v { max_v = a[r][i].abs(); piv = r; } }
        if max_v < 1e-12 { return None; }
        a.swap(i, piv); b.swap(i, piv);
        let diag = a[i][i];
        for r in (i + 1)..n {
            let f = a[r][i] / diag;
            for c in i..n { a[r][c] -= f * a[i][c]; }
            b[r] -= f * b[i];
        }
    }
    let mut x = vec![0.0; n];
    for i in (0..n).rev() {
        let mut s = b[i];
        for c in (i + 1)..n { s -= a[i][c] * x[c]; }
        x[i] = s / a[i][i];
    }
    Some(x)
}

struct EwLogReg { mu: Vec<f64>, sd: Vec<f64>, w: Vec<f64>, b: f64 }
impl EwLogReg {
    fn fit_bin(xs: &[Vec<f64>], yb: &[f64], weights: &[f64], l2: f64) -> Self {
        let d = xs[0].len();
        let w_sum = weights.iter().sum::<f64>().max(1e-9);
        let mut mu = vec![0.0; d];
        for (i, x) in xs.iter().enumerate() { for j in 0..d { mu[j] += (weights[i] / w_sum) * x[j]; } }
        let mut sd = vec![0.0; d];
        for (i, x) in xs.iter().enumerate() { for j in 0..d { sd[j] += (weights[i] / w_sum) * (x[j] - mu[j]).powi(2); } }
        for s in &mut sd { *s = s.max(1e-12).sqrt(); }
        let zs: Vec<Vec<f64>> = xs.iter().map(|x| (0..d).map(|j| ((x[j] - mu[j]) / sd[j]).clamp(-5.0, 5.0)).collect()).collect();
        let (mut w, mut b) = (vec![0.0; d], 0.0_f64);
        for _ in 0..40 {
            let (mut gw, mut gb) = (vec![0.0; d], 0.0);
            for (i, z) in zs.iter().enumerate() {
                let mut lin = b;
                for j in 0..d { lin += w[j] * z[j]; }
                let p = 1.0 / (1.0 + (-lin.clamp(-12.0, 12.0)).exp());
                let diff = (p - yb[i]) * (weights[i] / w_sum);
                gb += diff;
                for j in 0..d { gw[j] += diff * z[j]; }
            }
            b -= 0.12 * gb;
            for j in 0..d { w[j] -= 0.12 * (gw[j] + l2 * w[j]); }
        }
        Self { mu, sd, w, b }
    }
    fn predict_prob(&self, x: &[f64]) -> f64 {
        let mut lin = self.b;
        for j in 0..self.w.len() { lin += self.w[j] * ((x[j] - self.mu[j]) / self.sd[j]).clamp(-5.0, 5.0); }
        1.0 / (1.0 + (-lin.clamp(-12.0, 12.0)).exp())
    }
}

struct Rng(u64);
impl Rng {
    fn next_f64(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 11) as f64) / ((1u64 << 53) as f64)
    }
    fn next_gauss(&mut self) -> f64 {
        let u1 = self.next_f64().max(1e-12);
        let u2 = self.next_f64();
        (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos()
    }
}

#[inline]
fn silu(x: f64) -> f64 { x / (1.0 + (-x.clamp(-15.0, 15.0)).exp()) }
#[inline]
fn d_silu(x: f64) -> f64 {
    let xc = x.clamp(-15.0, 15.0);
    let s = 1.0 / (1.0 + (-xc).exp());
    s + xc * s * (1.0 - s)
}

struct ResMlp { d_in: usize, w1: Vec<f64>, b1: Vec<f64>, w2: Vec<f64>, b2: Vec<f64>, w3: Vec<f64>, b3: [f64; 2], w_skip: Vec<f64> }
impl ResMlp {
    fn fit_normed(zs: &[Vec<f64>], yb: &[f64], yr: &[f64], weights: &[f64], seed: u64) -> Self {
        let (n, d, h1, h2) = (zs.len(), zs[0].len(), 24usize, 12usize);
        let mut rng = Rng(seed ^ 0xA5A5A5A5F1234567);
        let (s1, s2, s3) = ((2.0 / d as f64).sqrt() * 0.5, (2.0 / h1 as f64).sqrt() * 0.5, (1.0 / h2 as f64).sqrt() * 0.5);
        let mut w1: Vec<f64> = (0..(h1 * d)).map(|_| rng.next_gauss() * s1).collect();
        let mut b1 = vec![0.0; h1];
        let mut w2: Vec<f64> = (0..(h2 * h1)).map(|_| rng.next_gauss() * s2).collect();
        let mut b2 = vec![0.0; h2];
        let mut w3: Vec<f64> = (0..(2 * h2)).map(|_| rng.next_gauss() * s3).collect();
        let mut b3 = [0.0_f64; 2];
        let mut w_skip = vec![0.0_f64; 2 * d];
        let np = w1.len() + b1.len() + w2.len() + b2.len() + w3.len() + 2 + w_skip.len();
        let (mut m, mut v) = (vec![0.0_f64; np], vec![0.0_f64; np]);
        let (lr, wd, beta1, beta2, eps) = (0.003_f64, 0.08_f64, 0.9_f64, 0.999_f64, 1e-8_f64);
        let mut step_t = 0i32;
        let mut order: Vec<usize> = (0..n).collect();

        for _epoch in 0..18 {
            for i in (1..n).rev() {
                let j = (rng.next_f64() * ((i + 1) as f64)) as usize % (i + 1);
                order.swap(i, j);
            }
            for chunk in order.chunks(64) {
                let (mut gw1, mut gb1) = (vec![0.0; w1.len()], vec![0.0; h1]);
                let (mut gw2, mut gb2) = (vec![0.0; w2.len()], vec![0.0; h2]);
                let (mut gw3, mut gb3) = (vec![0.0; w3.len()], [0.0; 2]);
                let mut gws = vec![0.0; w_skip.len()];
                let mut bw = 0.0;
                for &idx in chunk {
                    let wt = weights[idx];
                    bw += wt;
                    let x = &zs[idx];
                    let (mut z1, mut a1) = (vec![0.0; h1], vec![0.0; h1]);
                    for u in 0..h1 { let (mut s, off) = (b1[u], u * d); for j in 0..d { s += w1[off + j] * x[j]; } z1[u] = s; a1[u] = silu(s); }
                    let (mut z2, mut a2) = (vec![0.0; h2], vec![0.0; h2]);
                    for u in 0..h2 { let (mut s, off) = (b2[u], u * h1); for j in 0..h1 { s += w2[off + j] * a1[j]; } z2[u] = s; a2[u] = silu(s); }
                    let (mut o0, mut o1) = (b3[0], b3[1]);
                    for j in 0..h2 { o0 += w3[j] * a2[j]; o1 += w3[h2 + j] * a2[j]; }
                    for j in 0..d { o0 += w_skip[j] * x[j]; o1 += w_skip[d + j] * x[j]; }
                    let p = 1.0 / (1.0 + (-o0.clamp(-12.0, 12.0)).exp());
                    let y_s = if yb[idx] > 0.5 { 0.96 } else { 0.04 };
                    let r_tgt = (yr[idx] / 50.0).clamp(-3.0, 4.0);
                    let (d0, d1) = (wt * (p - y_s), wt * 0.30 * (o1 - r_tgt));
                    gb3[0] += d0; gb3[1] += d1;
                    for j in 0..d { gws[j] += d0 * x[j]; gws[d + j] += d1 * x[j]; }
                    let mut da2 = vec![0.0; h2];
                    for j in 0..h2 { gw3[j] += d0 * a2[j]; gw3[h2 + j] += d1 * a2[j]; da2[j] = d0 * w3[j] + d1 * w3[h2 + j]; }
                    let mut da1 = vec![0.0; h1];
                    for u in 0..h2 { let dz2 = da2[u] * d_silu(z2[u]); gb2[u] += dz2; let off = u * h1; for j in 0..h1 { gw2[off + j] += dz2 * a1[j]; da1[j] += dz2 * w2[off + j]; } }
                    for u in 0..h1 { let dz1 = da1[u] * d_silu(z1[u]); gb1[u] += dz1; let off = u * d; for j in 0..d { gw1[off + j] += dz1 * x[j]; } }
                }
                let inv = 1.0 / bw.max(1e-9);
                step_t += 1;
                let (bc1, bc2) = (1.0 - beta1.powi(step_t), 1.0 - beta2.powi(step_t));
                let mut off_s = 0usize;
                let mut step_p = |params: &mut [f64], grads: &[f64], dec: f64| {
                    for k in 0..params.len() {
                        let g = (grads[k] * inv).clamp(-2.0, 2.0);
                        let si = off_s + k;
                        m[si] = beta1 * m[si] + (1.0 - beta1) * g;
                        v[si] = beta2 * v[si] + (1.0 - beta2) * g * g;
                        params[k] -= lr * ((m[si] / bc1) / ((v[si] / bc2).sqrt() + eps) + dec * params[k]);
                    }
                    off_s += params.len();
                };
                step_p(&mut w1, &gw1, wd); step_p(&mut b1, &gb1, 0.0);
                step_p(&mut w2, &gw2, wd); step_p(&mut b2, &gb2, 0.0);
                step_p(&mut w3, &gw3, wd); step_p(&mut b3, &gb3, 0.0);
                step_p(&mut w_skip, &gws, wd * 1.5);
            }
        }
        Self { d_in: d, w1, b1, w2, b2, w3, b3, w_skip }
    }
    fn predict_normed(&self, x: &[f64]) -> (f64, f64) {
        let (d, h1, h2) = (self.d_in, 24usize, 12usize);
        let mut a1 = vec![0.0; h1];
        for u in 0..h1 { let (mut s, off) = (self.b1[u], u * d); for j in 0..d { s += self.w1[off + j] * x[j]; } a1[u] = silu(s); }
        let mut a2 = vec![0.0; h2];
        for u in 0..h2 { let (mut s, off) = (self.b2[u], u * h1); for j in 0..h1 { s += self.w2[off + j] * a1[j]; } a2[u] = silu(s); }
        let (mut o0, mut o1) = (self.b3[0], self.b3[1]);
        for j in 0..h2 { o0 += self.w3[j] * a2[j]; o1 += self.w3[h2 + j] * a2[j]; }
        for j in 0..d { o0 += self.w_skip[j] * x[j]; o1 += self.w_skip[d + j] * x[j]; }
        (1.0 / (1.0 + (-o0.clamp(-12.0, 12.0)).exp()), o1 * 50.0)
    }
}

struct BagResMlp { mu: Vec<f64>, sd: Vec<f64>, nets: Vec<ResMlp> }
impl BagResMlp {
    fn fit(xs: &[Vec<f64>], yb: &[f64], yr: &[f64], weights: &[f64], base_seed: u64) -> Self {
        let d = xs[0].len();
        let w_sum = weights.iter().sum::<f64>().max(1e-9);
        let mut mu = vec![0.0; d];
        for (i, x) in xs.iter().enumerate() { for j in 0..d { mu[j] += (weights[i] / w_sum) * x[j]; } }
        let mut sd = vec![0.0; d];
        for (i, x) in xs.iter().enumerate() { for j in 0..d { sd[j] += (weights[i] / w_sum) * (x[j] - mu[j]).powi(2); } }
        for s in &mut sd { *s = s.max(1e-12).sqrt(); }
        let zs: Vec<Vec<f64>> = xs.iter().map(|x| (0..d).map(|j| ((x[j] - mu[j]) / sd[j]).clamp(-5.0, 5.0)).collect()).collect();
        let nets = (0..5u64).map(|k| ResMlp::fit_normed(&zs, yb, yr, weights, base_seed + k * 101)).collect();
        Self { mu, sd, nets }
    }
    fn predict(&self, raw_x: &[f64]) -> (f64, f64) {
        let d = self.mu.len();
        let x: Vec<f64> = (0..d).map(|j| ((raw_x[j] - self.mu[j]) / self.sd[j]).clamp(-5.0, 5.0)).collect();
        let (mut ps, mut rs) = (0.0, 0.0);
        for n in &self.nets { let (p, r) = n.predict_normed(&x); ps += p; rs += r; }
        let k = self.nets.len() as f64;
        (ps / k, rs / k)
    }
}

fn load_btc_1m_csv(path: &str) -> Vec<MlBar> {
    let br = BufReader::new(File::open(path).expect("BTCUSDT_1m.csv"));
    let mut out = Vec::with_capacity(4320);
    for line in br.lines().map_while(Result::ok) {
        let mut it = line.split(',');
        let Some(t_ms) = it.next().and_then(|s| s.parse::<i64>().ok()) else { continue };
        let Some(o) = it.next().and_then(|s| s.parse::<f64>().ok()) else { continue };
        let Some(h) = it.next().and_then(|s| s.parse::<f64>().ok()) else { continue };
        let Some(l) = it.next().and_then(|s| s.parse::<f64>().ok()) else { continue };
        let Some(c) = it.next().and_then(|s| s.parse::<f64>().ok()) else { continue };
        let v = it.next().and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0);
        out.push(MlBar { ts_sec: t_ms / 1000, o, h, l, c, v, ..Default::default() });
    }
    out
}

fn stream_1m_bars(path: &Path, start_ms: i64, n_slots: usize) -> (Vec<MlBar>, usize) {
    let bms = 60_000i64;
    let br = BufReader::with_capacity(1 << 20, File::open(path).expect("coin csv"));
    #[derive(Default, Clone)]
    struct Bucket { has: bool, o: f64, h: f64, l: f64, c: f64, v: f64, tbv: f64, pv: f64, v15: f64, b15: f64, tc: f64 }
    let mut buckets = vec![Bucket::default(); n_slots];
    let mut n_ticks = 0usize;
    for line in br.lines().map_while(Result::ok) {
        let mut it = line.split(',');
        let Some(t_ms) = it.next().and_then(|s| s.parse::<i64>().ok()) else { continue };
        let Some(px) = it.next().and_then(|s| s.parse::<f64>().ok()) else { continue };
        let Some(qty) = it.next().and_then(|s| s.parse::<f64>().ok()) else { continue };
        let bm = it.next().is_some_and(|s| s == "1");
        if t_ms < start_ms || px <= 0.0 { continue; }
        let slot = ((t_ms - start_ms) / bms) as usize;
        if slot >= n_slots { continue; }
        n_ticks += 1;
        let bk = &mut buckets[slot];
        if !bk.has { bk.has = true; bk.o = px; bk.h = px; bk.l = px; bk.c = px; }
        else { if px > bk.h { bk.h = px; } if px < bk.l { bk.l = px; } bk.c = px; }
        bk.v += qty; bk.pv += px * qty; bk.tc += 1.0; if !bm { bk.tbv += qty; }
        if t_ms >= start_ms + ((slot + 1) as i64) * bms - 15_000 { bk.v15 += qty; if !bm { bk.b15 += qty; } }
    }
    let mut out = Vec::with_capacity(n_slots);
    let mut last_c = buckets.iter().find(|b| b.has).map_or(1.0, |b| b.o);
    for (slot, bk) in buckets.iter().enumerate() {
        let ts_sec = (start_ms + (slot as i64) * bms) / 1000;
        if bk.has {
            last_c = bk.c;
            let tbr = if bk.v > 0.0 { (bk.tbv / bk.v).clamp(0.0, 1.0) } else { 0.5 };
            let poc = if bk.v > 0.0 { bk.pv / bk.v } else { bk.c };
            let v15_f = if bk.v > 0.0 { (bk.v15 / bk.v).clamp(0.0, 1.0) } else { 0.25 };
            let d15_r = if bk.v15 > 0.0 { ((2.0 * bk.b15 - bk.v15) / bk.v15).clamp(-1.0, 1.0) } else { (tbr - 0.5) * 2.0 };
            out.push(MlBar { ts_sec, o: bk.o, h: bk.h, l: bk.l, c: bk.c, v: bk.v, tbr, poc, tick_cnt: bk.tc, vol_15s_frac: v15_f, delta_15s_ratio: d15_r, spread_bp: 2.0, ..Default::default() });
        } else {
            out.push(MlBar { ts_sec, o: last_c, h: last_c, l: last_c, c: last_c, v: 0.0, tbr: 0.5, poc: last_c, tick_cnt: 0.0, vol_15s_frac: 0.25, delta_15s_ratio: 0.0, spread_bp: 2.0, ..Default::default() });
        }
    }
    (out, n_ticks)
}

fn atr14_at(bars: &[MlBar], i: usize) -> f64 {
    if i < 14 { return 0.0; }
    let mut s = 0.0;
    for k in (i - 13)..=i { s += (bars[k].h - bars[k].l).max((bars[k].h - bars[k - 1].c).abs()).max((bars[k].l - bars[k - 1].c).abs()); }
    s / 14.0
}

fn er_over(bars: &[MlBar], i: usize, len: usize) -> f64 {
    if i < len + 1 { return 0.0; }
    let net = (bars[i].c - bars[i - len].c).abs();
    let mut sp = 0.0;
    for k in (i + 1 - len)..=i { sp += (bars[k].c - bars[k - 1].c).abs(); }
    if sp > 0.0 { (net / sp).min(1.0) } else { 0.0 }
}

fn ema_series(bars: &[MlBar], period: usize) -> Vec<f64> {
    let mut out = vec![0.0; bars.len()];
    if bars.is_empty() { return out; }
    let k = 2.0 / ((period as f64) + 1.0);
    out[0] = bars[0].c;
    for i in 1..bars.len() { out[i] = bars[i].c * k + out[i - 1] * (1.0 - k); }
    out
}

fn populate_steps(bars: &mut [MlBar], atr_len: usize, mult: f64, chop_buf: f64, er_len: usize) -> Vec<f64> {
    let mut prev_c: Option<f64> = None;
    let mut tr_warm = Vec::new();
    let mut rma: Option<f64> = None;
    let mut er_out = vec![0.0; bars.len()];
    for i in 0..bars.len() {
        let tr = match prev_c { None => bars[i].h - bars[i].l, Some(pc) => (bars[i].h - bars[i].l).max((bars[i].h - pc).abs()).max((bars[i].l - pc).abs()) };
        prev_c = Some(bars[i].c);
        if tr_warm.len() + 1 < atr_len { tr_warm.push(tr); }
        else if tr_warm.len() + 1 == atr_len { tr_warm.push(tr); rma = Some(tr_warm.iter().sum::<f64>() / (atr_len as f64)); }
        else if let Some(p) = rma { rma = Some((tr + ((atr_len - 1) as f64) * p) / (atr_len as f64)); }
        let e = er_over(bars, i, er_len);
        er_out[i] = e;
        bars[i].step_vv = rma.unwrap_or(0.0) * mult * (1.0 + chop_buf * (1.0 - e));
    }
    er_out
}

fn extract_48_multiscale_1m(
    bars: &[MlBar], i: usize, side: i32, hm_r: f64, r5: f64, r15: f64,
    ema105: &[f64], ema300: &[f64], er60: f64, er150: f64,
) -> Option<Vec<f64>> {
    if i < 365 { return None; }
    let base34 = extract_scalp_features(bars, i, side, hm_r, r5, r15, None)?;
    let c = bars[i].c;
    let atr14 = atr14_at(bars, i).max(c * 1e-5);
    let df = side as f64;
    let mut f = base34.to_vec();
    f.push((df * (c / bars[i - 150].c - 1.0) * 100.0).clamp(-15.0, 15.0));
    f.push((df * (c / bars[i - 360].c - 1.0) * 100.0).clamp(-20.0, 20.0));
    f.push((df * (c - ema105[i]) / atr14 / 3.0).clamp(-8.0, 8.0));
    f.push((df * (c - ema300[i]) / atr14 / 5.0).clamp(-10.0, 10.0));
    let (mut pv, mut vs) = (0.0, 0.0);
    for b in &bars[(i - 299)..=i] { pv += b.c * b.v; vs += b.v; }
    let vw300 = if vs > 1e-12 { pv / vs } else { c };
    f.push((df * (c - vw300) / atr14 / 5.0).clamp(-10.0, 10.0));
    f.push(er60);
    f.push(er150);
    for lag in 1..=4 { f.push((df * (bars[i + 1 - lag].c - bars[i - lag].c) / atr14).clamp(-5.0, 5.0)); }
    let tbr3: f64 = bars[(i - 2)..=i].iter().map(|b| df * (b.tbr - 0.5) * 2.0).sum::<f64>() / 3.0;
    let d15_3: f64 = bars[(i - 2)..=i].iter().map(|b| df * b.delta_15s_ratio).sum::<f64>() / 3.0;
    let step_bp = ((bars[i].step_vv / c) * 10_000.0).clamp(0.0, 300.0) / 100.0;
    f.push(tbr3);
    f.push(d15_3);
    f.push(step_bp);
    Some(f)
}

#[derive(Clone, Copy)]
struct ExitRule { tp1_sz: f64, tp1_m: f64, sl_m: f64, act_m: f64, cb_m: f64, slip_bp: f64, tp1_fee_bp: f64, max_hold: usize }

fn sim_bar_1m(bars: &[MlBar], i: usize, vv: f64, side: i32, r: &ExitRule) -> Option<f64> {
    if i + r.max_hold + 2 >= bars.len() || vv <= 0.0 || bars[i + 1].o <= 0.0 { return None; }
    let entry = bars[i + 1].o * (1.0 + (side as f64) * r.slip_bp / 10_000.0);
    let tp1_px = entry + (side as f64) * r.tp1_m * vv;
    let sl_px = entry - (side as f64) * r.sl_m * vv;
    let be_px = entry * (1.0 + (side as f64) * 0.0012);
    let (mut tp1_done, mut tp1_bps, mut rem, mut peak, mut tr) = (r.tp1_sz <= 0.0, 0.0, 1.0, 0.0, false);
    let end_j = (i + 1 + r.max_hold).min(bars.len() - 1);
    for b in &bars[(i + 1)..=end_j] {
        let mut asl = sl_px;
        if tp1_done && r.tp1_sz > 0.0 { asl = if side == 1 { asl.max(be_px) } else { asl.min(be_px) }; }
        if tr && r.cb_m > 0.0 {
            let st = if side == 1 { entry + peak - r.cb_m * vv } else { entry - peak + r.cb_m * vv };
            asl = if side == 1 { asl.max(st) } else { asl.min(st) };
        }
        if (side == 1 && b.l <= asl) || (side == -1 && b.h >= asl) {
            let fill = if side == 1 { b.o.min(asl) } else { b.o.max(asl) };
            return Some(tp1_bps + rem * ((side as f64) * (fill / entry - 1.0) * 10_000.0 - r.slip_bp - 10.0));
        }
        if !tp1_done && ((side == 1 && b.h >= tp1_px) || (side == -1 && b.l <= tp1_px)) {
            let raw = (side as f64) * (tp1_px / entry - 1.0) * 10_000.0;
            tp1_bps = r.tp1_sz * (raw - 5.0 - r.tp1_fee_bp);
            rem = 1.0 - r.tp1_sz; tp1_done = true;
        }
        let fav = if side == 1 { b.h - entry } else { entry - b.l };
        if fav > peak { peak = fav; }
        if r.act_m > 0.0 && peak >= r.act_m * vv { tr = true; }
    }
    let ex = bars[end_j].c;
    Some(tp1_bps + rem * ((side as f64) * (ex / entry - 1.0) * 10_000.0 - r.slip_bp - 10.0))
}

struct ActiveTickPos {
    side: i32, entry: f64, entry_ms: i64, slip_bp: f64, sl_px: f64, tp1_px: f64, be_px: f64,
    act_d: f64, cb_d: f64, tp1_sz: f64, tp1_fee_bp: f64, rem: f64, realized_bp: f64, tp1_hit: bool, trail_on: bool, peak: f64, max_end_ms: i64,
}
impl ActiveTickPos {
    fn new(side: i32, raw_px: f64, step_vv: f64, r: &ExitRule, open_ms: i64) -> Self {
        let entry = raw_px * (1.0 + (side as f64) * r.slip_bp / 10_000.0);
        Self {
            side, entry, entry_ms: open_ms, slip_bp: r.slip_bp,
            sl_px: entry - (side as f64) * (r.sl_m * step_vv),
            tp1_px: entry + (side as f64) * (r.tp1_m * step_vv),
            be_px: entry * (1.0 + (side as f64) * 0.0012),
            act_d: r.act_m * step_vv, cb_d: r.cb_m * step_vv, tp1_sz: r.tp1_sz, tp1_fee_bp: r.tp1_fee_bp,
            rem: 1.0, realized_bp: -5.0, tp1_hit: r.tp1_sz <= 0.0, trail_on: false, peak: entry,
            max_end_ms: open_ms + (r.max_hold as i64) * 60_000,
        }
    }
    fn on_tick(&mut self, t_ms: i64, px: f64) -> Option<f64> {
        if self.side == 1 {
            if px <= self.sl_px { return Some(self.realized_bp + self.rem * (((self.sl_px / self.entry - 1.0) * 10_000.0) - self.slip_bp - 5.0)); }
            if !self.tp1_hit && px >= self.tp1_px {
                self.tp1_hit = true;
                self.realized_bp += self.tp1_sz * (((self.tp1_px / self.entry - 1.0) * 10_000.0) - self.tp1_fee_bp);
                self.rem -= self.tp1_sz; self.sl_px = self.sl_px.max(self.be_px);
            }
            if px > self.peak { self.peak = px; }
            if self.act_d > 0.0 && self.peak - self.entry >= self.act_d { self.trail_on = true; }
            if self.trail_on && px <= self.peak - self.cb_d {
                return Some(self.realized_bp + self.rem * ((((self.peak - self.cb_d) / self.entry - 1.0) * 10_000.0) - self.slip_bp - 5.0));
            }
        } else {
            if px >= self.sl_px { return Some(self.realized_bp + self.rem * (((1.0 - self.sl_px / self.entry) * 10_000.0) - self.slip_bp - 5.0)); }
            if !self.tp1_hit && px <= self.tp1_px {
                self.tp1_hit = true;
                self.realized_bp += self.tp1_sz * (((1.0 - self.tp1_px / self.entry) * 10_000.0) - self.tp1_fee_bp);
                self.rem -= self.tp1_sz; self.sl_px = self.sl_px.min(self.be_px);
            }
            if px < self.peak { self.peak = px; }
            if self.act_d > 0.0 && self.entry - self.peak >= self.act_d { self.trail_on = true; }
            if self.trail_on && px >= self.peak + self.cb_d {
                return Some(self.realized_bp + self.rem * (((1.0 - (self.peak + self.cb_d) / self.entry) * 10_000.0) - self.slip_bp - 5.0));
            }
        }
        if t_ms >= self.max_end_ms {
            let p_bp = if self.side == 1 { (px / self.entry - 1.0) * 10_000.0 } else { (1.0 - px / self.entry) * 10_000.0 };
            return Some(self.realized_bp + self.rem * (p_bp - self.slip_bp - 5.0));
        }
        None
    }
}

#[derive(Clone)]
struct TickTrade { entry_ms: i64, exit_ms: i64, y_bp: f64 }

fn summarize(pnls: &[f64]) -> String {
    let n = pnls.len();
    if n == 0 { return "n=  0".to_string(); }
    let wr = pnls.iter().filter(|&&v| v > 0.0).count() as f64 / (n as f64) * 100.0;
    let gw: f64 = pnls.iter().filter(|&&v| v > 0.0).sum();
    let gl: f64 = pnls.iter().filter(|&&v| v < 0.0).map(|v| -v).sum();
    let pf = if gl > 0.0 { gw / gl } else { 9.99 };
    let sum: f64 = pnls.iter().sum();
    let avg = sum / (n as f64);
    let sd = (pnls.iter().map(|v| (v - avg).powi(2)).sum::<f64>() / (n as f64)).max(1e-9).sqrt();
    let t = (avg / sd) * (n as f64).sqrt();
    format!("n={:3} | WR={:5.1}% | PF={:4.2} | Avg={:+6.3}% | Sum={:+7.2}% | t={:+5.2}", n, wr, pf, avg / 100.0, sum / 100.0, t)
}

fn blk_ticks(trades: &[TickTrade], oos_start_ms: i64, blk_ms: i64) -> String {
    let mut s = String::new();
    for b in 0..4 {
        let (lo, hi) = (oos_start_ms + (b as i64) * blk_ms, oos_start_ms + ((b + 1) as i64) * blk_ms);
        let sub: Vec<f64> = trades.iter().filter(|t| t.entry_ms >= lo && t.entry_ms < hi).map(|t| t.y_bp).collect();
        s.push_str(&format!("B{}:{}({:+.2}%) ", b + 1, sub.len(), sub.iter().sum::<f64>() / 100.0));
    }
    s
}

fn apply_max_concurrent(trades: &[TickTrade], max_open: usize) -> Vec<TickTrade> {
    let mut sorted = trades.to_vec();
    sorted.sort_by_key(|t| t.entry_ms);
    let (mut act, mut out) = (Vec::new(), Vec::new());
    for t in sorted {
        act.retain(|&ex| ex > t.entry_ms);
        if act.len() < max_open { act.push(t.exit_ms); out.push(t); }
    }
    out
}

#[derive(Clone)]
struct Signal1m { bar_i: usize, close_ms: i64, coin_idx: usize, sd: i32, vv: f64, fv: Vec<f64>, yf: f64 }

fn btc_rets_1m(btc_1m: &[MlBar]) -> (BTreeMap<i64, f64>, BTreeMap<i64, f64>) {
    let (mut r5, mut r15) = (BTreeMap::new(), BTreeMap::new());
    for i in 15..btc_1m.len() {
        if btc_1m[i - 5].c > 0.0 { r5.insert(btc_1m[i].ts_sec, (btc_1m[i].c / btc_1m[i - 5].c - 1.0) * 10_000.0); }
        if btc_1m[i - 15].c > 0.0 { r15.insert(btc_1m[i].ts_sec, (btc_1m[i].c / btc_1m[i - 15].c - 1.0) * 10_000.0); }
    }
    (r5, r15)
}

fn main() {
    let t_all = Instant::now();
    let btc_1m = load_btc_1m_csv(&format!("{}/BTCUSDT_1m.csv", CACHE_DIR));
    let start_ms = btc_1m[0].ts_sec * 1000;
    let end_ms = btc_1m.last().unwrap().ts_sec * 1000 + 60_000;
    let n_1m = ((end_ms - start_ms) / 60_000) as usize;
    let oos_start_ms = start_ms + 24 * 3_600_000;

    let mut base_1m = Vec::new();
    let mut syms = Vec::new();
    let mut total_ticks = 0usize;
    for &sym in COINS {
        let p = Path::new(CACHE_DIR).join(format!("{}.csv", sym));
        if !p.exists() { continue; }
        let (bs, nt) = stream_1m_bars(&p, start_ms, n_1m);
        if nt >= 10_000 { total_ticks += nt; base_1m.push(bs); syms.push(sym.to_string()); }
    }
    let (btc_r5, btc_r15) = btc_rets_1m(&btc_1m);
    let hm_1m = compute_cross_sectional_heatmap(&base_1m);
    let ema105_by_c: Vec<Vec<f64>> = base_1m.iter().map(|b| ema_series(b, 105)).collect();
    let ema300_by_c: Vec<Vec<f64>> = base_1m.iter().map(|b| ema_series(b, 300)).collect();

    struct Spec { name: &'static str, mult: f64, chop_buf: f64, er_len: usize, retrain: usize, exit: ExitRule }
    let specs = [
        Spec { name: "1. 1m Hybrid ATR+ER(100x3.8+0.5*(1-ER150)) SplitTP1", mult: 3.8, chop_buf: 0.5, er_len: 150, retrain: 30,
               exit: ExitRule { tp1_sz: 0.50, tp1_m: 1.30, sl_m: 1.00, act_m: 1.50, cb_m: 0.45, slip_bp: 1.5, tp1_fee_bp: 2.0, max_hold: 180 } },
        Spec { name: "2. 1m Wide-ATR(100x4.5, MaxAtr65) SplitTP1",         mult: 4.5, chop_buf: 0.0, er_len: 150, retrain: 30,
               exit: ExitRule { tp1_sz: 0.50, tp1_m: 1.30, sl_m: 1.00, act_m: 1.50, cb_m: 0.45, slip_bp: 1.5, tp1_fee_bp: 2.0, max_hold: 180 } },
        Spec { name: "3. 1m Hybrid ATR+ER60(100x3.6+0.6*(1-ER60)) SplitTP1",mult: 3.6, chop_buf: 0.6, er_len: 60,  retrain: 30,
               exit: ExitRule { tp1_sz: 0.50, tp1_m: 1.30, sl_m: 1.00, act_m: 1.50, cb_m: 0.45, slip_bp: 1.5, tp1_fee_bp: 2.0, max_hold: 180 } },
        Spec { name: "4. 1m Hybrid ATR+ER Neighbor Exit (TP 1.20 / SL 0.95)", mult: 3.8, chop_buf: 0.5, er_len: 150, retrain: 30,
               exit: ExitRule { tp1_sz: 0.50, tp1_m: 1.20, sl_m: 0.95, act_m: 1.40, cb_m: 0.45, slip_bp: 1.5, tp1_fee_bp: 2.0, max_hold: 180 } },
    ];

    let ml_names = [
        "NoML (Follow)            ",
        "EW-Log+Ridge (HL=12h)    ",
        "EW-Log+Ridge (HL=6h)     ",
        "Bag5-ResMLP (DeepLearn)  ",
        "Consensus (MLP+Log+Ridge)",
        "2x SLIP+TakerTP1 Stress! ",
    ];
    let n_pol = specs.len() * ml_names.len();
    let mut pol_rules = Vec::with_capacity(n_pol);
    for sp in &specs {
        for mi in 0..ml_names.len() {
            let mut r = sp.exit;
            if mi == 5 { r.slip_bp = 3.0; r.tp1_fee_bp = 5.0; } // double friction stress on Consensus!
            pol_rules.push(r);
        }
    }
    let mut per_coin_evs: Vec<Vec<(i64, f64, Vec<Option<i32>>)>> = vec![Vec::new(); syms.len()];

    for (si, sp) in specs.iter().enumerate() {
        let mut s_bars = base_1m.clone();
        let er_vec: Vec<Vec<f64>> = s_bars.iter_mut().map(|bs| populate_steps(bs, 100, sp.mult, sp.chop_buf, sp.er_len)).collect();
        let mut cands: Vec<Signal1m> = Vec::new();
        for (ci, bs) in s_bars.iter().enumerate() {
            let mut anc = bs[0].c;
            for i in 365..bs.len().saturating_sub(sp.exit.max_hold + 2) {
                let vv = bs[i].step_vv;
                if vv > 0.0 && (bs[i].c - anc).abs() > vv {
                    let sd = if bs[i].c > anc { 1 } else { -1 };
                    anc = bs[i].c;
                    let c = bs[i].c;
                    let s_bp = (vv / c) * 10_000.0;
                    let a14_bp = (atr14_at(bs, i) / c) * 10_000.0;
                    let hm_r = hm_1m[ci][i];
                    if s_bp < 50.0 || s_bp > 220.0 || a14_bp > 65.0 || hm_r < 0.35 { continue; }
                    let ts = bs[i].ts_sec;
                    let r5 = btc_r5.range(..=ts).next_back().map_or(0.0, |(_, &x)| x);
                    let r15 = btc_r15.range(..=ts).next_back().map_or(0.0, |(_, &x)| x);
                    let er60 = er_over(bs, i, 60);
                    let er150 = if sp.er_len == 150 { er_vec[ci][i] } else { er_over(bs, i, 150) };
                    if let (Some(fv), Some(yf)) = (
                        extract_48_multiscale_1m(bs, i, sd, hm_r, r5, r15, &ema105_by_c[ci], &ema300_by_c[ci], er60, er150),
                        sim_bar_1m(bs, i, vv, sd, &sp.exit),
                    ) {
                        cands.push(Signal1m { bar_i: i, close_ms: (ts + 60) * 1000, coin_idx: ci, sd, vv, fv, yf });
                    }
                }
            }
        }
        cands.sort_by_key(|c| c.bar_i);
        let mut last_train: isize = -999;
        let (mut r12, mut l12, mut r6, mut l6, mut bmlp) = (None, None, None, None, None);

        for (idx, c) in cands.iter().enumerate() {
            if c.close_ms < oos_start_ms { continue; }
            if r12.is_none() || (c.bar_i as isize - last_train) >= sp.retrain as isize {
                let cutoff = c.bar_i.saturating_sub(sp.exit.max_hold + 2);
                let (mut xf, mut yf, mut ybf, mut w12, mut w6) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
                for prev in cands[..idx].iter().rev() {
                    if prev.bar_i <= cutoff {
                        let age = (c.bar_i - prev.bar_i) as f64;
                        w12.push((-age / 720.0).exp());
                        w6.push((-age / 360.0).exp());
                        xf.push(prev.fv.clone()); yf.push(prev.yf); ybf.push(if prev.yf > 0.0 { 1.0 } else { 0.0 });
                        if xf.len() >= 1500 { break; }
                    }
                }
                if xf.len() >= 50 {
                    r12 = Some(EwRidge::fit(&xf, &yf, &w12, 0.35));
                    l12 = Some(EwLogReg::fit_bin(&xf, &ybf, &w12, 0.08));
                    r6 = Some(EwRidge::fit(&xf, &yf, &w6, 0.35));
                    l6 = Some(EwLogReg::fit_bin(&xf, &ybf, &w6, 0.08));
                    bmlp = Some(BagResMlp::fit(&xf, &ybf, &yf, &w12, (c.bar_i as u64) + (si as u64 * 43)));
                    last_train = c.bar_i as isize;
                }
            }
            let (Some(ref rf12), Some(ref lf12), Some(ref rf6), Some(ref lf6), Some(ref m_f)) = (&r12, &l12, &r6, &l6, &bmlp) else { continue; };
            let (e12, p12) = (rf12.predict(&c.fv), lf12.predict_prob(&c.fv));
            let (e6, p6) = (rf6.predict(&c.fv), lf6.predict_prob(&c.fv));
            let (pm, rm) = m_f.predict(&c.fv);

            let cons = if (0.5 * pm + 0.5 * p12) >= 0.55 && e12 >= 2.0 && pm >= 0.52 { Some(c.sd) } else { None };
            let mut row = vec![None; n_pol];
            let bp = si * ml_names.len();
            row[bp]     = Some(c.sd);
            row[bp + 1] = if p12 >= 0.55 && e12 >= 2.0 { Some(c.sd) } else { None };
            row[bp + 2] = if p6 >= 0.55 && e6 >= 2.0 { Some(c.sd) } else { None };
            row[bp + 3] = if pm >= 0.55 && rm >= 2.0 { Some(c.sd) } else { None };
            row[bp + 4] = cons;
            row[bp + 5] = if p12 >= 0.55 && e12 >= 2.0 { Some(c.sd) } else { None }; // EW-Log+Ridge under 2x friction!
            per_coin_evs[c.coin_idx].push((c.close_ms, c.vv, row));
        }
    }
    for v in &mut per_coin_evs { v.sort_by_key(|e| e.0); }

    let mut trades_by_pol: Vec<Vec<TickTrade>> = vec![Vec::new(); n_pol];
    for (ci, sym) in syms.iter().enumerate() {
        let evs = &per_coin_evs[ci];
        if evs.is_empty() { continue; }
        let br = BufReader::with_capacity(1 << 20, File::open(Path::new(CACHE_DIR).join(format!("{}.csv", sym))).expect("csv2"));
        let mut active: Vec<Option<ActiveTickPos>> = (0..n_pol).map(|_| None).collect();
        let mut ev_idx = 0usize;
        for line in br.lines().map_while(Result::ok) {
            let mut it = line.split(',');
            let Some(t_ms) = it.next().and_then(|s| s.parse::<i64>().ok()) else { continue };
            let Some(px) = it.next().and_then(|s| s.parse::<f64>().ok()) else { continue };
            if t_ms < oos_start_ms || px <= 0.0 { continue; }
            for p in 0..n_pol {
                if let Some(pos) = active[p].as_mut() {
                    if let Some(y_bp) = pos.on_tick(t_ms, px) {
                        trades_by_pol[p].push(TickTrade { entry_ms: pos.entry_ms, exit_ms: t_ms, y_bp });
                        active[p] = None;
                    }
                }
            }
            while ev_idx < evs.len() && evs[ev_idx].0 <= t_ms {
                let (_, vv, ref sides) = evs[ev_idx];
                for p in 0..n_pol {
                    if active[p].is_none() {
                        if let Some(sd) = sides[p] { active[p] = Some(ActiveTickPos::new(sd, px, vv, &pol_rules[p], t_ms)); }
                    }
                }
                ev_idx += 1;
            }
        }
    }

    let blk_ms = 12 * 3_600_000i64;
    println!("=== TF 1m ROUND 3 (NEIGHBOR + RETRAIN 30m + BAG5 RES-MLP + 2x SLIP STRESS) @ {} TICKS ===", total_ticks);
    for (si, sp) in specs.iter().enumerate() {
        println!("\n--- {} ---", sp.name);
        for mi in 0..ml_names.len() {
            let p = si * ml_names.len() + mi;
            let vals: Vec<f64> = trades_by_pol[p].iter().map(|t| t.y_bp).collect();
            let port = apply_max_concurrent(&trades_by_pol[p], 3);
            let pvals: Vec<f64> = port.iter().map(|t| t.y_bp).collect();
            println!("  {} | All: {} | {}", ml_names[mi], summarize(&vals), blk_ticks(&trades_by_pol[p], oos_start_ms, blk_ms));
            println!("  {:25} | Mx3: {} | {}", "", summarize(&pvals), blk_ticks(&port, oos_start_ms, blk_ms));
        }
    }
    println!("\nSelesai Round 3 TF 1m dalam {:.2}s", t_all.elapsed().as_secs_f64());
}
