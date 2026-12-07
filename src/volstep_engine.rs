#![allow(dead_code)] // Live streaming hooks & AutoQuant signals are wired in Phase 3

use std::collections::VecDeque;

use serde::Serialize;
use serde_json::Value;

use crate::fvg_quant::FvgVolumeEngine;
use crate::ml_quant::MlBar;
use crate::state::{interval_ms, now_ms};

#[derive(Clone, Debug)]
pub struct StepEpisode {
    pub dir: i32,
    pub entry: f64,
    pub max_fav: f64,
    pub max_adv: f64,
    pub bars: usize,
}

#[derive(Clone, Debug)]
pub struct SrStepRecord {
    pub bar: usize,
    pub dir: i32,
    pub level: f64,
    pub prev_level: Option<f64>,
    pub pct: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct AggFlowStats {
    pub buy_vol: f64,
    pub sell_vol: f64,
    pub total_vol: f64,
    pub buy_pct: Option<f64>,
    pub sell_pct: Option<f64>,
    pub trades: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct StepProfile {
    pub cycles: usize,
    pub vol_pct: f64,
    pub mfe_p25: f64,
    pub mfe_p50: f64,
    pub mfe_p75: f64,
    pub mfe_p90: f64,
    pub mae_p50: f64,
    pub mae_p80: f64,
    pub win_mae_p85: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct QuantAnalysis {
    pub cycles: usize,
    pub vol_pct: f64,
    pub p50: f64,
    pub p75: f64,
    pub p90: f64,
    pub mae_p50: f64,
    pub mae_p80: f64,
    pub win_mae_p85: f64,
    pub up_dist_pct: Option<f64>,
    pub dn_dist_pct: Option<f64>,
    pub corridor_pct: Option<f64>,
    pub fibo_sl_pct: f64,
    pub gate_pct: f64,
    pub fibo_1618_pct: f64,
    pub fibo_2618_pct: f64,
    pub fibo_3618_pct: f64,
    pub agg_buy_pct: Option<f64>,
    pub agg_sell_pct: Option<f64>,
    pub agg_vol_usdt: f64,
    pub fibo_1618_px: Option<f64>,
    pub fibo_2618_px: Option<f64>,
    pub fibo_3618_px: Option<f64>,
    pub fibo_sl_px: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct QuantV2Signals {
    pub dominant_dir: i32,
    pub bias_label: String,
    pub score: f64,
    pub net_pct: f64,
    pub range_pos: f64,
    pub sr_trend: i32,
    pub base_bar_vol: f64,
    pub vol_ratio: f64,
    pub last_vol_ratio: f64,
    pub up_vol_pct: f64,
    pub adapt_min_vol: f64,
    pub flow15: AggFlowStats,
    pub flow45: AggFlowStats,
    pub oi_delta: Option<f64>,
    pub live_dwell_sec: f64,
}

#[derive(Clone, Debug)]
pub struct VolStepEngine {
    pub symbol: String,
    pub line_mode: String,
    pub vol_type: String,
    pub length: usize,
    pub vol_mult: f64,
    pub interval: String,
    pub tr_len: usize,
    pub base_mult: f64,
    pub er_len: usize,
    pub chop_buffer: f64,

    closed_closes_max: usize,
    pub closed_closes: VecDeque<f64>,
    tr_warmup: Vec<f64>,
    pub confirmed_rma: Option<f64>,
    pub prev_closed_close: Option<f64>,
    pub closed_bars_count: usize,
    pub last_closed_open_time: i64,
    pub last_reconcile_ts: f64,

    pub ema_tr: Option<f64>,
    pub eff_ratio: f64,
    pub adapt_mult: f64,

    pub price_decimals: usize,

    pub confirmed_sr: Option<f64>,
    pub cur_level: Option<f64>,
    pub prev_level: Option<f64>,
    pub cur_pct: Option<f64>,
    pub cur_dir: Option<String>,
    pub confirmed_vol_value: Option<f64>,

    pub live_open: Option<f64>,
    pub live_high: Option<f64>,
    pub live_low: Option<f64>,
    pub live_close: Option<f64>,
    pub tick_dir: i32,
    pub candle_open_time: i64,
    pub candle_close_time: i64,

    pub live_vol_value: Option<f64>,
    pub next_sr_active: bool,
    pub next_sr_dir: Option<String>,
    pub next_sr_price: Option<f64>,
    pub next_sr_pct: Option<f64>,

    pub step_triggered: bool,
    pub step_direction: i32,

    pub step_episodes: VecDeque<StepEpisode>,
    cur_ep: Option<StepEpisode>,
    pub swing_high: Option<f64>,
    pub swing_low: Option<f64>,
    agg_trades: VecDeque<(i64, f64, bool)>,
    step_profile_cache: Option<StepProfile>,
    pub closed_qvols: VecDeque<f64>,
    pub closed_up_flags: VecDeque<i32>,
    pub confirmed_sr_history: VecDeque<(i32, f64, f64)>,
    pub live_sr_dir_since_ms: Option<i64>,
    pub live_sr_last_dir: Option<String>,

    pub fvg_gap_filter: f64,
    pub fvg_mitigate_mode: String,
    pub fvg_engine: FvgVolumeEngine,
    pub sr_step_history: VecDeque<SrStepRecord>,
    pub closed_ml_bars: VecDeque<MlBar>,
    pub ml_consec_dir: i32,
    pub ml_consec_cnt: i32,
    pub ml_last_step_bar: usize,
    pub ml_last_step_jump_vv: f64,
    pub ml_last_step_dur: usize,
    cur_bar_ticks: usize,
    cur_bar_pv_sum: f64,
    cur_bar_q_sum: f64,
    last_tick_px: Option<f64>,
    last_tick_is_buy: Option<bool>,
    cur_bar_spread_bps: Vec<f64>,
    pub last_spread_bp: f64,
    cur_bar_liq_buy_usd: f64,
    cur_bar_liq_sell_usd: f64,
}

impl VolStepEngine {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        symbol: &str,
        line_mode: &str,
        vol_type: &str,
        length: usize,
        vol_mult: f64,
        interval: &str,
        tr_len: usize,
        base_mult: f64,
        er_len: usize,
        chop_buffer: f64,
    ) -> Self {
        let closed_closes_max = length.max(er_len + 50).max(500);
        Self {
            symbol: symbol.to_ascii_uppercase(),
            line_mode: line_mode.to_string(),
            vol_type: vol_type.to_string(),
            length,
            vol_mult,
            interval: interval.to_ascii_lowercase(),
            tr_len,
            base_mult,
            er_len,
            chop_buffer,

            closed_closes_max,
            closed_closes: VecDeque::with_capacity(closed_closes_max),
            tr_warmup: Vec::with_capacity(length.max(16)),
            confirmed_rma: None,
            prev_closed_close: None,
            closed_bars_count: 0,
            last_closed_open_time: -1,
            last_reconcile_ts: 0.0,

            ema_tr: None,
            eff_ratio: 0.0,
            adapt_mult: 1.0,

            price_decimals: 2,

            confirmed_sr: None,
            cur_level: None,
            prev_level: None,
            cur_pct: None,
            cur_dir: None,
            confirmed_vol_value: None,

            live_open: None,
            live_high: None,
            live_low: None,
            live_close: None,
            tick_dir: 0,
            candle_open_time: 0,
            candle_close_time: 0,

            live_vol_value: None,
            next_sr_active: false,
            next_sr_dir: None,
            next_sr_price: None,
            next_sr_pct: None,

            step_triggered: false,
            step_direction: 0,

            step_episodes: VecDeque::with_capacity(150),
            cur_ep: None,
            swing_high: None,
            swing_low: None,
            agg_trades: VecDeque::with_capacity(4000),
            step_profile_cache: None,
            closed_qvols: VecDeque::with_capacity(1500),
            closed_up_flags: VecDeque::with_capacity(1500),
            confirmed_sr_history: VecDeque::with_capacity(16),
            live_sr_dir_since_ms: None,
            live_sr_last_dir: None,

            fvg_gap_filter: 0.5,
            fvg_mitigate_mode: "candle_close".into(),
            fvg_engine: FvgVolumeEngine::new(0.5, 15, 10),
            sr_step_history: VecDeque::with_capacity(400),
            closed_ml_bars: VecDeque::with_capacity(1500),
            ml_consec_dir: 0,
            ml_consec_cnt: 0,
            ml_last_step_bar: 0,
            ml_last_step_jump_vv: 1.0,
            ml_last_step_dur: 1,
            cur_bar_ticks: 0,
            cur_bar_pv_sum: 0.0,
            cur_bar_q_sum: 0.0,
            last_tick_px: None,
            last_tick_is_buy: None,
            cur_bar_spread_bps: Vec::with_capacity(128),
            last_spread_bp: 0.0,
            cur_bar_liq_buy_usd: 0.0,
            cur_bar_liq_sell_usd: 0.0,
        }
    }

    pub fn record_liquidation(&mut self, is_buy: bool, usd: f64) {
        if usd <= 0.0 || !usd.is_finite() {
            return;
        }
        if is_buy {
            self.cur_bar_liq_buy_usd += usd;
        } else {
            self.cur_bar_liq_sell_usd += usd;
        }
    }

    pub fn set_book_spread_bp(&mut self, bid: f64, ask: f64) {
        if bid > 0.0 && ask >= bid {
            let mid = 0.5 * (bid + ask);
            if mid > 0.0 {
                let sp = ((ask - bid) / mid * 10_000.0).min(100.0);
                self.last_spread_bp = sp;
                if self.cur_bar_spread_bps.len() < 256 {
                    self.cur_bar_spread_bps.push(sp);
                }
            }
        }
    }

    pub fn live_liq_usd(&self) -> f64 {
        self.cur_bar_liq_buy_usd + self.cur_bar_liq_sell_usd
    }

    pub fn set_last_bar_oi(&mut self, oi_val: f64) {
        if oi_val > 0.0 && oi_val.is_finite() {
            if let Some(last) = self.closed_ml_bars.back_mut() {
                last.oi = oi_val;
            }
        }
    }

    pub fn patch_last_closed_ml_flow(&mut self, base_vol: f64, taker_buy_base_vol: f64) {
        if let Some(last) = self.closed_ml_bars.back_mut() {
            if base_vol > 0.0 {
                last.v = base_vol;
                last.tbr = (taker_buy_base_vol / base_vol).clamp(0.0, 1.0);
            }
        }
    }

    pub fn detect_precision(&mut self, raw_str: &str) {
        if !raw_str.contains('.') {
            return;
        }
        let trimmed = raw_str.trim_end_matches('0');
        if let Some((_, frac)) = trimmed.split_once('.') {
            let dec = frac.len();
            if dec > self.price_decimals {
                self.price_decimals = dec.min(8);
            }
        }
    }

    pub fn calc_stdev_manual(values: &[f64]) -> Option<f64> {
        let n = values.len();
        if n == 0 {
            return None;
        }
        let sum: f64 = values.iter().sum();
        let mean = sum / (n as f64);
        let var: f64 = values.iter().map(|&x| (x - mean).powi(2)).sum::<f64>() / (n as f64);
        Some(var.sqrt())
    }

    #[inline]
    fn is_hybrid_atr_er_type(vol_type: &str) -> bool {
        vol_type.eq_ignore_ascii_case("hybrid_atr_er") || vol_type.eq_ignore_ascii_case("hybridatrer")
    }

    pub fn calc_true_range(high: f64, low: f64, prev_close: Option<f64>) -> f64 {
        match prev_close {
            None => high - low,
            Some(pc) => (high - low).max((high - pc).abs()).max((low - pc).abs()),
        }
    }

    fn calc_er_closed(&self, close: f64, tr: f64) -> f64 {
        let n = self.closed_closes.len();
        let (net_move, sum_path) = if n > self.er_len {
            let net = (self.closed_closes[n - 1] - self.closed_closes[n - 1 - self.er_len]).abs();
            let mut sp = 0.0;
            for i in 0..self.er_len {
                sp += (self.closed_closes[n - 1 - i] - self.closed_closes[n - 2 - i]).abs();
            }
            (net, sp)
        } else {
            let pc = self.prev_closed_close.unwrap_or(close);
            ((close - pc).abs(), tr)
        };
        if sum_path > 0.0 {
            (net_move / sum_path).min(1.0)
        } else {
            0.0
        }
    }

    fn calc_er_live(&self, close: f64, live_tr: f64) -> f64 {
        let n = self.closed_closes.len();
        let (net_move, sum_path) = if n >= self.er_len {
            let net = (close - self.closed_closes[n - self.er_len]).abs();
            let mut sp = (close - self.closed_closes[n - 1]).abs();
            for i in 1..self.er_len {
                sp += (self.closed_closes[n - i] - self.closed_closes[n - 1 - i]).abs();
            }
            (net, sp)
        } else {
            let pc = self.prev_closed_close.unwrap_or(close);
            ((close - pc).abs(), live_tr)
        };
        if sum_path > 0.0 {
            (net_move / sum_path).min(1.0)
        } else {
            0.0
        }
    }

    fn compute_volatility_closed(&mut self, high: f64, low: f64, close: f64) -> Option<f64> {
        let tr = Self::calc_true_range(high, low, self.prev_closed_close);
        self.prev_closed_close = Some(close);
        if self.closed_closes.len() >= self.closed_closes_max {
            self.closed_closes.pop_front();
        }
        self.closed_closes.push_back(close);
        self.closed_bars_count += 1;

        if self.closed_bars_count < self.length {
            self.tr_warmup.push(tr);
            self.confirmed_rma = None;
        } else if self.closed_bars_count == self.length {
            self.tr_warmup.push(tr);
            self.confirmed_rma = Some(self.tr_warmup.iter().sum::<f64>() / (self.length as f64));
        } else {
            let prev_rma = self.confirmed_rma.unwrap_or(tr);
            self.confirmed_rma =
                Some((tr + ((self.length - 1) as f64) * prev_rma) / (self.length as f64));
        }

        let tr_alpha = 2.0 / ((self.tr_len as f64) + 1.0);
        self.ema_tr = Some(match self.ema_tr {
            None => tr,
            Some(prev) => tr_alpha * tr + (1.0 - tr_alpha) * prev,
        });

        if self.vol_type.eq_ignore_ascii_case("er") {
            let eff_ratio = self.calc_er_closed(close, tr);
            self.eff_ratio = eff_ratio;
            let adapt_mult = self.base_mult * (1.0 + self.chop_buffer * (1.0 - eff_ratio));
            self.adapt_mult = adapt_mult;
            let adapt_thresh = self.ema_tr.unwrap_or(tr) * adapt_mult;
            return Some(adapt_thresh);
        }

        if self.closed_bars_count < self.length {
            return None;
        }

        if Self::is_hybrid_atr_er_type(&self.vol_type) {
            let eff_ratio = self.calc_er_closed(close, tr);
            self.eff_ratio = eff_ratio;
            let adapt_mult = self.vol_mult * (1.0 + self.chop_buffer * (1.0 - eff_ratio));
            self.adapt_mult = adapt_mult;
            return self.confirmed_rma.map(|r| r * adapt_mult);
        }

        let raw_vol = if self.vol_type.eq_ignore_ascii_case("stdev") {
            let slice: Vec<f64> = self.closed_closes.iter().copied().collect();
            Self::calc_stdev_manual(&slice)
        } else {
            self.confirmed_rma
        };

        raw_vol.map(|v| v * self.vol_mult)
    }

    fn compute_volatility_live(&self, high: f64, low: f64, close: f64) -> Option<f64> {
        if self.vol_type.eq_ignore_ascii_case("er") {
            let ema_tr = self.ema_tr?;
            if self.closed_closes.is_empty() {
                return None;
            }
            let live_tr = Self::calc_true_range(high, low, self.prev_closed_close);
            let tr_alpha = 2.0 / ((self.tr_len as f64) + 1.0);
            let live_ema_tr = tr_alpha * live_tr + (1.0 - tr_alpha) * ema_tr;
            let eff_ratio = self.calc_er_live(close, live_tr);
            let adapt_mult = self.base_mult * (1.0 + self.chop_buffer * (1.0 - eff_ratio));
            return Some(live_ema_tr * adapt_mult);
        }

        if self.closed_bars_count + 1 < self.length {
            return None;
        }

        if Self::is_hybrid_atr_er_type(&self.vol_type) {
            let live_tr = Self::calc_true_range(high, low, self.prev_closed_close);
            let live_rma = if self.closed_bars_count + 1 == self.length {
                let warm_sum: f64 = self.tr_warmup.iter().sum();
                (warm_sum + live_tr) / (self.length as f64)
            } else {
                let rma = self.confirmed_rma.unwrap_or(live_tr);
                (live_tr + ((self.length - 1) as f64) * rma) / (self.length as f64)
            };
            let eff_ratio = self.calc_er_live(close, live_tr);
            let adapt_mult = self.vol_mult * (1.0 + self.chop_buffer * (1.0 - eff_ratio));
            return Some(live_rma * adapt_mult);
        }

        let raw_vol = if self.vol_type.eq_ignore_ascii_case("stdev") {
            let mut window: Vec<f64> = if self.length > 1 {
                let skip = self.closed_closes.len().saturating_sub(self.length - 1);
                self.closed_closes.iter().skip(skip).copied().collect()
            } else {
                Vec::new()
            };
            window.push(close);
            if window.len() < self.length {
                return None;
            }
            Self::calc_stdev_manual(&window)
        } else {
            let live_tr = Self::calc_true_range(high, low, self.prev_closed_close);
            if self.closed_bars_count + 1 == self.length {
                let warm_sum: f64 = self.tr_warmup.iter().sum();
                Some((warm_sum + live_tr) / (self.length as f64))
            } else {
                let rma = self.confirmed_rma.unwrap_or(live_tr);
                Some((live_tr + ((self.length - 1) as f64) * rma) / (self.length as f64))
            }
        };

        raw_vol.map(|v| v * self.vol_mult)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn process_closed_candle(
        &mut self,
        open_p: f64,
        high_p: f64,
        low_p: f64,
        close_p: f64,
        raw_close_str: Option<&str>,
        open_time: Option<i64>,
        close_time: Option<i64>,
        interval_ms_opt: Option<i64>,
        quote_vol: f64,
    ) {
        if let Some(ot) = open_time {
            if ot <= self.last_closed_open_time {
                return;
            }
            self.last_closed_open_time = ot;
        }

        if self.closed_qvols.len() >= 1500 {
            self.closed_qvols.pop_front();
        }
        self.closed_qvols.push_back(quote_vol.max(0.0));
        if self.closed_up_flags.len() >= 1500 {
            self.closed_up_flags.pop_front();
        }
        self.closed_up_flags.push_back(if close_p >= open_p { 1 } else { -1 });

        if let Some(raw) = raw_close_str {
            self.detect_precision(raw);
        }

        if self.confirmed_sr.is_none() {
            self.confirmed_sr = Some(close_p);
            self.swing_high = Some(high_p);
            self.swing_low = Some(low_p);
        } else {
            self.swing_high = Some(self.swing_high.map_or(high_p, |s| s.max(high_p)));
            self.swing_low = Some(self.swing_low.map_or(low_p, |s| s.min(low_p)));
        }

        if let Some(ref mut ep) = self.cur_ep {
            if ep.entry > 0.0 {
                if ep.dir == 1 {
                    ep.max_fav = ep.max_fav.max((high_p / ep.entry - 1.0) * 100.0);
                    ep.max_adv = ep.max_adv.min((low_p / ep.entry - 1.0) * 100.0);
                } else {
                    ep.max_fav = ep.max_fav.max((1.0 - low_p / ep.entry) * 100.0);
                    ep.max_adv = ep.max_adv.min((1.0 - high_p / ep.entry) * 100.0);
                }
                ep.bars += 1;
            }
        }

        let vol_value = self.compute_volatility_closed(high_p, low_p, close_p);
        self.confirmed_vol_value = vol_value;

        let cur_sr = self.confirmed_sr.unwrap_or(close_p);
        let mut is_step = false;
        let mut step_dir = 0_i32;
        let mut jump_vv = 1.0_f64;
        let new_level = if let Some(vv) = vol_value {
            let step_level = if self.line_mode == "Anchor" || self.vol_type.eq_ignore_ascii_case("er") {
                close_p
            } else {
                let dir = if close_p > cur_sr { 1.0 } else { -1.0 };
                cur_sr + dir * vv
            };
            if vv > 0.0 && (close_p - cur_sr).abs() > vv {
                is_step = true;
                step_dir = if step_level > cur_sr { 1 } else { -1 };
                jump_vv = (close_p - cur_sr).abs() / vv;
                step_level
            } else {
                cur_sr
            }
        } else {
            cur_sr
        };

        self.step_triggered = is_step;
        self.step_direction = step_dir;

        if is_step {
            if step_dir == self.ml_consec_dir {
                self.ml_consec_cnt += 1;
            } else {
                self.ml_consec_dir = step_dir;
                self.ml_consec_cnt = 1;
            }
            self.ml_last_step_dur = self.closed_bars_count.saturating_sub(self.ml_last_step_bar);
            self.ml_last_step_bar = self.closed_bars_count;
            self.ml_last_step_jump_vv = jump_vv;
        }

        // Estimate live tbr + sub-minute 15s surge/delta from agg_trades
        let mut tbr_est = 0.5_f64;
        let mut vol_15s_frac = 0.0_f64;
        let mut delta_15s_ratio = 0.0_f64;
        if let (Some(ot), Some(ct)) = (open_time, close_time) {
            let (mut buy_u, mut sell_u, mut cnt) = (0.0, 0.0, 0usize);
            let (mut buy_15, mut sell_15) = (0.0, 0.0);
            let cut_15 = ct.saturating_sub(15_000);
            for &(ts, usd, is_buy) in &self.agg_trades {
                if ts >= ot && ts <= ct {
                    if is_buy { buy_u += usd; } else { sell_u += usd; }
                    if ts >= cut_15 {
                        if is_buy { buy_15 += usd; } else { sell_15 += usd; }
                    }
                    cnt += 1;
                }
            }
            let tot_u = buy_u + sell_u;
            if cnt >= 4 && tot_u > 0.0 {
                tbr_est = (buy_u / tot_u).clamp(0.0, 1.0);
                let tot_15 = buy_15 + sell_15;
                vol_15s_frac = (tot_15 / tot_u).clamp(0.0, 1.0);
                if tot_15 > 0.0 {
                    delta_15s_ratio = ((buy_15 - sell_15) / tot_15).clamp(-1.0, 1.0);
                }
            }
        }
        let bar_poc = if self.cur_bar_q_sum > 0.0 && self.cur_bar_pv_sum > 0.0 {
            self.cur_bar_pv_sum / self.cur_bar_q_sum
        } else {
            (high_p + low_p + 2.0 * close_p) * 0.25
        };
        let mut bar_spread = self.last_spread_bp;
        if !self.cur_bar_spread_bps.is_empty() {
            let mut sp = std::mem::take(&mut self.cur_bar_spread_bps);
            sp.sort_by(|a, b| a.total_cmp(b));
            bar_spread = sp[sp.len() / 2];
            self.last_spread_bp = bar_spread;
        }
        let bar_ticks = self.cur_bar_ticks as f64;
        let liq_b = self.cur_bar_liq_buy_usd;
        let liq_s = self.cur_bar_liq_sell_usd;
        self.cur_bar_ticks = 0;
        self.cur_bar_pv_sum = 0.0;
        self.cur_bar_q_sum = 0.0;
        self.cur_bar_liq_buy_usd = 0.0;
        self.cur_bar_liq_sell_usd = 0.0;

        if self.closed_ml_bars.len() >= 1500 {
            self.closed_ml_bars.pop_front();
        }
        self.closed_ml_bars.push_back(MlBar {
            ts_sec: open_time.unwrap_or(0) / 1000,
            o: open_p,
            h: high_p,
            l: low_p,
            c: close_p,
            v: if close_p > 0.0 { quote_vol.max(0.0) / close_p } else { 0.0 },
            tbr: tbr_est,
            step_vv: vol_value.unwrap_or(0.0),
            poc: bar_poc,
            oi: 0.0,
            liq_buy_usd: liq_b,
            liq_sell_usd: liq_s,
            tick_cnt: bar_ticks,
            vol_15s_frac,
            delta_15s_ratio,
            spread_bp: bar_spread,
        });

        if is_step {
            if let Some(ep) = self.cur_ep.take() {
                if step_dir != ep.dir {
                    if self.step_episodes.len() >= 150 {
                        self.step_episodes.pop_front();
                    }
                    self.step_episodes.push_back(ep);
                    self.step_profile_cache = None;
                    self.swing_high = Some(high_p);
                    self.swing_low = Some(low_p);
                } else {
                    self.cur_ep = Some(ep);
                }
            }
            if self.cur_ep.is_none() {
                self.cur_ep = Some(StepEpisode {
                    dir: step_dir,
                    entry: close_p,
                    max_fav: 0.0,
                    max_adv: 0.0,
                    bars: 0,
                });
            }
        }

        self.confirmed_sr = Some(new_level);
        if is_step {
            if self.confirmed_sr_history.len() >= 16 {
                self.confirmed_sr_history.pop_front();
            }
            self.confirmed_sr_history.push_back((step_dir, new_level, close_p));
        }

        let is_price_step = self.cur_level.is_none_or(|cl| cl != new_level);
        if is_price_step {
            if let Some(cl) = self.cur_level {
                self.prev_level = Some(cl);
            }
            self.cur_level = Some(new_level);

            if let Some(pl) = self.prev_level.filter(|&p| p != 0.0) {
                let pct = ((new_level - pl) / pl) * 100.0;
                self.cur_pct = Some(pct);
                self.cur_dir = Some(if pct >= 0.0 { "LONG".into() } else { "SHORT".into() });
            } else {
                self.cur_pct = None;
                self.cur_dir = None;
            }
        }

        if is_step {
            if self.sr_step_history.len() >= 400 {
                self.sr_step_history.pop_front();
            }
            self.sr_step_history.push_back(SrStepRecord {
                bar: self.closed_bars_count,
                dir: step_dir,
                level: new_level,
                prev_level: self.prev_level,
                pct: self.cur_pct.unwrap_or(0.0),
            });
        }

        let mitigate_mode = self.fvg_mitigate_mode.clone();
        self.fvg_engine.on_candle_closed(
            open_p,
            high_p,
            low_p,
            close_p,
            quote_vol.max(0.0),
            self.closed_bars_count,
            open_time.unwrap_or(0),
            &mitigate_mode,
            Some(self.fvg_gap_filter),
        );

        if let (Some(ct), Some(iv_ms)) = (close_time, interval_ms_opt) {
            let next_open = ct + 1;
            let next_close = ct + iv_ms;
            if self.candle_open_time < next_open {
                self.candle_open_time = next_open;
                self.candle_close_time = next_close;
                self.live_open = Some(close_p);
                self.live_high = Some(close_p);
                self.live_low = Some(close_p);
                self.live_close = Some(close_p);
                self.clear_live_sr();
            } else {
                self.evaluate_live_sr();
            }
        } else {
            self.clear_live_sr();
        }
    }

    fn clear_live_sr(&mut self) {
        self.next_sr_active = false;
        self.next_sr_dir = None;
        self.next_sr_price = None;
        self.next_sr_pct = None;
        self.live_sr_dir_since_ms = None;
        self.live_sr_last_dir = None;
    }

    fn evaluate_live_sr(&mut self) {
        let (Some(lh), Some(ll), Some(lc)) = (self.live_high, self.live_low, self.live_close) else {
            return;
        };
        let vol_value = self.compute_volatility_live(lh, ll, lc);
        self.live_vol_value = vol_value;

        let (Some(vv), Some(conf_sr)) = (vol_value, self.confirmed_sr) else {
            self.next_sr_active = false;
            self.next_sr_dir = None;
            self.live_sr_dir_since_ms = None;
            self.live_sr_last_dir = None;
            return;
        };

        let diff = lc - conf_sr;
        if diff.abs() > vv {
            self.next_sr_active = true;
            let new_dir = if diff > 0.0 { "LONG" } else { "SHORT" };
            if self.live_sr_last_dir.as_deref() != Some(new_dir) || self.live_sr_dir_since_ms.is_none() {
                self.live_sr_dir_since_ms = Some(now_ms());
                self.live_sr_last_dir = Some(new_dir.to_string());
            }
            self.next_sr_dir = Some(new_dir.to_string());
            let next_px = if self.line_mode == "Anchor" || self.vol_type.eq_ignore_ascii_case("er") {
                lc
            } else {
                let dir = if diff > 0.0 { 1.0 } else { -1.0 };
                conf_sr + dir * vv
            };
            self.next_sr_price = Some(next_px);
            self.next_sr_pct = if conf_sr != 0.0 {
                Some(((next_px - conf_sr) / conf_sr) * 100.0)
            } else {
                Some(0.0)
            };
        } else {
            self.clear_live_sr();
        }
    }

    pub fn record_agg_trade(&mut self, trade_ts_ms: i64, qty: f64, price: f64, is_buyer_maker: bool) {
        if price <= 0.0 || qty <= 0.0 {
            return;
        }
        let ts = if trade_ts_ms > 0 { trade_ts_ms } else { now_ms() };
        let notional = qty * price;
        let is_buy = !is_buyer_maker;
        self.cur_bar_ticks += 1;
        self.cur_bar_pv_sum += price * qty;
        self.cur_bar_q_sum += qty;
        if let (Some(prev_px), Some(prev_buy)) = (self.last_tick_px, self.last_tick_is_buy) {
            if prev_buy != is_buy && prev_px > 0.0 {
                let sp = ((price - prev_px).abs() / price * 10_000.0).min(40.0);
                if sp > 0.0 {
                    if self.cur_bar_spread_bps.len() < 256 {
                        self.cur_bar_spread_bps.push(sp);
                    }
                    if self.last_spread_bp <= 0.0 {
                        self.last_spread_bp = sp;
                    }
                }
            }
        }
        self.last_tick_px = Some(price);
        self.last_tick_is_buy = Some(is_buy);

        if self.agg_trades.len() >= 4000 {
            self.agg_trades.pop_front();
        }
        self.agg_trades.push_back((ts, notional, is_buy));
        self.fvg_engine.record_live_sample(price, notional);
        let cutoff = ts - 60_000;
        while self.agg_trades.front().is_some_and(|x| x.0 < cutoff) {
            self.agg_trades.pop_front();
        }
    }

    pub fn get_agg_flow(&self, window_sec: f64) -> AggFlowStats {
        if self.agg_trades.is_empty() {
            return AggFlowStats {
                buy_vol: 0.0,
                sell_vol: 0.0,
                total_vol: 0.0,
                buy_pct: None,
                sell_pct: None,
                trades: 0,
            };
        }
        let last_ts = self.agg_trades.back().map_or(0, |x| x.0);
        let ref_ms = now_ms().max(last_ts);
        let win_ms = (window_sec.max(1.0) * 1000.0) as i64;
        let cutoff = ref_ms - win_ms;
        let mut buy_v = 0.0_f64;
        let mut sell_v = 0.0_f64;
        let mut cnt = 0usize;
        for &(ts_ms, notl, is_buy) in &self.agg_trades {
            if ts_ms >= cutoff {
                cnt += 1;
                if is_buy {
                    buy_v += notl;
                } else {
                    sell_v += notl;
                }
            }
        }
        let tot = buy_v + sell_v;
        if tot <= 0.0 {
            return AggFlowStats {
                buy_vol: 0.0,
                sell_vol: 0.0,
                total_vol: 0.0,
                buy_pct: None,
                sell_pct: None,
                trades: cnt,
            };
        }
        AggFlowStats {
            buy_vol: buy_v,
            sell_vol: sell_v,
            total_vol: tot,
            buy_pct: Some((buy_v / tot) * 100.0),
            sell_pct: Some((sell_v / tot) * 100.0),
            trades: cnt,
        }
    }

    pub fn get_step_profile(&mut self) -> StepProfile {
        if let Some(ref cached) = self.step_profile_cache {
            return cached.clone();
        }
        let vol_v = self.confirmed_vol_value.or(self.live_vol_value).unwrap_or(0.0);
        let px = self.live_close.or(self.confirmed_sr).unwrap_or(0.0);
        let vol_pct = if px > 0.0 && vol_v > 0.0 {
            (vol_v / px) * 100.0
        } else {
            1.0
        };

        let qtile = |arr: &[f64], q: f64| -> f64 {
            if arr.is_empty() {
                return 0.0;
            }
            let idx = ((q * ((arr.len() - 1) as f64)) as usize).min(arr.len() - 1);
            arr[idx]
        };

        let n = self.step_episodes.len();
        let (p25, p50, p75, p90, mae_p50, mae_p80, win_mae_p85) = if n >= 5 {
            let mut favs: Vec<f64> = self.step_episodes.iter().map(|e| e.max_fav).collect();
            let mut advs: Vec<f64> = self.step_episodes.iter().map(|e| e.max_adv.abs()).collect();
            favs.sort_by(f64::total_cmp);
            advs.sort_by(f64::total_cmp);
            let p25 = qtile(&favs, 0.25).max(0.35);
            let p50 = qtile(&favs, 0.50).max(p25 * 1.15);
            let p75 = qtile(&favs, 0.75).max(p50 * 1.25);
            let p90 = qtile(&favs, 0.90).max(p75 * 1.25);
            let mae_p50 = qtile(&advs, 0.50).max(0.35);
            let mae_p80 = qtile(&advs, 0.80).max(mae_p50 * 1.15);
            let mut win_advs: Vec<f64> = self
                .step_episodes
                .iter()
                .filter(|e| e.max_fav >= p25.max(0.8))
                .map(|e| e.max_adv.abs())
                .collect();
            let win_mae_p85 = if win_advs.len() >= 3 {
                win_advs.sort_by(f64::total_cmp);
                qtile(&win_advs, 0.85).max(0.50)
            } else {
                mae_p80.max(qtile(&advs, 0.85))
            };
            (p25, p50, p75, p90, mae_p50, mae_p80, win_mae_p85)
        } else {
            (
                (vol_pct * 0.75).max(0.45),
                (vol_pct * 1.25).max(0.80),
                (vol_pct * 2.25).max(1.50),
                (vol_pct * 3.60).max(2.50),
                (vol_pct * 0.90).max(0.50),
                (vol_pct * 1.50).max(1.00),
                (vol_pct * 1.80).max(1.20),
            )
        };

        let prof = StepProfile {
            cycles: n,
            vol_pct,
            mfe_p25: p25,
            mfe_p50: p50,
            mfe_p75: p75,
            mfe_p90: p90,
            mae_p50,
            mae_p80,
            win_mae_p85,
        };
        self.step_profile_cache = Some(prof.clone());
        prof
    }

    pub fn get_quant_analysis(&mut self, price: Option<f64>, side: i32, entry: Option<f64>) -> QuantAnalysis {
        let px = price.or(self.live_close).or(self.confirmed_sr).unwrap_or(0.0);
        let vol_v = self.confirmed_vol_value.or(self.live_vol_value).unwrap_or(0.0);
        let prof = self.get_step_profile();

        let (up_dist_pct, dn_dist_pct, corridor_pct) = if px > 0.0 && vol_v > 0.0 {
            if let Some(sr) = self.confirmed_sr {
                if sr > 0.0 {
                    let up_trig = sr + vol_v;
                    let dn_trig = sr - vol_v;
                    let up = (((up_trig - px) / px) * 100.0).max(0.0);
                    let dn = (((px - dn_trig) / px) * 100.0).max(0.0);
                    let corr = (((px - sr) / vol_v) * 100.0).clamp(-150.0, 150.0);
                    (Some(up), Some(dn), Some(corr))
                } else {
                    (None, None, None)
                }
            } else {
                (None, None, None)
            }
        } else {
            (None, None, None)
        };

        let swing_px = match (self.swing_high, self.swing_low) {
            (Some(sh), Some(sl)) if sh > sl => sh - sl,
            _ => vol_v,
        };
        let ref_px = entry.filter(|&e| e > 0.0).unwrap_or(if px > 0.0 { px } else { 1.0 });
        let raw_swing_pct = if ref_px > 0.0 {
            (swing_px / ref_px) * 100.0
        } else {
            prof.vol_pct
        };
        let clamped_swing = raw_swing_pct
            .min(prof.mfe_p75 * 1.25)
            .max(prof.vol_pct * 0.85);

        let fibo_0618_dn = (clamped_swing * 0.618).min(prof.mae_p80);
        let gate_pct = (clamped_swing * 0.618).min(prof.mfe_p50).max(0.35);
        let exp_mid_pct = (clamped_swing)
            .max(prof.mfe_p50)
            .min(prof.mfe_p75.max(prof.mfe_p50 * 1.35))
            .max(gate_pct * 1.35);
        let exp_high_pct = (clamped_swing * 1.618)
            .min(prof.mfe_p90.max(prof.mfe_p75 * 1.55))
            .max(exp_mid_pct * 1.35);
        let exp_max_pct = (clamped_swing * 2.618).max(exp_high_pct * 1.35);

        let flow = self.get_agg_flow(15.0);
        let (f1618, f2618, f3618, fsl) = if let Some(ent) = entry.filter(|&e| e > 0.0) {
            if side == 1 || side == -1 {
                let s = side as f64;
                (
                    Some(ent * (1.0 + s * (exp_mid_pct / 100.0))),
                    Some(ent * (1.0 + s * (exp_high_pct / 100.0))),
                    Some(ent * (1.0 + s * (exp_max_pct / 100.0))),
                    Some(ent * (1.0 - s * (fibo_0618_dn / 100.0))),
                )
            } else {
                (None, None, None, None)
            }
        } else {
            (None, None, None, None)
        };

        QuantAnalysis {
            cycles: prof.cycles,
            vol_pct: prof.vol_pct,
            p50: prof.mfe_p50,
            p75: prof.mfe_p75,
            p90: prof.mfe_p90,
            mae_p50: prof.mae_p50,
            mae_p80: prof.mae_p80,
            win_mae_p85: prof.win_mae_p85,
            up_dist_pct,
            dn_dist_pct,
            corridor_pct,
            fibo_sl_pct: fibo_0618_dn,
            gate_pct,
            fibo_1618_pct: exp_mid_pct,
            fibo_2618_pct: exp_high_pct,
            fibo_3618_pct: exp_max_pct,
            agg_buy_pct: flow.buy_pct,
            agg_sell_pct: flow.sell_pct,
            agg_vol_usdt: flow.total_vol,
            fibo_1618_px: f1618,
            fibo_2618_px: f2618,
            fibo_3618_px: f3618,
            fibo_sl_px: fsl,
        }
    }

    pub fn get_quant_v2_signals(&mut self, price: Option<f64>, oi_delta: Option<f64>) -> QuantV2Signals {
        let cur_px = price
            .or(self.live_close)
            .or_else(|| self.closed_closes.back().copied())
            .unwrap_or(0.0);
        let prof = self.get_step_profile();

        let mut net_pct = 0.0_f64;
        let mut range_pos = 0.5_f64;
        if cur_px > 0.0 && self.closed_closes.len() >= 20 {
            let win_n = 90.min(self.closed_closes.len() - 1);
            let ref_px = self.closed_closes[self.closed_closes.len() - 1 - win_n];
            if ref_px > 0.0 {
                net_pct = ((cur_px / ref_px) - 1.0) * 100.0;
            }
            let skip = self.closed_closes.len() - win_n;
            let mut lo_w = f64::INFINITY;
            let mut hi_w = f64::NEG_INFINITY;
            for &c in self.closed_closes.iter().skip(skip) {
                if c < lo_w {
                    lo_w = c;
                }
                if c > hi_w {
                    hi_w = c;
                }
            }
            if hi_w > lo_w {
                range_pos = ((cur_px - lo_w) / (hi_w - lo_w)).clamp(0.0, 1.0);
            }
        }

        let mut sr_trend = 0_i32;
        if self.confirmed_sr_history.len() >= 4 {
            let skip = self.confirmed_sr_history.len().saturating_sub(6);
            let lvls: Vec<f64> = self.confirmed_sr_history.iter().skip(skip).map(|x| x.1).collect();
            let v_tol = (prof.vol_pct * 0.45).max(0.15);
            let d_pct = if lvls[0] > 0.0 {
                ((lvls[lvls.len() - 1] / lvls[0]) - 1.0) * 100.0
            } else {
                0.0
            };
            let ln = lvls.len();
            if ln >= 4 && lvls[ln - 1] > lvls[ln - 3] && lvls[ln - 2] >= lvls[ln - 4] && d_pct >= v_tol {
                sr_trend = 1;
            } else if ln >= 4 && lvls[ln - 1] < lvls[ln - 3] && lvls[ln - 2] <= lvls[ln - 4] && d_pct <= -v_tol {
                sr_trend = -1;
            }
        }

        let qvols: Vec<f64> = self.closed_qvols.iter().copied().filter(|&v| v > 0.0).collect();
        let mut base_bar_vol = 0.0_f64;
        let mut vol_ratio = 1.0_f64;
        let mut last_vol_ratio = 1.0_f64;
        let mut up_vol_pct = 50.0_f64;

        if qvols.len() >= 20 {
            let start = qvols.len().saturating_sub(120);
            let mut base_slice = qvols[start..].to_vec();
            base_slice.sort_by(f64::total_cmp);
            base_bar_vol = base_slice[base_slice.len() / 2];

            let rec_skip = self.closed_qvols.len().saturating_sub(15);
            let rec_q: Vec<f64> = self.closed_qvols.iter().skip(rec_skip).copied().collect();
            let rec_f_skip = self.closed_up_flags.len().saturating_sub(15);
            let rec_f: Vec<i32> = self.closed_up_flags.iter().skip(rec_f_skip).copied().collect();
            let rec_avg = if !rec_q.is_empty() {
                rec_q.iter().sum::<f64>() / (rec_q.len() as f64)
            } else {
                0.0
            };
            if base_bar_vol > 0.0 {
                vol_ratio = rec_avg / base_bar_vol;
                last_vol_ratio = rec_q.last().copied().unwrap_or(base_bar_vol) / base_bar_vol;
            }
            let mut up_v = 0.0_f64;
            let mut dn_v = 0.0_f64;
            for (&q, &fl) in rec_q.iter().zip(rec_f.iter()) {
                if fl > 0 {
                    up_v += q;
                } else {
                    dn_v += q;
                }
            }
            let tot_ud = up_v + dn_v;
            if tot_ud > 0.0 {
                up_vol_pct = (up_v / tot_ud) * 100.0;
            }
        }

        let adapt_min_vol = if base_bar_vol > 0.0 {
            (base_bar_vol * 0.25).clamp(2000.0, 25000.0)
        } else {
            2000.0
        };
        let flow15 = self.get_agg_flow(15.0);
        let flow45 = self.get_agg_flow(45.0);

        let mut score = 0.0_f64;
        let mv_thr = (prof.vol_pct * 0.65).max(0.35);
        if net_pct >= mv_thr {
            score += if net_pct >= mv_thr * 2.2 { 2.0 } else { 1.0 };
        } else if net_pct <= -mv_thr {
            score -= if net_pct <= -mv_thr * 2.2 { 2.0 } else { 1.0 };
        }

        if range_pos >= 0.65 {
            score += 1.0;
        } else if range_pos <= 0.35 {
            score -= 1.0;
        }

        score += (sr_trend as f64) * 1.5;

        if up_vol_pct >= 58.0 {
            score += 1.0;
        } else if up_vol_pct <= 42.0 {
            score -= 1.0;
        }

        if flow45.trades >= 10 && flow45.total_vol >= adapt_min_vol {
            if let Some(f45_buy) = flow45.buy_pct {
                if f45_buy >= 57.0 {
                    score += 1.0;
                } else if f45_buy <= 43.0 {
                    score -= 1.0;
                }
            }
        }

        let dominant_dir = if score >= 2.0 {
            1
        } else if score <= -2.0 {
            -1
        } else {
            0
        };
        let bias_label = match dominant_dir {
            1 => "BULL".into(),
            -1 => "BEAR".into(),
            _ => "NETRAL".into(),
        };
        let live_dwell_sec = if self.next_sr_active {
            self.live_sr_dir_since_ms
                .map(|since| ((now_ms() - since).max(0) as f64) / 1000.0)
                .unwrap_or(0.0)
        } else {
            0.0
        };

        QuantV2Signals {
            dominant_dir,
            bias_label,
            score,
            net_pct,
            range_pos,
            sr_trend,
            base_bar_vol,
            vol_ratio,
            last_vol_ratio,
            up_vol_pct,
            adapt_min_vol,
            flow15,
            flow45,
            oi_delta,
            live_dwell_sec,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_live_tick(
        &mut self,
        price: f64,
        high_p: Option<f64>,
        low_p: Option<f64>,
        open_p: Option<f64>,
        open_time: Option<i64>,
        close_time: Option<i64>,
        raw_price_str: Option<&str>,
        trade_time: Option<i64>,
        interval_ms_val: i64,
    ) {
        if let Some(raw) = raw_price_str {
            self.detect_precision(raw);
        }

        if let Some(tt) = trade_time.filter(|&t| self.candle_close_time > 0 && t > self.candle_close_time) {
            let new_open = (tt / interval_ms_val) * interval_ms_val;
            let new_close = new_open + interval_ms_val - 1;
            self.candle_open_time = new_open;
            self.candle_close_time = new_close;
            self.live_open = Some(price);
            self.live_high = Some(price);
            self.live_low = Some(price);
        } else if let Some(ot) = open_time {
            if ot <= self.last_closed_open_time {
                return;
            }
            if ot > self.candle_open_time {
                self.candle_open_time = ot;
                if let Some(ct) = close_time {
                    self.candle_close_time = ct;
                }
                self.live_open = Some(open_p.unwrap_or(price));
                self.live_high = Some(high_p.unwrap_or(price));
                self.live_low = Some(low_p.unwrap_or(price));
            } else {
                if let Some(ct) = close_time {
                    self.candle_close_time = ct;
                }
                if let Some(op) = open_p {
                    self.live_open = Some(op);
                }
                if let Some(hp) = high_p {
                    self.live_high = Some(self.live_high.map_or(hp, |h| h.max(hp)));
                }
                if let Some(lp) = low_p {
                    self.live_low = Some(self.live_low.map_or(lp, |l| l.min(lp)));
                }
            }
        } else {
            if self.live_open.is_none() {
                self.live_open = Some(price);
            }
            self.live_high = Some(self.live_high.map_or(price, |h| h.max(price)));
            self.live_low = Some(self.live_low.map_or(price, |l| l.min(price)));
        }

        if let Some(prev) = self.live_close {
            if price != prev {
                self.tick_dir = if price > prev { 1 } else { -1 };
            }
        }
        self.live_close = Some(price);
        self.evaluate_live_sr();
    }
}

fn kline_f64(arr: &[Value], idx: usize) -> f64 {
    match arr.get(idx) {
        Some(Value::String(s)) => s.parse::<f64>().unwrap_or(0.0),
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        _ => 0.0,
    }
}

fn kline_i64(arr: &[Value], idx: usize) -> i64 {
    match arr.get(idx) {
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
        Some(Value::String(s)) => s.parse::<i64>().unwrap_or(0),
        _ => 0,
    }
}

fn kline_str(arr: &[Value], idx: usize) -> Option<&str> {
    arr.get(idx).and_then(|v| v.as_str())
}

pub fn initialize_engine_from_klines(
    eng: &mut VolStepEngine,
    klines: &[Value],
    interval: &str,
    server_offset_ms: i64,
) {
    if klines.is_empty() {
        return;
    }

    eng.interval = interval.to_ascii_lowercase();
    let iv_ms = interval_ms(interval);
    let binance_now = now_ms() + server_offset_ms;

    if klines.len() > 1 {
        for k_val in &klines[..klines.len() - 1] {
            let Some(k) = k_val.as_array() else {
                continue;
            };
            if k.len() < 7 {
                continue;
            }
            eng.process_closed_candle(
                kline_f64(k, 1),
                kline_f64(k, 2),
                kline_f64(k, 3),
                kline_f64(k, 4),
                kline_str(k, 4),
                Some(kline_i64(k, 0)),
                Some(kline_i64(k, 6)),
                Some(iv_ms),
                if k.len() > 7 { kline_f64(k, 7) } else { 0.0 },
            );
            if k.len() > 9 {
                eng.patch_last_closed_ml_flow(kline_f64(k, 5), kline_f64(k, 9));
            }
        }
    }

    let Some(last_k) = klines[klines.len() - 1].as_array() else {
        return;
    };
    if last_k.len() < 7 {
        return;
    }

    let open_time = kline_i64(last_k, 0);
    let open_p = kline_f64(last_k, 1);
    let high_p = kline_f64(last_k, 2);
    let low_p = kline_f64(last_k, 3);
    let close_p = kline_f64(last_k, 4);
    let close_time = kline_i64(last_k, 6);
    let quote_vol = if last_k.len() > 7 { kline_f64(last_k, 7) } else { 0.0 };
    let raw_close = kline_str(last_k, 4);

    if close_time <= binance_now {
        eng.process_closed_candle(
            open_p,
            high_p,
            low_p,
            close_p,
            raw_close,
            Some(open_time),
            Some(close_time),
            Some(iv_ms),
            quote_vol,
        );
    } else {
        eng.update_live_tick(
            close_p,
            Some(high_p),
            Some(low_p),
            Some(open_p),
            Some(open_time),
            Some(close_time),
            raw_close,
            None,
            iv_ms,
        );
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::fvg_quant::{detect_fvg_er_entry_signal, evaluate_fvg_er_coin};

    fn synthetic_320_bars() -> Vec<(f64, f64, f64, f64, f64, i64, i64)> {
        let mut bars: Vec<(f64, f64, f64, f64, f64, i64, i64)> = Vec::with_capacity(320);
        let mut px = 100.0_f64;
        for i in 0..320_usize {
            let fi = i as f64;
            let wave = (fi * 0.17).sin() * 0.65 + if i > 180 { 0.35 } else { -0.05 };
            let body = wave + if matches!(i, 225 | 255 | 285) { 2.8 } else { 0.0 };
            let o = px;
            let mut c = (o + body).max(10.0);
            let mut h = o.max(c) + 0.25 + ((i % 5) as f64) * 0.05;
            let mut l = o.min(c) - 0.22 - ((i % 4) as f64) * 0.04;
            let mut actual_o = o;
            if matches!(i, 226 | 256 | 286) {
                let b2_low = bars[bars.len() - 2].2;
                l = b2_low + 1.8;
                actual_o = l + 0.1;
                c = actual_o + 1.4;
                h = c + 0.3;
            }
            let qvol = 100_000.0 + ((i % 13) as f64) * 12_500.0;
            let t0 = 1_700_000_000_000_i64 + (i as i64) * 300_000;
            let t1 = t0 + 299_999;
            bars.push((actual_o, h, l, c, qvol, t0, t1));
            px = c;
        }
        bars
    }

    fn approx_eq(a: f64, b: f64) {
        assert!(
            (a - b).abs() < 1e-9,
            "Parity mismatch: rust={} vs python={} (diff={})",
            a,
            b,
            (a - b).abs()
        );
    }

    #[test]
    fn test_python_rust_exact_parity_fixture() {
        let bars = synthetic_320_bars();

        // 1. Adaptive ER parity
        let mut eng_er = VolStepEngine::new("BTCUSDT", "Anchor", "ER", 200, 4.0, "5m", 100, 2.5, 20, 0.6);
        let mut last_sig: Option<(usize, &'static str, f64)> = None;
        let empty_traded = HashSet::new();

        for (idx, &(o, h, l, c, qv, t0, t1)) in bars.iter().enumerate() {
            let raw = format!("{:.4}", c);
            eng_er.process_closed_candle(o, h, l, c, Some(&raw), Some(t0), Some(t1), Some(300_000), qv);
            let ev = evaluate_fvg_er_coin(&eng_er, Some(c), 0.5, 36);
            let (sig, fz) = detect_fvg_er_entry_signal(
                &eng_er,
                &ev,
                eng_er.step_triggered,
                eng_er.step_direction,
                c,
                h,
                l,
                "tier_a_combo",
                true,
                10,
                true,
                &empty_traded,
            );
            if let Some(s) = sig {
                last_sig = Some((idx + 1, s, fz.map_or(0.0, |z| z.poc_px)));
            }
        }

        approx_eq(eng_er.confirmed_sr.unwrap(), 151.02730569975458);
        approx_eq(eng_er.confirmed_vol_value.unwrap(), 3.0105658094366636);
        approx_eq(eng_er.eff_ratio, 0.9731043568480883);
        approx_eq(eng_er.adapt_mult, 2.5403434647278678);
        assert_eq!(eng_er.fvg_engine.active_counts(), (6, 0));

        let expected_fvgs = [
            (107.73253647114093, 107.19417080104807, 107.4633536360945, 0.5460034592523696),
            (113.7387599624537, 113.20875996519435, 113.43842663067339, 0.5471285126805575),
            (120.29858196504489, 119.36590247895278, 120.14313538402953, 0.9541251239690637),
            (128.6888139331351, 128.21743961951347, 128.3902768678414, 0.5005090563026897),
            (137.97680721821774, 137.09171505406562, 137.6522734246953, 0.9385985226572315),
            (148.2724138320288, 147.83265519220416, 147.99390002680653, 0.5062104341808401),
        ];
        for (got, &(top, bot, poc, gz)) in eng_er.fvg_engine.active_fvgs.iter().zip(expected_fvgs.iter()) {
            assert!(got.is_bull);
            approx_eq(got.top, top);
            approx_eq(got.bot, bot);
            approx_eq(got.poc_px, poc);
            approx_eq(got.gap_z, gz);
        }

        let last_c = bars[bars.len() - 1].3;
        let ev = evaluate_fvg_er_coin(&eng_er, Some(last_c), 0.5, 36);
        assert_eq!(ev.regime_dir, 1);
        assert!(ev.passed);
        approx_eq(ev.step_pct, 1.9622770197027308);
        approx_eq(ev.efficiency, 1.0);
        approx_eq(ev.rank_score, 1317.4);

        let ls = last_sig.expect("last signal present");
        assert_eq!(ls.0, 311);
        assert_eq!(ls.1, "FVG_FOLLOWED_SR");
        approx_eq(ls.2, 147.99390002680653);

        let qa = eng_er.get_quant_analysis(Some(last_c), 1, Some(last_c));
        approx_eq(qa.vol_pct, 1.9622770197027308);
        approx_eq(qa.p50, 2.948573077611416);
        approx_eq(qa.p75, 3.68571634701427);
        approx_eq(qa.fibo_sl_pct, 2.8472158780685235);
        approx_eq(qa.fibo_1618_pct, 3.980573654775412);

        // 2. Anchor Stdev parity
        let mut eng_stdev = VolStepEngine::new("BTCUSDT", "Anchor", "Stdev", 200, 4.0, "5m", 100, 1.0, 20, 0.6);
        for &(o, h, l, c, qv, t0, t1) in &bars {
            eng_stdev.process_closed_candle(o, h, l, c, None, Some(t0), Some(t1), Some(300_000), qv);
        }
        approx_eq(eng_stdev.confirmed_sr.unwrap(), 99.95);
        approx_eq(eng_stdev.confirmed_vol_value.unwrap(), 65.77453166654831);

        // 3. Without-Anchor ATR parity
        let mut eng_atr = VolStepEngine::new("BTCUSDT", "Without Anchor", "ATR", 200, 4.0, "5m", 100, 1.0, 20, 0.6);
        for &(o, h, l, c, qv, t0, t1) in &bars {
            eng_atr.process_closed_candle(o, h, l, c, None, Some(t0), Some(t1), Some(300_000), qv);
        }
        approx_eq(eng_atr.confirmed_sr.unwrap(), 152.90711804591);
        approx_eq(eng_atr.confirmed_vol_value.unwrap(), 4.496934864397328);

        // 4. AggFlow + Quant V2 signals smoke verification
        let ts = now_ms();
        for k in 0..12 {
            eng_er.record_agg_trade(ts - 1000 + k * 50, 5.0, last_c, false);
        }
        let qv2 = eng_er.get_quant_v2_signals(Some(last_c), Some(1.5));
        assert_eq!(qv2.bias_label, "BULL");
        assert_eq!(qv2.flow15.trades, 12);
    }

    #[test]
    fn test_hybrid_atr_er_step_widens_in_chop_and_narrows_in_trend() {
        let mut eng_trend = VolStepEngine::new("ETHUSDT", "Anchor", "HybridAtrEr", 10, 3.8, "1m", 10, 3.8, 12, 0.5);
        let mut eng_chop = VolStepEngine::new("ETHUSDT", "Anchor", "HybridAtrEr", 10, 3.8, "1m", 10, 3.8, 12, 0.5);
        for i in 0..30 {
            let t0 = (i as i64) * 60_000;
            let t1 = t0 + 59_999;
            // Pure trend: constant +1 close per bar, TR = 1.0 => ER = 1.0 => mult = 3.8
            let c_t = 100.0 + (i as f64);
            eng_trend.process_closed_candle(c_t - 0.5, c_t + 0.5, c_t - 0.5, c_t, None, Some(t0), Some(t1), Some(60_000), 10_000.0);
            // Pure chop: alternates 100 <-> 101 every bar, same TR => ER ~ 0 => mult = 3.8 * 1.5 = 5.7
            let c_c = if i % 2 == 0 { 100.0 } else { 101.0 };
            eng_chop.process_closed_candle(c_c, c_c + 0.5, c_c - 0.5, c_c, None, Some(t0), Some(t1), Some(60_000), 10_000.0);
        }
        assert!(eng_trend.eff_ratio > 0.9);
        assert!(eng_chop.eff_ratio < 0.15);
        assert!(eng_chop.confirmed_vol_value.unwrap() > eng_trend.confirmed_vol_value.unwrap() * 1.35);
    }
}
