use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const N_FEAT: usize = 18;
pub const N_SCALP_FEAT: usize = 34;

#[derive(Clone, Copy, Debug, Default)]
pub struct MlBar {
    pub ts_sec: i64,
    pub o: f64,
    pub h: f64,
    pub l: f64,
    pub c: f64,
    pub v: f64,
    pub tbr: f64,
    pub step_vv: f64,
    pub poc: f64,
    pub oi: f64,
    pub liq_buy_usd: f64,
    pub liq_sell_usd: f64,
    pub tick_cnt: f64,
    pub vol_15s_frac: f64,
    pub delta_15s_ratio: f64,
    pub spread_bp: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RidgeModel {
    pub mu: Vec<f64>,
    pub sd: Vec<f64>,
    pub w: Vec<f64>,
    pub b: f64,
}

impl RidgeModel {
    pub fn fit(xs: &[Vec<f64>], ys: &[f64], l2: f64) -> Self {
        let n = xs.len();
        let d = xs.first().map_or(N_FEAT, |r| r.len());
        let mut mu = vec![0.0; d];
        let mut sd = vec![1.0; d];
        if n == 0 || d == 0 {
            return Self { mu, sd, w: vec![0.0; d], b: 0.0 };
        }
        let nf = n as f64;
        for j in 0..d {
            mu[j] = xs.iter().map(|r| r[j]).sum::<f64>() / nf;
            let var = xs.iter().map(|r| (r[j] - mu[j]).powi(2)).sum::<f64>() / nf;
            let s = var.sqrt();
            sd[j] = if s > 1e-12 { s } else { 1.0 };
        }
        let my = ys.iter().sum::<f64>() / nf;

        let mut xtx = vec![vec![0.0; d]; d];
        let mut xty = vec![0.0; d];
        for i in 0..n {
            let yi = ys[i] - my;
            let mut zx = vec![0.0; d];
            for j in 0..d {
                zx[j] = (xs[i][j] - mu[j]) / sd[j];
            }
            for a in 0..d {
                xty[a] += zx[a] * yi;
                for b in a..d {
                    xtx[a][b] += zx[a] * zx[b];
                }
            }
        }
        for a in 0..d {
            for b in 0..a {
                xtx[a][b] = xtx[b][a];
            }
            xtx[a][a] += l2 * nf.max(1.0);
        }
        let w = solve_linear_system(xtx, xty);
        Self { mu, sd, w, b: my }
    }

    pub fn predict(&self, x: &[f64]) -> f64 {
        let mut out = self.b;
        for (j, ((&wj, &mj), &sj)) in self.w.iter().zip(self.mu.iter()).zip(self.sd.iter()).enumerate() {
            if let Some(&xj) = x.get(j) {
                out += wj * ((xj - mj) / sj);
            }
        }
        out
    }
}

fn solve_linear_system(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Vec<f64> {
    let n = b.len();
    for i in 0..n {
        let mut piv = i;
        for r in (i + 1)..n {
            if a[r][i].abs() > a[piv][i].abs() {
                piv = r;
            }
        }
        a.swap(i, piv);
        b.swap(i, piv);
        let div = a[i][i];
        if div.abs() < 1e-12 {
            continue;
        }
        for j in i..n {
            a[i][j] /= div;
        }
        b[i] /= div;
        for r in 0..n {
            if r == i {
                continue;
            }
            let f = a[r][i];
            if f.abs() < 1e-12 {
                continue;
            }
            for j in i..n {
                a[r][j] -= f * a[i][j];
            }
            b[r] -= f * b[i];
        }
    }
    b
}

#[derive(Clone, Debug)]
pub struct TrainedAtrMl {
    pub model: RidgeModel,
    pub threshold_bp: f64,
    pub top_pct: f64,
    pub n_samples: usize,
    pub trained_at_ms: i64,
    pub btc_r5_by_ts: BTreeMap<i64, f64>,
    pub latest_btc_r5: f64,
}

impl TrainedAtrMl {
    pub fn score_bar_list(
        &self,
        bars: &[MlBar],
        dir: i32,
        step_vv: f64,
        jump_vv: f64,
        consec: i32,
        dur_bars: usize,
    ) -> Option<f64> {
        let idx = bars.len().checked_sub(1)?;
        let ts = bars[idx].ts_sec;
        let btc_r5 = self
            .btc_r5_by_ts
            .range(..=ts)
            .next_back()
            .map(|(_, &r)| r)
            .unwrap_or(self.latest_btc_r5);
        let feats = extract_step_features(bars, idx, dir, step_vv, jump_vv, consec, dur_bars, btc_r5)?;
        Some(self.model.predict(&feats))
    }
}

fn er_over(bars: &[MlBar], i: usize, len: usize) -> f64 {
    if i < len || len == 0 {
        return 0.0;
    }
    let net = (bars[i].c - bars[i - len].c).abs();
    let mut sum = 0.0;
    for k in (i + 1 - len)..=i {
        sum += (bars[k].c - bars[k - 1].c).abs();
    }
    if sum > 1e-12 { (net / sum).min(1.0) } else { 0.0 }
}

pub fn extract_step_features(
    bars: &[MlBar],
    i: usize,
    dir: i32,
    vv: f64,
    jump_vv: f64,
    consec: i32,
    dur_bars: usize,
    btc_r5_bp: f64,
) -> Option<[f64; N_FEAT]> {
    if i < 125 || i >= bars.len() || bars[i].c <= 0.0 || vv <= 0.0 {
        return None;
    }
    let entry_px = bars[i].c;
    let vv_bp = (vv / entry_px) * 10_000.0;
    let er20 = er_over(bars, i, 20);
    let er60 = er_over(bars, i, 60);
    let df = dir as f64;
    let tbr1 = (bars[i].tbr - 0.5) * df;
    let tbr5 = ((bars[i - 4..=i].iter().map(|b| b.tbr).sum::<f64>() / 5.0) - 0.5) * df;

    let avg_v20 = bars[i - 20..i].iter().map(|b| b.v).sum::<f64>() / 20.0;
    let vol_ratio20 = if avg_v20 > 1e-12 { (bars[i].v / avg_v20).min(10.0) } else { 1.0 };

    let hl = (bars[i].h - bars[i].l).max(entry_px * 1e-6);
    let body_align = df * (bars[i].c - bars[i].o) / hl;
    let opp_wick = if dir == 1 {
        (bars[i].h - bars[i].c.max(bars[i].o)) / hl
    } else {
        (bars[i].c.min(bars[i].o) - bars[i].l) / hl
    };

    let ret5 = (entry_px / bars[i - 5].c - 1.0) * 10_000.0;
    let ret30 = (entry_px / bars[i - 30].c - 1.0) * 10_000.0;
    let ret120 = (entry_px / bars[i - 120].c - 1.0) * 10_000.0;
    let denom_vv = vv_bp.max(5.0);
    let btc_ret5_align = df * btc_r5_bp;

    let mut lo60 = entry_px;
    let mut hi60 = entry_px;
    for b in &bars[i - 60..=i] {
        lo60 = lo60.min(b.l);
        hi60 = hi60.max(b.h);
    }
    let rng60 = (hi60 - lo60).max(entry_px * 1e-6);
    let pos60 = (entry_px - lo60) / rng60;
    let range_pos60_align = df * (2.0 * pos60 - 1.0);

    Some([
        df,
        jump_vv.min(6.0),
        vv_bp.min(500.0),
        er20,
        er60,
        er20 - er60,
        tbr1,
        tbr5,
        vol_ratio20,
        body_align,
        (df * ret5 / denom_vv).clamp(-8.0, 8.0),
        (df * ret30 / denom_vv).clamp(-12.0, 12.0),
        (df * ret120 / denom_vv).clamp(-20.0, 20.0),
        (btc_ret5_align / denom_vv).clamp(-8.0, 8.0),
        (consec as f64).min(8.0),
        (dur_bars as f64).min(120.0),
        range_pos60_align,
        opp_wick,
    ])
}

fn sim_atr_wide_outcome(
    bars: &[MlBar],
    bar_idx: usize,
    vv: f64,
    dir: i32,
    sl_mult: f64,
    act_mult: f64,
    cb_mult: f64,
    max_hold: usize,
) -> Option<f64> {
    let mh = max_hold.max(6);
    if bar_idx + mh + 2 >= bars.len() || vv <= 0.0 || bars[bar_idx].c <= 0.0 {
        return None;
    }
    let entry_px = bars[bar_idx].c;
    let sl_px = if sl_mult > 0.0 {
        Some(if dir == 1 { entry_px - sl_mult * vv } else { entry_px + sl_mult * vv })
    } else {
        None
    };
    let act_dist = act_mult * vv;
    let cb_dist = cb_mult * vv;
    let mut peak_fav = 0.0;
    let mut trail_active = false;
    let end_bar = (bar_idx + mh).min(bars.len() - 1);

    for k in (bar_idx + 1)..=end_bar {
        let b = &bars[k];
        if dir == 1 {
            if let Some(sl) = sl_px {
                if b.l <= sl {
                    let fill = b.o.min(sl);
                    return Some((fill / entry_px - 1.0) * 10_000.0);
                }
            }
            if act_mult > 0.0 && trail_active {
                let stop_px = entry_px + peak_fav - cb_dist;
                if b.l <= stop_px {
                    let fill = b.o.min(stop_px);
                    return Some((fill / entry_px - 1.0) * 10_000.0);
                }
            }
            let fav = b.h - entry_px;
            if fav > peak_fav {
                peak_fav = fav;
            }
            if act_mult > 0.0 && peak_fav >= act_dist {
                trail_active = true;
            }
        } else {
            if let Some(sl) = sl_px {
                if b.h >= sl {
                    let fill = b.o.max(sl);
                    return Some((1.0 - fill / entry_px) * 10_000.0);
                }
            }
            if act_mult > 0.0 && trail_active {
                let stop_px = entry_px - peak_fav + cb_dist;
                if b.h >= stop_px {
                    let fill = b.o.max(stop_px);
                    return Some((1.0 - fill / entry_px) * 10_000.0);
                }
            }
            let fav = entry_px - b.l;
            if fav > peak_fav {
                peak_fav = fav;
            }
            if act_mult > 0.0 && peak_fav >= act_dist {
                trail_active = true;
            }
        }
    }
    let ex_c = bars[end_bar].c;
    Some((dir as f64) * (ex_c / entry_px - 1.0) * 10_000.0)
}

pub fn parse_klines_to_ml_bars(
    klines: &[Value],
    line_mode: &str,
    vol_type: &str,
    length: usize,
    vol_mult: f64,
) -> Vec<MlBar> {
    if klines.is_empty() {
        return Vec::new();
    }
    let val_f = |k: &[Value], i: usize| -> f64 {
        match k.get(i) {
            Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
            Some(Value::String(s)) => s.parse::<f64>().unwrap_or(0.0),
            _ => 0.0,
        }
    };
    let val_i = |k: &[Value], i: usize| -> i64 {
        match k.get(i) {
            Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
            Some(Value::String(s)) => s.parse::<i64>().unwrap_or(0),
            _ => 0,
        }
    };
    let use_stdev = vol_type.eq_ignore_ascii_case("stdev");
    let _ = line_mode;
    let n = klines.len().saturating_sub(1); // skip live incomplete last bar
    let mut out = Vec::with_capacity(n);
    let mut prev_c: Option<f64> = None;
    let mut tr_warm = Vec::with_capacity(length.max(16));
    let mut rma: Option<f64> = None;
    let mut closes = Vec::with_capacity(n);

    for k_val in &klines[..n] {
        let Some(k) = k_val.as_array() else { continue };
        if k.len() < 7 { continue; }
        let ts_ms = val_i(k, 0);
        let o = val_f(k, 1);
        let h = val_f(k, 2);
        let l = val_f(k, 3);
        let c = val_f(k, 4);
        let v = val_f(k, 5);
        let tbv = val_f(k, 9);
        if c <= 0.0 || ts_ms <= 0 { continue; }
        let tbr = if v > 0.0 { (tbv / v).clamp(0.0, 1.0) } else { 0.5 };
        let tr = match prev_c {
            None => h - l,
            Some(pc) => (h - l).max((h - pc).abs()).max((l - pc).abs()),
        };
        prev_c = Some(c);
        closes.push(c);

        let raw_v = if use_stdev {
            if closes.len() >= length {
                let win = &closes[closes.len() - length..];
                let mean = win.iter().sum::<f64>() / (length as f64);
                let var = win.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (length as f64);
                var.max(0.0).sqrt()
            } else {
                0.0
            }
        } else {
            if tr_warm.len() + 1 < length {
                tr_warm.push(tr);
                0.0
            } else if tr_warm.len() + 1 == length {
                tr_warm.push(tr);
                let init = tr_warm.iter().sum::<f64>() / (length as f64);
                rma = Some(init);
                init
            } else {
                let pr = rma.unwrap_or(tr);
                let nxt = (tr + ((length - 1) as f64) * pr) / (length as f64);
                rma = Some(nxt);
                nxt
            }
        };

        let poc = if c > 0.0 { (h + l + 2.0 * c) * 0.25 } else { c };
        out.push(MlBar {
            ts_sec: ts_ms / 1000,
            o,
            h,
            l,
            c,
            v,
            tbr,
            step_vv: raw_v * vol_mult,
            poc,
            ..Default::default()
        });
    }
    out
}

pub fn train_atr_ml_from_histories(
    coin_histories: &[Vec<MlBar>],
    btc_bars: &[MlBar],
    line_mode: &str,
    sl_mult: f64,
    act_mult: f64,
    cb_mult: f64,
    max_hold: usize,
    top_pct: f64,
    now_ts_ms: i64,
) -> Option<TrainedAtrMl> {
    let mut btc_r5_by_ts = BTreeMap::new();
    let mut latest_btc_r5 = 0.0;
    for i in 5..btc_bars.len() {
        if btc_bars[i - 5].c > 0.0 {
            let r5 = (btc_bars[i].c / btc_bars[i - 5].c - 1.0) * 10_000.0;
            btc_r5_by_ts.insert(btc_bars[i].ts_sec, r5);
            latest_btc_r5 = r5;
        }
    }

    let anchor_mode = !line_mode.to_ascii_lowercase().contains("without");
    let mut xs = Vec::new();
    let mut ys = Vec::new();

    for bars in coin_histories {
        if bars.len() < 160 {
            continue;
        }
        let mut cur_sr = bars[0].c;
        let mut consec_dir = 0_i32;
        let mut consec_cnt = 0_i32;
        let mut last_step_i = 0usize;

        for i in 0..bars.len() {
            let vv = bars[i].step_vv;
            if vv <= 0.0 {
                continue;
            }
            let diff = bars[i].c - cur_sr;
            if diff.abs() > vv {
                let dir = if diff > 0.0 { 1 } else { -1 };
                let jump_vv = diff.abs() / vv;
                cur_sr = if anchor_mode { bars[i].c } else { cur_sr + (dir as f64) * vv };
                if dir == consec_dir {
                    consec_cnt += 1;
                } else {
                    consec_dir = dir;
                    consec_cnt = 1;
                }
                let dur = i.saturating_sub(last_step_i);
                last_step_i = i;

                let ts = bars[i].ts_sec;
                let btc_r5 = btc_r5_by_ts
                    .range(..=ts)
                    .next_back()
                    .map(|(_, &r)| r)
                    .unwrap_or(latest_btc_r5);

                if let (Some(f), Some(y)) = (
                    extract_step_features(bars, i, dir, vv, jump_vv, consec_cnt, dur, btc_r5),
                    sim_atr_wide_outcome(bars, i, vv, dir, sl_mult, act_mult, cb_mult, max_hold),
                ) {
                    xs.push(f.to_vec());
                    ys.push(y);
                }
            }
        }
    }

    if xs.len() < 30 {
        return None;
    }

    let model = RidgeModel::fit(&xs, &ys, 0.4);
    let mut scores: Vec<f64> = xs.iter().map(|x| model.predict(x)).collect();
    scores.sort_by(|a, b| a.total_cmp(b));
    let clamped_pct = top_pct.clamp(5.0, 95.0);
    let q_cut = 1.0 - (clamped_pct / 100.0);
    let idx = ((scores.len() as f64 * q_cut) as usize).min(scores.len() - 1);
    let threshold_bp = scores[idx];

    Some(TrainedAtrMl {
        model,
        threshold_bp,
        top_pct: clamped_pct,
        n_samples: xs.len(),
        trained_at_ms: now_ts_ms,
        btc_r5_by_ts,
        latest_btc_r5,
    })
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum GbdtBranch {
    Leaf(f64),
    Split { feat: usize, thr: f64, left: f64, right: f64 },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GbdtTree {
    pub feat: usize,
    pub thr: f64,
    pub left: GbdtBranch,
    pub right: GbdtBranch,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GbdtClassifier {
    pub f0: f64,
    pub lr: f64,
    pub trees: Vec<GbdtTree>,
}

impl GbdtClassifier {
    fn best_stump(xs: &[Vec<f64>], idx: &[usize], grad: &[f64], hess: &[f64], min_leaf: usize) -> Option<(usize, f64, Vec<usize>, Vec<usize>)> {
        let d = xs.first()?.len();
        if idx.len() < min_leaf * 2 {
            return None;
        }
        let tot_g: f64 = idx.iter().map(|&i| grad[i]).sum();
        let tot_h: f64 = idx.iter().map(|&i| hess[i]).sum::<f64>() + 5.0;
        let base = (tot_g * tot_g) / tot_h;

        let mut best_gain = 1e-6_f64;
        let mut best: Option<(usize, f64)> = None;
        let qs = [0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9];
        let mut col_vals: Vec<f64> = Vec::with_capacity(idx.len());

        for j in 0..d {
            col_vals.clear();
            for &i in idx {
                col_vals.push(xs[i][j]);
            }
            col_vals.sort_by(|a, b| a.total_cmp(b));
            let mut prev_thr = f64::NAN;
            for q in qs {
                let qi = ((col_vals.len() as f64) * q) as usize;
                let thr = col_vals[qi.min(col_vals.len() - 1)];
                if prev_thr.is_finite() && (thr - prev_thr).abs() <= 1e-12 {
                    continue;
                }
                prev_thr = thr;
                let (mut nl, mut nr, mut gl, mut hl) = (0usize, 0usize, 0.0_f64, 5.0_f64);
                for &i in idx {
                    if xs[i][j] <= thr {
                        nl += 1;
                        gl += grad[i];
                        hl += hess[i];
                    } else {
                        nr += 1;
                    }
                }
                if nl < min_leaf || nr < min_leaf {
                    continue;
                }
                let gr = tot_g - gl;
                let hr = (tot_h - hl).max(5.0) + 5.0;
                let gain = (gl * gl) / hl + (gr * gr) / hr - base;
                if gain > best_gain {
                    best_gain = gain;
                    best = Some((j, thr));
                }
            }
        }

        let (feat, thr) = best?;
        let mut left_idx = Vec::with_capacity(idx.len());
        let mut right_idx = Vec::with_capacity(idx.len());
        for &i in idx {
            if xs[i][feat] <= thr {
                left_idx.push(i);
            } else {
                right_idx.push(i);
            }
        }
        Some((feat, thr, left_idx, right_idx))
    }

    fn leaf_val(idx: &[usize], grad: &[f64], hess: &[f64]) -> f64 {
        let g: f64 = idx.iter().map(|&i| grad[i]).sum();
        let h: f64 = idx.iter().map(|&i| hess[i]).sum::<f64>() + 10.0;
        (g / h).clamp(-3.0, 3.0)
    }

    pub fn fit(xs: &[Vec<f64>], ys_bin: &[f64], n_trees: usize, lr: f64, min_leaf: usize) -> Self {
        let n = xs.len();
        if n == 0 {
            return Self { f0: 0.0, lr, trees: Vec::new() };
        }
        let p0 = (ys_bin.iter().sum::<f64>() / (n as f64)).clamp(0.05, 0.95);
        let f0 = (p0 / (1.0 - p0)).ln();
        let mut f = vec![f0; n];
        let mut trees = Vec::with_capacity(n_trees);
        let all_idx: Vec<usize> = (0..n).collect();
        let mut grad = vec![0.0_f64; n];
        let mut hess = vec![0.0_f64; n];

        for _ in 0..n_trees {
            for i in 0..n {
                let pr = 1.0 / (1.0 + (-f[i].clamp(-15.0, 15.0)).exp());
                grad[i] = ys_bin[i] - pr;
                hess[i] = (pr * (1.0 - pr)).max(1e-4);
            }
            let Some((root_f, root_thr, l_idx, r_idx)) = Self::best_stump(xs, &all_idx, &grad, &hess, min_leaf) else {
                break;
            };
            let left = if let Some((lf, lt, ll, lr_idx)) = Self::best_stump(xs, &l_idx, &grad, &hess, min_leaf) {
                let lv = Self::leaf_val(&ll, &grad, &hess);
                let rv = Self::leaf_val(&lr_idx, &grad, &hess);
                for &i in &ll { f[i] += lr * lv; }
                for &i in &lr_idx { f[i] += lr * rv; }
                GbdtBranch::Split { feat: lf, thr: lt, left: lv, right: rv }
            } else {
                let v = Self::leaf_val(&l_idx, &grad, &hess);
                for &i in &l_idx { f[i] += lr * v; }
                GbdtBranch::Leaf(v)
            };
            let right = if let Some((rf, rt, rl, rr)) = Self::best_stump(xs, &r_idx, &grad, &hess, min_leaf) {
                let lv = Self::leaf_val(&rl, &grad, &hess);
                let rv = Self::leaf_val(&rr, &grad, &hess);
                for &i in &rl { f[i] += lr * lv; }
                for &i in &rr { f[i] += lr * rv; }
                GbdtBranch::Split { feat: rf, thr: rt, left: lv, right: rv }
            } else {
                let v = Self::leaf_val(&r_idx, &grad, &hess);
                for &i in &r_idx { f[i] += lr * v; }
                GbdtBranch::Leaf(v)
            };
            trees.push(GbdtTree { feat: root_f, thr: root_thr, left, right });
        }

        Self { f0, lr, trees }
    }

    pub fn predict_prob(&self, x: &[f64]) -> f64 {
        let mut f = self.f0;
        for t in &self.trees {
            let v_root = x.get(t.feat).copied().unwrap_or(0.0);
            let branch = if v_root <= t.thr { &t.left } else { &t.right };
            let delta = match branch {
                GbdtBranch::Leaf(v) => *v,
                GbdtBranch::Split { feat, thr, left, right } => {
                    if x.get(*feat).copied().unwrap_or(0.0) <= *thr { *left } else { *right }
                }
            };
            f += self.lr * delta;
        }
        1.0 / (1.0 + (-f.clamp(-15.0, 15.0)).exp())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HeatmapRow {
    pub symbol: String,
    pub price: f64,
    pub hot_score: f64,
    pub hm_rank: f64,
    pub step_bp: f64,
    pub atr14_bp: f64,
    pub vol_ratio: f64,
    pub er30: f64,
    pub spread_bp: f64,
    pub oi_delta_pct: f64,
    pub liq_5m_usd: f64,
    pub chg_24h_pct: f64,
    pub coin_pf: f64,
    pub whiplash_rate: f64,
    pub wick_ratio: f64,
    pub muted: bool,
    pub eligible: bool,
    pub reason: String,
}

#[derive(Clone, Debug)]
pub struct CoinQualityStats {
    pub coin_pf: f64,
    pub coin_wr_pct: f64,
    pub whiplash_rate: f64,
    pub wick_ratio: f64,
    pub step_bp: f64,
    pub atr14_bp: f64,
    pub valid_signals: usize,
    pub quality_score: f64,
}

#[derive(Clone, Debug)]
pub struct HeatmapEvalCfg<'a> {
    pub line_mode: &'a str,
    pub tp1_size_frac: f64,
    pub tp1_mult: f64,
    pub sl_mult: f64,
    pub act_mult: f64,
    pub cb_mult: f64,
    pub max_hold: usize,
    pub min_step_bp: f64,
    pub max_step_bp: f64,
    pub max_atr_bp: f64,
    pub max_spread_bp: f64,
    pub min_coin_pf: f64,
    pub anti_destroyer: bool,
    pub muted_syms: &'a HashSet<String>,
}

#[derive(Clone, Debug)]
pub struct TrainedScalpMl {
    pub ridge: RidgeModel,
    pub gbdt: GbdtClassifier,
    pub n_samples: usize,
    pub trained_at_ms: i64,
    pub btc_r5_by_ts: BTreeMap<i64, f64>,
    pub btc_r15_by_ts: BTreeMap<i64, f64>,
    pub latest_btc_r5: f64,
    pub latest_btc_r15: f64,
}

fn atr_over_bars(bars: &[MlBar], end_i: usize, len: usize) -> f64 {
    if end_i == 0 || len == 0 {
        return 0.0;
    }
    let start = end_i.saturating_sub(len * 2).max(1);
    let mut trs = Vec::with_capacity(end_i - start + 1);
    for k in start..=end_i {
        let tr = (bars[k].h - bars[k].l)
            .max((bars[k].h - bars[k - 1].c).abs())
            .max((bars[k].l - bars[k - 1].c).abs());
        trs.push(tr);
    }
    if trs.len() <= len {
        return trs.iter().sum::<f64>() / (trs.len().max(1) as f64);
    }
    let mut rma = trs[..len].iter().sum::<f64>() / (len as f64);
    let a = 1.0 / (len as f64);
    for &t in &trs[len..] {
        rma = rma * (1.0 - a) + t * a;
    }
    rma
}

fn ema_at(bars: &[MlBar], end_i: usize, len: usize) -> f64 {
    let start = end_i.saturating_sub(len * 3);
    let a = 2.0 / ((len as f64) + 1.0);
    let mut cur = bars[start].c;
    for b in &bars[(start + 1)..=end_i] {
        cur = a * b.c + (1.0 - a) * cur;
    }
    cur
}

fn rsi14_at(bars: &[MlBar], end_i: usize) -> f64 {
    if end_i < 15 {
        return 50.0;
    }
    let start = end_i.saturating_sub(42).max(1);
    let mut gains = Vec::with_capacity(end_i - start + 1);
    let mut losses = Vec::with_capacity(end_i - start + 1);
    for k in start..=end_i {
        let d = bars[k].c - bars[k - 1].c;
        gains.push(d.max(0.0));
        losses.push((-d).max(0.0));
    }
    let len = 14usize.min(gains.len());
    let mut ag = gains[..len].iter().sum::<f64>() / (len as f64);
    let mut al = losses[..len].iter().sum::<f64>() / (len as f64);
    let a = 1.0 / 14.0;
    for k in len..gains.len() {
        ag = ag * (1.0 - a) + gains[k] * a;
        al = al * (1.0 - a) + losses[k] * a;
    }
    if al <= 1e-12 {
        100.0
    } else {
        100.0 - 100.0 / (1.0 + ag / al)
    }
}

pub fn compute_hot_score_at(bars: &[MlBar], i: usize) -> (f64, f64, f64, f64) {
    if i < 120 || i >= bars.len() || bars[i].c <= 0.0 {
        return (0.0, 0.0, 1.0, 0.0);
    }
    let c = bars[i].c;
    let atr14 = atr_over_bars(bars, i, 14);
    let atr14_bp = (atr14 / c) * 10_000.0;
    let avg_v120 = (bars[(i - 120)..i].iter().map(|b| b.v).sum::<f64>() / 120.0).max(1e-12);
    let vol_ratio = (bars[i].v / avg_v120).clamp(0.0, 20.0);
    let er30 = er_over(bars, i, 30);
    let hot = (1.0 + vol_ratio).ln() * 0.35 + (atr14_bp / 30.0).min(4.0) * 0.35 + er30 * 0.30;
    (hot, atr14_bp, vol_ratio, er30)
}

pub fn compute_cross_sectional_heatmap(histories: &[Vec<MlBar>]) -> Vec<Vec<f64>> {
    let mut ranks: Vec<Vec<f64>> = histories.iter().map(|h| vec![0.5; h.len()]).collect();
    let mut by_ts: HashMap<i64, Vec<(usize, usize, f64)>> = HashMap::new();
    for (ci, bars) in histories.iter().enumerate() {
        for i in 125..bars.len() {
            let (hot, _, _, _) = compute_hot_score_at(bars, i);
            by_ts.entry(bars[i].ts_sec).or_default().push((ci, i, hot));
        }
    }
    for mut entries in by_ts.into_values() {
        let k = entries.len().max(1) as f64;
        entries.sort_by(|a, b| a.2.total_cmp(&b.2));
        for (pos, &(ci, i, _)) in entries.iter().enumerate() {
            ranks[ci][i] = ((pos + 1) as f64) / k;
        }
    }
    ranks
}

pub fn evaluate_coin_scalp_quality(
    bars: &[MlBar],
    line_mode: &str,
    tp1_size_frac: f64,
    tp1_mult: f64,
    sl_mult: f64,
    act_mult: f64,
    cb_mult: f64,
    max_hold: usize,
) -> CoinQualityStats {
    if bars.is_empty() {
        return CoinQualityStats {
            coin_pf: 1.0,
            coin_wr_pct: 50.0,
            whiplash_rate: 0.0,
            wick_ratio: 0.0,
            step_bp: 0.0,
            atr14_bp: 0.0,
            valid_signals: 0,
            quality_score: 0.0,
        };
    }
    let last_i = bars.len() - 1;
    let last_c = bars[last_i].c;
    let last_vv = bars[last_i].step_vv;
    let step_bp = if last_c > 0.0 && last_vv > 0.0 {
        (last_vv / last_c) * 10_000.0
    } else {
        0.0
    };
    let (_, atr14_bp, _, er30) = compute_hot_score_at(bars, last_i);

    // Mean upper+lower wick fraction over the last 30 bars detects noisy trap/wick coins
    let wick_start = bars.len().saturating_sub(30);
    let mut wick_sum = 0.0;
    let mut wick_n = 0usize;
    for b in &bars[wick_start..] {
        let hl = b.h - b.l;
        if hl > 1e-12 {
            let body = (b.c - b.o).abs();
            wick_sum += ((hl - body) / hl).clamp(0.0, 1.0);
            wick_n += 1;
        }
    }
    let wick_ratio = if wick_n > 0 { wick_sum / (wick_n as f64) } else { 0.0 };

    let anchor_mode = !line_mode.to_ascii_lowercase().contains("without");
    let mut cur_sr = bars[0].c;
    let mut sum_win = 0.0_f64;
    let mut sum_loss = 0.0_f64;
    let mut wins = 0usize;
    let mut valid_signals = 0usize;
    let scan_from = bars.len().saturating_sub(720);

    for (i, b) in bars.iter().enumerate() {
        let vv = b.step_vv;
        if vv <= 0.0 {
            continue;
        }
        let diff = b.c - cur_sr;
        if diff.abs() > vv {
            let dir = if diff > 0.0 { 1 } else { -1 };
            cur_sr = if anchor_mode { b.c } else { cur_sr + (dir as f64) * vv };
            if i < scan_from {
                continue;
            }
            if let Some(y) = sim_scalp_tp1_outcome(
                bars, i, vv, dir, tp1_size_frac, tp1_mult, sl_mult, act_mult, cb_mult, max_hold, 10.0,
            ) {
                valid_signals += 1;
                if y > 0.0 {
                    wins += 1;
                    sum_win += y;
                } else {
                    sum_loss += (-y).max(0.0);
                }
            }
        }
    }

    let coin_wr_pct = if valid_signals > 0 {
        (wins as f64) * 100.0 / (valid_signals as f64)
    } else {
        50.0
    };
    let coin_pf = if valid_signals == 0 {
        1.0
    } else if sum_loss <= 1e-6 {
        if sum_win > 0.0 { 5.0 } else { 1.0 }
    } else {
        (sum_win / sum_loss).clamp(0.0, 5.0)
    };
    let whiplash_rate = if valid_signals > 0 {
        1.0 - (wins as f64) / (valid_signals as f64)
    } else {
        0.0
    };
    let net_avg_bp = if valid_signals > 0 {
        ((sum_win - sum_loss) / (valid_signals as f64)).clamp(-100.0, 200.0)
    } else {
        0.0
    };
    let quality_score = coin_pf.min(3.0) * 0.45
        + (coin_wr_pct / 100.0) * 0.35
        + er30 * 0.25
        + (net_avg_bp / 50.0).clamp(-0.5, 0.5) * 0.20
        - (wick_ratio - 0.55).max(0.0) * 0.40;

    CoinQualityStats {
        coin_pf: (coin_pf * 100.0).round() / 100.0,
        coin_wr_pct: (coin_wr_pct * 10.0).round() / 10.0,
        whiplash_rate: (whiplash_rate * 100.0).round() / 100.0,
        wick_ratio: (wick_ratio * 100.0).round() / 100.0,
        step_bp: (step_bp * 10.0).round() / 10.0,
        atr14_bp: (atr14_bp * 10.0).round() / 10.0,
        valid_signals,
        quality_score: (quality_score * 1000.0).round() / 1000.0,
    }
}

pub fn compute_live_heatmap_rows(
    items: &[(&str, f64, f64, &[MlBar], f64, f64, f64, f64)], // (sym, last_px, chg24h, bars, step_vv, oi_delta_pct, spread_live_bp, live_liq_5m_usd)
    cfg: &HeatmapEvalCfg<'_>,
) -> Vec<HeatmapRow> {
    let mut raw_rows = Vec::with_capacity(items.len());
    for &(sym, last_px, chg24h, bars, step_vv, oi_delta_pct, spread_fb, live_liq_usd) in items {
        let idx_opt = bars.len().checked_sub(1);
        let (hot, atr14_bp, vol_ratio, er30, liq_5m, sp_bp, px) = if let Some(i) = idx_opt {
            let (h, a14, vr, e30) = compute_hot_score_at(bars, i);
            let closed_l5: f64 = bars[i.saturating_sub(4)..=i]
                .iter()
                .map(|b| b.liq_buy_usd + b.liq_sell_usd)
                .sum();
            let l5 = live_liq_usd.max(closed_l5);
            let sp = if spread_fb > 0.0 { spread_fb } else { bars[i].spread_bp };
            let p = if last_px > 0.0 { last_px } else { bars[i].c };
            (h, a14, vr, e30, l5, sp, p)
        } else {
            (0.0, 0.0, 1.0, 0.0, live_liq_usd, spread_fb, last_px)
        };
        let step_bp = if px > 0.0 && step_vv > 0.0 {
            (step_vv / px) * 10_000.0
        } else {
            0.0
        };
        let cq = evaluate_coin_scalp_quality(
            bars,
            cfg.line_mode,
            cfg.tp1_size_frac,
            cfg.tp1_mult,
            cfg.sl_mult,
            cfg.act_mult,
            cfg.cb_mult,
            cfg.max_hold,
        );
        let muted = cfg.anti_destroyer && cfg.muted_syms.contains(sym);

        let (eligible, reason) = if muted {
            (false, "Anti-Perusak Cooldown".to_string())
        } else if cfg.min_step_bp > 0.0 && step_bp < cfg.min_step_bp {
            (false, format!("Step < {:.0}bp", cfg.min_step_bp))
        } else if cfg.anti_destroyer && cfg.max_step_bp > 0.0 && step_bp > cfg.max_step_bp {
            (false, format!("Step > {:.0}bp", cfg.max_step_bp))
        } else if cfg.max_atr_bp > 0.0 && atr14_bp > cfg.max_atr_bp {
            (false, format!("ATR > {:.0}bp", cfg.max_atr_bp))
        } else if cfg.max_spread_bp > 0.0 && sp_bp > cfg.max_spread_bp {
            (false, format!("Spread > {:.1}bp", cfg.max_spread_bp))
        } else if cfg.anti_destroyer && cfg.min_coin_pf > 0.0 && cq.valid_signals >= 4 && cq.coin_pf < cfg.min_coin_pf {
            (false, format!("PF {:.2} < {:.2}", cq.coin_pf, cfg.min_coin_pf))
        } else {
            (true, "OK".to_string())
        };
        raw_rows.push(HeatmapRow {
            symbol: sym.to_string(),
            price: px,
            hot_score: (hot * 100.0).round() / 100.0,
            hm_rank: 0.5,
            step_bp: (step_bp * 10.0).round() / 10.0,
            atr14_bp: (atr14_bp * 10.0).round() / 10.0,
            vol_ratio: (vol_ratio * 100.0).round() / 100.0,
            er30: (er30 * 100.0).round() / 100.0,
            spread_bp: (sp_bp * 100.0).round() / 100.0,
            oi_delta_pct: (oi_delta_pct * 100.0).round() / 100.0,
            liq_5m_usd: liq_5m.round(),
            chg_24h_pct: (chg24h * 10.0).round() / 10.0,
            coin_pf: cq.coin_pf,
            whiplash_rate: cq.whiplash_rate,
            wick_ratio: cq.wick_ratio,
            muted,
            eligible,
            reason,
        });
    }
    // Assign cross-sectional hm_rank (0..1 ascending by hot_score) then return sorted hottest-first
    let n = raw_rows.len().max(1) as f64;
    raw_rows.sort_by(|a, b| a.hot_score.total_cmp(&b.hot_score));
    for (pos, row) in raw_rows.iter_mut().enumerate() {
        row.hm_rank = (((pos + 1) as f64) / n * 100.0).round() / 100.0;
    }
    raw_rows.reverse();
    raw_rows
}

#[allow(clippy::too_many_arguments)]
pub fn extract_scalp_features(
    bars: &[MlBar],
    i: usize,
    side: i32,
    hm_rank: f64,
    btc_r5_bp: f64,
    btc_r15_bp: f64,
    live_oi_delta_pct: Option<f64>,
) -> Option<[f64; N_SCALP_FEAT]> {
    if i < 125 || i >= bars.len() || bars[i].c <= 0.0 {
        return None;
    }
    let c = bars[i].c;
    let atr14 = atr_over_bars(bars, i, 14).max(c * 1e-5);
    let atr30 = atr_over_bars(bars, i, 30).max(c * 1e-5);
    let atr60 = atr_over_bars(bars, i, 60).max(c * 1e-5);
    let atr_bp = (atr14 / c) * 10_000.0;
    let atr60_bp = (atr60 / c) * 10_000.0;
    let denom_bp = atr_bp.max(5.0);
    let df = side as f64;

    let er15 = er_over(bars, i, 15);
    let er30 = er_over(bars, i, 30);
    let er60 = er_over(bars, i, 60);

    let ret3 = df * (c / bars[i - 3].c - 1.0) * 10_000.0 / denom_bp;
    let ret10 = df * (c / bars[i - 10].c - 1.0) * 10_000.0 / denom_bp;
    let ret30 = df * (c / bars[i - 30].c - 1.0) * 10_000.0 / denom_bp;
    let ret120 = df * (c / bars[i - 120].c - 1.0) * 10_000.0 / denom_bp;

    let ema21 = ema_at(bars, i, 21);
    let ema60 = ema_at(bars, i, 60);

    let vwap_win = |win: usize| -> f64 {
        let st = i + 1 - win.min(i + 1);
        let (mut pv, mut vs) = (0.0, 0.0);
        for b in &bars[st..=i] {
            let p = if b.poc > 0.0 { b.poc } else { b.c };
            pv += p * b.v;
            vs += b.v;
        }
        if vs > 1e-12 { pv / vs } else { c }
    };
    let vwap30 = vwap_win(30);
    let vwap120 = vwap_win(120);
    let poc_now = if bars[i].poc > 0.0 { bars[i].poc } else { c };

    let hl = (bars[i].h - bars[i].l).max(c * 1e-6);
    let body = df * (c - bars[i].o) / hl;
    let wick_rej = df * ((bars[i].o.min(c) - bars[i].l) - (bars[i].h - bars[i].o.max(c))) / hl;

    let avg_v120 = (bars[(i - 120)..i].iter().map(|b| b.v).sum::<f64>() / 120.0).max(1e-12);
    let vol_rat = (1.0 + (bars[i].v / avg_v120).min(15.0)).ln();

    let delta_win = |win: usize| -> f64 {
        let st = i + 1 - win.min(i + 1);
        let (mut dsum, mut vsum) = (0.0, 0.0);
        for b in &bars[st..=i] {
            dsum += b.v * (2.0 * b.tbr - 1.0);
            vsum += b.v;
        }
        if vsum > 1e-12 { df * (dsum / vsum) } else { 0.0 }
    };
    let d1 = delta_win(1);
    let d5 = delta_win(5);
    let d15 = delta_win(15);

    let oi_chg = |k: usize| -> f64 {
        if i >= k && bars[i].oi > 0.0 && bars[i - k].oi > 0.0 {
            (bars[i].oi / bars[i - k].oi - 1.0) * 100.0
        } else {
            live_oi_delta_pct.unwrap_or(0.0)
        }
    };
    let oi5 = df * oi_chg(5).clamp(-5.0, 5.0);
    let oi15 = df * oi_chg(15).clamp(-10.0, 10.0);
    let oi60 = oi_chg(60).clamp(-20.0, 20.0);

    let usd_vol_60 = (bars[(i - 60)..i].iter().map(|b| b.v * b.c).sum::<f64>() / 60.0).max(1.0);
    let (mut l_buy5, mut l_sell5) = (0.0, 0.0);
    for b in &bars[(i - 4)..=i] {
        l_buy5 += b.liq_buy_usd;
        l_sell5 += b.liq_sell_usd;
    }
    let liq_fav_raw = if side == 1 { l_sell5 } else { l_buy5 } / usd_vol_60;
    let liq_opp_raw = if side == 1 { l_buy5 } else { l_sell5 } / usd_vol_60;
    let liq_fav = (1.0 + liq_fav_raw.min(0.5) * 100.0).ln();
    let liq_opp = (1.0 + liq_opp_raw.min(0.5) * 100.0).ln();

    let rsi_align = df * (rsi14_at(bars, i) - 50.0) / 25.0;
    let btc5 = (df * btc_r5_bp / denom_bp).clamp(-4.0, 4.0);
    let btc15 = (df * btc_r15_bp / denom_bp).clamp(-6.0, 6.0);

    let avg_tk60 = (bars[(i - 60)..i].iter().map(|b| b.tick_cnt).sum::<f64>() / 60.0).max(1.0);
    let tick_rat = if bars[i].tick_cnt > 0.0 {
        (1.0 + (bars[i].tick_cnt / avg_tk60).min(15.0)).ln()
    } else {
        vol_rat
    };

    Some([
        df,
        (atr_bp / 40.0).min(5.0),
        (atr60_bp / 50.0).min(5.0),
        er15,
        er30,
        er60,
        hm_rank.clamp(0.0, 1.0),
        ret3.clamp(-6.0, 6.0),
        ret10.clamp(-8.0, 8.0),
        ret30.clamp(-10.0, 10.0),
        ret120.clamp(-15.0, 15.0),
        (df * (c - ema21) / atr14).clamp(-6.0, 6.0),
        (df * (c - ema60) / atr30).clamp(-8.0, 8.0),
        (df * (c - vwap30) / atr30).clamp(-8.0, 8.0),
        (df * (c - vwap120) / atr60).clamp(-10.0, 10.0),
        (df * (c - poc_now) / atr14).clamp(-4.0, 4.0),
        body,
        wick_rej,
        vol_rat,
        d1,
        d5,
        d15,
        oi5,
        oi15,
        oi60,
        liq_fav,
        liq_opp,
        rsi_align,
        btc5,
        btc15,
        tick_rat,
        bars[i].vol_15s_frac.clamp(0.0, 1.0),
        (df * bars[i].delta_15s_ratio).clamp(-1.0, 1.0),
        bars[i].spread_bp.clamp(0.0, 30.0),
    ])
}

#[allow(clippy::too_many_arguments)]
fn sim_scalp_tp1_outcome(
    bars: &[MlBar],
    bar_idx: usize,
    vv: f64,
    dir: i32,
    tp1_size_frac: f64,
    tp1_mult: f64,
    sl_mult: f64,
    act_mult: f64,
    cb_mult: f64,
    max_hold: usize,
    cost_rt_bp: f64,
) -> Option<f64> {
    let mh = max_hold.max(8);
    if bar_idx + mh + 2 >= bars.len() || vv <= 0.0 || bars[bar_idx + 1].o <= 0.0 {
        return None;
    }
    let entry = bars[bar_idx + 1].o;
    let tp1_px = entry + (dir as f64) * tp1_mult * vv;
    let sl_px = if sl_mult > 0.0 {
        Some(entry - (dir as f64) * sl_mult * vv)
    } else {
        None
    };
    let tp1_sz = tp1_size_frac.clamp(0.0, 0.9);
    let mut tp1_done = false;
    let mut tp1_bps = 0.0_f64;
    let mut rem = 1.0_f64;
    let mut peak_fav = 0.0_f64;
    let mut trail_on = false;
    let end_bar = (bar_idx + 1 + mh).min(bars.len() - 1);

    for b in &bars[(bar_idx + 1)..=end_bar] {
        let mut active_sl = sl_px;
        if tp1_done {
            let be_px = if dir == 1 { entry * 1.0012 } else { entry * 0.9988 };
            active_sl = Some(match active_sl {
                Some(s) => if dir == 1 { s.max(be_px) } else { s.min(be_px) },
                None => be_px,
            });
        }
        if trail_on && cb_mult > 0.0 {
            let st = if dir == 1 {
                entry + peak_fav - cb_mult * vv
            } else {
                entry - peak_fav + cb_mult * vv
            };
            active_sl = Some(match active_sl {
                Some(s) => if dir == 1 { s.max(st) } else { s.min(st) },
                None => st,
            });
        }
        if let Some(sl) = active_sl {
            let hit = if dir == 1 { b.l <= sl } else { b.h >= sl };
            if hit {
                let fill = if dir == 1 { b.o.min(sl) } else { b.o.max(sl) };
                let r_rem = (dir as f64) * (fill / entry - 1.0) * 10_000.0 - cost_rt_bp;
                return Some(tp1_bps + rem * r_rem);
            }
        }
        if !tp1_done && tp1_sz > 0.0 {
            let tp_hit = if dir == 1 { b.h >= tp1_px } else { b.l <= tp1_px };
            if tp_hit {
                let raw = (dir as f64) * (tp1_px / entry - 1.0) * 10_000.0;
                tp1_bps = tp1_sz * (raw - cost_rt_bp);
                rem = 1.0 - tp1_sz;
                tp1_done = true;
            }
        }
        let fav = if dir == 1 { b.h - entry } else { entry - b.l };
        if fav > peak_fav {
            peak_fav = fav;
        }
        if act_mult > 0.0 && peak_fav >= act_mult * vv {
            trail_on = true;
        }
    }
    let ex = bars[end_bar].c;
    let r_rem = (dir as f64) * (ex / entry - 1.0) * 10_000.0 - cost_rt_bp;
    Some(tp1_bps + rem * r_rem)
}

impl TrainedScalpMl {
    #[allow(clippy::too_many_arguments)]
    pub fn score_bar_list(
        &self,
        bars: &[MlBar],
        side: i32,
        hm_rank: f64,
        live_oi_delta_pct: Option<f64>,
    ) -> Option<(f64, f64)> {
        let idx = bars.len().checked_sub(1)?;
        let ts = bars[idx].ts_sec;
        let r5 = self.btc_r5_by_ts.range(..=ts).next_back().map_or(self.latest_btc_r5, |(_, &r)| r);
        let r15 = self.btc_r15_by_ts.range(..=ts).next_back().map_or(self.latest_btc_r15, |(_, &r)| r);
        let feats = extract_scalp_features(bars, idx, side, hm_rank, r5, r15, live_oi_delta_pct)?;
        Some((self.ridge.predict(&feats), self.gbdt.predict_prob(&feats)))
    }
}

#[allow(clippy::too_many_arguments)]
pub fn train_scalp_ml_from_histories(
    coin_histories: &[Vec<MlBar>],
    btc_bars: &[MlBar],
    line_mode: &str,
    tp1_size_frac: f64,
    tp1_mult: f64,
    sl_mult: f64,
    act_mult: f64,
    cb_mult: f64,
    max_hold: usize,
    now_ts_ms: i64,
) -> Option<TrainedScalpMl> {
    let mut btc_r5_by_ts = BTreeMap::new();
    let mut btc_r15_by_ts = BTreeMap::new();
    let mut latest_btc_r5 = 0.0;
    let mut latest_btc_r15 = 0.0;
    for i in 5..btc_bars.len() {
        if btc_bars[i - 5].c > 0.0 {
            let r5 = (btc_bars[i].c / btc_bars[i - 5].c - 1.0) * 10_000.0;
            btc_r5_by_ts.insert(btc_bars[i].ts_sec, r5);
            latest_btc_r5 = r5;
        }
        if i >= 15 && btc_bars[i - 15].c > 0.0 {
            let r15 = (btc_bars[i].c / btc_bars[i - 15].c - 1.0) * 10_000.0;
            btc_r15_by_ts.insert(btc_bars[i].ts_sec, r15);
            latest_btc_r15 = r15;
        }
    }

    let hm_ranks = compute_cross_sectional_heatmap(coin_histories);
    let anchor_mode = !line_mode.to_ascii_lowercase().contains("without");
    let mut xs = Vec::new();
    let mut ys_ret = Vec::new();
    let mut ys_win = Vec::new();

    for (ci, bars) in coin_histories.iter().enumerate() {
        if bars.len() < 200 {
            continue;
        }
        let mut cur_sr = bars[0].c;
        for i in 0..bars.len() {
            let vv = bars[i].step_vv;
            if vv <= 0.0 {
                continue;
            }
            let diff = bars[i].c - cur_sr;
            if diff.abs() > vv {
                let dir = if diff > 0.0 { 1 } else { -1 };
                cur_sr = if anchor_mode { bars[i].c } else { cur_sr + (dir as f64) * vv };
                let ts = bars[i].ts_sec;
                let r5 = btc_r5_by_ts.range(..=ts).next_back().map_or(latest_btc_r5, |(_, &r)| r);
                let r15 = btc_r15_by_ts.range(..=ts).next_back().map_or(latest_btc_r15, |(_, &r)| r);
                let hm_r = hm_ranks.get(ci).and_then(|v| v.get(i)).copied().unwrap_or(0.5);

                if let (Some(f), Some(y)) = (
                    extract_scalp_features(bars, i, dir, hm_r, r5, r15, None),
                    sim_scalp_tp1_outcome(
                        bars, i, vv, dir, tp1_size_frac, tp1_mult, sl_mult, act_mult, cb_mult, max_hold, 12.0,
                    ),
                ) {
                    xs.push(f.to_vec());
                    ys_ret.push(y);
                    ys_win.push(if y > 0.0 { 1.0 } else { 0.0 });
                }
            }
        }
    }

    if xs.len() < 30 {
        return None;
    }

    let ridge = RidgeModel::fit(&xs, &ys_ret, 0.30);
    let gbdt = GbdtClassifier::fit(&xs, &ys_win, 30, 0.08, 12);

    Some(TrainedScalpMl {
        ridge,
        gbdt,
        n_samples: xs.len(),
        trained_at_ms: now_ts_ms,
        btc_r5_by_ts,
        btc_r15_by_ts,
        latest_btc_r5,
        latest_btc_r15,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synth_ml_bars(seed: f64, n: usize) -> Vec<MlBar> {
        let mut out = Vec::with_capacity(n);
        let mut px = 100.0_f64;
        for i in 0..n {
            let fi = i as f64;
            let ret = (fi * 0.13 + seed).sin() * 0.45 + if i % 47 == 0 { 1.4 } else if i % 61 == 0 { -1.3 } else { 0.03 };
            let o = px;
            let c = (o + ret).max(5.0);
            let h = o.max(c) + 0.35;
            let l = o.min(c) - 0.32;
            out.push(MlBar {
                ts_sec: 1_700_000_000 + (i as i64) * 180,
                o,
                h,
                l,
                c,
                v: 10_000.0 + (i % 17) as f64 * 800.0,
                tbr: if c >= o { 0.62 } else { 0.38 },
                step_vv: 2.2,
                poc: (h + l + 2.0 * c) * 0.25,
                ..Default::default()
            });
            px = c;
        }
        out
    }

    #[test]
    fn test_ridge_fit_learns_positive_signal() {
        let mut xs = Vec::new();
        let mut ys = Vec::new();
        for k in 0..80 {
            let sig = if k % 2 == 0 { 1.0 } else { -1.0 };
            let mut f = vec![0.0; N_FEAT];
            f[0] = sig;
            f[6] = sig * 0.3;
            xs.push(f);
            ys.push(sig * 25.0);
        }
        let m = RidgeModel::fit(&xs, &ys, 0.4);
        let mut hi = vec![0.0; N_FEAT];
        hi[0] = 1.0;
        hi[6] = 0.3;
        let mut lo = vec![0.0; N_FEAT];
        lo[0] = -1.0;
        lo[6] = -0.3;
        assert!(m.predict(&hi) > m.predict(&lo));
    }

    #[test]
    fn test_train_atr_ml_from_histories_succeeds() {
        let btc = synth_ml_bars(0.1, 1400);
        let c1 = synth_ml_bars(1.2, 1400);
        let c2 = synth_ml_bars(2.5, 1400);
        let c3 = synth_ml_bars(3.9, 1400);
        let trained = train_atr_ml_from_histories(
            &[btc.clone(), c1, c2, c3],
            &btc,
            "Anchor",
            1.2,
            1.5,
            0.6,
            120,
            30.0,
            1_700_300_000_000,
        )
        .expect("should produce valid trained ML model");
        assert!(trained.n_samples >= 30);
        assert!(trained.threshold_bp.is_finite());
    }

    #[test]
    fn test_gbdt_classifier_separates_non_linear_signal() {
        let mut xs = Vec::new();
        let mut ys = Vec::new();
        for k in 0..120 {
            let mut f = vec![0.0; N_SCALP_FEAT];
            let a = if k % 2 == 0 { 1.0 } else { -1.0 };
            let b = if k % 3 == 0 { 1.0 } else { -1.0 };
            f[0] = a;
            f[6] = if a * b > 0.0 { 0.85 } else { 0.15 };
            xs.push(f);
            ys.push(if a * b > 0.0 { 1.0 } else { 0.0 });
        }
        let clf = GbdtClassifier::fit(&xs, &ys, 16, 0.20, 8);
        let mut win_f = vec![0.0; N_SCALP_FEAT];
        win_f[0] = 1.0;
        win_f[6] = 0.85;
        let mut loss_f = vec![0.0; N_SCALP_FEAT];
        loss_f[0] = 1.0;
        loss_f[6] = 0.15;
        assert!(clf.predict_prob(&win_f) > clf.predict_prob(&loss_f));
    }

    #[test]
    fn test_train_scalp_ml_and_heatmap_ranking() {
        let btc = synth_ml_bars(0.1, 1400);
        let c1 = synth_ml_bars(1.4, 1400);
        let c2 = synth_ml_bars(2.7, 1400);
        let c3 = synth_ml_bars(4.1, 1400);
        let histories = [btc.clone(), c1.clone(), c2, c3];
        let ranks = compute_cross_sectional_heatmap(&histories);
        assert_eq!(ranks.len(), 4);
        assert!(ranks[1][1300] > 0.0 && ranks[1][1300] <= 1.0);

        let trained = train_scalp_ml_from_histories(
            &histories,
            &btc,
            "Anchor",
            0.50,
            0.85,
            1.25,
            1.30,
            0.50,
            120,
            1_700_300_000_000,
        )
        .expect("should train Dual-ML scalp model");
        assert!(trained.n_samples >= 30);
        let sc = trained.score_bar_list(&c1, 1, 0.7, Some(1.2)).expect("score");
        assert!(sc.0.is_finite());
        assert!(sc.1 > 0.0 && sc.1 < 1.0);

        let muted: HashSet<String> = ["BADCOIN".to_string()].into_iter().collect();
        let eval_on = HeatmapEvalCfg {
            line_mode: "Anchor",
            tp1_size_frac: 0.50,
            tp1_mult: 0.80,
            sl_mult: 1.25,
            act_mult: 1.30,
            cb_mult: 0.50,
            max_hold: 120,
            min_step_bp: 10.0,
            max_step_bp: 120.0,
            max_atr_bp: 200.0,
            max_spread_bp: 9.0,
            min_coin_pf: 0.0,
            anti_destroyer: true,
            muted_syms: &muted,
        };
        let last_p = c1.last().unwrap().c;
        let items = vec![
            ("GOODCOIN", last_p, 5.0, c1.as_slice(), last_p * 0.006, 0.5, 2.0, 12_500.0),
            ("WIDECOIN", last_p, 8.0, c1.as_slice(), last_p * 0.025, 0.5, 2.0, 0.0),
            ("BADCOIN", last_p, -4.0, c1.as_slice(), last_p * 0.006, 0.0, 2.0, 0.0),
        ];
        let hm = compute_live_heatmap_rows(&items, &eval_on);
        assert_eq!(hm.len(), 3);
        let good = hm.iter().find(|r| r.symbol == "GOODCOIN").unwrap();
        assert!(good.eligible);
        assert!((good.liq_5m_usd - 12_500.0).abs() < 1e-6);
        assert!(!hm.iter().find(|r| r.symbol == "WIDECOIN").unwrap().eligible);
        assert!(!hm.iter().find(|r| r.symbol == "BADCOIN").unwrap().eligible);

        let mut eval_off = eval_on.clone();
        eval_off.anti_destroyer = false;
        let hm_off = compute_live_heatmap_rows(&items, &eval_off);
        assert!(hm_off.iter().find(|r| r.symbol == "WIDECOIN").unwrap().eligible);
        assert!(hm_off.iter().find(|r| r.symbol == "BADCOIN").unwrap().eligible);
    }
}
