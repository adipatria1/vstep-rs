use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const N_FEAT: usize = 18;

#[derive(Clone, Copy, Debug)]
pub struct MlBar {
    pub ts_sec: i64,
    pub o: f64,
    pub h: f64,
    pub l: f64,
    pub c: f64,
    pub v: f64,
    pub tbr: f64,
    pub step_vv: f64,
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

        out.push(MlBar {
            ts_sec: ts_ms / 1000,
            o,
            h,
            l,
            c,
            v,
            tbr,
            step_vv: raw_v * vol_mult,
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
}
