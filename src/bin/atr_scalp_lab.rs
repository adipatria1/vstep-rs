#![allow(dead_code)]

#[path = "../ml_quant.rs"]
mod ml_quant;

use ml_quant::{
    compute_cross_sectional_heatmap, extract_scalp_features, parse_klines_to_ml_bars, GbdtClassifier,
    MlBar, RidgeModel, N_SCALP_FEAT,
};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy)]
struct ScalpCfg {
    name: &'static str,
    dir_mult: i32,     // 1 = Follow VolStep, -1 = Fade VolStep
    tp1_sz: f64,       // fraction closed at TP1
    tp1_m: f64,        // TP1 distance in step_vv
    sl_m: f64,         // SL distance in step_vv
    act_m: f64,        // trail activation in step_vv
    cb_m: f64,         // trail callback in step_vv
    clamp_roi: f64,    // 0.70 = 70% ROI @ 15x; 0.0 = off
    min_step_bp: f64,
    max_step_bp: f64,
    max_atr_bp: f64,
    max_hold: usize,
    p_thr: f64,
    r_thr: f64,
    retrain_bars: usize,
    lookback_bars: usize,
}

#[derive(Clone)]
struct Cand {
    bar_i: usize,
    coin_idx: usize,
    fv: [f64; N_SCALP_FEAT],
    y: f64,
    gate_ok: bool,
}

#[derive(Clone, Copy)]
struct AggTick {
    t_ms: i64,
    px: f64,
    qty: f64,
    is_buyer_maker: bool,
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
    fn new(side: i32, raw_px: f64, step_vv: f64, cfg: &ScalpCfg, open_ms: i64) -> Self {
        let slip_bp = 1.5; // half 3bp spread taker slip
        let entry = raw_px * (1.0 + (side as f64) * slip_bp / 10_000.0);
        let raw_sl = entry - (side as f64) * (cfg.sl_m * step_vv);
        let sl_px = if cfg.clamp_roi > 0.0 {
            let max_d = entry * (cfg.clamp_roi / 15.0);
            if side == 1 { raw_sl.max(entry - max_d) } else { raw_sl.min(entry + max_d) }
        } else {
            raw_sl
        };
        let tp1_px = entry + (side as f64) * (cfg.tp1_m * step_vv);
        let be_px = entry * (1.0 + (side as f64) * 12.0 / 10_000.0);
        Self {
            side,
            entry,
            slip_bp,
            sl_px,
            tp1_px,
            be_px,
            act_d: cfg.act_m * step_vv,
            cb_d: cfg.cb_m * step_vv,
            tp1_sz: cfg.tp1_sz,
            rem: 1.0,
            realized_bp: -5.0, // entry taker fee
            tp1_hit: cfg.tp1_sz <= 0.0,
            trail_on: false,
            peak: entry,
            max_end_ms: open_ms + (cfg.max_hold as i64) * 60_000,
        }
    }

    fn on_tick(&mut self, t_ms: i64, px: f64) -> Option<f64> {
        if self.side == 1 {
            if px <= self.sl_px {
                let r = ((self.sl_px / self.entry - 1.0) * 10_000.0) - self.slip_bp - 5.0;
                return Some(self.realized_bp + self.rem * r);
            }
            if !self.tp1_hit && px >= self.tp1_px {
                self.tp1_hit = true;
                self.realized_bp += self.tp1_sz * (((self.tp1_px / self.entry - 1.0) * 10_000.0) - 2.0);
                self.rem -= self.tp1_sz;
                self.sl_px = self.sl_px.max(self.be_px);
            }
            if px > self.peak {
                self.peak = px;
            }
            if self.act_d > 0.0 && self.peak - self.entry >= self.act_d {
                self.trail_on = true;
            }
            if self.trail_on && px <= self.peak - self.cb_d {
                let r = (((self.peak - self.cb_d) / self.entry - 1.0) * 10_000.0) - self.slip_bp - 5.0;
                return Some(self.realized_bp + self.rem * r);
            }
        } else {
            if px >= self.sl_px {
                let r = ((1.0 - self.sl_px / self.entry) * 10_000.0) - self.slip_bp - 5.0;
                return Some(self.realized_bp + self.rem * r);
            }
            if !self.tp1_hit && px <= self.tp1_px {
                self.tp1_hit = true;
                self.realized_bp += self.tp1_sz * (((1.0 - self.tp1_px / self.entry) * 10_000.0) - 2.0);
                self.rem -= self.tp1_sz;
                self.sl_px = self.sl_px.min(self.be_px);
            }
            if px < self.peak {
                self.peak = px;
            }
            if self.act_d > 0.0 && self.entry - self.peak >= self.act_d {
                self.trail_on = true;
            }
            if self.trail_on && px >= self.peak + self.cb_d {
                let r = ((1.0 - (self.peak + self.cb_d) / self.entry) * 10_000.0) - self.slip_bp - 5.0;
                return Some(self.realized_bp + self.rem * r);
            }
        }
        if t_ms >= self.max_end_ms {
            let p_bp = if self.side == 1 {
                (px / self.entry - 1.0) * 10_000.0
            } else {
                (1.0 - px / self.entry) * 10_000.0
            };
            return Some(self.realized_bp + self.rem * (p_bp - self.slip_bp - 5.0));
        }
        None
    }
}

fn atr14_at(bars: &[MlBar], i: usize) -> f64 {
    if i < 14 { return 0.0; }
    let mut sum = 0.0;
    for k in (i - 13)..=i {
        let tr = (bars[k].h - bars[k].l)
            .max((bars[k].h - bars[k - 1].c).abs())
            .max((bars[k].l - bars[k - 1].c).abs());
        sum += tr;
    }
    sum / 14.0
}

fn sim_bar_scalp(bars: &[MlBar], i: usize, vv: f64, side: i32, cfg: &ScalpCfg) -> Option<f64> {
    if i + cfg.max_hold + 2 >= bars.len() || vv <= 0.0 || bars[i + 1].o <= 0.0 {
        return None;
    }
    let entry = bars[i + 1].o;
    let tp1_px = entry + (side as f64) * cfg.tp1_m * vv;
    let raw_sl = entry - (side as f64) * cfg.sl_m * vv;
    let sl_px = if cfg.clamp_roi > 0.0 {
        let max_d = entry * (cfg.clamp_roi / 15.0);
        if side == 1 { raw_sl.max(entry - max_d) } else { raw_sl.min(entry + max_d) }
    } else {
        raw_sl
    };
    let be_px = entry * (1.0 + (side as f64) * 0.0012);
    let mut tp1_done = cfg.tp1_sz <= 0.0;
    let mut tp1_bps = 0.0;
    let mut rem = 1.0;
    let mut peak_fav = 0.0;
    let mut trail_on = false;
    let end_j = (i + 1 + cfg.max_hold).min(bars.len() - 1);

    for b in &bars[(i + 1)..=end_j] {
        let mut act_sl = sl_px;
        if tp1_done && cfg.tp1_sz > 0.0 {
            act_sl = if side == 1 { act_sl.max(be_px) } else { act_sl.min(be_px) };
        }
        if trail_on && cfg.cb_m > 0.0 {
            let st = if side == 1 {
                entry + peak_fav - cfg.cb_m * vv
            } else {
                entry - peak_fav + cfg.cb_m * vv
            };
            act_sl = if side == 1 { act_sl.max(st) } else { act_sl.min(st) };
        }
        let hit_sl = if side == 1 { b.l <= act_sl } else { b.h >= act_sl };
        if hit_sl {
            let fill = if side == 1 { b.o.min(act_sl) } else { b.o.max(act_sl) };
            let r_rem = (side as f64) * (fill / entry - 1.0) * 10_000.0 - 12.0;
            return Some(tp1_bps + rem * r_rem);
        }
        if !tp1_done {
            let hit_tp = if side == 1 { b.h >= tp1_px } else { b.l <= tp1_px };
            if hit_tp {
                let raw = (side as f64) * (tp1_px / entry - 1.0) * 10_000.0;
                tp1_bps = cfg.tp1_sz * (raw - 7.0);
                rem = 1.0 - cfg.tp1_sz;
                tp1_done = true;
            }
        }
        let fav = if side == 1 { b.h - entry } else { entry - b.l };
        if fav > peak_fav {
            peak_fav = fav;
        }
        if cfg.act_m > 0.0 && peak_fav >= cfg.act_m * vv {
            trail_on = true;
        }
    }
    let ex = bars[end_j].c;
    Some(tp1_bps + rem * ((side as f64) * (ex / entry - 1.0) * 10_000.0 - 12.0))
}

fn summarize(pnls: &[f64]) -> String {
    let n = pnls.len();
    if n == 0 {
        return "n=  0".to_string();
    }
    let wins = pnls.iter().filter(|&&v| v > 0.0).count();
    let wr = (wins as f64) / (n as f64) * 100.0;
    let gw: f64 = pnls.iter().filter(|&&v| v > 0.0).sum();
    let gl: f64 = pnls.iter().filter(|&&v| v < 0.0).map(|v| -v).sum();
    let pf = if gl > 0.0 { gw / gl } else { 9.99 };
    let sum: f64 = pnls.iter().sum();
    let avg = sum / (n as f64);
    let var = pnls.iter().map(|v| (v - avg).powi(2)).sum::<f64>() / (n as f64);
    let sd = var.max(1e-9).sqrt();
    let t_stat = (avg / sd) * (n as f64).sqrt();
    format!(
        "n={:4} | WR={:5.1}% | PF={:4.2} | Avg={:+6.3}% | Sum={:+7.2}% | t={:+5.2}",
        n,
        wr,
        pf,
        avg / 100.0,
        sum / 100.0,
        t_stat
    )
}

async fn get_json_retry(client: &reqwest::Client, url: &str) -> Result<Value, String> {
    for att in 0..5 {
        let resp = client.get(url).send().await;
        match resp {
            Ok(r) if r.status().as_u16() == 429 || r.status().as_u16() == 418 => {
                tokio::time::sleep(std::time::Duration::from_millis(1500 * (att + 1))).await;
            }
            Ok(r) if r.status().is_success() => {
                return r.json::<Value>().await.map_err(|e| e.to_string());
            }
            Ok(r) => {
                return Err(format!("HTTP {} for {}", r.status(), url));
            }
            Err(e) => {
                if att == 4 { return Err(e.to_string()); }
                tokio::time::sleep(std::time::Duration::from_millis(600)).await;
            }
        }
    }
    Err(format!("Failed after retries: {}", url))
}

async fn fetch_top_20_coins(client: &reqwest::Client) -> Result<Vec<String>, String> {
    let val = get_json_retry(client, "https://fapi.binance.com/fapi/v1/ticker/24hr").await?;
    let arr = val.as_array().ok_or("bad 24hr")?;
    let mut ranked: Vec<(f64, String)> = Vec::new();
    for x in arr {
        let sym = x["symbol"].as_str().unwrap_or("");
        if !sym.ends_with("USDT") || sym == "BTCUSDT" || sym == "USDCUSDT" || sym.starts_with("1000") {
            continue;
        }
        let qv = x["quoteVolume"].as_str().and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0);
        let chg = x["priceChangePercent"].as_str().and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0).abs();
        if qv >= 25_000_000.0 {
            ranked.push((chg, sym.to_string()));
        }
    }
    ranked.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut syms: Vec<String> = ranked.into_iter().take(20).map(|x| x.1).collect();
    syms.push("BTCUSDT".to_string());
    Ok(syms)
}

async fn fetch_klines_pages(client: &reqwest::Client, sym: &str, pages: usize) -> Result<Vec<MlBar>, String> {
    let mut all_raw: Vec<Value> = Vec::new();
    let mut end_time: Option<i64> = None;
    for _ in 0..pages {
        let url = match end_time {
            Some(et) => format!(
                "https://fapi.binance.com/fapi/v1/klines?symbol={}&interval=1m&limit=1500&endTime={}",
                sym, et
            ),
            None => format!(
                "https://fapi.binance.com/fapi/v1/klines?symbol={}&interval=1m&limit=1500",
                sym
            ),
        };
        let chunk = get_json_retry(client, &url).await?;
        let arr = chunk.as_array().ok_or("bad klines")?;
        if arr.is_empty() {
            break;
        }
        let first_ts = arr[0].as_array().and_then(|a| a.first()).and_then(|v| v.as_i64()).unwrap_or(0);
        let mut cur: Vec<Value> = arr.clone();
        cur.extend(all_raw);
        all_raw = cur;
        if arr.len() < 1500 || first_ts <= 0 {
            break;
        }
        end_time = Some(first_ts - 1);
    }
    // dedup & sort by open_ms
    let mut uniq: BTreeMap<i64, Value> = BTreeMap::new();
    for v in all_raw {
        if let Some(ts) = v.as_array().and_then(|a| a.first()).and_then(|x| x.as_i64()) {
            uniq.insert(ts, v);
        }
    }
    let ordered: Vec<Value> = uniq.into_values().collect();
    let mut bars = parse_klines_to_ml_bars(&ordered, "With Anchor", "ATR", 100, 2.0);
    // Match tick_cnt & default spread_bp
    for (idx, b) in bars.iter_mut().enumerate() {
        b.tick_cnt = ordered[idx]
            .as_array()
            .and_then(|k| k.get(8))
            .and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
            .unwrap_or(100.0);
        b.vol_15s_frac = 0.25;
        b.delta_15s_ratio = (b.tbr - 0.5) * 2.0;
        b.spread_bp = 2.0;
    }
    Ok(bars)
}

async fn fetch_agg_trades(
    client: &reqwest::Client,
    sym: &str,
    start_ms: i64,
    end_ms: i64,
    max_reqs: usize,
) -> Result<Vec<AggTick>, String> {
    let mut seen: HashSet<i64> = HashSet::new();
    let mut out: Vec<AggTick> = Vec::new();
    let mut cur_end = end_ms;
    for _ in 0..max_reqs {
        let url = format!(
            "https://fapi.binance.com/fapi/v1/aggTrades?symbol={}&endTime={}&limit=1000",
            sym, cur_end
        );
        let v = get_json_retry(client, &url).await?;
        let arr = v.as_array().ok_or("bad aggTrades")?;
        if arr.is_empty() {
            break;
        }
        let mut min_t = cur_end;
        let mut added = 0;
        for tr in arr {
            let aid = tr["a"].as_i64().unwrap_or(0);
            if !seen.insert(aid) {
                continue;
            }
            let t = tr["T"].as_i64().unwrap_or(0);
            if t < min_t {
                min_t = t;
            }
            if t >= start_ms {
                let px = tr["p"].as_str().and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0);
                let qty = tr["q"].as_str().and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0);
                let bm = tr["m"].as_bool().unwrap_or(false);
                if px > 0.0 {
                    out.push(AggTick { t_ms: t, px, qty, is_buyer_maker: bm });
                    added += 1;
                }
            }
        }
        if min_t <= start_ms || arr.len() < 1000 || added == 0 {
            break;
        }
        cur_end = min_t - 1;
        tokio::time::sleep(std::time::Duration::from_millis(220)).await;
    }
    out.sort_by_key(|x| x.t_ms);
    Ok(out)
}

fn eval_rolling_rust(
    cfg: &ScalpCfg,
    syms: &[String],
    aligned: &[Vec<MlBar>],
    hm_ranks: &[Vec<f64>],
    btc_r5: &BTreeMap<i64, f64>,
    btc_r15: &BTreeMap<i64, f64>,
) -> ([Vec<(usize, f64)>; 4], f64, usize) {
    let n_b = aligned[0].len();
    let mut cands: Vec<Cand> = Vec::new();
    for (ci, bars) in aligned.iter().enumerate() {
        let mut anc = bars[0].c;
        for i in 125..(n_b - cfg.max_hold - 2) {
            let vv = bars[i].step_vv;
            if vv > 0.0 && (bars[i].c - anc).abs() > vv {
                let raw_sd = if bars[i].c > anc { 1 } else { -1 };
                anc = bars[i].c;
                let sd = raw_sd * cfg.dir_mult;
                let c = bars[i].c;
                let s_bp = (vv / c) * 10_000.0;
                let a14_bp = (atr14_at(bars, i) / c) * 10_000.0;
                let hm_r = hm_ranks[ci][i];
                let ts = bars[i].ts_sec;
                let r5 = btc_r5.range(..=ts).next_back().map_or(0.0, |(_, &v)| v);
                let r15 = btc_r15.range(..=ts).next_back().map_or(0.0, |(_, &v)| v);
                if let (Some(fv), Some(y)) = (
                    extract_scalp_features(bars, i, sd, hm_r, r5, r15, None),
                    sim_bar_scalp(bars, i, vv, sd, cfg),
                ) {
                    let gate_ok = s_bp >= cfg.min_step_bp
                        && s_bp <= cfg.max_step_bp
                        && a14_bp <= cfg.max_atr_bp
                        && hm_r >= 0.35;
                    cands.push(Cand { bar_i: i, coin_idx: ci, fv, y, gate_ok });
                }
            }
        }
    }
    cands.sort_by_key(|c| c.bar_i);
    let oos_bars = 720usize.min(n_b / 2); // maks 12 jam OOS (total data ~1 hari)
    let start_bar = n_b.saturating_sub(oos_bars);

    let mut last_train: isize = -999;
    let mut ridge: Option<RidgeModel> = None;
    let mut gbdt: Option<GbdtClassifier> = None;
    let mut elig = vec![true; syms.len()];
    let mut ml_time_ms = 0.0_f64;

    let mut res: [Vec<(usize, f64)>; 4] = [Vec::new(), Vec::new(), Vec::new(), Vec::new()]; // NoML, Dual, RidgeOnly, GbdtOnly
    let mut act = vec![vec![0usize; syms.len()]; 4];
    let mut cpnl = vec![vec![0.0_f64; syms.len()]; 4];
    let mut muted = vec![vec![0usize; syms.len()]; 4];

    for (idx, cand) in cands.iter().enumerate() {
        if cand.bar_i < start_bar {
            continue;
        }
        if ridge.is_none() || (cand.bar_i as isize - last_train) >= cfg.retrain_bars as isize {
            let cutoff = cand.bar_i.saturating_sub(cfg.max_hold + 2);
            let min_bar = cand.bar_i.saturating_sub(cfg.lookback_bars);
            let mut xs = Vec::new();
            let mut y_ret = Vec::new();
            let mut y_win = Vec::new();
            let mut c_pnls: Vec<Vec<f64>> = vec![Vec::new(); syms.len()];
            for prev in cands[..idx].iter().rev() {
                if prev.bar_i <= cutoff {
                    if prev.bar_i < min_bar && xs.len() >= 40 {
                        break;
                    }
                    xs.push(prev.fv.to_vec());
                    y_ret.push(prev.y);
                    y_win.push(if prev.y > 0.0 { 1.0 } else { 0.0 });
                    c_pnls[prev.coin_idx].push(prev.y);
                    if xs.len() >= 1500 {
                        break;
                    }
                }
            }
            if xs.len() >= 40 {
                let t0 = Instant::now();
                ridge = Some(RidgeModel::fit(&xs, &y_ret, 0.30));
                gbdt = Some(GbdtClassifier::fit(&xs, &y_win, 30, 0.08, 12));
                ml_time_ms += t0.elapsed().as_secs_f64() * 1000.0;
                for (ci, v) in c_pnls.iter().enumerate() {
                    if v.len() < 4 {
                        elig[ci] = true;
                    } else {
                        let gw: f64 = v.iter().filter(|&&z| z > 0.0).sum();
                        let gl: f64 = v.iter().filter(|&&z| z < 0.0).map(|z| -z).sum();
                        elig[ci] = (if gl > 0.0 { gw / gl } else { 5.0 }) >= 0.95;
                    }
                }
                last_train = cand.bar_i as isize;
            }
        }

        if !cand.gate_ok || !elig[cand.coin_idx] {
            continue;
        }
        let (er, pw) = if let (Some(rm), Some(gm)) = (&ridge, &gbdt) {
            (rm.predict(&cand.fv), gm.predict_prob(&cand.fv))
        } else {
            (-999.0, 0.0)
        };
        let flags = [
            true,
            pw >= cfg.p_thr && er >= cfg.r_thr,
            er >= cfg.r_thr,
            pw >= cfg.p_thr,
        ];
        for m in 0..4 {
            if !flags[m] || muted[m][cand.coin_idx] > cand.bar_i {
                continue;
            }
            let open_cnt = act[m].iter().filter(|&&u| u > cand.bar_i).count();
            if act[m][cand.coin_idx] > cand.bar_i || open_cnt >= 3 {
                continue;
            }
            res[m].push((cand.bar_i - start_bar, cand.y));
            act[m][cand.coin_idx] = cand.bar_i + 15;
            cpnl[m][cand.coin_idx] += cand.y;
            if cpnl[m][cand.coin_idx] <= -133.0 {
                muted[m][cand.coin_idx] = cand.bar_i + 45;
                cpnl[m][cand.coin_idx] = 0.0;
            }
        }
    }
    (res, ml_time_ms, oos_bars)
}

fn verify_pertick_rust(
    cfg: &ScalpCfg,
    tick_syms: &[String],
    all_aligned: &[Vec<MlBar>],
    hm_all: &[Vec<f64>],
    warm_bars: &[Vec<MlBar>],
    ticks_by_coin: &[Vec<AggTick>],
    btc_r5: &BTreeMap<i64, f64>,
    btc_r15: &BTreeMap<i64, f64>,
    tick_start_ms: i64,
    now_ms: i64,
) {
    // Build all candidate training samples strictly from closed bars with timestamp
    let mut raw_samples: Vec<(i64, Vec<f64>, f64, f64)> = Vec::new();
    for (ci, bars) in all_aligned.iter().enumerate() {
        let mut anc = bars[0].c;
        for i in 125..bars.len().saturating_sub(cfg.max_hold + 2) {
            let vv = bars[i].step_vv;
            if vv > 0.0 && (bars[i].c - anc).abs() > vv {
                let raw_sd = if bars[i].c > anc { 1 } else { -1 };
                anc = bars[i].c;
                let sd = raw_sd * cfg.dir_mult;
                let hm_r = hm_all.get(ci).and_then(|v| v.get(i)).copied().unwrap_or(0.5);
                let ts = bars[i].ts_sec;
                let r5 = btc_r5.range(..=ts).next_back().map_or(0.0, |(_, &v)| v);
                let r15 = btc_r15.range(..=ts).next_back().map_or(0.0, |(_, &v)| v);
                if let (Some(fv), Some(y)) = (
                    extract_scalp_features(bars, i, sd, hm_r, r5, r15, None),
                    sim_bar_scalp(bars, i, vv, sd, cfg),
                ) {
                    raw_samples.push((ts * 1000, fv.to_vec(), y, if y > 0.0 { 1.0 } else { 0.0 }));
                }
            }
        }
    }
    raw_samples.sort_by_key(|x| x.0);

    // Precompute causal rolling (Ridge, GBDT) snapshots every retrain_bars minutes across [tick_start_ms .. now_ms]
    let step_ms = (cfg.retrain_bars.max(10) as i64) * 60_000;
    let settle_ms = ((cfg.max_hold + 2) as i64) * 60_000;
    let lookback_ms = (cfg.lookback_bars as i64) * 60_000;
    let mut snapshots: Vec<(i64, RidgeModel, GbdtClassifier, usize)> = Vec::new();
    let mut snap_t = tick_start_ms;
    while snap_t <= now_ms {
        let cutoff = snap_t - settle_ms;
        let min_t = snap_t - lookback_ms;
        let mut xs = Vec::new();
        let mut y_ret = Vec::new();
        let mut y_win = Vec::new();
        for (t, fv, y, yw) in raw_samples.iter().rev() {
            if *t <= cutoff {
                if *t < min_t && xs.len() >= 40 {
                    break;
                }
                xs.push(fv.clone());
                y_ret.push(*y);
                y_win.push(*yw);
                if xs.len() >= 1500 {
                    break;
                }
            }
        }
        if xs.len() >= 30 {
            let n_tr = xs.len();
            snapshots.push((
                snap_t,
                RidgeModel::fit(&xs, &y_ret, 0.30),
                GbdtClassifier::fit(&xs, &y_win, 30, 0.08, 12),
                n_tr,
            ));
        }
        snap_t += step_ms;
    }
    if snapshots.is_empty() {
        return;
    }
    let avg_trn: usize = snapshots.iter().map(|s| s.3).sum::<usize>() / snapshots.len();

    let mut out = [Vec::new(), Vec::new(), Vec::new(), Vec::new()]; // NoML, Dual, Ridge, GBDT
    let mut total_ticks = 0usize;

    for (ci, _sym) in tick_syms.iter().enumerate() {
        let mut bs = warm_bars[ci].clone();
        let mut anc = bs[0].c;
        for b in &bs {
            if b.step_vv > 0.0 && (b.c - anc).abs() > b.step_vv {
                anc = b.c;
            }
        }
        // Maintain Wilder RMA(100) for step_vv identically to parse_klines_to_ml_bars
        let mut rma = if let Some(last) = bs.last() {
            if last.step_vv > 0.0 { last.step_vv / 2.0 } else { 0.0 }
        } else { 0.0 };
        let mut prev_c = bs.last().map_or(0.0, |b| b.c);

        let mut cur_k: Option<i64> = None;
        let mut o = 0.0;
        let mut h = 0.0;
        let mut l = 0.0;
        let mut c = 0.0;
        let mut v = 0.0;
        let mut tbv = 0.0;
        let mut tc = 0.0;
        let mut pos: [Option<ActiveTickPos>; 4] = [None, None, None, None];

        for tk in &ticks_by_coin[ci] {
            if tk.t_ms < tick_start_ms {
                continue;
            }
            total_ticks += 1;
            for m in 0..4 {
                if let Some(p) = pos[m].as_mut() {
                    if let Some(ret) = p.on_tick(tk.t_ms, tk.px) {
                        out[m].push(ret);
                        pos[m] = None;
                    }
                }
            }
            let k = (tk.t_ms / 60_000) * 60_000;
            if cur_k.is_none() {
                cur_k = Some(k);
                o = tk.px; h = tk.px; l = tk.px; c = tk.px;
                v = tk.qty; tbv = if !tk.is_buyer_maker { tk.qty } else { 0.0 }; tc = 1.0;
            } else if Some(k) > cur_k {
                let tr = if prev_c > 0.0 {
                    (h - l).max((h - prev_c).abs()).max((l - prev_c).abs())
                } else { h - l };
                rma = if rma > 0.0 { (tr + 99.0 * rma) / 100.0 } else { tr };
                prev_c = c;
                let tbr = if v > 0.0 { (tbv / v).clamp(0.0, 1.0) } else { 0.5 };
                let vv = rma * 2.0;
                bs.push(MlBar {
                    ts_sec: cur_k.unwrap() / 1000,
                    o, h, l, c, v, tbr,
                    step_vv: vv,
                    poc: (h + l + 2.0 * c) * 0.25,
                    tick_cnt: tc,
                    vol_15s_frac: 0.25,
                    delta_15s_ratio: (tbr - 0.5) * 2.0,
                    spread_bp: 2.0,
                    ..Default::default()
                });
                let idx = bs.len() - 1;
                if vv > 0.0 && (c - anc).abs() > vv {
                    let raw_sd = if c > anc { 1 } else { -1 };
                    anc = c;
                    let sd = raw_sd * cfg.dir_mult;
                    let s_bp = (vv / c) * 10_000.0;
                    let a14_bp = (atr14_at(&bs, idx) / c) * 10_000.0;
                    if s_bp >= cfg.min_step_bp && s_bp <= cfg.max_step_bp && a14_bp <= cfg.max_atr_bp {
                        let ts = bs[idx].ts_sec;
                        let r5 = btc_r5.range(..=ts).next_back().map_or(0.0, |(_, &x)| x);
                        let r15 = btc_r15.range(..=ts).next_back().map_or(0.0, |(_, &x)| x);
                        if let Some(fv) = extract_scalp_features(&bs, idx, sd, 0.65, r5, r15, None) {
                            let snap_idx = snapshots.partition_point(|s| s.0 <= tk.t_ms).saturating_sub(1);
                            let (_, ref rm, ref gm, _) = snapshots[snap_idx];
                            let er = rm.predict(&fv);
                            let pw = gm.predict_prob(&fv);
                            let take = [
                                true,
                                pw >= cfg.p_thr && er >= cfg.r_thr,
                                er >= cfg.r_thr,
                                pw >= cfg.p_thr,
                            ];
                            for m in 0..4 {
                                if take[m] && pos[m].is_none() {
                                    pos[m] = Some(ActiveTickPos::new(sd, c, vv, cfg, tk.t_ms));
                                }
                            }
                        }
                    }
                }
                cur_k = Some(k);
                o = tk.px; h = tk.px; l = tk.px; c = tk.px;
                v = tk.qty; tbv = if !tk.is_buyer_maker { tk.qty } else { 0.0 }; tc = 1.0;
            } else {
                h = h.max(tk.px); l = l.min(tk.px); c = tk.px;
                v += tk.qty; tc += 1.0;
                if !tk.is_buyer_maker { tbv += tk.qty; }
            }
        }
    }
    println!("\n  [PER-TICK {}] (AvgTrainN={}, Retrains={}, Ticks={})", cfg.name, avg_trn, snapshots.len(), total_ticks);
    println!("    NoML      : {}", summarize(&out[0]));
    println!("    Dual-ML   : {}", summarize(&out[1]));
    println!("    RidgeOnly : {}", summarize(&out[2]));
    println!("    GbdtOnly  : {}", summarize(&out[3]));
}

#[tokio::main]
async fn main() {
    let t_all = Instant::now();
    let client = reqwest::Client::builder()
        .user_agent("vstep-ml-lab/1.0")
        .build()
        .expect("http client");

    let all_syms = fetch_top_20_coins(&client).await.expect("24hr");
    let trade_syms: Vec<String> = all_syms.iter().filter(|s| s.as_str() != "BTCUSDT").cloned().collect();
    println!("=== RUST ATR-SCALP ML LAB (ml_quant.rs asli) ===");
    println!("20-Koin Aktif: {}", trade_syms.join(", "));

    // Fetch 1 page (~1,499 bars = ~25 jam, maks 1 hari per koin!)
    let t_fetch = Instant::now();
    let mut bar_map: HashMap<String, Vec<MlBar>> = HashMap::new();
    for s in &all_syms {
        match fetch_klines_pages(&client, s, 1).await {
            Ok(bs) => {
                bar_map.insert(s.clone(), bs);
            }
            Err(e) => eprintln!("Skip {}: {}", s, e),
        }
    }
    let syms_ok: Vec<String> = trade_syms
        .into_iter()
        .filter(|s| bar_map.get(s).is_some_and(|v| v.len() >= 1400))
        .collect();
    let min_len = syms_ok.iter().map(|s| bar_map[s].len()).min().unwrap_or(0);
    let aligned: Vec<Vec<MlBar>> = syms_ok
        .iter()
        .map(|s| {
            let v = &bar_map[s];
            v[(v.len() - min_len)..].to_vec()
        })
        .collect();
    let btc_bars = &bar_map["BTCUSDT"];
    let mut btc_r5 = BTreeMap::new();
    let mut btc_r15 = BTreeMap::new();
    for i in 15..btc_bars.len() {
        if btc_bars[i - 5].c > 0.0 {
            btc_r5.insert(btc_bars[i].ts_sec, (btc_bars[i].c / btc_bars[i - 5].c - 1.0) * 10_000.0);
        }
        if btc_bars[i - 15].c > 0.0 {
            btc_r15.insert(btc_bars[i].ts_sec, (btc_bars[i].c / btc_bars[i - 15].c - 1.0) * 10_000.0);
        }
    }
    println!(
        "Fetched {} koin x {} bar 1m (~{:.1} jam, maks 1 hari) in {:.2}s",
        syms_ok.len(),
        min_len,
        min_len as f64 / 60.0,
        t_fetch.elapsed().as_secs_f64()
    );
    let hm_ranks = compute_cross_sectional_heatmap(&aligned);

    let cfgs = [
        ScalpCfg { name: "1. Asli Bot (Train ~20h, Retrain 60m, Hold 120m)",            dir_mult: 1,  tp1_sz: 0.50, tp1_m: 0.80, sl_m: 1.25, act_m: 1.30, cb_m: 0.50, clamp_roi: 0.70, min_step_bp: 35.0, max_step_bp: 130.0, max_atr_bp: 95.0,  max_hold: 120, p_thr: 0.55, r_thr: 2.0, retrain_bars: 60, lookback_bars: 1500 },
        ScalpCfg { name: "2. Adaptif 6 Jam / 30m (Asli Follow + Hold 45m)",             dir_mult: 1,  tp1_sz: 0.50, tp1_m: 0.80, sl_m: 1.25, act_m: 1.30, cb_m: 0.50, clamp_roi: 0.70, min_step_bp: 35.0, max_step_bp: 130.0, max_atr_bp: 95.0,  max_hold: 45,  p_thr: 0.55, r_thr: 2.0, retrain_bars: 30, lookback_bars: 360  },
        ScalpCfg { name: "3. Adaptif 4 Jam / 15m (Asli Follow + Hold 45m)",             dir_mult: 1,  tp1_sz: 0.50, tp1_m: 0.80, sl_m: 1.25, act_m: 1.30, cb_m: 0.50, clamp_roi: 0.70, min_step_bp: 35.0, max_step_bp: 130.0, max_atr_bp: 95.0,  max_hold: 45,  p_thr: 0.55, r_thr: 2.0, retrain_bars: 15, lookback_bars: 240  },
        ScalpCfg { name: "4. Adaptif 6 Jam / 30m + Tanpa Clamp (SL 1.25x full, 45m)",   dir_mult: 1,  tp1_sz: 0.50, tp1_m: 0.80, sl_m: 1.25, act_m: 1.30, cb_m: 0.50, clamp_roi: 0.00, min_step_bp: 35.0, max_step_bp: 130.0, max_atr_bp: 95.0,  max_hold: 45,  p_thr: 0.55, r_thr: 2.0, retrain_bars: 30, lookback_bars: 360  },
        ScalpCfg { name: "5. Adaptif 6 Jam / 30m + R:R Dibalik (TP1 1.4x, SL 1.0x)",    dir_mult: 1,  tp1_sz: 0.50, tp1_m: 1.40, sl_m: 1.00, act_m: 1.60, cb_m: 0.45, clamp_roi: 0.00, min_step_bp: 35.0, max_step_bp: 130.0, max_atr_bp: 95.0,  max_hold: 45,  p_thr: 0.52, r_thr: 0.0, retrain_bars: 30, lookback_bars: 360  },
        ScalpCfg { name: "6. Adaptif 6 Jam / 30m + FADE Step>=45bp (TP1 1.0x, SL 1.35)",dir_mult: -1, tp1_sz: 0.60, tp1_m: 1.00, sl_m: 1.35, act_m: 1.40, cb_m: 0.45, clamp_roi: 0.00, min_step_bp: 45.0, max_step_bp: 140.0, max_atr_bp: 110.0, max_hold: 45,  p_thr: 0.54, r_thr: 0.0, retrain_bars: 30, lookback_bars: 360  },
    ];

    let blk_fmt = |arr: &[(usize, f64)]| -> String {
        let mut s = String::new();
        for b in 0..4 {
            let lo = b * 180;
            let hi = (b + 1) * 180;
            let sub: Vec<f64> = arr.iter().filter(|&&(t, _)| t >= lo && t < hi).map(|&(_, y)| y).collect();
            let sm: f64 = sub.iter().sum();
            s.push_str(&format!("J{}-{}:n={}({:+.2}%) ", b * 3 + 1, b * 3 + 3, sub.len(), sm / 100.0));
        }
        s
    };

    println!("\n=== PHASE 1: PENYESUAIAN ULANG ML (12 jam OOS, breakdown per 3 jam) ===");
    for c in &cfgs {
        let (res, ml_ms, _) = eval_rolling_rust(c, &syms_ok, &aligned, &hm_ranks, &btc_r5, &btc_r15);
        let v0: Vec<f64> = res[0].iter().map(|x| x.1).collect();
        let v1: Vec<f64> = res[1].iter().map(|x| x.1).collect();
        let v2: Vec<f64> = res[2].iter().map(|x| x.1).collect();
        let v3: Vec<f64> = res[3].iter().map(|x| x.1).collect();
        println!("\n[{}] (Rust ML total retrain={:.0}ms)", c.name, ml_ms);
        println!("  NoML      : {}", summarize(&v0));
        println!("  Dual-ML   : {} | {}", summarize(&v1), blk_fmt(&res[1]));
        println!("  RidgeOnly : {}", summarize(&v2));
        println!("  GbdtOnly  : {} | {}", summarize(&v3), blk_fmt(&res[3]));
    }

    println!("\n=== PHASE 2: PER-TICK NYATA + ROLLING RETRAIN LIVE (aggTrades 180 menit, 10 Koin) ===");
    let now_ms = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64;
    let tick_start_ms = ((now_ms - 180 * 60_000) / 60_000) * 60_000;
    let tick_syms: Vec<String> = syms_ok.iter().take(10).cloned().collect();
    let mut warm_bars: Vec<Vec<MlBar>> = Vec::new();
    let mut ticks_by_coin: Vec<Vec<AggTick>> = Vec::new();
    for s in &tick_syms {
        let wb: Vec<MlBar> = bar_map[s]
            .iter()
            .filter(|b| b.ts_sec * 1000 < tick_start_ms)
            .cloned()
            .collect();
        warm_bars.push(wb);
        let tks = fetch_agg_trades(&client, s, tick_start_ms, now_ms, 50)
            .await
            .unwrap_or_default();
        println!("  Fetched {} -> {} ticks", s, tks.len());
        ticks_by_coin.push(tks);
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }

    for c in &cfgs {
        verify_pertick_rust(c, &tick_syms, &aligned, &hm_ranks, &warm_bars, &ticks_by_coin, &btc_r5, &btc_r15, tick_start_ms, now_ms);
    }
    println!("\nSelesai total Rust Lab dalam {:.2}s", t_all.elapsed().as_secs_f64());
}
