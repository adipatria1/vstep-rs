#![allow(dead_code)]

#[path = "../ml_quant.rs"]
mod ml_quant;

use ml_quant::{
    compute_cross_sectional_heatmap, extract_scalp_features, GbdtClassifier, MlBar, RidgeModel,
    N_SCALP_FEAT,
};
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

struct EwRidge { mu: Vec<f64>, sd: Vec<f64>, w: Vec<f64>, b: f64 }
impl EwRidge {
    fn fit(xs: &[Vec<f64>], ys: &[f64], weights: &[f64], l2_fac: f64) -> Self {
        let (n, d) = (xs.len(), xs[0].len());
        let w_sum: f64 = weights.iter().sum::<f64>().max(1e-9);
        let mut mu = vec![0.0; d];
        for (i, x) in xs.iter().enumerate() {
            let wi = weights[i] / w_sum;
            for j in 0..d { mu[j] += wi * x[j]; }
        }
        let mut sd = vec![0.0; d];
        for (i, x) in xs.iter().enumerate() {
            let wi = weights[i] / w_sum;
            for j in 0..d { sd[j] += wi * (x[j] - mu[j]).powi(2); }
        }
        for s in &mut sd { *s = s.max(1e-12).sqrt(); }
        let my: f64 = xs.iter().enumerate().map(|(i, _)| (weights[i] / w_sum) * ys[i]).sum();
        let (mut xtx, mut xty) = (vec![vec![0.0; d]; d], vec![0.0; d]);
        for i in 0..n {
            let wi = weights[i];
            let z: Vec<f64> = (0..d).map(|j| ((xs[i][j] - mu[j]) / sd[j]).clamp(-6.0, 6.0)).collect();
            let dy = ys[i] - my;
            for a in 0..d {
                xty[a] += wi * z[a] * dy;
                for b in a..d { xtx[a][b] += wi * z[a] * z[b]; }
            }
        }
        for a in 0..d {
            for b in 0..a { xtx[a][b] = xtx[b][a]; }
            xtx[a][a] += l2_fac * w_sum;
        }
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

struct KernelKnn { mu: Vec<f64>, sd: Vec<f64>, zs: Vec<Vec<f64>>, ys: Vec<f64>, time_w: Vec<f64> }
impl KernelKnn {
    fn fit(xs: &[Vec<f64>], ys: &[f64], weights: &[f64]) -> Self {
        let (d, n) = (xs[0].len(), xs.len() as f64);
        let mut mu = vec![0.0; d];
        for x in xs { for j in 0..d { mu[j] += x[j] / n; } }
        let mut sd = vec![0.0; d];
        for x in xs { for j in 0..d { sd[j] += (x[j] - mu[j]).powi(2) / n; } }
        for s in &mut sd { *s = s.max(1e-12).sqrt(); }
        let zs = xs.iter().map(|x| (0..d).map(|j| ((x[j] - mu[j]) / sd[j]).clamp(-5.0, 5.0)).collect()).collect();
        Self { mu, sd, zs, ys: ys.to_vec(), time_w: weights.to_vec() }
    }
    fn predict(&self, x: &[f64], k_top: usize) -> (f64, f64) {
        let d = self.mu.len();
        let zq: Vec<f64> = (0..d).map(|j| ((x[j] - self.mu[j]) / self.sd[j]).clamp(-5.0, 5.0)).collect();
        let mut dists: Vec<(f64, usize)> = self.zs.iter().enumerate().map(|(i, zi)| {
            let d2: f64 = (0..d).map(|j| (zq[j] - zi[j]).powi(2)).sum();
            (d2 / (d as f64), i)
        }).collect();
        dists.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut ws, mut rs, mut wins) = (0.0, 0.0, 0.0);
        for &(d2, idx) in &dists[..k_top.min(dists.len()).max(1)] {
            let w = (-d2 * 0.8).exp() * self.time_w[idx];
            ws += w; rs += w * self.ys[idx]; if self.ys[idx] > 0.0 { wins += w; }
        }
        if ws <= 1e-12 { (0.0, 0.5) } else { (rs / ws, wins / ws) }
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

fn stream_coin_ticks_to_tf(path: &Path, start_ms: i64, tf_mins: usize, n_slots: usize, atr_len: usize, vol_mult: f64) -> (Vec<MlBar>, usize) {
    let bms = (tf_mins as i64) * 60_000;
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
        if t_ms >= start_ms + ((slot + 1) as i64) * bms - 15_000 {
            bk.v15 += qty; if !bm { bk.b15 += qty; }
        }
    }
    let mut out = Vec::with_capacity(n_slots);
    let mut last_c = buckets.iter().find(|b| b.has).map_or(1.0, |b| b.o);
    let mut prev_c: Option<f64> = None;
    let mut tr_warm = Vec::new();
    let mut rma: Option<f64> = None;
    for (slot, bk) in buckets.iter().enumerate() {
        let ts_sec = (start_ms + (slot as i64) * bms) / 1000;
        let (o, h, l, c, v, tbr, poc, v15_f, d15_r, tc) = if bk.has {
            last_c = bk.c;
            let tbr = if bk.v > 0.0 { (bk.tbv / bk.v).clamp(0.0, 1.0) } else { 0.5 };
            let poc = if bk.v > 0.0 { bk.pv / bk.v } else { bk.c };
            let v15_f = if bk.v > 0.0 { (bk.v15 / bk.v).clamp(0.0, 1.0) } else { 0.25 };
            let d15_r = if bk.v15 > 0.0 { ((2.0 * bk.b15 - bk.v15) / bk.v15).clamp(-1.0, 1.0) } else { (tbr - 0.5) * 2.0 };
            (bk.o, bk.h, bk.l, bk.c, bk.v, tbr, poc, v15_f, d15_r, bk.tc)
        } else { (last_c, last_c, last_c, last_c, 0.0, 0.5, last_c, 0.25, 0.0, 0.0) };
        let tr = match prev_c { None => h - l, Some(pc) => (h - l).max((h - pc).abs()).max((l - pc).abs()) };
        prev_c = Some(c);
        let raw_v = if tr_warm.len() + 1 < atr_len { tr_warm.push(tr); 0.0 }
        else if tr_warm.len() + 1 == atr_len { tr_warm.push(tr); let init = tr_warm.iter().sum::<f64>() / (atr_len as f64); rma = Some(init); init }
        else { let pr = rma.unwrap_or(tr); let nxt = (tr + ((atr_len - 1) as f64) * pr) / (atr_len as f64); rma = Some(nxt); nxt };
        out.push(MlBar { ts_sec, o, h, l, c, v, tbr, step_vv: raw_v * vol_mult, poc, tick_cnt: tc, vol_15s_frac: v15_f, delta_15s_ratio: d15_r, spread_bp: 2.0, ..Default::default() });
    }
    (out, n_ticks)
}

fn atr14_at(bars: &[MlBar], i: usize) -> f64 {
    if i < 14 { return 0.0; }
    let mut s = 0.0;
    for k in (i - 13)..=i { s += (bars[k].h - bars[k].l).max((bars[k].h - bars[k - 1].c).abs()).max((bars[k].l - bars[k - 1].c).abs()); }
    s / 14.0
}

#[derive(Clone, Copy)]
struct ExitRule {
    tf_mins: usize,
    tp1_sz: f64,
    tp1_m: f64,
    sl_m: f64,
    act_m: f64,
    cb_m: f64,
    clamp_roi: f64, // e.g. 0.70 / 15.0 = 46.7bp; 0.0 = off
    slip_bp: f64,
    tp1_fee_bp: f64,
    max_hold_bars: usize,
}

fn sim_bar_label(bars: &[MlBar], i: usize, vv: f64, side: i32, r: &ExitRule) -> Option<f64> {
    if i + r.max_hold_bars + 2 >= bars.len() || vv <= 0.0 || bars[i + 1].o <= 0.0 { return None; }
    let entry = bars[i + 1].o * (1.0 + (side as f64) * r.slip_bp / 10_000.0);
    let tp1_px = entry + (side as f64) * r.tp1_m * vv;
    let raw_sl = entry - (side as f64) * r.sl_m * vv;
    let sl_px = if r.clamp_roi > 0.0 {
        let md = entry * (r.clamp_roi / 15.0);
        if side == 1 { raw_sl.max(entry - md) } else { raw_sl.min(entry + md) }
    } else { raw_sl };
    let be_px = entry * (1.0 + (side as f64) * 0.0012);
    let (mut tp1_done, mut tp1_bps, mut rem, mut peak_fav, mut trail_on) = (r.tp1_sz <= 0.0, 0.0, 1.0, 0.0, false);
    let end_j = (i + 1 + r.max_hold_bars).min(bars.len() - 1);
    for b in &bars[(i + 1)..=end_j] {
        let mut act_sl = sl_px;
        if tp1_done && r.tp1_sz > 0.0 { act_sl = if side == 1 { act_sl.max(be_px) } else { act_sl.min(be_px) }; }
        if trail_on && r.cb_m > 0.0 {
            let st = if side == 1 { entry + peak_fav - r.cb_m * vv } else { entry - peak_fav + r.cb_m * vv };
            act_sl = if side == 1 { act_sl.max(st) } else { act_sl.min(st) };
        }
        if (side == 1 && b.l <= act_sl) || (side == -1 && b.h >= act_sl) {
            let fill = if side == 1 { b.o.min(act_sl) } else { b.o.max(act_sl) };
            return Some(tp1_bps + rem * ((side as f64) * (fill / entry - 1.0) * 10_000.0 - r.slip_bp - 10.0));
        }
        if !tp1_done && ((side == 1 && b.h >= tp1_px) || (side == -1 && b.l <= tp1_px)) {
            let raw = (side as f64) * (tp1_px / entry - 1.0) * 10_000.0;
            tp1_bps = r.tp1_sz * (raw - 5.0 - r.tp1_fee_bp);
            rem = 1.0 - r.tp1_sz;
            tp1_done = true;
        }
        let fav = if side == 1 { b.h - entry } else { entry - b.l };
        if fav > peak_fav { peak_fav = fav; }
        if r.act_m > 0.0 && peak_fav >= r.act_m * vv { trail_on = true; }
    }
    let ex = bars[end_j].c;
    Some(tp1_bps + rem * ((side as f64) * (ex / entry - 1.0) * 10_000.0 - r.slip_bp - 10.0))
}

#[derive(Clone)]
struct Cand {
    bar_i: usize, close_ms: i64, coin_idx: usize, follow_sd: i32, vv: f64, hm_r: f64,
    fv_f: [f64; N_SCALP_FEAT], fv_fd: [f64; N_SCALP_FEAT],
    y_lbls_f: [f64; 5], y_lbls_fd: [f64; 5], // 5 distinct exit rule labels
}

struct ActiveTickPos {
    side: i32, entry: f64, entry_ms: i64, slip_bp: f64, sl_px: f64, tp1_px: f64,
    be_px: f64, act_d: f64, cb_d: f64, tp1_sz: f64, tp1_fee_bp: f64,
    rem: f64, realized_bp: f64, tp1_hit: bool, trail_on: bool, peak: f64, max_end_ms: i64,
}
impl ActiveTickPos {
    fn new(side: i32, raw_px: f64, step_vv: f64, r: &ExitRule, open_ms: i64) -> Self {
        let entry = raw_px * (1.0 + (side as f64) * r.slip_bp / 10_000.0);
        let raw_sl = entry - (side as f64) * (r.sl_m * step_vv);
        let sl_px = if r.clamp_roi > 0.0 {
            let md = entry * (r.clamp_roi / 15.0);
            if side == 1 { raw_sl.max(entry - md) } else { raw_sl.min(entry + md) }
        } else { raw_sl };
        Self {
            side, entry, entry_ms: open_ms, slip_bp: r.slip_bp, sl_px,
            tp1_px: entry + (side as f64) * (r.tp1_m * step_vv),
            be_px: entry * (1.0 + (side as f64) * 0.0012),
            act_d: r.act_m * step_vv, cb_d: r.cb_m * step_vv, tp1_sz: r.tp1_sz, tp1_fee_bp: r.tp1_fee_bp,
            rem: 1.0, realized_bp: -5.0, tp1_hit: r.tp1_sz <= 0.0, trail_on: false,
            peak: entry, max_end_ms: open_ms + ((r.max_hold_bars * r.tf_mins) as i64) * 60_000,
        }
    }
    fn on_tick(&mut self, t_ms: i64, px: f64) -> Option<f64> {
        if self.side == 1 {
            if px <= self.sl_px {
                return Some(self.realized_bp + self.rem * (((self.sl_px / self.entry - 1.0) * 10_000.0) - self.slip_bp - 5.0));
            }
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
            if px >= self.sl_px {
                return Some(self.realized_bp + self.rem * (((1.0 - self.sl_px / self.entry) * 10_000.0) - self.slip_bp - 5.0));
            }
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

fn btc_rets_from_1m(btc_1m: &[MlBar], tf_mins: usize) -> (BTreeMap<i64, f64>, BTreeMap<i64, f64>) {
    let mut grouped: Vec<(i64, f64)> = Vec::new();
    let bsec = (tf_mins * 60) as i64;
    for b in btc_1m {
        let k = (b.ts_sec / bsec) * bsec;
        if grouped.last().is_some_and(|x| x.0 == k) { grouped.last_mut().unwrap().1 = b.c; }
        else { grouped.push((k, b.c)); }
    }
    let (mut r5, mut r15) = (BTreeMap::new(), BTreeMap::new());
    for i in 15..grouped.len() {
        if grouped[i - 5].1 > 0.0 { r5.insert(grouped[i].0, (grouped[i].1 / grouped[i - 5].1 - 1.0) * 10_000.0); }
        if grouped[i - 15].1 > 0.0 { r15.insert(grouped[i].0, (grouped[i].1 / grouped[i - 15].1 - 1.0) * 10_000.0); }
    }
    (r5, r15)
}

fn main() {
    let t_start = Instant::now();
    let btc_1m = load_btc_1m_csv(&format!("{}/BTCUSDT_1m.csv", CACHE_DIR));
    let start_ms = btc_1m[0].ts_sec * 1000;
    let end_ms = btc_1m.last().unwrap().ts_sec * 1000 + 60_000;
    let n_5m = ((end_ms - start_ms) / 60_000) as usize / 5;
    let oos_start_ms = start_ms + 24 * 3_600_000;

    let mut bars_5m = Vec::new();
    let mut syms = Vec::new();
    let mut total_ticks = 0usize;
    for &sym in COINS {
        let p = Path::new(CACHE_DIR).join(format!("{}.csv", sym));
        if !p.exists() { continue; }
        let (bs, nt) = stream_coin_ticks_to_tf(&p, start_ms, 5, n_5m, 100, 2.0);
        if nt >= 10_000 { total_ticks += nt; bars_5m.push(bs); syms.push(sym.to_string()); }
    }
    let (btc_r5, btc_r15) = btc_rets_from_1m(&btc_1m, 5);
    let hm_5m = compute_cross_sectional_heatmap(&bars_5m);

    // 5 Exit Rules around SplitTP1
    let rules = [
        // 0: Champion SplitTP1 (TP1 1.30/50%, SL 1.00, act 1.50, cb 0.45, NoClamp)
        ExitRule { tf_mins: 5, tp1_sz: 0.50, tp1_m: 1.30, sl_m: 1.00, act_m: 1.50, cb_m: 0.45, clamp_roi: 0.00, slip_bp: 1.5, tp1_fee_bp: 2.0, max_hold_bars: 36 },
        // 1: SplitTP1 + Clamp 70% @ 15x (bot current clamp = 46.7bp!)
        ExitRule { tf_mins: 5, tp1_sz: 0.50, tp1_m: 1.30, sl_m: 1.00, act_m: 1.50, cb_m: 0.45, clamp_roi: 0.70, slip_bp: 1.5, tp1_fee_bp: 2.0, max_hold_bars: 36 },
        // 2: SplitTP1 + Safe Clamp 150% @ 15x (100bp cap)
        ExitRule { tf_mins: 5, tp1_sz: 0.50, tp1_m: 1.30, sl_m: 1.00, act_m: 1.50, cb_m: 0.45, clamp_roi: 1.50, slip_bp: 1.5, tp1_fee_bp: 2.0, max_hold_bars: 36 },
        // 3: Neighbor A (TP1 1.15/50%, SL 0.90)
        ExitRule { tf_mins: 5, tp1_sz: 0.50, tp1_m: 1.15, sl_m: 0.90, act_m: 1.40, cb_m: 0.45, clamp_roi: 0.00, slip_bp: 1.5, tp1_fee_bp: 2.0, max_hold_bars: 36 },
        // 4: Neighbor B (TP1 1.45/50%, SL 1.10) + also 2x friction uses separate rule below
        ExitRule { tf_mins: 5, tp1_sz: 0.50, tp1_m: 1.45, sl_m: 1.10, act_m: 1.60, cb_m: 0.45, clamp_roi: 0.00, slip_bp: 1.5, tp1_fee_bp: 2.0, max_hold_bars: 36 },
    ];
    let rule_2x_fric = ExitRule { tf_mins: 5, tp1_sz: 0.50, tp1_m: 1.30, sl_m: 1.00, act_m: 1.50, cb_m: 0.45, clamp_roi: 0.00, slip_bp: 3.0, tp1_fee_bp: 5.0, max_hold_bars: 36 };

    let mut cands = Vec::new();
    for (ci, bars) in bars_5m.iter().enumerate() {
        let mut anc = bars[0].c;
        for i in 125..bars.len().saturating_sub(38) {
            let vv = bars[i].step_vv;
            if vv > 0.0 && (bars[i].c - anc).abs() > vv {
                let sd = if bars[i].c > anc { 1 } else { -1 };
                anc = bars[i].c;
                let c = bars[i].c;
                let s_bp = (vv / c) * 10_000.0;
                let a14_bp = (atr14_at(bars, i) / c) * 10_000.0;
                let hm_r = hm_5m[ci][i];
                if s_bp < 50.0 || s_bp > 220.0 || a14_bp > 150.0 || hm_r < 0.35 { continue; }
                let ts = bars[i].ts_sec;
                let r5 = btc_r5.range(..=ts).next_back().map_or(0.0, |(_, &x)| x);
                let r15 = btc_r15.range(..=ts).next_back().map_or(0.0, |(_, &x)| x);
                let (Some(ff), Some(fd)) = (
                    extract_scalp_features(bars, i, sd, hm_r, r5, r15, None),
                    extract_scalp_features(bars, i, -sd, hm_r, r5, r15, None),
                ) else { continue; };
                let mut yf = [0.0; 5];
                let mut yfd = [0.0; 5];
                let mut ok = true;
                for ri in 0..5 {
                    match (sim_bar_label(bars, i, vv, sd, &rules[ri]), sim_bar_label(bars, i, vv, -sd, &rules[ri])) {
                        (Some(a), Some(b)) => { yf[ri] = a; yfd[ri] = b; }
                        _ => { ok = false; break; }
                    }
                }
                if ok {
                    cands.push(Cand { bar_i: i, close_ms: (ts + 300) * 1000, coin_idx: ci, follow_sd: sd, vv, hm_r, fv_f: ff, fv_fd: fd, y_lbls_f: yf, y_lbls_fd: yfd });
                }
            }
        }
    }
    cands.sort_by_key(|c| c.bar_i);

    // 12 Stress-Test Policies around SplitTP1
    let pol_names = [
        "01. Split NoML (Follow Baseline)     ",
        "02. CHAMPION SplitTP1 EW-Log+Ridge   ",
        "03. Split + Clamp 70%@15x (46.7bp)   ",
        "04. Split + Clamp 150%@15x (100bp)   ",
        "05. CHAMPION + 2x SLIP & TAKER TP1!  ",
        "06. Neighbor A (TP1 1.15x, SL 0.90x) ",
        "07. Neighbor B (TP1 1.45x, SL 1.10x) ",
        "08. Split DualSide (Follow vs Fade)  ",
        "09. Split Faster HL=6h (72 bars)     ",
        "10. Split RustNative GBDT+Ridge      ",
        "11. Split 3-ModelVote(Log+Ridge+KNN) ",
        "12. CHAMPION + Hot>=.45 & CoinPF>=.90",
    ];
    let pol_rules: Vec<ExitRule> = vec![
        rules[0], rules[0], rules[1], rules[2], rule_2x_fric, rules[3], rules[4],
        rules[0], rules[0], rules[0], rules[0], rules[0],
    ];

    struct Pack { rf: EwRidge, rfd: EwRidge, lf: EwLogReg, lfd: EwLogReg, knn: KernelKnn, r_nat: RidgeModel, g_nat: GbdtClassifier }
    let train_pack = |idx: usize, cur_bar: usize, ri: usize, hl: f64| -> Option<(Pack, Vec<bool>)> {
        let cutoff = cur_bar.saturating_sub(38);
        let (mut xf, mut yf, mut ybf, mut xfd, mut yfd, mut ybfd, mut ws) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut by_c: Vec<Vec<f64>> = vec![Vec::new(); syms.len()];
        for prev in cands[..idx].iter().rev() {
            if prev.bar_i <= cutoff {
                ws.push((-((cur_bar - prev.bar_i) as f64) / hl).exp());
                xf.push(prev.fv_f.to_vec()); yf.push(prev.y_lbls_f[ri]); ybf.push(if prev.y_lbls_f[ri] > 0.0 { 1.0 } else { 0.0 });
                xfd.push(prev.fv_fd.to_vec()); yfd.push(prev.y_lbls_fd[ri]); ybfd.push(if prev.y_lbls_fd[ri] > 0.0 { 1.0 } else { 0.0 });
                by_c[prev.coin_idx].push(prev.y_lbls_f[ri]);
                if xf.len() >= 1500 { break; }
            }
        }
        if xf.len() < 50 { return None; }
        let elig = by_c.iter().map(|v| {
            if v.len() < 4 { true } else {
                let gw: f64 = v.iter().filter(|&&z| z > 0.0).sum();
                let gl: f64 = v.iter().filter(|&&z| z < 0.0).map(|z| -z).sum();
                (if gl > 0.0 { gw / gl } else { 5.0 }) >= 0.90
            }
        }).collect();
        Some((Pack {
            rf: EwRidge::fit(&xf, &yf, &ws, 0.35),
            rfd: EwRidge::fit(&xfd, &yfd, &ws, 0.35),
            lf: EwLogReg::fit_bin(&xf, &ybf, &ws, 0.08),
            lfd: EwLogReg::fit_bin(&xfd, &ybfd, &ws, 0.08),
            knn: KernelKnn::fit(&xf, &yf, &ws),
            r_nat: RidgeModel::fit(&xf, &yf, 0.30),
            g_nat: GbdtClassifier::fit(&xf, &ybf, 30, 0.08, 12),
        }, elig))
    };

    let mut per_coin: Vec<Vec<(i64, f64, Vec<Option<i32>>)>> = vec![Vec::new(); syms.len()];
    let mut last_bar: isize = -999;
    let (mut p0, mut p1, mut p2, mut p3, mut p4, mut p6h) = (None, None, None, None, None, None);

    for (idx, c) in cands.iter().enumerate() {
        if c.close_ms < oos_start_ms { continue; }
        if p0.is_none() || (c.bar_i as isize - last_bar) >= 12 {
            p0 = train_pack(idx, c.bar_i, 0, 144.0);
            p1 = train_pack(idx, c.bar_i, 1, 144.0);
            p2 = train_pack(idx, c.bar_i, 2, 144.0);
            p3 = train_pack(idx, c.bar_i, 3, 144.0);
            p4 = train_pack(idx, c.bar_i, 4, 144.0);
            p6h = train_pack(idx, c.bar_i, 0, 72.0);
            last_bar = c.bar_i as isize;
        }
        let (Some((ref pk0, ref el0)), Some((ref pk1, _)), Some((ref pk2, _)), Some((ref pk3, _)), Some((ref pk4, _)), Some((ref pk6, _))) =
            (&p0, &p1, &p2, &p3, &p4, &p6h) else { continue; };

        let sd = c.follow_sd;
        let (e0, f0) = (pk0.rf.predict(&c.fv_f), pk0.lf.predict_prob(&c.fv_f));
        let (ed0, fd0) = (pk0.rfd.predict(&c.fv_fd), pk0.lfd.predict_prob(&c.fv_fd));
        let (ek, pk) = pk0.knn.predict(&c.fv_f, 40);
        let votes = (e0 >= 2.0) as u8 + (f0 >= 0.54) as u8 + (ek >= 2.0 && pk >= 0.54) as u8;
        let (nr, ng) = (pk0.r_nat.predict(&c.fv_f), pk0.g_nat.predict_prob(&c.fv_f));

        let ok = |pk: &Pack| if pk.lf.predict_prob(&c.fv_f) >= 0.55 && pk.rf.predict(&c.fv_f) >= 2.0 { Some(sd) } else { None };
        let c01 = Some(sd);
        let c02 = if f0 >= 0.55 && e0 >= 2.0 { Some(sd) } else { None };
        let c03 = ok(pk1);
        let c04 = ok(pk2);
        let c05 = c02; // exact same CHAMPION signals, just executed under 2x friction!
        let c06 = ok(pk3);
        let c07 = ok(pk4);
        let c08 = if f0 >= 0.55 && e0 >= 2.0 && (!(fd0 >= 0.55 && ed0 >= 2.0) || e0 >= ed0) { Some(sd) }
                  else if fd0 >= 0.55 && ed0 >= 2.0 { Some(-sd) } else { None };
        let c09 = ok(pk6);
        let c10 = if ng >= 0.55 && nr >= 2.0 { Some(sd) } else { None };
        let c11 = if votes >= 2 { Some(sd) } else { None };
        let c12 = if c.hm_r >= 0.45 && el0[c.coin_idx] && f0 >= 0.55 && e0 >= 2.0 { Some(sd) } else { None };

        per_coin[c.coin_idx].push((c.close_ms, c.vv, vec![c01, c02, c03, c04, c05, c06, c07, c08, c09, c10, c11, c12]));
    }

    let n_pol = pol_names.len();
    let mut trades_by_pol: Vec<Vec<TickTrade>> = vec![Vec::new(); n_pol];
    for (ci, sym) in syms.iter().enumerate() {
        let evs = &per_coin[ci];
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
                        if let Some(sd) = sides[p] {
                            active[p] = Some(ActiveTickPos::new(sd, px, vv, &pol_rules[p], t_ms));
                        }
                    }
                }
                ev_idx += 1;
            }
        }
    }

    let blk_ms = 12 * 3_600_000i64;
    println!("=== STRESS TEST & NEIGHBOR STABILITY ATAS {} REAL TICKS (48h OOS) ===", total_ticks);
    for p in 0..n_pol {
        let vals: Vec<f64> = trades_by_pol[p].iter().map(|t| t.y_bp).collect();
        let port = apply_max_concurrent(&trades_by_pol[p], 3);
        let pvals: Vec<f64> = port.iter().map(|t| t.y_bp).collect();
        println!("  {}", pol_names[p]);
        println!("    All-Coins: {} | {}", summarize(&vals), blk_ticks(&trades_by_pol[p], oos_start_ms, blk_ms));
        println!("    Bot Max3 : {} | {}", summarize(&pvals), blk_ticks(&port, oos_start_ms, blk_ms));
    }
    println!("\nSelesai stress test 20M+ ticks dalam {:.2}s", t_start.elapsed().as_secs_f64());
}
