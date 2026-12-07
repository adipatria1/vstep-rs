#![allow(dead_code)]

#[path = "../ml_quant.rs"]
mod ml_quant;

use ml_quant::{
    compute_cross_sectional_heatmap, extract_scalp_features, parse_klines_to_ml_bars,
    MlBar, N_SCALP_FEAT,
};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

// ============================================================
// ADAPTIVE ML QUANT MODELS (RECENCY-WEIGHTED RIDGE & LOGREG)
// ============================================================
struct EwRidge {
    mu: Vec<f64>,
    sd: Vec<f64>,
    w: Vec<f64>,
    b: f64,
}

impl EwRidge {
    fn fit(xs: &[Vec<f64>], ys: &[f64], weights: &[f64], l2_fac: f64) -> Self {
        let n = xs.len();
        let d = xs[0].len();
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

        let mut xtx = vec![vec![0.0; d]; d];
        let mut xty = vec![0.0; d];
        for i in 0..n {
            let wi = weights[i];
            let mut z = vec![0.0; d];
            for j in 0..d { z[j] = ((xs[i][j] - mu[j]) / sd[j]).clamp(-6.0, 6.0); }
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
        for j in 0..self.w.len() {
            s += self.w[j] * ((x[j] - self.mu[j]) / self.sd[j]).clamp(-6.0, 6.0);
        }
        s
    }
}

fn solve_linear(a_in: &[Vec<f64>], b_in: &[f64]) -> Option<Vec<f64>> {
    let n = b_in.len();
    let mut a = a_in.to_vec();
    let mut b = b_in.to_vec();
    for i in 0..n {
        let (mut piv, mut max_v) = (i, a[i][i].abs());
        for r in (i + 1)..n {
            if a[r][i].abs() > max_v { max_v = a[r][i].abs(); piv = r; }
        }
        if max_v < 1e-12 { return None; }
        a.swap(i, piv);
        b.swap(i, piv);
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

struct EwLogReg {
    mu: Vec<f64>,
    sd: Vec<f64>,
    w: Vec<f64>,
    b: f64,
}

impl EwLogReg {
    fn fit(xs: &[Vec<f64>], ys: &[f64], weights: &[f64], l2: f64) -> Self {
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
                let yb = if ys[i] > 0.0 { 1.0 } else { 0.0 };
                let diff = (p - yb) * (weights[i] / w_sum);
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
        for j in 0..self.w.len() {
            lin += self.w[j] * ((x[j] - self.mu[j]) / self.sd[j]).clamp(-5.0, 5.0);
        }
        1.0 / (1.0 + (-lin.clamp(-12.0, 12.0)).exp())
    }
}

#[derive(Clone, Copy)]
struct AggTick {
    t_ms: i64,
    px: f64,
    qty: f64,
    is_buyer_maker: bool,
}

#[derive(Clone, Copy)]
struct ExitRule {
    name: &'static str,
    tf_mins: usize,
    min_step_bp: f64,
    max_step_bp: f64,
    max_atr_bp: f64,
    tp1_sz: f64,
    tp1_m: f64,
    sl_m: f64,
    act_m: f64,
    cb_m: f64,
    max_hold_bars: usize,
}

fn atr_at(bars: &[MlBar], i: usize, len: usize) -> f64 {
    if i < len { return 0.0; }
    let mut sum = 0.0;
    for k in (i + 1 - len)..=i {
        sum += (bars[k].h - bars[k].l)
            .max((bars[k].h - bars[k - 1].c).abs())
            .max((bars[k].l - bars[k - 1].c).abs());
    }
    sum / (len as f64)
}

fn agg_tf(bars_1m: &[MlBar], tf_mins: usize, atr_len: usize, vol_mult: f64) -> Vec<MlBar> {
    let bsec = (tf_mins * 60) as i64;
    let mut out = Vec::new();
    let mut cur_k: Option<i64> = None;
    let mut acc = MlBar::default();
    let mut tbv_acc = 0.0;
    let mut prev_c: Option<f64> = None;
    let mut tr_warm = Vec::new();
    let mut rma: Option<f64> = None;

    let push_bar = |acc: &mut MlBar, tbv: f64, prev_c: &mut Option<f64>, tr_warm: &mut Vec<f64>, rma: &mut Option<f64>, out: &mut Vec<MlBar>| {
        acc.tbr = if acc.v > 0.0 { (tbv / acc.v).clamp(0.0, 1.0) } else { 0.5 };
        acc.poc = (acc.h + acc.l + 2.0 * acc.c) * 0.25;
        acc.delta_15s_ratio = (acc.tbr - 0.5) * 2.0;
        let tr = match *prev_c {
            None => acc.h - acc.l,
            Some(pc) => (acc.h - acc.l).max((acc.h - pc).abs()).max((acc.l - pc).abs()),
        };
        *prev_c = Some(acc.c);
        let raw_v = if tr_warm.len() + 1 < atr_len {
            tr_warm.push(tr);
            0.0
        } else if tr_warm.len() + 1 == atr_len {
            tr_warm.push(tr);
            let init = tr_warm.iter().sum::<f64>() / (atr_len as f64);
            *rma = Some(init);
            init
        } else {
            let pr = rma.unwrap_or(tr);
            let nxt = (tr + ((atr_len - 1) as f64) * pr) / (atr_len as f64);
            *rma = Some(nxt);
            nxt
        };
        acc.step_vv = raw_v * vol_mult;
        out.push(*acc);
    };

    for b in bars_1m {
        let k = (b.ts_sec / bsec) * bsec;
        if cur_k.is_none() {
            cur_k = Some(k);
            acc = MlBar { ts_sec: k, o: b.o, h: b.h, l: b.l, c: b.c, v: b.v, tick_cnt: b.tick_cnt, vol_15s_frac: 0.25, spread_bp: 2.0, ..Default::default() };
            tbv_acc = b.v * b.tbr;
        } else if Some(k) > cur_k {
            push_bar(&mut acc, tbv_acc, &mut prev_c, &mut tr_warm, &mut rma, &mut out);
            cur_k = Some(k);
            acc = MlBar { ts_sec: k, o: b.o, h: b.h, l: b.l, c: b.c, v: b.v, tick_cnt: b.tick_cnt, vol_15s_frac: 0.25, spread_bp: 2.0, ..Default::default() };
            tbv_acc = b.v * b.tbr;
        } else {
            acc.h = acc.h.max(b.h);
            acc.l = acc.l.min(b.l);
            acc.c = b.c;
            acc.v += b.v;
            acc.tick_cnt += b.tick_cnt;
            tbv_acc += b.v * b.tbr;
        }
    }
    out
}

// Simulate training outcome on TF bars (causal inside TF history)
fn sim_tf_bar(bars: &[MlBar], i: usize, vv: f64, side: i32, rule: &ExitRule) -> Option<f64> {
    if i + rule.max_hold_bars + 2 >= bars.len() || vv <= 0.0 || bars[i + 1].o <= 0.0 { return None; }
    let slip_bp = 1.5;
    let entry = bars[i + 1].o * (1.0 + (side as f64) * slip_bp / 10_000.0);
    let tp1_px = entry + (side as f64) * rule.tp1_m * vv;
    let sl_px = entry - (side as f64) * rule.sl_m * vv;
    let be_px = entry * (1.0 + (side as f64) * 0.0012);
    let mut tp1_done = rule.tp1_sz <= 0.0;
    let mut tp1_bps = 0.0;
    let mut rem = 1.0;
    let mut peak_fav = 0.0;
    let mut trail_on = false;
    let end_j = (i + 1 + rule.max_hold_bars).min(bars.len() - 1);

    for b in &bars[(i + 1)..=end_j] {
        let mut act_sl = sl_px;
        if tp1_done && rule.tp1_sz > 0.0 { act_sl = if side == 1 { act_sl.max(be_px) } else { act_sl.min(be_px) }; }
        if trail_on && rule.cb_m > 0.0 {
            let st = if side == 1 { entry + peak_fav - rule.cb_m * vv } else { entry - peak_fav + rule.cb_m * vv };
            act_sl = if side == 1 { act_sl.max(st) } else { act_sl.min(st) };
        }
        if (side == 1 && b.l <= act_sl) || (side == -1 && b.h >= act_sl) {
            let fill = if side == 1 { b.o.min(act_sl) } else { b.o.max(act_sl) };
            return Some(tp1_bps + rem * ((side as f64) * (fill / entry - 1.0) * 10_000.0 - slip_bp - 10.0));
        }
        if !tp1_done && ((side == 1 && b.h >= tp1_px) || (side == -1 && b.l <= tp1_px)) {
            let raw = (side as f64) * (tp1_px / entry - 1.0) * 10_000.0;
            tp1_bps = rule.tp1_sz * (raw - 7.0);
            rem = 1.0 - rule.tp1_sz;
            tp1_done = true;
        }
        let fav = if side == 1 { b.h - entry } else { entry - b.l };
        if fav > peak_fav { peak_fav = fav; }
        if rule.act_m > 0.0 && peak_fav >= rule.act_m * vv { trail_on = true; }
    }
    let ex = bars[end_j].c;
    Some(tp1_bps + rem * ((side as f64) * (ex / entry - 1.0) * 10_000.0 - slip_bp - 10.0))
}

// High-resolution 1m execution for OOS evaluation (5x finer inside 5m candle!)
fn sim_1m_exec(bars_1m: &[MlBar], close_ts_sec: i64, vv: f64, side: i32, rule: &ExitRule) -> Option<f64> {
    let start_idx = bars_1m.partition_point(|b| b.ts_sec < close_ts_sec);
    let max_1m_bars = rule.max_hold_bars * rule.tf_mins;
    if start_idx + 2 >= bars_1m.len() || start_idx + max_1m_bars >= bars_1m.len() || vv <= 0.0 { return None; }
    let slip_bp = 1.5;
    let entry = bars_1m[start_idx].o * (1.0 + (side as f64) * slip_bp / 10_000.0);
    let tp1_px = entry + (side as f64) * rule.tp1_m * vv;
    let sl_px = entry - (side as f64) * rule.sl_m * vv;
    let be_px = entry * (1.0 + (side as f64) * 0.0012);
    let mut tp1_done = rule.tp1_sz <= 0.0;
    let mut tp1_bps = 0.0;
    let mut rem = 1.0;
    let mut peak_fav = 0.0;
    let mut trail_on = false;
    let end_j = (start_idx + max_1m_bars).min(bars_1m.len() - 1);

    for b in &bars_1m[start_idx..=end_j] {
        let mut act_sl = sl_px;
        if tp1_done && rule.tp1_sz > 0.0 { act_sl = if side == 1 { act_sl.max(be_px) } else { act_sl.min(be_px) }; }
        if trail_on && rule.cb_m > 0.0 {
            let st = if side == 1 { entry + peak_fav - rule.cb_m * vv } else { entry - peak_fav + rule.cb_m * vv };
            act_sl = if side == 1 { act_sl.max(st) } else { act_sl.min(st) };
        }
        if (side == 1 && b.l <= act_sl) || (side == -1 && b.h >= act_sl) {
            let fill = if side == 1 { b.o.min(act_sl) } else { b.o.max(act_sl) };
            return Some(tp1_bps + rem * ((side as f64) * (fill / entry - 1.0) * 10_000.0 - slip_bp - 10.0));
        }
        if !tp1_done && ((side == 1 && b.h >= tp1_px) || (side == -1 && b.l <= tp1_px)) {
            let raw = (side as f64) * (tp1_px / entry - 1.0) * 10_000.0;
            tp1_bps = rule.tp1_sz * (raw - 7.0);
            rem = 1.0 - rule.tp1_sz;
            tp1_done = true;
        }
        let fav = if side == 1 { b.h - entry } else { entry - b.l };
        if fav > peak_fav { peak_fav = fav; }
        if rule.act_m > 0.0 && peak_fav >= rule.act_m * vv { trail_on = true; }
    }
    let ex = bars_1m[end_j].c;
    Some(tp1_bps + rem * ((side as f64) * (ex / entry - 1.0) * 10_000.0 - slip_bp - 10.0))
}

struct ActiveTickPos {
    side: i32,
    entry: f64,
    slip_bp: f64,
    sl_px: f64,
    tp1_px: f64,
    be_px: f64,
    act_d: f64,
    cb_d: f64,
    tp1_sz: f64,
    rem: f64,
    realized_bp: f64,
    tp1_hit: bool,
    trail_on: bool,
    peak: f64,
    max_end_ms: i64,
}

impl ActiveTickPos {
    fn new(side: i32, raw_px: f64, step_vv: f64, rule: &ExitRule, open_ms: i64) -> Self {
        let slip_bp = 1.5;
        let entry = raw_px * (1.0 + (side as f64) * slip_bp / 10_000.0);
        let sl_px = entry - (side as f64) * (rule.sl_m * step_vv);
        let tp1_px = entry + (side as f64) * (rule.tp1_m * step_vv);
        let be_px = entry * (1.0 + (side as f64) * 0.0012);
        Self {
            side, entry, slip_bp, sl_px, tp1_px, be_px,
            act_d: rule.act_m * step_vv, cb_d: rule.cb_m * step_vv, tp1_sz: rule.tp1_sz,
            rem: 1.0, realized_bp: -5.0, tp1_hit: rule.tp1_sz <= 0.0, trail_on: false,
            peak: entry, max_end_ms: open_ms + ((rule.max_hold_bars * rule.tf_mins) as i64) * 60_000,
        }
    }

    fn on_tick(&mut self, t_ms: i64, px: f64) -> Option<f64> {
        if self.side == 1 {
            if px <= self.sl_px {
                return Some(self.realized_bp + self.rem * (((self.sl_px / self.entry - 1.0) * 10_000.0) - self.slip_bp - 5.0));
            }
            if !self.tp1_hit && px >= self.tp1_px {
                self.tp1_hit = true;
                self.realized_bp += self.tp1_sz * (((self.tp1_px / self.entry - 1.0) * 10_000.0) - 2.0);
                self.rem -= self.tp1_sz;
                self.sl_px = self.sl_px.max(self.be_px);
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
                self.realized_bp += self.tp1_sz * (((1.0 - self.tp1_px / self.entry) * 10_000.0) - 2.0);
                self.rem -= self.tp1_sz;
                self.sl_px = self.sl_px.min(self.be_px);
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

fn blk_fmt(arr: &[(usize, f64)], blk_bars: usize) -> String {
    let mut s = String::new();
    for b in 0..4 {
        let (lo, hi) = (b * blk_bars, (b + 1) * blk_bars);
        let sub: Vec<f64> = arr.iter().filter(|&&(t, _)| t >= lo && t < hi).map(|&(_, y)| y).collect();
        s.push_str(&format!("B{}:{}({:+.2}%) ", b + 1, sub.len(), sub.iter().sum::<f64>() / 100.0));
    }
    s
}

async fn get_json_retry(client: &reqwest::Client, url: &str) -> Result<Value, String> {
    for att in 0..5 {
        match client.get(url).send().await {
            Ok(r) if r.status().as_u16() == 429 || r.status().as_u16() == 418 => {
                tokio::time::sleep(std::time::Duration::from_millis(2000 * (att + 1))).await;
            }
            Ok(r) if r.status().is_success() => return r.json::<Value>().await.map_err(|e| e.to_string()),
            Ok(r) => return Err(format!("HTTP {} {}", r.status(), url)),
            Err(e) => {
                if att == 4 { return Err(e.to_string()); }
                tokio::time::sleep(std::time::Duration::from_millis(600)).await;
            }
        }
    }
    Err("retry exhausted".to_string())
}

async fn fetch_top_20(client: &reqwest::Client) -> Result<Vec<String>, String> {
    let val = get_json_retry(client, "https://fapi.binance.com/fapi/v1/ticker/24hr").await?;
    let arr = val.as_array().ok_or("bad 24hr")?;
    let mut ranked: Vec<(f64, String)> = Vec::new();
    for x in arr {
        let sym = x["symbol"].as_str().unwrap_or("");
        if !sym.ends_with("USDT") || sym == "BTCUSDT" || sym == "USDCUSDT" || sym.starts_with("1000") { continue; }
        let qv = x["quoteVolume"].as_str().and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0);
        let chg = x["priceChangePercent"].as_str().and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0).abs();
        if qv >= 25_000_000.0 { ranked.push((chg, sym.to_string())); }
    }
    ranked.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut syms: Vec<String> = ranked.into_iter().take(20).map(|x| x.1).collect();
    syms.push("BTCUSDT".to_string());
    Ok(syms)
}

async fn fetch_klines_1m(client: &reqwest::Client, sym: &str, pages: usize) -> Result<Vec<MlBar>, String> {
    let mut all_raw: Vec<Value> = Vec::new();
    let mut end_time: Option<i64> = None;
    for _ in 0..pages {
        let url = match end_time {
            Some(et) => format!("https://fapi.binance.com/fapi/v1/klines?symbol={}&interval=1m&limit=1500&endTime={}", sym, et),
            None => format!("https://fapi.binance.com/fapi/v1/klines?symbol={}&interval=1m&limit=1500", sym),
        };
        let chunk = get_json_retry(client, &url).await?;
        let arr = chunk.as_array().ok_or("bad klines")?;
        if arr.is_empty() { break; }
        let first_ts = arr[0].as_array().and_then(|a| a.first()).and_then(|v| v.as_i64()).unwrap_or(0);
        let mut cur = arr.clone();
        cur.extend(all_raw);
        all_raw = cur;
        if arr.len() < 1500 || first_ts <= 0 { break; }
        end_time = Some(first_ts - 1);
    }
    let mut uniq: BTreeMap<i64, Value> = BTreeMap::new();
    for v in all_raw {
        if let Some(ts) = v.as_array().and_then(|a| a.first()).and_then(|x| x.as_i64()) { uniq.insert(ts, v); }
    }
    let ordered: Vec<Value> = uniq.into_values().collect();
    let mut bars = parse_klines_to_ml_bars(&ordered, "With Anchor", "ATR", 100, 2.0);
    for (idx, b) in bars.iter_mut().enumerate() {
        b.tick_cnt = ordered[idx].as_array().and_then(|k| k.get(8)).and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok()))).unwrap_or(100.0);
        b.vol_15s_frac = 0.25;
        b.delta_15s_ratio = (b.tbr - 0.5) * 2.0;
        b.spread_bp = 2.0;
    }
    Ok(bars)
}

async fn fetch_agg_trades(client: &reqwest::Client, sym: &str, start_ms: i64, end_ms: i64, max_reqs: usize) -> Vec<AggTick> {
    let mut seen: HashSet<i64> = HashSet::new();
    let mut out: Vec<AggTick> = Vec::new();
    let mut cur_end = end_ms;
    for _ in 0..max_reqs {
        let url = format!("https://fapi.binance.com/fapi/v1/aggTrades?symbol={}&endTime={}&limit=1000", sym, cur_end);
        let Ok(v) = get_json_retry(client, &url).await else { break; };
        let Some(arr) = v.as_array() else { break; };
        if arr.is_empty() { break; }
        let mut min_t = cur_end;
        let mut added = 0;
        for tr in arr {
            let aid = tr["a"].as_i64().unwrap_or(0);
            if !seen.insert(aid) { continue; }
            let t = tr["T"].as_i64().unwrap_or(0);
            if t < min_t { min_t = t; }
            if t >= start_ms {
                let px = tr["p"].as_str().and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0);
                let qty = tr["q"].as_str().and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0);
                let bm = tr["m"].as_bool().unwrap_or(false);
                if px > 0.0 { out.push(AggTick { t_ms: t, px, qty, is_buyer_maker: bm }); added += 1; }
            }
        }
        if min_t <= start_ms || arr.len() < 1000 || added == 0 { break; }
        cur_end = min_t - 1;
        tokio::time::sleep(std::time::Duration::from_millis(240)).await;
    }
    out.sort_by_key(|x| x.t_ms);
    out
}

fn btc_rets(btc_bars: &[MlBar]) -> (BTreeMap<i64, f64>, BTreeMap<i64, f64>) {
    let (mut r5, mut r15) = (BTreeMap::new(), BTreeMap::new());
    for i in 15..btc_bars.len() {
        if btc_bars[i - 5].c > 0.0 { r5.insert(btc_bars[i].ts_sec, (btc_bars[i].c / btc_bars[i - 5].c - 1.0) * 10_000.0); }
        if btc_bars[i - 15].c > 0.0 { r15.insert(btc_bars[i].ts_sec, (btc_bars[i].c / btc_bars[i - 15].c - 1.0) * 10_000.0); }
    }
    (r5, r15)
}

#[derive(Clone)]
struct Cand1m {
    bar_i: usize,
    ts_sec: i64,
    coin_idx: usize,
    fv_f: [f64; N_SCALP_FEAT],
    y_train_f: f64,
    y_1m_f: f64,
    fv_fd: [f64; N_SCALP_FEAT],
    y_train_fd: f64,
    y_1m_fd: f64,
}

fn collect_cands(
    rule: &ExitRule,
    al_tf: &[Vec<MlBar>],
    al_1m: &[Vec<MlBar>],
    hm_tf: &[Vec<f64>],
    btc_r5: &BTreeMap<i64, f64>,
    btc_r15: &BTreeMap<i64, f64>,
) -> Vec<Cand1m> {
    let n_b = al_tf[0].len();
    let mut out = Vec::new();
    for (ci, bars) in al_tf.iter().enumerate() {
        let mut anc = bars[0].c;
        for i in 125..bars.len().saturating_sub(rule.max_hold_bars + 2) {
            let vv = bars[i].step_vv;
            if vv > 0.0 && (bars[i].c - anc).abs() > vv {
                let sd = if bars[i].c > anc { 1 } else { -1 };
                anc = bars[i].c;
                let c = bars[i].c;
                let s_bp = (vv / c) * 10_000.0;
                let a14_bp = (atr_at(bars, i, 14) / c) * 10_000.0;
                let hm_r = hm_tf[ci][i];
                if s_bp < rule.min_step_bp || s_bp > rule.max_step_bp || a14_bp > rule.max_atr_bp || hm_r < 0.35 { continue; }
                let ts = bars[i].ts_sec;
                let r5 = btc_r5.range(..=ts).next_back().map_or(0.0, |(_, &v)| v);
                let r15 = btc_r15.range(..=ts).next_back().map_or(0.0, |(_, &v)| v);
                let close_ts = ts + (rule.tf_mins as i64) * 60;
                if let (Some(ff), Some(fd), Some(ytf), Some(ytfd), Some(y1f), Some(y1fd)) = (
                    extract_scalp_features(bars, i, sd, hm_r, r5, r15, None),
                    extract_scalp_features(bars, i, -sd, hm_r, r5, r15, None),
                    sim_tf_bar(bars, i, vv, sd, rule),
                    sim_tf_bar(bars, i, vv, -sd, rule),
                    sim_1m_exec(&al_1m[ci], close_ts, vv, sd, rule),
                    sim_1m_exec(&al_1m[ci], close_ts, vv, -sd, rule),
                ) {
                    if i < n_b {
                        out.push(Cand1m { bar_i: i, ts_sec: ts, coin_idx: ci, fv_f: ff, y_train_f: ytf, y_1m_f: y1f, fv_fd: fd, y_train_fd: ytfd, y_1m_fd: y1fd });
                    }
                }
            }
        }
    }
    out.sort_by_key(|c| c.bar_i);
    out
}

fn eval_1m_res(rule: &ExitRule, cands: &[Cand1m], n_coins: usize, oos_bars: usize, total_bars: usize, half_life: f64, retrain: usize, lock: usize) {
    let start_bar = total_bars.saturating_sub(oos_bars);
    let blk = (oos_bars / 4).max(1);
    let mut last_train: isize = -999;
    let (mut rf, mut rfd, mut lf, mut lfd) = (None, None, None, None);

    // 4 key policies using 1m-resolution execution:
    // 0: NoML (Follow)
    // 1: EW-Log+Ridge Follow-Only (P>=55% & E>=2bp)
    // 2: EW-Ridge DualSide (E>=2bp)
    // 3: EW-Log+Ridge DualSide (P>=55% & E>=2bp)
    let mut res: [Vec<(usize, f64)>; 4] = Default::default();
    let mut act = vec![vec![0usize; n_coins]; 4];

    for (idx, p) in cands.iter().enumerate() {
        if p.bar_i < start_bar { continue; }
        if rf.is_none() || (p.bar_i as isize - last_train) >= retrain as isize {
            let cutoff = p.bar_i.saturating_sub(rule.max_hold_bars + 2);
            let (mut xf, mut yf, mut xfd, mut yfd, mut ws) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
            for prev in cands[..idx].iter().rev() {
                if prev.bar_i <= cutoff {
                    let wt = (-((p.bar_i - prev.bar_i) as f64) / half_life).exp();
                    xf.push(prev.fv_f.to_vec());
                    yf.push(prev.y_train_f);
                    xfd.push(prev.fv_fd.to_vec());
                    yfd.push(prev.y_train_fd);
                    ws.push(wt);
                    if xf.len() >= 1500 { break; }
                }
            }
            if xf.len() >= 50 {
                rf = Some(EwRidge::fit(&xf, &yf, &ws, 0.35));
                rfd = Some(EwRidge::fit(&xfd, &yfd, &ws, 0.35));
                lf = Some(EwLogReg::fit(&xf, &yf, &ws, 0.08));
                lfd = Some(EwLogReg::fit(&xfd, &yfd, &ws, 0.08));
                last_train = p.bar_i as isize;
            }
        }
        let (Some(r_f), Some(r_fd), Some(l_f), Some(l_fd)) = (&rf, &rfd, &lf, &lfd) else { continue; };
        let (ef, pf) = (r_f.predict(&p.fv_f), l_f.predict_prob(&p.fv_f));
        let (efd, pfd) = (r_fd.predict(&p.fv_fd), l_fd.predict_prob(&p.fv_fd));

        let c0 = Some(p.y_1m_f);
        let c1 = if pf >= 0.55 && ef >= 2.0 { Some(p.y_1m_f) } else { None };
        let c2 = if ef >= 2.0 && (efd < 2.0 || ef >= efd) { Some(p.y_1m_f) } else if efd >= 2.0 { Some(p.y_1m_fd) } else { None };
        let c3 = if pf >= 0.55 && ef >= 2.0 && (!(pfd >= 0.55 && efd >= 2.0) || ef >= efd) { Some(p.y_1m_f) }
                 else if pfd >= 0.55 && efd >= 2.0 { Some(p.y_1m_fd) }
                 else { None };
        for (m, ch) in [c0, c1, c2, c3].iter().enumerate() {
            if let Some(y) = *ch {
                let oc = act[m].iter().filter(|&&u| u > p.bar_i).count();
                if act[m][p.coin_idx] > p.bar_i || oc >= 3 { continue; }
                res[m].push((p.bar_i - start_bar, y));
                act[m][p.coin_idx] = p.bar_i + lock;
            }
        }
    }
    let names = ["NoML (Follow)         ", "EW-Log+Ridge Follow   ", "EW-Ridge DualSide     ", "EW-Log+Ridge DualSide "];
    println!("\n=== 1m-EXEC CHECK: {} ===", rule.name);
    for m in 0..4 {
        let vals: Vec<f64> = res[m].iter().map(|x| x.1).collect();
        println!("  {} : {} | {}", names[m], summarize(&vals), blk_fmt(&res[m], blk));
    }
}

fn verify_pertick_dual(
    rule: &ExitRule,
    tick_syms: &[String],
    al_tf_all: &[Vec<MlBar>],
    hm_tf_all: &[Vec<f64>],
    warm_1m: &[Vec<MlBar>],
    ticks_by_coin: &[Vec<AggTick>],
    btc_r5: &BTreeMap<i64, f64>,
    btc_r15: &BTreeMap<i64, f64>,
    tick_start_ms: i64,
    now_ms: i64,
    half_life_bars: f64,
) {
    // Collect training pairs from all 20 coins strictly before snapshot time
    let mut raw: Vec<(i64, Vec<f64>, f64, Vec<f64>, f64)> = Vec::new();
    for (ci, bars) in al_tf_all.iter().enumerate() {
        let mut anc = bars[0].c;
        for i in 125..bars.len().saturating_sub(rule.max_hold_bars + 2) {
            let vv = bars[i].step_vv;
            if vv > 0.0 && (bars[i].c - anc).abs() > vv {
                let sd = if bars[i].c > anc { 1 } else { -1 };
                anc = bars[i].c;
                let hm_r = hm_tf_all.get(ci).and_then(|v| v.get(i)).copied().unwrap_or(0.5);
                let ts = bars[i].ts_sec;
                let r5 = btc_r5.range(..=ts).next_back().map_or(0.0, |(_, &v)| v);
                let r15 = btc_r15.range(..=ts).next_back().map_or(0.0, |(_, &v)| v);
                if let (Some(ff), Some(fd), Some(yf), Some(yfd)) = (
                    extract_scalp_features(bars, i, sd, hm_r, r5, r15, None),
                    extract_scalp_features(bars, i, -sd, hm_r, r5, r15, None),
                    sim_tf_bar(bars, i, vv, sd, rule),
                    sim_tf_bar(bars, i, vv, -sd, rule),
                ) {
                    raw.push((ts * 1000, ff.to_vec(), yf, fd.to_vec(), yfd));
                }
            }
        }
    }
    raw.sort_by_key(|x| x.0);

    let step_ms = 3_600_000i64; // retrain hourly
    let settle_ms = ((rule.max_hold_bars * rule.tf_mins + 2) as i64) * 60_000;
    let hl_ms = half_life_bars * (rule.tf_mins as f64) * 60_000.0;
    let mut snaps: Vec<(i64, EwRidge, EwRidge, EwLogReg, EwLogReg)> = Vec::new();
    let mut t_s = tick_start_ms;
    while t_s <= now_ms {
        let cutoff = t_s - settle_ms;
        let (mut xf, mut yf, mut xfd, mut yfd, mut ws) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for (ts_m, ff, y_f, fd, y_fd) in raw.iter().rev() {
            if *ts_m <= cutoff {
                ws.push((-((t_s - *ts_m) as f64) / hl_ms).exp());
                xf.push(ff.clone());
                yf.push(*y_f);
                xfd.push(fd.clone());
                yfd.push(*y_fd);
                if xf.len() >= 1500 { break; }
            }
        }
        if xf.len() >= 45 {
            snaps.push((
                t_s,
                EwRidge::fit(&xf, &yf, &ws, 0.35),
                EwRidge::fit(&xfd, &yfd, &ws, 0.35),
                EwLogReg::fit(&xf, &yf, &ws, 0.08),
                EwLogReg::fit(&xfd, &yfd, &ws, 0.08),
            ));
        }
        t_s += step_ms;
    }
    if snaps.is_empty() { return; }

    let bms = (rule.tf_mins as i64) * 60_000;
    let mut out: [Vec<f64>; 4] = Default::default();
    let mut total_ticks = 0usize;

    for ci in 0..tick_syms.len() {
        let mut bs = agg_tf(&warm_1m[ci], rule.tf_mins, 100, 2.0);
        if bs.is_empty() { continue; }
        let mut anc = bs[0].c;
        for b in &bs {
            if b.step_vv > 0.0 && (b.c - anc).abs() > b.step_vv { anc = b.c; }
        }
        let mut rma = bs.last().map_or(0.0, |b| b.step_vv / 2.0);
        let mut prev_c = bs.last().map_or(0.0, |b| b.c);

        let mut cur_k: Option<i64> = None;
        let (mut o, mut h, mut l, mut c, mut v, mut tbv, mut tc) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        let mut pos: [Option<ActiveTickPos>; 4] = [None, None, None, None];

        for tk in &ticks_by_coin[ci] {
            if tk.t_ms < tick_start_ms { continue; }
            total_ticks += 1;
            for m in 0..4 {
                if let Some(p) = pos[m].as_mut() {
                    if let Some(r) = p.on_tick(tk.t_ms, tk.px) { out[m].push(r); pos[m] = None; }
                }
            }
            let k = (tk.t_ms / bms) * bms;
            if cur_k.is_none() {
                cur_k = Some(k); o = tk.px; h = tk.px; l = tk.px; c = tk.px;
                v = tk.qty; tbv = if !tk.is_buyer_maker { tk.qty } else { 0.0 }; tc = 1.0;
            } else if Some(k) > cur_k {
                let tr = if prev_c > 0.0 { (h - l).max((h - prev_c).abs()).max((l - prev_c).abs()) } else { h - l };
                rma = if rma > 0.0 { (tr + 99.0 * rma) / 100.0 } else { tr };
                prev_c = c;
                let tbr = if v > 0.0 { (tbv / v).clamp(0.0, 1.0) } else { 0.5 };
                let vv = rma * 2.0;
                bs.push(MlBar {
                    ts_sec: cur_k.unwrap() / 1000, o, h, l, c, v, tbr, step_vv: vv,
                    poc: (h + l + 2.0 * c) * 0.25, tick_cnt: tc, vol_15s_frac: 0.25,
                    delta_15s_ratio: (tbr - 0.5) * 2.0, spread_bp: 2.0, ..Default::default()
                });
                let idx = bs.len() - 1;
                if vv > 0.0 && (c - anc).abs() > vv {
                    let sd = if c > anc { 1 } else { -1 };
                    anc = c;
                    let s_bp = (vv / c) * 10_000.0;
                    let a14_bp = (atr_at(&bs, idx, 14) / c) * 10_000.0;
                    if s_bp >= rule.min_step_bp && s_bp <= rule.max_step_bp && a14_bp <= rule.max_atr_bp {
                        let ts = bs[idx].ts_sec;
                        let r5 = btc_r5.range(..=ts).next_back().map_or(0.0, |(_, &x)| x);
                        let r15 = btc_r15.range(..=ts).next_back().map_or(0.0, |(_, &x)| x);
                        if let (Some(ff), Some(fd)) = (
                            extract_scalp_features(&bs, idx, sd, 0.65, r5, r15, None),
                            extract_scalp_features(&bs, idx, -sd, 0.65, r5, r15, None),
                        ) {
                            let sidx = snaps.partition_point(|s| s.0 <= tk.t_ms).saturating_sub(1);
                            let (_, ref rf, ref rfd, ref lf, ref lfd) = snaps[sidx];
                            let (ef, pf) = (rf.predict(&ff), lf.predict_prob(&ff));
                            let (efd, pfd) = (rfd.predict(&fd), lfd.predict_prob(&fd));
                            let c0 = Some(sd);
                            let c1 = if pf >= 0.55 && ef >= 2.0 { Some(sd) } else { None };
                            let c2 = if ef >= 2.0 && (efd < 2.0 || ef >= efd) { Some(sd) } else if efd >= 2.0 { Some(-sd) } else { None };
                            let c3 = if pf >= 0.55 && ef >= 2.0 && (!(pfd >= 0.55 && efd >= 2.0) || ef >= efd) { Some(sd) }
                                     else if pfd >= 0.55 && efd >= 2.0 { Some(-sd) } else { None };
                            for (m, ch) in [c0, c1, c2, c3].iter().enumerate() {
                                if let Some(chosen_sd) = *ch {
                                    if pos[m].is_none() { pos[m] = Some(ActiveTickPos::new(chosen_sd, c, vv, rule, tk.t_ms)); }
                                }
                            }
                        }
                    }
                }
                cur_k = Some(k); o = tk.px; h = tk.px; l = tk.px; c = tk.px;
                v = tk.qty; tbv = if !tk.is_buyer_maker { tk.qty } else { 0.0 }; tc = 1.0;
            } else {
                h = h.max(tk.px); l = l.min(tk.px); c = tk.px; v += tk.qty; tc += 1.0;
                if !tk.is_buyer_maker { tbv += tk.qty; }
            }
        }
    }
    println!("\n=== PER-TICK aggTrades: {} (Ticks={}, HourlyRetrains={}) ===", rule.name, total_ticks, snaps.len());
    println!("  NoML (Follow)         : {}", summarize(&out[0]));
    println!("  EW-Log+Ridge Follow   : {}", summarize(&out[1]));
    println!("  EW-Ridge DualSide     : {}", summarize(&out[2]));
    println!("  EW-Log+Ridge DualSide : {}", summarize(&out[3]));
}

#[tokio::main]
async fn main() {
    let t0 = Instant::now();
    let client = reqwest::Client::builder().user_agent("vstep-quant-lab/3.0").build().expect("http");
    let all_syms = fetch_top_20(&client).await.expect("24hr");
    let trade_syms: Vec<String> = all_syms.iter().filter(|s| s.as_str() != "BTCUSDT").cloned().collect();
    println!("=== RUST ML QUANT ROUND 3: 1m-RES VALIDATION + REAL PER-TICK aggTrades ===");

    let mut bmap1: HashMap<String, Vec<MlBar>> = HashMap::new();
    for s in &all_syms {
        if let Ok(bs) = fetch_klines_1m(&client, s, 5).await { bmap1.insert(s.clone(), bs); }
    }
    let syms_ok: Vec<String> = trade_syms.into_iter().filter(|s| bmap1.get(s).is_some_and(|v| v.len() >= 6000)).collect();
    let min1 = syms_ok.iter().map(|s| bmap1[s].len()).min().unwrap_or(0);
    let al1: Vec<Vec<MlBar>> = syms_ok.iter().map(|s| bmap1[s][(bmap1[s].len() - min1)..].to_vec()).collect();
    let btc1 = &bmap1["BTCUSDT"];

    let al3: Vec<Vec<MlBar>> = syms_ok.iter().map(|s| agg_tf(&bmap1[s], 3, 100, 2.0)).collect();
    let min3 = al3.iter().map(|v| v.len()).min().unwrap_or(0);
    let al3_trim: Vec<Vec<MlBar>> = al3.iter().map(|v| v[(v.len() - min3)..].to_vec()).collect();
    let btc3 = agg_tf(btc1, 3, 100, 2.0);
    let (btc3_r5, btc3_r15) = btc_rets(&btc3);
    let hm3 = compute_cross_sectional_heatmap(&al3_trim);

    let al5: Vec<Vec<MlBar>> = syms_ok.iter().map(|s| agg_tf(&bmap1[s], 5, 100, 2.0)).collect();
    let min5 = al5.iter().map(|v| v.len()).min().unwrap_or(0);
    let al5_trim: Vec<Vec<MlBar>> = al5.iter().map(|v| v[(v.len() - min5)..].to_vec()).collect();
    let btc5 = agg_tf(btc1, 5, 100, 2.0);
    let (btc5_r5, btc5_r15) = btc_rets(&btc5);
    let hm5 = compute_cross_sectional_heatmap(&al5_trim);

    let rules = [
        ExitRule { name: "1. 5m VolStep Full Trail (act 1.1x, cb 0.45x, SL 1.2x)", tf_mins: 5, min_step_bp: 50.0, max_step_bp: 220.0, max_atr_bp: 150.0, tp1_sz: 0.0, tp1_m: 0.0, sl_m: 1.2, act_m: 1.1, cb_m: 0.45, max_hold_bars: 36 },
        ExitRule { name: "2. 5m VolStep Split (TP1 1.3x/50%, SL 1.0x, act 1.5x)", tf_mins: 5, min_step_bp: 50.0, max_step_bp: 220.0, max_atr_bp: 150.0, tp1_sz: 0.5, tp1_m: 1.3, sl_m: 1.0, act_m: 1.5, cb_m: 0.45, max_hold_bars: 36 },
        ExitRule { name: "3. 3m VolStep Full Trail (act 1.1x, cb 0.45x, SL 1.2x)", tf_mins: 3, min_step_bp: 45.0, max_step_bp: 180.0, max_atr_bp: 130.0, tp1_sz: 0.0, tp1_m: 0.0, sl_m: 1.2, act_m: 1.1, cb_m: 0.45, max_hold_bars: 45 },
    ];

    println!("\n=== PHASE 1: 72h OOS (4x18h) DENGAN EKSEKUSI 1-MENIT ===");
    let c0 = collect_cands(&rules[0], &al5_trim, &al1, &hm5, &btc5_r5, &btc5_r15);
    eval_1m_res(&rules[0], &c0, syms_ok.len(), 864, min5, 144.0, 12, 5);
    let c1 = collect_cands(&rules[1], &al5_trim, &al1, &hm5, &btc5_r5, &btc5_r15);
    eval_1m_res(&rules[1], &c1, syms_ok.len(), 864, min5, 144.0, 12, 5);
    let c2 = collect_cands(&rules[2], &al3_trim, &al1, &hm3, &btc3_r5, &btc3_r15);
    eval_1m_res(&rules[2], &c2, syms_ok.len(), 1440, min3, 240.0, 20, 8);

    println!("\n=== PHASE 2: VERIFIKASI PER-TICK NYATA (360 menit / 6 jam aggTrades, 12 Koin) ===");
    let now_ms = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64;
    let tick_start_ms = ((now_ms - 360 * 60_000) / 60_000) * 60_000;
    let tick_syms: Vec<String> = syms_ok.iter().take(12).cloned().collect();
    let mut warm_1m: Vec<Vec<MlBar>> = Vec::new();
    let mut ticks_by_coin: Vec<Vec<AggTick>> = Vec::new();
    for s in &tick_syms {
        warm_1m.push(bmap1[s].iter().filter(|b| b.ts_sec * 1000 < tick_start_ms).cloned().collect());
        let tks = fetch_agg_trades(&client, s, tick_start_ms, now_ms, 45).await;
        println!("  Fetched {} -> {} ticks", s, tks.len());
        ticks_by_coin.push(tks);
        tokio::time::sleep(std::time::Duration::from_millis(280)).await;
    }

    verify_pertick_dual(&rules[0], &tick_syms, &al5_trim, &hm5, &warm_1m, &ticks_by_coin, &btc5_r5, &btc5_r15, tick_start_ms, now_ms, 144.0);
    verify_pertick_dual(&rules[1], &tick_syms, &al5_trim, &hm5, &warm_1m, &ticks_by_coin, &btc5_r5, &btc5_r15, tick_start_ms, now_ms, 144.0);
    verify_pertick_dual(&rules[2], &tick_syms, &al3_trim, &hm3, &warm_1m, &ticks_by_coin, &btc3_r5, &btc3_r15, tick_start_ms, now_ms, 240.0);

    println!("\nRound 3 selesai dalam {:.2}s", t0.elapsed().as_secs_f64());
}
