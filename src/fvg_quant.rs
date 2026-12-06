#![allow(dead_code)] // Several FVG/ER helpers are consumed incrementally across Phases 2-3

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use serde::Serialize;
use serde_json::Value;
use tokio::sync::RwLock;

use crate::state::{now_ms, AllCoinTick, BotContext};
use crate::volstep_engine::VolStepEngine;

pub const FAPI_TICKER_24HR_URL: &str = "https://fapi.binance.com/fapi/v1/ticker/24hr";

/// Population standard deviation matching `pop_stdev` in `fvg_quant.py`.
pub fn pop_stdev(values: &VecDeque<f64>) -> f64 {
    let n = values.len();
    if n == 0 {
        return 0.0;
    }
    let sum: f64 = values.iter().sum();
    let mean = sum / (n as f64);
    let var: f64 = values.iter().map(|&x| (x - mean).powi(2)).sum::<f64>() / (n as f64);
    var.sqrt()
}

#[derive(Clone, Debug, Serialize)]
pub struct FvgZone {
    pub fvg_id: u64,
    pub is_bull: bool,
    pub top: f64,
    pub bot: f64,
    pub poc_px: f64,
    pub created_bar: usize,
    pub created_time: i64,
    pub gap_z: f64,
    pub total_vol: f64,
}

#[derive(Clone, Debug)]
pub struct RetestSignal {
    pub fvg: FvgZone,
    pub age: usize,
    pub high_z: bool,
    pub poc_reject: bool,
}

#[derive(Clone, Debug)]
struct BarEntry {
    open: f64,
    high: f64,
    low: f64,
    close: f64,
    vol: f64,
    open_time: i64,
    samples: Vec<(f64, f64)>,
}

#[derive(Clone, Debug)]
pub struct FvgVolumeEngine {
    pub gap_filter: f64,
    pub bins: usize,
    pub max_active: usize,
    pub bull_gaps: VecDeque<f64>,
    pub bear_gaps: VecDeque<f64>,
    pub active_fvgs: Vec<FvgZone>,
    next_id: u64,
    bar_hist: VecDeque<BarEntry>,
    cur_live_samples: VecDeque<(f64, f64)>,
    pub last_retest_signals: Vec<RetestSignal>,
    pub last_mitigated_ids: HashSet<u64>,
}

impl FvgVolumeEngine {
    pub fn new(gap_filter: f64, bins: usize, max_active: usize) -> Self {
        Self {
            gap_filter,
            bins: bins.max(2),
            max_active: max_active.max(1),
            bull_gaps: VecDeque::with_capacity(200),
            bear_gaps: VecDeque::with_capacity(200),
            active_fvgs: Vec::new(),
            next_id: 1,
            bar_hist: VecDeque::with_capacity(4),
            cur_live_samples: VecDeque::with_capacity(1500),
            last_retest_signals: Vec::new(),
            last_mitigated_ids: HashSet::new(),
        }
    }

    pub fn record_live_sample(&mut self, price: f64, volume: f64) {
        if price > 0.0 && volume > 0.0 {
            if self.cur_live_samples.len() >= 1500 {
                self.cur_live_samples.pop_front();
            }
            self.cur_live_samples.push_back((price, volume));
        }
    }

    fn compute_poc(&self, top: f64, bot: f64, mid_bar: &BarEntry) -> (f64, f64) {
        let span = top - bot;
        if span <= 0.0 {
            return ((top + bot) * 0.5, 0.0);
        }

        let fallback: [(f64, f64); 5];
        let pts: &[(f64, f64)] = if !mid_bar.samples.is_empty() {
            &mid_bar.samples
        } else if mid_bar.vol > 0.0 {
            fallback = [
                (mid_bar.open, mid_bar.vol * 0.20),
                (mid_bar.high, mid_bar.vol * 0.15),
                (mid_bar.low, mid_bar.vol * 0.15),
                ((mid_bar.open + mid_bar.close) * 0.5, mid_bar.vol * 0.25),
                (mid_bar.close, mid_bar.vol * 0.25),
            ];
            &fallback
        } else {
            &[]
        };

        let bin_size = span / (self.bins as f64);
        let mut prof = vec![0.0_f64; self.bins];
        let mut tot_v = 0.0_f64;

        for &(px, v) in pts {
            tot_v += v;
            for (k, slot) in prof.iter_mut().enumerate() {
                let mid = bot + bin_size * (k as f64) + (bin_size * 0.5);
                if (px - mid).abs() <= bin_size {
                    *slot += v;
                }
            }
        }

        let mut max_v = 0.0_f64;
        let mut best_k = 0usize;
        for (k, &v) in prof.iter().enumerate() {
            if v > max_v {
                max_v = v;
                best_k = k;
            }
        }

        let poc_px = if max_v > 0.0 {
            bot + bin_size * (best_k as f64) + (bin_size * 0.5)
        } else {
            (top + bot) * 0.5
        };

        (poc_px, if tot_v > 0.0 { tot_v } else { mid_bar.vol })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn on_candle_closed(
        &mut self,
        open_p: f64,
        high_p: f64,
        low_p: f64,
        close_p: f64,
        volume: f64,
        bar_idx: usize,
        open_time: i64,
        mitigate_mode: &str,
        gap_filter: Option<f64>,
    ) {
        let gf = gap_filter.unwrap_or(self.gap_filter);
        let samples: Vec<(f64, f64)> = self.cur_live_samples.drain(..).collect();
        if self.bar_hist.len() >= 4 {
            self.bar_hist.pop_front();
        }
        self.bar_hist.push_back(BarEntry {
            open: open_p,
            high: high_p,
            low: low_p,
            close: close_p,
            vol: volume.max(0.0),
            open_time,
            samples,
        });

        self.last_retest_signals.clear();
        self.last_mitigated_ids.clear();

        let mut created_id: Option<u64> = None;
        let hist_len = self.bar_hist.len();
        if hist_len >= 3 {
            let b2 = self.bar_hist[hist_len - 3].clone();
            let b1 = self.bar_hist[hist_len - 2].clone();
            let h2 = b2.high;
            let l2 = b2.low;
            let h1 = b1.high;
            let l1 = b1.low;

            let bear_gap = l2 - high_p;
            let bull_gap = low_p - h2;
            if self.bear_gaps.len() >= 200 {
                self.bear_gaps.pop_front();
            }
            self.bear_gaps.push_back(bear_gap);
            if self.bull_gaps.len() >= 200 {
                self.bull_gaps.pop_front();
            }
            self.bull_gaps.push_back(bull_gap);

            let bull_sd = if self.bull_gaps.len() >= 200 {
                pop_stdev(&self.bull_gaps)
            } else {
                0.0
            };
            let bear_sd = if self.bear_gaps.len() >= 200 {
                pop_stdev(&self.bear_gaps)
            } else {
                0.0
            };
            let bull_z = if bull_sd > 0.0 { bull_gap / bull_sd } else { 0.0 };
            let bear_z = if bear_sd > 0.0 { bear_gap / bear_sd } else { 0.0 };

            if low_p > h2 && h1 > h2 && bull_z > gf {
                let (poc_px, tot_v) = self.compute_poc(low_p, h2, &b1);
                let id = self.next_id;
                self.next_id += 1;
                self.active_fvgs.push(FvgZone {
                    fvg_id: id,
                    is_bull: true,
                    top: low_p,
                    bot: h2,
                    poc_px,
                    created_bar: bar_idx,
                    created_time: open_time,
                    gap_z: bull_z,
                    total_vol: tot_v,
                });
                created_id = Some(id);
            }

            if high_p < l2 && l1 < l2 && bear_z > gf {
                let (poc_px, tot_v) = self.compute_poc(l2, high_p, &b1);
                let id = self.next_id;
                self.next_id += 1;
                self.active_fvgs.push(FvgZone {
                    fvg_id: id,
                    is_bull: false,
                    top: l2,
                    bot: high_p,
                    poc_px,
                    created_bar: bar_idx,
                    created_time: open_time,
                    gap_z: bear_z,
                    total_vol: tot_v,
                });
                created_id = Some(id);
            }
        }

        while self.active_fvgs.len() > self.max_active {
            let old = self.active_fvgs.remove(0);
            self.last_mitigated_ids.insert(old.fvg_id);
        }

        let is_wick_mode = mitigate_mode.eq_ignore_ascii_case("realtime_wick");
        let mut surviving = Vec::with_capacity(self.active_fvgs.len());
        for f in self.active_fvgs.drain(..) {
            if Some(f.fvg_id) == created_id {
                surviving.push(f);
                continue;
            }

            let mitigated = if f.is_bull {
                if is_wick_mode { low_p < f.bot } else { close_p < f.bot }
            } else if is_wick_mode {
                high_p > f.top
            } else {
                close_p > f.top
            };

            if mitigated {
                self.last_mitigated_ids.insert(f.fvg_id);
                continue;
            }

            let touched = low_p <= f.top && high_p >= f.bot;
            if touched {
                let age = bar_idx.saturating_sub(f.created_bar);
                let poc_reject = if low_p <= f.poc_px && f.poc_px <= high_p {
                    if f.is_bull { close_p > f.poc_px } else { close_p < f.poc_px }
                } else {
                    false
                };
                self.last_retest_signals.push(RetestSignal {
                    fvg: f.clone(),
                    age,
                    high_z: f.gap_z >= 1.5,
                    poc_reject,
                });
            }
            surviving.push(f);
        }
        self.active_fvgs = surviving;
    }

    pub fn active_counts(&self) -> (usize, usize) {
        let mut bull = 0usize;
        let mut bear = 0usize;
        for f in &self.active_fvgs {
            if f.is_bull {
                bull += 1;
            } else {
                bear += 1;
            }
        }
        (bull, bear)
    }

    pub fn count_recent_cluster(&self, is_bull: bool, cur_bar: usize, window_bars: usize) -> usize {
        self.active_fvgs
            .iter()
            .filter(|f| f.is_bull == is_bull && cur_bar.saturating_sub(f.created_bar) <= window_bars)
            .count()
    }

    pub fn has_recent_fvg(&self, is_bull: bool, cur_bar: usize, max_age: usize) -> Option<FvgZone> {
        self.active_fvgs
            .iter()
            .rev()
            .find(|f| f.is_bull == is_bull && cur_bar.saturating_sub(f.created_bar) <= max_age)
            .cloned()
    }

    pub fn nearest_opposite_fvg(&self, side: i32, price: f64) -> Option<FvgZone> {
        if side == 1 {
            self.active_fvgs
                .iter()
                .filter(|f| !f.is_bull && f.top >= price)
                .min_by(|a, b| a.bot.total_cmp(&b.bot))
                .cloned()
        } else {
            self.active_fvgs
                .iter()
                .filter(|f| f.is_bull && f.bot <= price)
                .max_by(|a, b| a.top.total_cmp(&b.top))
                .cloned()
        }
    }

    pub fn is_id_active(&self, fvg_id: u64) -> bool {
        if fvg_id == 0 {
            return false;
        }
        self.active_fvgs.iter().any(|f| f.fvg_id == fvg_id)
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct FvgEvalResult {
    pub regime: String,
    pub regime_dir: i32,
    pub up_score: i32,
    pub down_score: i32,
    pub top_score: i32,
    pub step_pct: f64,
    pub count_steps: usize,
    pub net_move_pct: f64,
    pub efficiency: f64,
    pub bull_fvgs: usize,
    pub bear_fvgs: usize,
    pub skip_reason: Option<String>,
    pub passed: bool,
    pub rank_score: f64,
}

fn format_compact_float(v: f64) -> String {
    let s = format!("{}", v);
    s
}

pub fn evaluate_fvg_er_coin(
    eng: &VolStepEngine,
    price: Option<f64>,
    min_step_pct: f64,
    regime_bars: usize,
) -> FvgEvalResult {
    let px = price
        .filter(|&p| p > 0.0)
        .or(eng.live_close)
        .or(eng.confirmed_sr)
        .unwrap_or(0.0);
    let vol_val = eng.confirmed_vol_value.or(eng.live_vol_value).unwrap_or(0.0);
    let step_pct = if px > 0.0 && vol_val > 0.0 {
        (vol_val / px) * 100.0
    } else {
        0.0
    };

    let cur_bar = eng.closed_bars_count;
    let win_start = cur_bar.saturating_sub(regime_bars.max(1));
    let win_steps: Vec<_> = eng
        .sr_step_history
        .iter()
        .filter(|e| e.bar >= win_start)
        .collect();
    let count_steps = win_steps.len();
    let gross_move_pct: f64 = win_steps.iter().map(|e| e.pct.abs()).sum();

    let sr_now = eng.confirmed_sr.unwrap_or(if px > 0.0 { px } else { 1.0 });
    let prior_last = eng
        .sr_step_history
        .iter()
        .filter(|e| e.bar < win_start)
        .next_back();
    let sr_ago = if let Some(ev) = prior_last {
        ev.level
    } else if let Some(first) = win_steps.first() {
        first.prev_level.filter(|&p| p != 0.0).unwrap_or(sr_now)
    } else {
        sr_now
    };

    let net_move_pct = if sr_ago > 0.0 {
        (sr_now - sr_ago) / sr_ago * 100.0
    } else {
        0.0
    };
    let efficiency = if gross_move_pct > 0.0 {
        (net_move_pct.abs() / gross_move_pct).min(1.0)
    } else if net_move_pct.abs() > 0.0 {
        1.0
    } else {
        0.0
    };

    let (bull_cnt, bear_cnt) = eng.fvg_engine.active_counts();

    let mut skip_reason: Option<String> = None;
    if step_pct < min_step_pct {
        skip_reason = Some(format!(
            "STEP SEMPIT ({:.2}% < {}%)",
            step_pct,
            format_compact_float(min_step_pct)
        ));
    } else if count_steps >= 3 && efficiency < 0.25 && bull_cnt.abs_diff(bear_cnt) < 2 {
        skip_reason = Some(format!(
            "CHOPPY (Steps {}, Eff {:.2}, FVG {}B/{}S)",
            count_steps, efficiency, bull_cnt, bear_cnt
        ));
    }

    let mut up_score = 0_i32;
    let mut down_score = 0_i32;
    if net_move_pct > 0.0 {
        up_score += 1;
    } else if net_move_pct < 0.0 {
        down_score += 1;
    }

    if let Some(sr) = eng.confirmed_sr {
        if px > 0.0 {
            if px > sr {
                up_score += 1;
            } else if px < sr {
                down_score += 1;
            }
        }
    }

    if bull_cnt > bear_cnt {
        up_score += 1;
    } else if bear_cnt > bull_cnt {
        down_score += 1;
    }

    let (regime, regime_dir, top_score) = if up_score >= 2 && up_score > down_score {
        ("UP".to_string(), 1, up_score)
    } else if down_score >= 2 && down_score > up_score {
        ("DOWN".to_string(), -1, down_score)
    } else {
        let ts = up_score.max(down_score);
        if skip_reason.is_none() {
            skip_reason = Some(format!("MIXED ({}U/{}D)", up_score, down_score));
        }
        ("MIXED".to_string(), 0, ts)
    };

    let is_clean = skip_reason.is_none() && regime_dir != 0;
    let fvg_imbalance = bull_cnt.abs_diff(bear_cnt) as f64;
    let raw_rank = (if is_clean { 1000.0 } else { 0.0 })
        + (if top_score == 3 { 200.0 } else { 0.0 })
        + step_pct.min(10.0) * 15.0
        + fvg_imbalance * 8.0
        + efficiency * 40.0;
    let rank_score = (raw_rank * 10.0).round() / 10.0;

    FvgEvalResult {
        regime,
        regime_dir,
        up_score,
        down_score,
        top_score,
        step_pct,
        count_steps,
        net_move_pct,
        efficiency,
        bull_fvgs: bull_cnt,
        bear_fvgs: bear_cnt,
        skip_reason,
        passed: is_clean,
        rank_score,
    }
}

#[allow(clippy::too_many_arguments)]
pub fn detect_fvg_er_entry_signal(
    eng: &VolStepEngine,
    eval_res: &FvgEvalResult,
    is_step: bool,
    step_dir: i32,
    close_p: f64,
    _high_p: f64,
    _low_p: f64,
    signal_tier: &str,
    allow_retest: bool,
    retest_max_age: usize,
    allow_sr_inside_opp: bool,
    traded_fvg_ids: &HashSet<u64>,
) -> (Option<&'static str>, Option<FvgZone>) {
    if !eval_res.passed {
        return (None, None);
    }
    let reg_dir = eval_res.regime_dir;
    if reg_dir != 1 && reg_dir != -1 {
        return (None, None);
    }

    let is_bull_reg = reg_dir == 1;
    let fvg_eng = &eng.fvg_engine;
    let cur_bar = eng.closed_bars_count;
    let tier_a_only = signal_tier.eq_ignore_ascii_case("tier_a_plus");

    if is_step && step_dir == reg_dir {
        let cluster_cnt = fvg_eng.count_recent_cluster(is_bull_reg, cur_bar, 15);
        let recent_fvg = fvg_eng.has_recent_fvg(is_bull_reg, cur_bar, 25);
        if cluster_cnt >= 2 {
            return (Some("FVG_STACK_CLUSTER"), recent_fvg);
        }

        let flow = eng.get_agg_flow(15.0);
        let fav_pct = if is_bull_reg { flow.buy_pct } else { flow.sell_pct };
        if flow.trades >= 6 && flow.total_vol >= 1500.0 {
            if let Some(pct) = fav_pct {
                if pct >= 75.0 {
                    return (Some("ER_DOMINANCE_STRONG"), recent_fvg);
                }
            }
        }

        if !tier_a_only {
            if let Some(fz) = recent_fvg {
                return (Some("FVG_FOLLOWED_SR"), Some(fz));
            }
        }
    }

    if allow_retest && !fvg_eng.last_retest_signals.is_empty() {
        for rt in fvg_eng.last_retest_signals.iter().rev() {
            let fz = &rt.fvg;
            if fz.is_bull != is_bull_reg || traded_fvg_ids.contains(&fz.fvg_id) {
                continue;
            }
            let age = rt.age;
            if rt.high_z && age <= 15 {
                return (Some("HIGH_Z_FVG_RETEST"), Some(fz.clone()));
            }
            if rt.poc_reject && age <= retest_max_age.max(15) {
                return (Some("POC_REJECTION_RETEST"), Some(fz.clone()));
            }
            if !tier_a_only && age <= retest_max_age {
                return (Some("RETEST_SURVIVE_BAR"), Some(fz.clone()));
            }
        }
    }

    if !tier_a_only && allow_sr_inside_opp && is_step && step_dir == -reg_dir {
        for fz in fvg_eng.active_fvgs.iter().rev() {
            if fz.is_bull == is_bull_reg
                && !traded_fvg_ids.contains(&fz.fvg_id)
                && close_p >= fz.bot
                && close_p <= fz.top
            {
                return (Some("SR_INSIDE_OPP_FVG"), Some(fz.clone()));
            }
        }
    }

    (None, None)
}

#[derive(Clone, Debug, Serialize)]
pub struct FvgCandidateRow {
    pub symbol: String,
    pub quote_vol_m: f64,
    pub chg_pct: f64,
    pub last_price: f64,
}

fn parse_f64_field(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::String(s)) => s.parse::<f64>().unwrap_or(0.0),
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        _ => 0.0,
    }
}

pub async fn scan_fvg_er_candidates(
    http: &reqwest::Client,
    source: &str,
    min_vol_m: f64,
    min_chg_pct: f64,
    limit: usize,
    manual_symbols: &[String],
    exclude_symbols: &HashSet<String>,
) -> Vec<FvgCandidateRow> {
    let excl: HashSet<String> = exclude_symbols
        .iter()
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty())
        .collect();
    let src = source.trim().to_ascii_lowercase();
    let src = if src.is_empty() {
        "top_gainers_losers".to_string()
    } else {
        src
    };
    let lim = limit.clamp(1, 40);

    if src == "manual" {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for s in manual_symbols {
            let mut su = s.trim().to_ascii_uppercase();
            if su.is_empty() {
                continue;
            }
            if !(su.ends_with("USDT") || su.ends_with("USDC") || su.ends_with("BUSD")) {
                su.push_str("USDT");
            }
            if !excl.contains(&su) && seen.insert(su.clone()) {
                out.push(FvgCandidateRow {
                    symbol: su,
                    quote_vol_m: 0.0,
                    chg_pct: 0.0,
                    last_price: 0.0,
                });
            }
        }
        if out.is_empty() {
            out.push(FvgCandidateRow {
                symbol: "BTCUSDT".into(),
                quote_vol_m: 0.0,
                chg_pct: 0.0,
                last_price: 0.0,
            });
        }
        return out;
    }

    let Ok(resp) = http
        .get(FAPI_TICKER_24HR_URL)
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
    else {
        return Vec::new();
    };
    if !resp.status().is_success() {
        return Vec::new();
    }
    let Ok(Value::Array(items)) = resp.json::<Value>().await else {
        return Vec::new();
    };

    let min_vol_usd = min_vol_m.max(0.0) * 1_000_000.0;
    let min_chg = min_chg_pct.max(0.0);

    struct RawTicker {
        symbol: String,
        qvol: f64,
        quote_vol_m: f64,
        chg_pct: f64,
        last_price: f64,
    }

    let mut usdt: Vec<RawTicker> = Vec::new();
    for item in items {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let sym = obj
            .get("symbol")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_ascii_uppercase();
        if !sym.ends_with("USDT") || excl.contains(&sym) {
            continue;
        }
        if sym.starts_with("USDC")
            || sym.starts_with("FDUSD")
            || sym.starts_with("TUSD")
            || sym.starts_with("EUR")
            || sym.starts_with("BUSD")
        {
            continue;
        }
        let qvol = parse_f64_field(obj.get("quoteVolume"));
        let chg = parse_f64_field(obj.get("priceChangePercent"));
        let last_px = parse_f64_field(obj.get("lastPrice"));
        if qvol < min_vol_usd {
            continue;
        }
        if src != "all_liquid" && chg.abs() < min_chg {
            continue;
        }
        usdt.push(RawTicker {
            symbol: sym,
            qvol,
            quote_vol_m: (qvol / 100_000.0).round() / 10.0,
            chg_pct: (chg * 100.0).round() / 100.0,
            last_price: last_px,
        });
    }

    if usdt.is_empty() {
        return Vec::new();
    }

    let to_row = |r: &RawTicker| FvgCandidateRow {
        symbol: r.symbol.clone(),
        quote_vol_m: r.quote_vol_m,
        chg_pct: r.chg_pct,
        last_price: r.last_price,
    };

    match src.as_str() {
        "top_gainers" => {
            usdt.sort_by(|a, b| b.chg_pct.total_cmp(&a.chg_pct));
            usdt.iter().take(lim).map(to_row).collect()
        }
        "top_losers" => {
            usdt.sort_by(|a, b| a.chg_pct.total_cmp(&b.chg_pct));
            usdt.iter().take(lim).map(to_row).collect()
        }
        "all_liquid" => {
            usdt.sort_by(|a, b| {
                let sa = a.chg_pct.abs() * a.qvol.max(10.0).log10();
                let sb = b.chg_pct.abs() * b.qvol.max(10.0).log10();
                sb.total_cmp(&sa)
            });
            usdt.iter().take(lim).map(to_row).collect()
        }
        _ => {
            usdt.sort_by(|a, b| b.chg_pct.total_cmp(&a.chg_pct));
            let half = (lim / 2).max(1);
            let mut combined = Vec::new();
            let mut seen = HashSet::new();
            for r in usdt.iter().take(half) {
                if seen.insert(r.symbol.clone()) {
                    combined.push(to_row(r));
                }
            }
            let tail_cnt = lim.saturating_sub(half).max(1);
            for r in usdt.iter().rev().take(tail_cnt) {
                if seen.insert(r.symbol.clone()) {
                    combined.push(to_row(r));
                }
            }
            combined
        }
    }
}

pub async fn scan_top_symbols(
    http: &reqwest::Client,
    mode: &str,
    limit: usize,
) -> Vec<String> {
    scan_top_symbols_with_filter(http, mode, limit, 3_000_000.0, None).await
}

pub async fn scan_top_symbols_with_filter(
    http: &reqwest::Client,
    mode: &str,
    limit: usize,
    min_vol_usd: f64,
    banned: Option<&HashSet<String>>,
) -> Vec<String> {
    let lim = limit.max(1);
    let Ok(resp) = http
        .get(FAPI_TICKER_24HR_URL)
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
    else {
        return Vec::new();
    };
    if !resp.status().is_success() {
        return Vec::new();
    }
    let Ok(Value::Array(items)) = resp.json::<Value>().await else {
        return Vec::new();
    };

    let mut usdt: Vec<(String, f64)> = items
        .into_iter()
        .filter_map(|item| {
            let obj = item.as_object()?;
            let sym = obj.get("symbol")?.as_str()?.to_string();
            if !is_valid_usdt_futures_sym(&sym) {
                return None;
            }
            if banned.is_some_and(|b| b.contains(&sym)) {
                return None;
            }
            let qvol = parse_f64_field(obj.get("quoteVolume"));
            if qvol < min_vol_usd.max(0.0) {
                return None;
            }
            let chg = parse_f64_field(obj.get("priceChangePercent"));
            Some((sym, chg))
        })
        .collect();

    if usdt.is_empty() {
        return Vec::new();
    }

    usdt.sort_by(|a, b| b.1.total_cmp(&a.1));
    match mode {
        "top_gainers" => usdt.into_iter().take(lim).map(|x| x.0).collect(),
        "top_losers" => {
            let skip = usdt.len().saturating_sub(lim);
            usdt.into_iter().skip(skip).map(|x| x.0).collect()
        }
        "top_gainers_losers" => {
            let half = (lim / 2).max(1);
            let mut out = Vec::new();
            let mut seen = HashSet::new();
            for (sym, _) in usdt.iter().take(half) {
                if seen.insert(sym.clone()) {
                    out.push(sym.clone());
                }
            }
            let skip = usdt.len().saturating_sub(half);
            for (sym, _) in usdt.iter().skip(skip) {
                if seen.insert(sym.clone()) {
                    out.push(sym.clone());
                }
            }
            out
        }
        _ => Vec::new(),
    }
}

pub fn is_valid_usdt_futures_sym(sym: &str) -> bool {
    sym.ends_with("USDT")
        && !(sym.starts_with("USDC")
            || sym.starts_with("FDUSD")
            || sym.starts_with("TUSD")
            || sym.starts_with("EUR")
            || sym.starts_with("BUSD"))
}

/// Zero-REST-weight All-Coin shortlist ranked by live 15m volume/trade burst, liquidation flow, and directional move.
pub fn rank_all_coin_shortlist(
    all_ticks: &HashMap<String, AllCoinTick>,
    now_ts_ms: i64,
    min_vol_m: f64,
    limit: usize,
) -> Vec<String> {
    let min_qv = min_vol_m.max(1.0) * 1_000_000.0;
    let mut scored: Vec<(String, f64)> = all_ticks
        .iter()
        .filter_map(|(sym, t)| {
            if !is_valid_usdt_futures_sym(sym) || t.qvol_24h < min_qv || t.last_px <= 0.0 {
                return None;
            }
            let (px_15m_pct, vol_burst, liq_5m) = t.burst_15m_metrics(now_ts_ms);
            let burst_sc = (1.0 + vol_burst).ln() * 0.40;
            let mom_sc = (px_15m_pct.min(10.0) / 3.0) * 0.25;
            let liq_sc = (1.0 + liq_5m / 10_000.0).ln().min(4.0) * 0.20;
            let chg_sc = (t.chg_24h_pct.abs().min(40.0) / 40.0) * 0.15;
            let vol_tie = (t.qvol_24h / 500_000_000.0).min(0.05);
            Some((sym.clone(), burst_sc + mom_sc + liq_sc + chg_sc + vol_tie))
        })
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    scored.into_iter().take(limit.max(1)).map(|x| x.0).collect()
}

/// Seeds `all_coin_ticks` once from `ticker/24hr` (40 REST weight) when the WS stream has not yet populated ticks.
pub async fn scan_all_coin_shortlist_with_rest_fallback(
    http: &reqwest::Client,
    ctx: &Arc<RwLock<BotContext>>,
    min_vol_m: f64,
    limit: usize,
) -> Vec<String> {
    let ts_now = now_ms();
    {
        let c = ctx.read().await;
        if c.all_coin_ticks.len() >= 40 {
            let ranked = rank_all_coin_shortlist(&c.all_coin_ticks, ts_now, min_vol_m, limit);
            if !ranked.is_empty() {
                return ranked;
            }
        }
    }
    let Ok(resp) = http
        .get(FAPI_TICKER_24HR_URL)
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
    else {
        return Vec::new();
    };
    if let Some(w) = resp
        .headers()
        .get("x-mbx-used-weight-1m")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u32>().ok())
    {
        ctx.write().await.used_weight_1m = w;
    }
    if !resp.status().is_success() {
        return Vec::new();
    }
    let Ok(Value::Array(items)) = resp.json::<Value>().await else {
        return Vec::new();
    };
    let mut c = ctx.write().await;
    let seed_ts = now_ms();
    for item in items {
        let Some(obj) = item.as_object() else { continue; };
        let sym = obj.get("symbol").and_then(|v| v.as_str()).unwrap_or("");
        if !is_valid_usdt_futures_sym(sym) {
            continue;
        }
        let px = parse_f64_field(obj.get("lastPrice"));
        let qv = parse_f64_field(obj.get("quoteVolume"));
        let chg = parse_f64_field(obj.get("priceChangePercent"));
        let tr = obj.get("count").and_then(|v| v.as_u64()).unwrap_or(0);
        if px > 0.0 && qv > 0.0 {
            c.all_coin_ticks
                .entry(sym.to_string())
                .or_default()
                .record_ws_tick(sym, seed_ts, px, qv, chg, tr);
        }
    }
    rank_all_coin_shortlist(&c.all_coin_ticks, seed_ts, min_vol_m, limit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_fvg_detection_poc_and_mitigation() {
        let mut fe = FvgVolumeEngine::new(0.5, 15, 10);
        for i in 0..205 {
            let base = 100.0 + (i as f64) * 0.05;
            fe.on_candle_closed(base, base + 0.3, base - 0.3, base + 0.05, 5000.0, i + 1, (i as i64) * 300_000, "candle_close", None);
        }
        // Record live samples inside mid bar before clean bull gap
        let h2 = 100.0 + 204.0 * 0.05 + 0.3;
        fe.on_candle_closed(h2 - 0.1, h2 + 3.0, h2 - 0.2, h2 + 2.8, 25000.0, 206, 206 * 300_000, "candle_close", None);
        fe.record_live_sample(h2 + 1.0, 9000.0);
        // Candle[0]: low strictly above candle[2].high
        fe.on_candle_closed(h2 + 2.5, h2 + 3.8, h2 + 2.2, h2 + 3.5, 18000.0, 207, 207 * 300_000, "candle_close", None);

        assert_eq!(fe.active_fvgs.len(), 1);
        let z = fe.active_fvgs[0].clone();
        assert!(z.is_bull);
        assert!(z.poc_px >= z.bot && z.poc_px <= z.top);
        assert!(z.gap_z > 0.5);

        // Retest into zone without closing below bot (should survive in candle_close mode)
        let mid = (z.bot + z.top) * 0.5;
        fe.on_candle_closed(z.top + 0.2, z.top + 0.4, mid, z.poc_px + 0.1, 8000.0, 208, 208 * 300_000, "candle_close", None);
        assert_eq!(fe.active_fvgs.len(), 1);
        assert_eq!(fe.last_retest_signals.len(), 1);

        // Wick dip below bot survives candle_close, mitigated in realtime_wick
        fe.on_candle_closed(mid, z.top, z.bot - 0.1, z.bot + 0.05, 4000.0, 209, 209 * 300_000, "candle_close", None);
        assert_eq!(fe.active_fvgs.len(), 1);
        fe.on_candle_closed(mid, z.top, z.bot - 0.1, z.bot + 0.05, 4000.0, 210, 210 * 300_000, "realtime_wick", None);
        assert!(fe.active_fvgs.is_empty());
        assert!(fe.last_mitigated_ids.contains(&z.fvg_id));
    }

    #[test]
    fn test_all_coin_shortlist_ranking_prefers_active_burst() {
        let mut ticks = HashMap::new();
        let t0 = 1_700_000_000_000_i64;
        let t1 = t0 + 300_000;

        // Coin A: high 15m momentum + volume burst + liq
        let mut a = AllCoinTick::default();
        a.record_ws_tick("SOLUSDT", t0, 100.0, 80_000_000.0, 4.0, 100_000);
        a.record_ws_tick("SOLUSDT", t1, 104.5, 85_000_000.0, 8.5, 115_000);
        a.record_liq("SOLUSDT", t1, 250_000.0);
        ticks.insert("SOLUSDT".into(), a);

        // Coin B: flat right now despite earlier 24h move
        let mut b = AllCoinTick::default();
        b.record_ws_tick("OLDUSDT", t0, 10.0, 20_000_000.0, 9.0, 40_000);
        b.record_ws_tick("OLDUSDT", t1, 10.0, 20_020_000.0, 9.0, 40_050);
        ticks.insert("OLDUSDT".into(), b);

        // Coin C: below min $12M volume -> filtered out
        let mut c = AllCoinTick::default();
        c.record_ws_tick("THINUSDT", t1, 1.0, 3_000_000.0, 30.0, 5_000);
        ticks.insert("THINUSDT".into(), c);

        let ranked = rank_all_coin_shortlist(&ticks, t1, 12.0, 10);
        assert_eq!(ranked, vec!["SOLUSDT".to_string(), "OLDUSDT".to_string()]);
    }
}
