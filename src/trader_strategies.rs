#![allow(dead_code)]

use rust_decimal::RoundingStrategy;
use serde_json::Value;

use crate::binance_rest::SymbolInfo;
use crate::fvg_quant::FvgZone;
use crate::state::{dstr, now_ms, quantize, FundingEntry};
use crate::volstep_engine::VolStepEngine;

pub const HEDGE_MAX_MARGIN_PCT: f64 = 0.45;
pub const MIN_LEG_MARGIN_USDT: f64 = 0.05;
pub const MIN_LEG_NOTIONAL_USDT: f64 = 5.0;

pub fn is_aq_strategy(strat: &str) -> bool {
    matches!(strat, "auto_quant" | "auto_quant_v2")
}

/// Number formatting matching Python's `f"{val:,.{decimals}f}"`.
pub fn fmt_price(decimals: usize, val: Option<f64>) -> String {
    let Some(v) = val else {
        return "-".into();
    };
    if !v.is_finite() {
        return "-".into();
    }
    let sign = if v < 0.0 { "-" } else { "" };
    let raw = format!("{:.*}", decimals, v.abs());
    let (int_part, dec_part) = match raw.split_once('.') {
        Some((i, d)) => (i, Some(d)),
        None => (raw.as_str(), None),
    };
    let mut out = String::with_capacity(int_part.len() + 6);
    for (idx, ch) in int_part.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    let formatted_int: String = out.chars().rev().collect();
    match dec_part {
        Some(d) => format!("{}{}.{}", sign, formatted_int, d),
        None => format!("{}{}", sign, formatted_int),
    }
}

pub fn quantize_f64(val: f64, step: &str, rounding: RoundingStrategy) -> f64 {
    quantize(val, step, rounding)
        .and_then(|d| dstr(d).parse::<f64>().map_err(|e| e.to_string()))
        .unwrap_or(val)
}

#[derive(Clone, Debug)]
pub struct StratCfg {
    pub is_live: bool,
    pub rest_url: String,
    pub hedge: bool,
    pub dual_mode: bool,
    pub leverage: i64,
    pub leverage_mode: String,
    pub margin_pct: f64, // normalized fraction (e.g. 0.25 for 25%)
    pub margin_type: String,
    pub margin_fixed: f64,
    pub coin_mode: String,
    pub max_active_coins: usize,
    pub trail_strategy: String,
    pub trail_mode_type: String,
    pub trail_act: f64,     // normalized fraction (0.006 or 0.10)
    pub trail_cb_pct: f64,  // e.g. 0.3 or 5.0
    pub taker_fee: f64,     // fraction (0.0005)
    pub maker_fee: f64,     // fraction (0.0002)
    pub emergency_sl: f64,  // fraction (0.0 if off)
    pub step1_act_roi: f64, // fraction (0.12)
    pub step1_cb_roi: f64,  // pct points (7.0)
    pub step2_act_roi: f64,
    pub step2_cb_roi: f64,
    pub step3_act_roi: f64,
    pub step3_cb_roi: f64,
    pub hyb_tp_roi: f64,        // fraction (0.12)
    pub hyb_runner_be_roi: f64, // fraction (0.02)
    pub hyb_runner_cb_roi: f64, // pct points (8.0)
    pub tp_runner_basis: String,
    pub tp1_size: f64,   // fraction (0.50)
    pub tp2_size: f64,   // fraction (0.25)
    pub tp1_roi: f64,    // fraction
    pub tp2_roi: f64,    // fraction
    pub tp_be_roi: f64,  // fraction
    pub tp1_px_pct: f64, // fraction
    pub tp2_px_pct: f64, // fraction
    pub tp_be_px_pct: f64,
    pub be_cover_fee: bool,
    pub be_slippage_pct: f64, // fraction
    pub funding_protect: bool,
    pub funding_threshold_pct: f64, // e.g. 0.01 (meaning 0.01%)
    pub funding_avoid_entry_sec: i64,
    pub funding_close_sec: i64,
    pub funding_settle_wait_sec: i64,
    pub live_sr_cut_loss: bool,
    pub trail_exec_mode: String,
    pub trail_limit_timeout_sec: f64,
    pub aq_max_sl_roi: f64,
    pub sr_shift_mode: String,
    pub sr_sl_buffer_pct: f64, // fraction
    pub sr_flip_cooldown_min: f64,
    pub fvg_gap_filter: f64,
    pub fvg_mitigate_mode: String,
    pub fvg_min_step_pct: f64,
    pub fvg_regime_bars: usize,
    pub fvg_signal_tier: String,
    pub fvg_allow_retest: bool,
    pub fvg_retest_max_age: usize,
    pub fvg_allow_sr_inside_opp: bool,
    pub fvg_exit_mode: String,
    pub fvg_max_hold_bars: usize,
    pub atr_sl_mult: f64,
    pub atr_act_mult: f64,
    pub atr_cb_mult: f64,
    pub atr_max_hold_bars: usize,
    pub atr_ml_enabled: bool,
    pub atr_ml_top_pct: f64,
    pub scalp_tp1_size: f64, // fraction 0..1
    pub scalp_tp1_mult: f64,
    pub scalp_sl_mult: f64,
    pub scalp_act_mult: f64,
    pub scalp_cb_mult: f64,
    pub scalp_max_hold_bars: usize,
    pub scalp_min_step_bp: f64,
    pub scalp_max_atr_bp: f64,
    pub scalp_max_spread_bp: f64,
    pub scalp_hm_min_rank: f64,
    pub scalp_ml_enabled: bool,
    pub scalp_ml_min_prob: f64,
    pub scalp_ml_min_ret_bp: f64,
    pub scalp_anti_destroyer: bool,
    pub scalp_max_step_bp: f64,
    pub scalp_max_loss_roi_pct: f64,
    pub scalp_min_coin_pf: f64,
    pub scalp_coin_max_dd_mult: f64,
    pub scalp_scan_all_coins: bool,
    pub coin_guard_enabled: bool,
    pub coin_guard_max_dd_mult: f64,
    pub coin_guard_loss_streak: usize,
    pub coin_guard_scanner_mode: bool,
    pub q1m_capvp_enabled: bool,
    pub q1m_min_atr_bp: f64,
    pub q1m_long_min_slope: f64,
    pub q1m_long_min_d15: f64,
    pub q1m_long_max_vw240_atr: f64,
    pub q1m_long_sl_mult: f64,
    pub q1m_long_act_mult: f64,
    pub q1m_long_cb_mult: f64,
    pub q1m_long_max_hold_bars: usize,
    pub q1m_short_enabled: bool,
    pub q1m_short_min_er60: f64,
    pub q1m_short_min_slope: f64,
    pub q1m_short_max_d15: f64,
    pub q1m_short_sl_mult: f64,
    pub q1m_short_act_mult: f64,
    pub q1m_short_cb_mult: f64,
    pub q1m_short_max_hold_bars: usize,
    pub q1m_sl_cooldown_min: usize,
}

pub fn is_scalp_family(s: &str) -> bool {
    matches!(s, "atr_scalp" | "quant_v2")
}

impl StratCfg {
    pub fn coin_guard_active(&self) -> bool {
        self.coin_guard_enabled || (is_scalp_family(&self.trail_strategy) && self.scalp_anti_destroyer)
    }

    pub fn eff_coin_dd_mult(&self) -> f64 {
        if is_scalp_family(&self.trail_strategy) {
            self.scalp_coin_max_dd_mult
        } else {
            self.coin_guard_max_dd_mult
        }
    }
}

#[derive(Clone, Debug)]
pub struct Leg {
    pub ps: String, // "BOTH" | "LONG" | "SHORT"
    pub side: i32,  // 1 | -1
    pub entry: f64,
    pub qty: f64,
    pub init_qty: f64,
    pub margin: f64,
    pub init_margin: f64,
    pub entry_oid: i64,
    pub act_price: Option<f64>,
    pub cb_price_pct: f64,
    pub sl_price: Option<f64>,
    pub peak: f64,
    pub trail_active: bool,
    pub trail_mode: String,
    pub soft_trigger: bool,
    pub trail_algo: Option<i64>,
    pub sl_algo: Option<i64>,
    pub opened_at_ms: i64,
    pub flat_seen: usize,
    pub closing: bool,
    pub in_close_routine: bool,
    pub stepped_tier: usize,
    pub tp1_oid: Option<i64>,
    pub tp1_price: Option<f64>,
    pub tp1_qty: f64,
    pub tp1_filled_qty: f64,
    pub tp1_done: bool,
    pub tp1_bar_open_time: Option<i64>,
    pub tp1_last_chk_ms: i64,
    pub tp1_verifying: bool,
    pub tp2_oid: Option<i64>,
    pub tp2_price: Option<f64>,
    pub tp2_qty: f64,
    pub tp2_filled_qty: f64,
    pub tp2_done: bool,
    pub tp2_last_chk_ms: i64,
    pub tp2_verifying: bool,
    pub is_full_runner: bool,
    pub runner_sl_price: Option<f64>,
    pub mark_price: f64,
    pub exchange_upnl: Option<f64>,
    pub exchange_ts_ms: i64,
    pub limit_exit_oid: Option<i64>,
    pub limit_exit_price: Option<f64>,
    pub limit_exit_reason: Option<String>,
    pub limit_exit_placed_at_ms: i64,
    pub limit_exit_trades: Vec<Value>,
    pub abort_limit_wait: bool,
    pub trail_lock_price: Option<f64>,
    // AutoQuant state
    pub aq_state: String,
    pub aq_reason: String,
    pub aq_floor_px: Option<f64>,
    pub aq_sl_px: Option<f64>,
    pub aq_target_label: String,
    pub aq_target_px: Option<f64>,
    pub aq_last_log_state: String,
    pub aq_be_locked: bool,
    pub aq_stretch: bool,
    pub aq_ms_100: bool,
    pub aq_ms_200: bool,
    pub aq_ms_300: bool,
    // FVG + ER metadata
    pub fvg_trigger_id: Option<u64>,
    pub fvg_trigger_bot: Option<f64>,
    pub fvg_trigger_top: Option<f64>,
    pub fvg_entry_signal: String,
    pub opened_bar: usize,
    pub atr_vv: f64,
    pub q1m_cb_mult: f64,
    pub q1m_max_hold_bars: usize,
}

impl Leg {
    pub fn new(ps: String, side: i32, entry: f64, qty: f64, margin: f64, entry_oid: i64) -> Self {
        Self {
            ps,
            side,
            entry,
            qty,
            init_qty: qty,
            margin,
            init_margin: margin,
            entry_oid,
            act_price: None,
            cb_price_pct: 0.3,
            sl_price: None,
            peak: entry,
            trail_active: false,
            trail_mode: "soft".into(),
            soft_trigger: false,
            trail_algo: None,
            sl_algo: None,
            opened_at_ms: now_ms(),
            flat_seen: 0,
            closing: false,
            in_close_routine: false,
            stepped_tier: 0,
            tp1_oid: None,
            tp1_price: None,
            tp1_qty: 0.0,
            tp1_filled_qty: 0.0,
            tp1_done: false,
            tp1_bar_open_time: None,
            tp1_last_chk_ms: 0,
            tp1_verifying: false,
            tp2_oid: None,
            tp2_price: None,
            tp2_qty: 0.0,
            tp2_filled_qty: 0.0,
            tp2_done: false,
            tp2_last_chk_ms: 0,
            tp2_verifying: false,
            is_full_runner: false,
            runner_sl_price: None,
            mark_price: 0.0,
            exchange_upnl: None,
            exchange_ts_ms: 0,
            limit_exit_oid: None,
            limit_exit_price: None,
            limit_exit_reason: None,
            limit_exit_placed_at_ms: 0,
            limit_exit_trades: Vec::new(),
            abort_limit_wait: false,
            trail_lock_price: None,
            aq_state: "MONITOR".into(),
            aq_reason: String::new(),
            aq_floor_px: None,
            aq_sl_px: None,
            aq_target_label: String::new(),
            aq_target_px: None,
            aq_last_log_state: String::new(),
            aq_be_locked: false,
            aq_stretch: false,
            aq_ms_100: false,
            aq_ms_200: false,
            aq_ms_300: false,
            fvg_trigger_id: None,
            fvg_trigger_bot: None,
            fvg_trigger_top: None,
            fvg_entry_signal: String::new(),
            opened_bar: 0,
            atr_vv: 0.0,
            q1m_cb_mult: 0.0,
            q1m_max_hold_bars: 0,
        }
    }

    pub fn tag(&self, cfg: &StratCfg) -> String {
        let prefix = if cfg.hedge { "H-" } else { "" };
        let side_str = if self.side == 1 { "LONG" } else { "SHORT" };
        format!("{}{}", prefix, side_str)
    }
}

#[derive(Clone, Debug)]
pub struct PendingFvgMeta {
    pub signal: String,
    pub fvg: Option<FvgZone>,
    pub dir: i32,
}

#[derive(Clone, Debug)]
pub struct CloseCmd {
    pub ps: String,
    pub why: String,
    pub lock_price: Option<f64>,
}

#[derive(Clone, Debug)]
pub struct VerifyTpCmd {
    pub ps: String,
    pub idx: u8,
}

#[derive(Clone, Debug)]
pub struct LogLine {
    pub msg: String,
    pub style: &'static str,
    pub level: &'static str,
}

#[derive(Clone, Debug)]
pub struct FundingSnapshot {
    pub rate: f64,
    pub rate_pct: f64,
    pub next_time: i64,
    pub countdown_sec: f64,
    pub countdown_str: String,
    pub is_settling: bool,
    pub active_condition: String,
    pub condition_desc: String,
}

pub fn calc_net_roi(cfg: &StratCfg, entry: f64, px: f64, side: i32, exit_fee: Option<f64>) -> f64 {
    let lev = cfg.leverage.max(1) as f64;
    let r = if entry > 0.0 { px / entry } else { 1.0 };
    let f_entry = cfg.taker_fee;
    let f_exit = exit_fee.unwrap_or(cfg.taker_fee);
    if side == 1 {
        lev * ((r - 1.0) - f_entry - f_exit * r)
    } else {
        lev * ((1.0 - r) - f_entry - f_exit * r)
    }
}

pub fn calc_roi_px(
    cfg: &StratCfg,
    entry: f64,
    target_net_roi: f64,
    side: i32,
    exit_fee: Option<f64>,
) -> f64 {
    let lev = cfg.leverage.max(1) as f64;
    let f_entry = cfg.taker_fee;
    let f_exit = exit_fee.unwrap_or(cfg.taker_fee);
    if side == 1 {
        let denom = (1.0 - f_exit).max(0.0001);
        entry * ((1.0 + f_entry + (target_net_roi / lev)) / denom)
    } else {
        let ratio = ((1.0 - f_entry - (target_net_roi / lev)) / (1.0 + f_exit)).max(0.0001);
        entry * ratio
    }
}

pub fn calc_act_price(cfg: &StratCfg, info: &SymbolInfo, entry: f64, side: i32) -> f64 {
    let raw = if cfg.trail_strategy != "classic" && cfg.trail_mode_type == "roi" {
        calc_roi_px(cfg, entry, cfg.trail_act, side, None)
    } else {
        entry * (1.0 + (side as f64) * cfg.trail_act)
    };
    quantize_f64(raw, &info.tick, RoundingStrategy::MidpointNearestEven)
}

pub fn calc_cb_price_pct(cfg: &StratCfg) -> f64 {
    let raw = if cfg.trail_strategy != "classic" && cfg.trail_mode_type == "roi" {
        cfg.trail_cb_pct / (cfg.leverage.max(1) as f64)
    } else {
        cfg.trail_cb_pct
    };
    ((raw * 10.0).round() / 10.0).clamp(0.1, 10.0)
}

pub fn calc_tp_runner_target_px(cfg: &StratCfg, entry: f64, val: f64, side: i32) -> f64 {
    if cfg.tp_runner_basis == "price" {
        entry * (1.0 + (side as f64) * val).max(0.0001)
    } else {
        calc_roi_px(cfg, entry, val, side, Some(cfg.maker_fee))
    }
}

pub fn calc_tp_runner_be_px(cfg: &StratCfg, entry: f64, val: f64, side: i32) -> f64 {
    let slip = cfg.be_slippage_pct.max(0.0);
    let denom_slip = if side == 1 {
        (1.0 - slip).max(0.0001)
    } else {
        1.0 + slip
    };
    if cfg.tp_runner_basis == "price" {
        if cfg.be_cover_fee {
            let net_zero = calc_roi_px(cfg, entry, 0.0, side, Some(cfg.taker_fee)) / denom_slip;
            (net_zero + (side as f64) * (entry * val)).max(0.0001)
        } else {
            entry * (1.0 + (side as f64) * val).max(0.0001)
        }
    } else if cfg.be_cover_fee {
        calc_roi_px(cfg, entry, val, side, Some(cfg.taker_fee)) / denom_slip
    } else {
        let lev = cfg.leverage.max(1) as f64;
        entry * (1.0 + (side as f64) * (val / lev)).max(0.0001)
    }
}

pub fn calc_funding_condition(cfg: &StratCfg, side: i32, rate: f64) -> (&'static str, String) {
    let thr = cfg.funding_threshold_pct / 100.0;
    if rate.abs() < thr || side == 0 {
        return ("NEUTRAL", "Funding rate normal / mendekati nol".into());
    }
    if side == 1 {
        if rate > thr {
            return (
                "AVOID_PAYING",
                format!("LONG membayar funding ({:+.4}%)", rate * 100.0),
            );
        }
        return (
            "RECEIVE_FUNDING",
            format!("LONG menerima funding ({:+.4}%)", rate * 100.0),
        );
    }
    if rate < -thr {
        (
            "AVOID_PAYING",
            format!("SHORT membayar funding ({:+.4}%)", rate * 100.0),
        )
    } else {
        (
            "RECEIVE_FUNDING",
            format!("SHORT menerima funding ({:+.4}%)", rate * 100.0),
        )
    }
}

pub fn get_funding_snapshot(
    cfg: &StratCfg,
    entry: Option<&FundingEntry>,
    active_side: i32,
    server_offset_ms: i64,
) -> FundingSnapshot {
    let rate = entry.map_or(0.0, |e| e.rate);
    let next_time = entry.map_or(0, |e| e.next_time);
    let binance_now_ms = now_ms() + server_offset_ms;

    let (countdown_sec, is_settling, countdown_str) = if next_time > 0 {
        let diff_ms = next_time - binance_now_ms;
        let cs = (diff_ms as f64) / 1000.0;
        let wait_sec = cfg.funding_settle_wait_sec as f64;
        let settling = cs >= -wait_sec && cs <= 0.0;
        let rem_sec = (cs.max(0.0)) as i64;
        let hrs = rem_sec / 3600;
        let mins = (rem_sec % 3600) / 60;
        let secs = rem_sec % 60;
        (cs, settling, format!("{:02}:{:02}:{:02}", hrs, mins, secs))
    } else {
        (99_999.0, false, "--:--:--".into())
    };

    let (cond, desc) = calc_funding_condition(cfg, active_side, rate);
    FundingSnapshot {
        rate,
        rate_pct: rate * 100.0,
        next_time,
        countdown_sec,
        countdown_str,
        is_settling,
        active_condition: cond.to_string(),
        condition_desc: desc,
    }
}

pub fn calc_follow_sr_sl(cfg: &StratCfg, info: &SymbolInfo, side: i32, ref_eq: f64) -> f64 {
    let buf = cfg.sr_sl_buffer_pct.max(0.0);
    let raw = if side == 1 {
        ref_eq * (1.0 - buf).max(0.0001)
    } else {
        ref_eq * (1.0 + buf)
    };
    quantize_f64(raw, &info.tick, RoundingStrategy::MidpointNearestEven)
}

pub fn trail_level(cfg: &StratCfg, leg: &Leg) -> Option<f64> {
    let strat = cfg.trail_strategy.as_str();
    match strat {
        "stepped" => {
            let peak_roi = calc_net_roi(cfg, leg.entry, leg.peak, leg.side, None);
            let cb = if peak_roi >= cfg.step3_act_roi {
                cfg.step3_cb_roi
            } else if peak_roi >= cfg.step2_act_roi {
                cfg.step2_cb_roi
            } else {
                cfg.step1_cb_roi
            };
            let lock_roi = peak_roi - (cb / 100.0);
            Some(calc_roi_px(cfg, leg.entry, lock_roi, leg.side, None))
        }
        "hybrid" => {
            if !leg.tp1_done {
                leg.tp1_price
            } else {
                let peak_roi = calc_net_roi(cfg, leg.entry, leg.peak, leg.side, None);
                let lock_roi = cfg
                    .hyb_runner_be_roi
                    .max(peak_roi - (cfg.hyb_runner_cb_roi / 100.0));
                Some(calc_roi_px(cfg, leg.entry, lock_roi, leg.side, None))
            }
        }
        "tp_runner" => {
            if leg.tp1_done && leg.runner_sl_price.is_some() {
                leg.runner_sl_price
            } else {
                leg.tp1_price
            }
        }
        s if is_aq_strategy(s) => leg.aq_floor_px.or(leg.aq_sl_px),
        "follow_sr" => leg.runner_sl_price,
        "atr_wide" | "atr_scalp" | "quant_v2" => leg.runner_sl_price.or(leg.sl_price),
        "sr_flip" | "fvg_er_quant" => None,
        "classic" => Some(leg.peak * (1.0 - (leg.side as f64) * (leg.cb_price_pct / 100.0))),
        _ => {
            if cfg.trail_mode_type == "roi" {
                let peak_roi = calc_net_roi(cfg, leg.entry, leg.peak, leg.side, None);
                let lock_roi = peak_roi - (cfg.trail_cb_pct / 100.0);
                Some(calc_roi_px(cfg, leg.entry, lock_roi, leg.side, None))
            } else {
                Some(leg.peak * (1.0 - (leg.side as f64) * (leg.cb_price_pct / 100.0)))
            }
        }
    }
}

pub fn init_auto_quant_leg(
    cfg: &StratCfg,
    info: &SymbolInfo,
    eng: &mut VolStepEngine,
    leg: &mut Leg,
    is_stretch: bool,
) {
    let ref_px = eng.live_close.unwrap_or(leg.entry);
    let qa = eng.get_quant_analysis(Some(ref_px), leg.side, Some(leg.entry));
    let mut win_sl_pct = qa.win_mae_p85 * 1.10;
    if is_stretch {
        win_sl_pct *= 0.80;
    }
    let win_sl_px = leg.entry * (1.0 - (leg.side as f64) * (win_sl_pct / 100.0)).max(0.0001);

    let max_ruin_px = calc_roi_px(cfg, leg.entry, -1.50, leg.side, Some(cfg.taker_fee));
    let mut eff_sl = if leg.side == 1 {
        max_ruin_px.max(win_sl_px)
    } else {
        max_ruin_px.min(win_sl_px)
    };
    if let Some(prev_sl) = leg.sl_price {
        eff_sl = if leg.side == 1 {
            prev_sl.max(eff_sl)
        } else {
            prev_sl.min(eff_sl)
        };
    }

    leg.aq_stretch = is_stretch;
    let q_sl = quantize_f64(eff_sl, &info.tick, RoundingStrategy::MidpointNearestEven);
    leg.aq_sl_px = Some(q_sl);
    leg.sl_price = Some(q_sl);
    leg.aq_floor_px = None;
    leg.aq_be_locked = false;
    leg.aq_state = "WATCH".into();
    leg.aq_target_label = "Fibo 1.618".into();
    let t_px = qa.fibo_1618_px.unwrap_or(leg.entry);
    leg.aq_target_px = Some(quantize_f64(t_px, &info.tick, RoundingStrategy::MidpointNearestEven));
    let sl_roi_pct = calc_net_roi(cfg, leg.entry, q_sl, leg.side, None) * 100.0;
    leg.aq_reason = format!("P50 +{:.2}% | AutoSL {:.0}%", qa.p50, sl_roi_pct);
    let act_raw = leg.entry * (1.0 + (leg.side as f64) * (qa.gate_pct / 100.0));
    leg.act_price = Some(quantize_f64(act_raw, &info.tick, RoundingStrategy::MidpointNearestEven));
    leg.trail_mode = "soft".into();
}

fn set_atr_step_levels(
    info: &SymbolInfo,
    eng: &VolStepEngine,
    leg: &mut Leg,
    sl_mult: f64,
    act_mult: f64,
    tp1_mult: f64,
) {
    let step_vv = eng
        .confirmed_vol_value
        .or(eng.live_vol_value)
        .filter(|&v| v > 0.0 && v.is_finite())
        .unwrap_or(leg.entry * 0.008);
    leg.atr_vv = step_vv;
    leg.runner_sl_price = None;
    leg.trail_active = false;
    leg.cb_price_pct = 0.0;
    leg.trail_mode = "soft".into();

    if sl_mult > 0.0 {
        let sl_raw = (leg.entry - (leg.side as f64) * sl_mult * step_vv).max(leg.entry * 0.05);
        let q_sl = quantize_f64(sl_raw, &info.tick, RoundingStrategy::MidpointNearestEven);
        leg.sl_price = Some(match leg.sl_price {
            Some(prev) => if leg.side == 1 { prev.max(q_sl) } else { prev.min(q_sl) },
            None => q_sl,
        });
    }
    if act_mult > 0.0 {
        let act_raw = leg.entry + (leg.side as f64) * act_mult * step_vv;
        let q_act = quantize_f64(act_raw, &info.tick, RoundingStrategy::MidpointNearestEven);
        leg.act_price = Some(q_act);
    } else {
        leg.act_price = None;
    }
    if tp1_mult > 0.0 {
        let tp1_raw = leg.entry + (leg.side as f64) * tp1_mult * step_vv;
        leg.tp1_price = Some(quantize_f64(tp1_raw, &info.tick, RoundingStrategy::MidpointNearestEven));
    }
}

pub fn init_atr_wide_leg(
    cfg: &StratCfg,
    info: &SymbolInfo,
    eng: &VolStepEngine,
    leg: &mut Leg,
) {
    set_atr_step_levels(info, eng, leg, cfg.atr_sl_mult, cfg.atr_act_mult, 0.0);
}

pub fn clamp_scalp_risk_sl(
    entry: f64,
    side: i32,
    cur_sl: Option<f64>,
    lev: i64,
    max_loss_roi_pct: f64,
    tick: &str,
) -> Option<f64> {
    if max_loss_roi_pct <= 0.0 || entry <= 0.0 {
        return cur_sl;
    }
    let lev_f = (lev.max(1)) as f64;
    let max_px_frac = ((max_loss_roi_pct / 100.0) / lev_f).max(0.0015);
    let raw_cap = (entry * (1.0 - (side as f64) * max_px_frac)).max(entry * 0.05);
    let q_cap = quantize_f64(raw_cap, tick, RoundingStrategy::MidpointNearestEven);
    Some(match cur_sl {
        Some(prev) => if side == 1 { prev.max(q_cap) } else { prev.min(q_cap) },
        None => q_cap,
    })
}

pub fn init_atr_scalp_leg(
    cfg: &StratCfg,
    info: &SymbolInfo,
    eng: &VolStepEngine,
    leg: &mut Leg,
) {
    set_atr_step_levels(info, eng, leg, cfg.scalp_sl_mult, cfg.scalp_act_mult, cfg.scalp_tp1_mult);
    if cfg.scalp_anti_destroyer && cfg.scalp_max_loss_roi_pct > 0.0 {
        leg.sl_price = clamp_scalp_risk_sl(
            leg.entry,
            leg.side,
            leg.sl_price,
            cfg.leverage,
            cfg.scalp_max_loss_roi_pct,
            &info.tick,
        );
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Q1mSignal {
    pub side: i32,
    pub close_px: f64,
    pub atr14_px: f64,
    pub atr14_bp: f64,
    pub slope_atr: f64,
    pub er60: f64,
    pub d15: f64,
    pub vw240_dist_atr: f64,
    pub sl_mult: f64,
    pub act_mult: f64,
    pub cb_mult: f64,
    pub max_hold_bars: usize,
    pub capvp_mult: f64,
}

/// Evaluate Quantum 1m HFT signal (Champ#3 CapVP / Balanced55 CapVP) on closed 1m MlBars.
pub fn eval_quantum_1m_signal(cfg: &StratCfg, bars: &[crate::ml_quant::MlBar]) -> Option<Q1mSignal> {
    if bars.len() < 260 {
        return None;
    }
    let i = bars.len() - 1;
    let last = &bars[i];
    let close = last.c;
    if !close.is_finite() || close <= 0.0 {
        return None;
    }
    let atr14_px = crate::ml_quant::atr_over_bars(bars, i, 14);
    if !atr14_px.is_finite() || atr14_px <= 0.0 {
        return None;
    }
    let atr14_bp = (atr14_px / close) * 10_000.0;
    if atr14_bp < cfg.q1m_min_atr_bp {
        return None;
    }
    let ema21 = crate::ml_quant::ema_at(bars, i, 21);
    let ema60 = crate::ml_quant::ema_at(bars, i, 60);
    let ema240 = crate::ml_quant::ema_at(bars, i, 240);
    let vw30 = crate::ml_quant::vwap_over(bars, i, 30);
    let vw240 = crate::ml_quant::vwap_over(bars, i, 240);
    let er60 = crate::ml_quant::er_over(bars, i, 60);
    let slope_atr = (ema21 - ema240) / atr14_px;
    let vw240_dist_atr = (close - vw240) / atr14_px;
    // Prefer real 15s aggTrade flow once live WS ticks exist; fall back to bar TBR before first WS close.
    let d15 = if last.tick_cnt >= 4.0 {
        last.delta_15s_ratio
    } else {
        2.0 * last.tbr - 1.0
    };

    let build = |side: i32, sl_mult: f64, act_mult: f64, cb_mult: f64, max_hold_bars: usize| {
        let capvp_mult = if cfg.q1m_capvp_enabled && sl_mult > 0.0 && atr14_bp > 0.0 {
            (180.0 / (sl_mult * atr14_bp)).clamp(0.50, 1.50)
        } else {
            1.0
        };
        Q1mSignal {
            side,
            close_px: close,
            atr14_px,
            atr14_bp,
            slope_atr,
            er60,
            d15,
            vw240_dist_atr,
            sl_mult,
            act_mult,
            cb_mult,
            max_hold_bars,
            capvp_mult,
        }
    };

    if ema21 > ema60
        && ema60 > ema240
        && slope_atr >= cfg.q1m_long_min_slope
        && (close <= vw30 || close <= ema21)
        && vw240_dist_atr <= cfg.q1m_long_max_vw240_atr
        && d15 > cfg.q1m_long_min_d15
    {
        return Some(build(
            1,
            cfg.q1m_long_sl_mult,
            cfg.q1m_long_act_mult,
            cfg.q1m_long_cb_mult,
            cfg.q1m_long_max_hold_bars,
        ));
    }

    if cfg.q1m_short_enabled
        && er60 >= cfg.q1m_short_min_er60
        && ema21 < ema60
        && ema60 < ema240
        && (-slope_atr) >= cfg.q1m_short_min_slope
        && (close >= vw30 || close >= ema21)
        && d15 < cfg.q1m_short_max_d15
    {
        return Some(build(
            -1,
            cfg.q1m_short_sl_mult,
            cfg.q1m_short_act_mult,
            cfg.q1m_short_cb_mult,
            cfg.q1m_short_max_hold_bars,
        ));
    }

    None
}

/// Initialize per-leg Quantum 1m ATR SL, activation, callback, and max-hold state.
pub fn init_quantum_1m_leg(
    info: &SymbolInfo,
    eng: &VolStepEngine,
    sig: &Q1mSignal,
    leg: &mut Leg,
) {
    leg.opened_bar = eng.closed_bars_count;
    leg.atr_vv = sig.atr14_px;
    leg.q1m_cb_mult = sig.cb_mult;
    leg.q1m_max_hold_bars = sig.max_hold_bars;
    leg.trail_mode = "soft".into();
    leg.cb_price_pct = 0.0;
    leg.trail_active = false;
    leg.runner_sl_price = None;

    let sf = leg.side as f64;
    let raw_sl = (leg.entry - sf * sig.sl_mult * sig.atr14_px).max(leg.entry * 0.05);
    leg.sl_price = Some(quantize_f64(raw_sl, &info.tick, RoundingStrategy::MidpointNearestEven));
    let raw_act = (leg.entry + sf * sig.act_mult * sig.atr14_px).max(leg.entry * 0.05);
    leg.act_price = Some(quantize_f64(raw_act, &info.tick, RoundingStrategy::MidpointNearestEven));
}

pub fn eval_auto_quant_leg(
    sym: &str,
    cfg: &StratCfg,
    info: &SymbolInfo,
    eng: &mut VolStepEngine,
    leg: &mut Leg,
    price: f64,
    oi_delta: Option<f64>,
    logs: &mut Vec<LogLine>,
) -> Option<CloseCmd> {
    let is_v2 = cfg.trail_strategy == "auto_quant_v2";
    let qa = eng.get_quant_analysis(Some(price), leg.side, Some(leg.entry));
    let v2 = if is_v2 {
        Some(eng.get_quant_v2_signals(Some(price), oi_delta))
    } else {
        None
    };
    let cur_roi = calc_net_roi(cfg, leg.entry, price, leg.side, None);
    let peak_roi = calc_net_roi(cfg, leg.entry, leg.peak, leg.side, None);
    let cur_px_pct = if leg.entry > 0.0 {
        (leg.side as f64) * (price / leg.entry - 1.0) * 100.0
    } else {
        0.0
    };
    let peak_px_pct = if leg.entry > 0.0 {
        (leg.side as f64) * (leg.peak / leg.entry - 1.0) * 100.0
    } else {
        0.0
    };

    let flow_fast = eng.get_agg_flow(10.0);
    let flow_win = eng.get_agg_flow(25.0);
    let mut opp_pct = if leg.side == 1 {
        flow_fast.sell_pct
    } else {
        flow_fast.buy_pct
    };
    if opp_pct.is_none() {
        opp_pct = if leg.side == 1 {
            flow_win.sell_pct
        } else {
            flow_win.buy_pct
        };
    }
    let fav_pct = opp_pct.map(|o| 100.0 - o);
    let adapt_vol = v2.as_ref().map_or(5000.0, |x| x.adapt_min_vol);
    let same_live_cont = v2.as_ref().is_some_and(|x| {
        eng.next_sr_active
            && ((leg.side == 1 && eng.next_sr_dir.as_deref() == Some("LONG"))
                || (leg.side == -1 && eng.next_sr_dir.as_deref() == Some("SHORT")))
            && x.live_dwell_sec >= 3.0
            && fav_pct.is_some_and(|f| f >= 55.0)
            && peak_px_pct < qa.p75
    });

    // 1. Statistical AutoSL check
    if let Some(aq_sl) = leg.aq_sl_px {
        let sl_hit = (leg.side == 1 && price <= aq_sl) || (leg.side == -1 && price >= aq_sl);
        if sl_hit {
            leg.closing = true;
            leg.trail_lock_price = Some(aq_sl);
            leg.aq_state = "EXIT".into();
            leg.aq_reason = format!("Kena batas AutoSL {:+.1}% ROI", cur_roi * 100.0);
            return Some(CloseCmd {
                ps: leg.ps.clone(),
                why: "aq_sl".into(),
                lock_price: Some(aq_sl),
            });
        }
    }

    // 2. BE Gate & Adaptive Target Ladder
    let gate_roi_min = {
        let raw_px = leg.entry * (1.0 + (leg.side as f64) * (qa.gate_pct / 100.0));
        let r = calc_net_roi(cfg, leg.entry, raw_px, leg.side, None);
        (if is_v2 { 0.22_f64 } else { 0.12_f64 }).max(r)
    };
    let gate_roi = gate_roi_min.min(if is_v2 { 0.40 } else { 0.35 });
    let decimals = eng.price_decimals;
    let tag = leg.tag(cfg);

    if peak_roi >= gate_roi {
        let be_lock_lvl = if is_v2 { 0.03 } else { 0.02 };
        if !leg.aq_be_locked {
            leg.aq_be_locked = true;
            leg.trail_active = true;
            let be_floor = calc_roi_px(cfg, leg.entry, be_lock_lvl, leg.side, Some(cfg.taker_fee));
            let q_floor = quantize_f64(be_floor, &info.tick, RoundingStrategy::MidpointNearestEven);
            leg.aq_floor_px = Some(q_floor);
            logs.push(LogLine {
                msg: format!(
                    "{} {} AutoQuant BE GATE AKTIF (+{:.1}% ROI) | Floor @ {}",
                    sym,
                    tag,
                    peak_roi * 100.0,
                    fmt_price(decimals, Some(q_floor))
                ),
                style: "bright_green",
                level: "info",
            });
        }

        let mut lock_roi = if peak_roi < 1.00 {
            let pb_allow = if is_v2 {
                (peak_roi * 0.40).max(0.26)
            } else {
                (peak_roi * 0.35).max(0.22)
            };
            (peak_roi - pb_allow).max(be_lock_lvl)
        } else if peak_roi < 2.00 {
            (peak_roi * 0.68).max(be_lock_lvl)
        } else {
            (peak_roi * 0.76).max(be_lock_lvl)
        };

        let in_climax_pucuk = is_v2
            && (peak_px_pct >= qa.fibo_2618_pct || (leg.aq_stretch && peak_roi >= 0.45));
        if in_climax_pucuk
            && v2.as_ref().is_some_and(|x| x.vol_ratio >= 1.75)
            && opp_pct.is_some_and(|o| o >= 64.0)
            && oi_delta.is_none_or(|d| d <= -0.15)
        {
            lock_roi = lock_roi.max(peak_roi * 0.80);
        }

        let mut dyn_floor = quantize_f64(
            calc_roi_px(cfg, leg.entry, lock_roi, leg.side, Some(cfg.taker_fee)),
            &info.tick,
            RoundingStrategy::MidpointNearestEven,
        );

        let ratchet_ready =
            !is_v2 || peak_px_pct >= qa.p75.max(1.8) || peak_roi >= 0.45;
        if ratchet_ready {
            if let (Some(conf_sr), Some(conf_vol)) = (eng.confirmed_sr, eng.confirmed_vol_value) {
                let cush_dist = if is_v2 {
                    let mae_buf = if leg.entry > 0.0 {
                        leg.entry * (qa.mae_p50 / 100.0)
                    } else {
                        0.0
                    };
                    (1.25 * conf_vol).max(mae_buf)
                } else {
                    0.45 * conf_vol
                };
                let sr_cushion = conf_sr - (leg.side as f64) * cush_dist;
                let sr_roi = calc_net_roi(cfg, leg.entry, sr_cushion, leg.side, Some(cfg.taker_fee));
                if sr_roi > lock_roi
                    && ((leg.side == 1 && sr_cushion < price)
                        || (leg.side == -1 && sr_cushion > price))
                {
                    dyn_floor =
                        quantize_f64(sr_cushion, &info.tick, RoundingStrategy::MidpointNearestEven);
                }
            }
        }

        let should_raise = match leg.aq_floor_px {
            None => true,
            Some(prev) => (leg.side == 1 && dyn_floor > prev) || (leg.side == -1 && dyn_floor < prev),
        };
        if should_raise {
            leg.aq_floor_px = Some(dyn_floor);
        }

        for (ms, done_flag) in [
            (1.0_f64, &mut leg.aq_ms_100),
            (2.0_f64, &mut leg.aq_ms_200),
            (3.0_f64, &mut leg.aq_ms_300),
        ] {
            if peak_roi >= ms && !*done_flag {
                *done_flag = true;
                let fl_px = leg.aq_floor_px.unwrap_or(dyn_floor);
                let fl_roi = calc_net_roi(cfg, leg.entry, fl_px, leg.side, None) * 100.0;
                logs.push(LogLine {
                    msg: format!(
                        "{} {} AutoQuant MILESTONE +{}% ROI! Floor naik ke +{:.0}% ROI (@ {})",
                        sym,
                        tag,
                        (ms * 100.0) as i32,
                        fl_roi,
                        fmt_price(decimals, Some(fl_px))
                    ),
                    style: "bright_green",
                    level: "success",
                });
            }
        }

        let f1618_px = qa.fibo_1618_px.unwrap_or(price);
        let f2618_px = qa.fibo_2618_px.unwrap_or(price);
        let f3618_px = qa.fibo_3618_px.unwrap_or(price);
        if (leg.side == 1 && leg.peak < f1618_px) || (leg.side == -1 && leg.peak > f1618_px) {
            leg.aq_target_label = "Fibo 1.618".into();
            leg.aq_target_px =
                Some(quantize_f64(f1618_px, &info.tick, RoundingStrategy::MidpointNearestEven));
        } else if (leg.side == 1 && leg.peak < f2618_px) || (leg.side == -1 && leg.peak > f2618_px) {
            leg.aq_target_label = "Fibo 2.618".into();
            leg.aq_target_px =
                Some(quantize_f64(f2618_px, &info.tick, RoundingStrategy::MidpointNearestEven));
        } else {
            leg.aq_target_label = "Fibo 3.618".into();
            leg.aq_target_px =
                Some(quantize_f64(f3618_px, &info.tick, RoundingStrategy::MidpointNearestEven));
        }

        // 3A. Floor hit
        if let Some(floor_px) = leg.aq_floor_px {
            if (leg.side == 1 && price <= floor_px) || (leg.side == -1 && price >= floor_px) {
                leg.closing = true;
                leg.trail_lock_price = Some(floor_px);
                leg.aq_state = "EXIT".into();
                leg.aq_reason = format!("Floor terkunci @ {}", fmt_price(decimals, Some(floor_px)));
                return Some(CloseCmd {
                    ps: leg.ps.clone(),
                    why: "aq_floor".into(),
                    lock_price: Some(floor_px),
                });
            }
        }

        // 3B. Distribution flow exit
        let in_exp_zone =
            peak_roi >= 0.80 || (peak_px_pct >= qa.fibo_1618_pct && peak_roi >= 0.50);
        let roi_pullback = peak_roi - cur_roi;
        let need_pb = if same_live_cont {
            (peak_roi * 0.18).max(0.18)
        } else {
            (peak_roi * 0.14).max(0.15)
        };
        let has_heavy_dist = flow_fast.trades >= 12 && flow_fast.total_vol >= adapt_vol;
        let oi_confirms =
            oi_delta.is_some_and(|d| d < -0.20) || opp_pct.is_some_and(|o| o >= 75.0);
        if !same_live_cont
            && in_exp_zone
            && roi_pullback >= need_pb
            && has_heavy_dist
            && opp_pct.is_some_and(|o| o >= 70.0)
            && oi_confirms
        {
            let opp_v = opp_pct.unwrap_or(0.0);
            leg.closing = true;
            leg.trail_lock_price = Some(price);
            leg.aq_state = "EXIT".into();
            leg.aq_reason = format!("Distribusi aggTrade {:.0}%", opp_v);
            logs.push(LogLine {
                msg: format!(
                    "{} {} AutoQuant FLOW EXIT @ {} (Peak +{:.1}% ROI, OppFlow {:.0}%)",
                    sym,
                    tag,
                    fmt_price(decimals, Some(price)),
                    peak_roi * 100.0,
                    opp_v
                ),
                style: "bright_green",
                level: "success",
            });
            return Some(CloseCmd {
                ps: leg.ps.clone(),
                why: "aq_flow".into(),
                lock_price: Some(price),
            });
        }

        let flow_txt = fav_pct
            .map(|f| format!("Flow +{:.0}%", f))
            .unwrap_or_else(|| "Tren Aktif".into());
        let oi_txt = oi_delta
            .map(|d| format!(" | OI {:+.1}%", d))
            .unwrap_or_default();
        if same_live_cont {
            leg.aq_state = "HOLD".into();
            leg.aq_reason = format!("S/R Live Lanjut | {}{}", flow_txt, oi_txt);
        } else if fav_pct.is_some_and(|f| f >= 52.0) && oi_delta.is_none_or(|d| d >= -0.3) {
            leg.aq_state = "HOLD".into();
            leg.aq_reason = format!("{}{}", flow_txt, oi_txt);
        } else if opp_pct.is_some_and(|o| o >= 60.0) {
            leg.aq_state = "WATCH".into();
            leg.aq_reason = format!("Pullback {:.0}%{}", opp_pct.unwrap_or(0.0), oi_txt);
        } else {
            let fl_px = leg.aq_floor_px.unwrap_or(dyn_floor);
            leg.aq_state = "LOCK".into();
            leg.aq_reason = format!(
                "Floor +{:.0}% ROI",
                calc_net_roi(cfg, leg.entry, fl_px, leg.side, None) * 100.0
            );
        }
    } else if opp_pct.is_some_and(|o| o >= 62.0) && cur_px_pct < 0.0 {
        leg.aq_state = "WATCH".into();
        leg.aq_reason = format!("Tekanan balik {:.0}%", opp_pct.unwrap_or(0.0));
    } else {
        let flow_txt = fav_pct
            .map(|f| format!("Flow +{:.0}%", f))
            .unwrap_or_else(|| "Pantau S/R".into());
        leg.aq_state = "MONITOR".into();
        leg.aq_reason = format!("{} | Menunggu BE +{:.0}%", flow_txt, gate_roi * 100.0);
    }

    if (leg.aq_state == "HOLD" || leg.aq_state == "WATCH")
        && leg.aq_last_log_state != leg.aq_state
        && cur_roi >= 0.25
    {
        leg.aq_last_log_state = leg.aq_state.clone();
        logs.push(LogLine {
            msg: format!(
                "{} {} AutoQuant {}: {} (Target {})",
                sym, tag, leg.aq_state, leg.aq_reason, leg.aq_target_label
            ),
            style: "cyan",
            level: "info",
        });
    }

    None
}

pub fn fvg_leg_exit_reason(
    cfg: &StratCfg,
    eng: &VolStepEngine,
    leg: &Leg,
    high_p: f64,
    low_p: f64,
    close_p: f64,
    is_step: bool,
    step_dir: i32,
    cur_bar: usize,
    exit_mode: &str,
    max_hold: usize,
) -> Option<&'static str> {
    if is_step && step_dir != 0 && step_dir != leg.side {
        return Some("next");
    }
    if max_hold > 0 && leg.opened_bar > 0 && cur_bar.saturating_sub(leg.opened_bar) >= max_hold {
        return Some("max_hold");
    }
    if exit_mode != "fvg_cut_zone_or_sr" {
        return None;
    }

    if let Some(trig_id) = leg.fvg_trigger_id {
        let mit_by_id = eng.fvg_engine.last_mitigated_ids.contains(&trig_id);
        let mit_bull = leg.side == 1
            && leg.fvg_trigger_bot.is_some_and(|b| b > 0.0 && close_p < b);
        let mit_bear = leg.side == -1
            && leg.fvg_trigger_top.is_some_and(|t| t > 0.0 && close_p > t);
        if mit_by_id || mit_bull || mit_bear {
            return Some("fvg_mitigated");
        }
    }

    let cur_roi = calc_net_roi(cfg, leg.entry, close_p, leg.side, None);
    if cur_roi > 0.0 {
        if let Some(opp_fvg) = eng.fvg_engine.nearest_opposite_fvg(leg.side, close_p) {
            let touched_opp = (leg.side == 1 && high_p >= opp_fvg.bot)
                || (leg.side == -1 && low_p <= opp_fvg.top);
            if touched_opp {
                return Some("fvg_opp_tp");
            }
        }
    }
    None
}

pub fn aq_v2_allow_entry(
    eng: &mut VolStepEngine,
    step_dir: i32,
    close_p: f64,
    oi_delta: Option<f64>,
) -> (bool, String) {
    let v2 = eng.get_quant_v2_signals(Some(close_p), oi_delta);
    let qa = eng.get_quant_analysis(Some(close_p), step_dir, Some(close_p));
    let dom_dir = v2.dominant_dir;
    let eff_vol = v2.vol_ratio.max(v2.last_vol_ratio);

    let (flow, fav_pct) = if v2.flow15.trades >= 4 {
        let fav = if step_dir == 1 {
            v2.flow15.buy_pct
        } else {
            v2.flow15.sell_pct
        };
        (&v2.flow15, fav)
    } else {
        let fav = if step_dir == 1 {
            v2.flow45.buy_pct
        } else {
            v2.flow45.sell_pct
        };
        (&v2.flow45, fav)
    };
    let trades = flow.trades;
    let tot_vol = flow.total_vol;
    let f15_fav = if step_dir == 1 {
        v2.flow15.buy_pct
    } else {
        v2.flow15.sell_pct
    };
    let f45_fav = if step_dir == 1 {
        v2.flow45.buy_pct
    } else {
        v2.flow45.sell_pct
    };

    let is_counter = dom_dir != 0 && dom_dir != step_dir;
    let is_neutral = dom_dir == 0;
    let mut req_flow: f64 = if is_counter {
        62.0
    } else if is_neutral {
        60.0
    } else {
        56.0
    };
    let min_req_vol = (v2.adapt_min_vol * if is_counter { 0.75 } else { 0.65 }).max(1200.0);

    let is_er = eng.vol_type.eq_ignore_ascii_case("er");
    if is_er && eng.eff_ratio < 0.18 {
        req_flow = req_flow.max(63.0);
        if eff_vol < 1.25 {
            return (
                false,
                format!(
                    "SKIP ER Chop (ER {:.0}%, Vol {:.1}x < 1.25x)",
                    eng.eff_ratio * 100.0,
                    eff_vol
                ),
            );
        }
    }

    let cur_step_ext = eng.cur_pct.map_or(0.0, |p| p.abs());
    let max_chase = (qa.p75 * 1.25).max(qa.p50 * 2.2);
    if cur_step_ext > max_chase && fav_pct.is_none_or(|f| f < 64.0) {
        return (
            false,
            format!(
                "SKIP Chase Pucuk (Step {:.2}% > {:.2}%, Flow {:.0}%)",
                cur_step_ext,
                max_chase,
                fav_pct.unwrap_or(0.0)
            ),
        );
    }

    if v2.flow15.trades >= 6 && v2.flow45.trades >= 10 {
        if let (Some(f15), Some(f45)) = (f15_fav, f45_fav) {
            if f15 < (f45 - 8.0) && f15 < 52.0 {
                return (
                    false,
                    format!("SKIP Flow Melemah (15s {:.0}% < 45s {:.0}%)", f15, f45),
                );
            }
        }
    }

    let oi_ok = !is_counter || oi_delta.is_none_or(|d| d >= -0.30);
    let vol_ok = !is_counter || eff_vol >= 0.90;
    let flow_ok =
        trades >= 6 && tot_vol >= min_req_vol && fav_pct.is_some_and(|f| f >= req_flow);

    if flow_ok && vol_ok && oi_ok {
        let mode_tag = if is_counter {
            "counter-trend"
        } else if is_neutral {
            "netral"
        } else {
            "searah"
        };
        return (
            true,
            format!(
                "v2 {} lolos (Flow {:.0}%, Vol {:.1}x)",
                mode_tag,
                fav_pct.unwrap_or(0.0),
                eff_vol
            ),
        );
    }

    let fav_lbl = fav_pct
        .map(|f| format!("{:.0}%", f))
        .unwrap_or_else(|| "0%".into());
    let lbl = if is_counter {
        "SKIP Counter-Trend"
    } else if is_neutral {
        "SKIP Sideways"
    } else {
        "SKIP Flow Lemah"
    };
    (
        false,
        format!(
            "{} (Bias {}, Flow {}/{}t ${:.0}, Vol {:.1}x)",
            lbl, v2.bias_label, fav_lbl, trades, tot_vol, eff_vol
        ),
    )
}

pub fn aq_allow_sr_exit(
    cfg: &StratCfg,
    eng: &mut VolStepEngine,
    leg: &Leg,
    is_live_bar: bool,
    cur_px: f64,
    oi_delta: Option<f64>,
) -> (bool, String) {
    let is_v2 = cfg.trail_strategy == "auto_quant_v2";
    let flow = eng.get_agg_flow(15.0);
    let trades = flow.trades;
    let tot_vol = flow.total_vol;
    let opp_pct = if leg.side == 1 {
        flow.sell_pct
    } else {
        flow.buy_pct
    };
    let cur_roi = if cur_px > 0.0 {
        calc_net_roi(cfg, leg.entry, cur_px, leg.side, None)
    } else {
        0.0
    };
    let v2 = if is_v2 {
        Some(eng.get_quant_v2_signals(Some(cur_px), oi_delta))
    } else {
        None
    };
    let adapt_vol = v2.as_ref().map_or(3500.0, |x| x.adapt_min_vol);

    if is_v2 && is_live_bar {
        let dwell = v2.as_ref().map_or(0.0, |x| x.live_dwell_sec);
        if dwell < 4.0 {
            return (false, format!("v2 tahan kedip ({:.1}s < 4s)", dwell));
        }
    }

    if leg.aq_be_locked && cur_roi >= 0.25 {
        let mut above_floor = true;
        if let Some(fl) = leg.aq_floor_px {
            if cur_px > 0.0 {
                above_floor = if leg.side == 1 {
                    cur_px > fl
                } else {
                    cur_px < fl
                };
            }
        }
        if above_floor {
            let heavy_rev =
                trades >= 10 && tot_vol >= adapt_vol && opp_pct.is_some_and(|o| o >= 68.0);
            if !heavy_rev {
                return (
                    false,
                    format!("HOLD di atas Floor ({:+.0}% ROI)", cur_roi * 100.0),
                );
            }
        }
    }

    if let Some(ref v2_sig) = v2 {
        if is_live_bar {
            let mut near_half_sl = false;
            if let Some(aq_sl) = leg.aq_sl_px {
                if cur_px > 0.0 && leg.entry > 0.0 {
                    let sl_roi = calc_net_roi(cfg, leg.entry, aq_sl, leg.side, None);
                    if sl_roi < 0.0 && cur_roi <= (sl_roi * 0.55) {
                        near_half_sl = true;
                    }
                }
            }
            let strong_rev =
                trades >= 8 && tot_vol >= adapt_vol && opp_pct.is_some_and(|o| o >= 62.0);
            let deep_rev = near_half_sl
                && trades >= 4
                && tot_vol >= (adapt_vol * 0.5).max(1000.0)
                && opp_pct.is_some_and(|o| o >= 55.0);
            if strong_rev || deep_rev {
                return (true, String::new());
            }
            let opp_lbl = opp_pct
                .map(|o| format!("{:.0}%", o))
                .unwrap_or_else(|| "0%".into());
            return (
                false,
                format!(
                    "v2 tahan noise live ({}t ${:.0}, Lawan {})",
                    trades, tot_vol, opp_lbl
                ),
            );
        } else if cur_roi >= -0.10 && v2_sig.dominant_dir == leg.side {
            let opp_dir = -leg.side;
            let (ok_flip, _) = aq_v2_allow_entry(eng, opp_dir, cur_px, oi_delta);
            if !ok_flip {
                return (
                    false,
                    format!("v2 tahan flip lemah (Bias tetap {})", v2_sig.bias_label),
                );
            }
        }
        return (true, String::new());
    }

    if is_live_bar
        && cur_roi <= 0.05
        && trades >= 6
        && tot_vol >= 1500.0
        && opp_pct.is_some_and(|o| o < 58.0)
    {
        return (
            false,
            format!(
                "Tahan fake wick (Flow searah {:.0}%)",
                100.0 - opp_pct.unwrap_or(0.0)
            ),
        );
    }

    (true, String::new())
}

pub fn eval_trail_tick(
    sym: &str,
    cfg: &StratCfg,
    info: &SymbolInfo,
    eng: &mut VolStepEngine,
    legs: &mut std::collections::HashMap<String, Leg>,
    long_px: f64,
    short_px: Option<f64>,
    oi_delta: Option<f64>,
    logs: &mut Vec<LogLine>,
    close_cmds: &mut Vec<CloseCmd>,
    verify_tps: &mut Vec<VerifyTpCmd>,
) {
    if legs.is_empty() || long_px <= 0.0 {
        return;
    }
    let sh_px = short_px.filter(|&p| p > 0.0).unwrap_or(long_px);
    let strat = cfg.trail_strategy.as_str();
    let decimals = eng.price_decimals;
    let cur_bar_open = eng.candle_open_time;
    let now_ts_ms = now_ms();

    let keys: Vec<String> = legs.keys().cloned().collect();
    for ps in keys {
        let Some(leg) = legs.get_mut(&ps) else {
            continue;
        };
        if leg.closing || leg.limit_exit_oid.is_some() {
            continue;
        }
        let price = if leg.side == 1 { long_px } else { sh_px };
        if price <= 0.0 {
            continue;
        }
        if leg.side == 1 {
            if price > leg.peak {
                leg.peak = price;
            }
        } else if price < leg.peak {
            leg.peak = price;
        }

        let tag = leg.tag(cfg);

        match strat {
            "stepped" => {
                let peak_roi = calc_net_roi(cfg, leg.entry, leg.peak, leg.side, None);
                if !leg.trail_active && peak_roi >= cfg.step1_act_roi {
                    leg.trail_active = true;
                    leg.stepped_tier = 1;
                    logs.push(LogLine {
                        msg: format!(
                            "📈 {} {} STEPPED TRAIL AKTIF (Tier 1: +{}%)! Callback: {}%",
                            sym,
                            tag,
                            cfg.step1_act_roi * 100.0,
                            cfg.step1_cb_roi
                        ),
                        style: "bright_green",
                        level: "info",
                    });
                }
                if leg.trail_active {
                    let cb = if peak_roi >= cfg.step3_act_roi {
                        if leg.stepped_tier < 3 {
                            leg.stepped_tier = 3;
                            logs.push(LogLine {
                                msg: format!(
                                    "🚀 {} {} STEPPED TIER 3 AKTIF (+{}%)! Callback: {}%",
                                    sym,
                                    tag,
                                    cfg.step3_act_roi * 100.0,
                                    cfg.step3_cb_roi
                                ),
                                style: "bright_green",
                                level: "info",
                            });
                        }
                        cfg.step3_cb_roi
                    } else if peak_roi >= cfg.step2_act_roi {
                        if leg.stepped_tier < 2 {
                            leg.stepped_tier = 2;
                            logs.push(LogLine {
                                msg: format!(
                                    "🔥 {} {} STEPPED TIER 2 AKTIF (+{}%)! Callback: {}%",
                                    sym,
                                    tag,
                                    cfg.step2_act_roi * 100.0,
                                    cfg.step2_cb_roi
                                ),
                                style: "bright_green",
                                level: "info",
                            });
                        }
                        cfg.step2_cb_roi
                    } else {
                        cfg.step1_cb_roi
                    };

                    let lock_roi = peak_roi - (cb / 100.0);
                    let dyn_sl = calc_roi_px(cfg, leg.entry, lock_roi, leg.side, None);
                    if leg.sl_price.is_none_or(|prev| {
                        (leg.side == 1 && dyn_sl > prev) || (leg.side == -1 && dyn_sl < prev)
                    }) {
                        leg.sl_price = Some(dyn_sl);
                    }

                    if let Some(sl) = leg.sl_price {
                        if (leg.side == 1 && price <= sl) || (leg.side == -1 && price >= sl) {
                            leg.closing = true;
                            leg.trail_lock_price = Some(sl);
                            close_cmds.push(CloseCmd {
                                ps: leg.ps.clone(),
                                why: format!("StepTrail T{}", leg.stepped_tier),
                                lock_price: Some(sl),
                            });
                        }
                    }
                }
            }
            "hybrid" => {
                if leg.is_full_runner {
                    let peak_roi = calc_net_roi(cfg, leg.entry, leg.peak, leg.side, None);
                    if !leg.trail_active && peak_roi >= cfg.hyb_runner_be_roi {
                        leg.trail_active = true;
                        let be_px = calc_roi_px(
                            cfg,
                            leg.entry,
                            cfg.hyb_runner_be_roi,
                            leg.side,
                            Some(cfg.taker_fee),
                        );
                        let q_be = quantize_f64(
                            be_px,
                            &info.tick,
                            RoundingStrategy::MidpointNearestEven,
                        );
                        leg.runner_sl_price = Some(q_be);
                        logs.push(LogLine {
                            msg: format!(
                                "★ {} {} FULL RUNNER AKTIF @ peak ROI +{:.2}%! Lock BE @ {} (+{}% Net ROI)",
                                sym,
                                tag,
                                peak_roi * 100.0,
                                fmt_price(decimals, Some(q_be)),
                                cfg.hyb_runner_be_roi * 100.0
                            ),
                            style: "bright_green",
                            level: "info",
                        });
                    }
                } else if !leg.tp1_done && leg.tp1_oid.is_some() {
                    if let Some(tp1_px) = leg.tp1_price {
                        let tp1_hit = (leg.side == 1 && price >= tp1_px)
                            || (leg.side == -1 && price <= tp1_px);
                        if tp1_hit {
                            verify_tps.push(VerifyTpCmd {
                                ps: leg.ps.clone(),
                                idx: 1,
                            });
                        }
                    }
                }

                if (leg.tp1_done || leg.is_full_runner) && leg.trail_active {
                    let peak_roi = calc_net_roi(cfg, leg.entry, leg.peak, leg.side, None);
                    let lock_roi = cfg
                        .hyb_runner_be_roi
                        .max(peak_roi - (cfg.hyb_runner_cb_roi / 100.0));
                    let dyn_sl =
                        calc_roi_px(cfg, leg.entry, lock_roi, leg.side, Some(cfg.taker_fee));
                    if leg.runner_sl_price.is_none_or(|prev| {
                        (leg.side == 1 && dyn_sl > prev) || (leg.side == -1 && dyn_sl < prev)
                    }) {
                        leg.runner_sl_price = Some(dyn_sl);
                    }
                    if let Some(rsl) = leg.runner_sl_price {
                        if (leg.side == 1 && price <= rsl) || (leg.side == -1 && price >= rsl) {
                            leg.closing = true;
                            leg.trail_lock_price = Some(rsl);
                            close_cmds.push(CloseCmd {
                                ps: leg.ps.clone(),
                                why: "hyb_runner".into(),
                                lock_price: Some(rsl),
                            });
                        }
                    }
                }
            }
            "tp_runner" => {
                if leg.is_full_runner {
                    if !leg.tp1_done {
                        if let Some(tp1_px) = leg.tp1_price {
                            if (leg.side == 1 && price >= tp1_px)
                                || (leg.side == -1 && price <= tp1_px)
                            {
                                leg.tp1_done = true;
                                leg.tp1_bar_open_time = Some(cur_bar_open);
                                leg.trail_active = true;
                                let be_val = if cfg.tp_runner_basis == "price" {
                                    cfg.tp_be_px_pct
                                } else {
                                    cfg.tp_be_roi
                                };
                                let be_px = calc_tp_runner_be_px(cfg, leg.entry, be_val, leg.side);
                                let q_be = quantize_f64(
                                    be_px,
                                    &info.tick,
                                    RoundingStrategy::MidpointNearestEven,
                                );
                                leg.runner_sl_price = Some(q_be);
                                logs.push(LogLine {
                                    msg: format!(
                                        "★ {} {} TP1 Full Runner tersentuh @ {}! BE aktif next bar @ {}",
                                        sym,
                                        tag,
                                        fmt_price(decimals, Some(price)),
                                        fmt_price(decimals, Some(q_be))
                                    ),
                                    style: "bright_green",
                                    level: "info",
                                });
                            }
                        }
                    }
                } else {
                    if !leg.tp1_done && leg.tp1_oid.is_some() {
                        if let Some(tp1_px) = leg.tp1_price {
                            if ((leg.side == 1 && price >= tp1_px)
                                || (leg.side == -1 && price <= tp1_px))
                                && (now_ts_ms - leg.tp1_last_chk_ms) >= 700
                            {
                                leg.tp1_last_chk_ms = now_ts_ms;
                                verify_tps.push(VerifyTpCmd {
                                    ps: leg.ps.clone(),
                                    idx: 1,
                                });
                            }
                        }
                    }
                    if leg.tp1_done && !leg.tp2_done && leg.tp2_oid.is_some() {
                        if let Some(tp2_px) = leg.tp2_price {
                            if ((leg.side == 1 && price >= tp2_px)
                                || (leg.side == -1 && price <= tp2_px))
                                && (now_ts_ms - leg.tp2_last_chk_ms) >= 700
                            {
                                leg.tp2_last_chk_ms = now_ts_ms;
                                verify_tps.push(VerifyTpCmd {
                                    ps: leg.ps.clone(),
                                    idx: 2,
                                });
                            }
                        }
                    }
                }

                let be_bar_ready = leg
                    .tp1_bar_open_time
                    .is_some_and(|t1| cur_bar_open > t1);
                if leg.tp1_done && be_bar_ready {
                    if let Some(rsl) = leg.runner_sl_price {
                        if (leg.side == 1 && price <= rsl) || (leg.side == -1 && price >= rsl) {
                            leg.closing = true;
                            leg.trail_lock_price = Some(rsl);
                            close_cmds.push(CloseCmd {
                                ps: leg.ps.clone(),
                                why: "tp_be".into(),
                                lock_price: Some(rsl),
                            });
                        }
                    }
                }
            }
            s if is_aq_strategy(s) => {
                if let Some(cmd) = eval_auto_quant_leg(sym, cfg, info, eng, leg, price, oi_delta, logs) {
                    close_cmds.push(cmd);
                }
            }
            "follow_sr" => {
                if let Some(rsl) = leg.runner_sl_price {
                    if (leg.side == 1 && price <= rsl) || (leg.side == -1 && price >= rsl) {
                        leg.closing = true;
                        leg.trail_lock_price = Some(rsl);
                        close_cmds.push(CloseCmd {
                            ps: leg.ps.clone(),
                            why: "follow_sr".into(),
                            lock_price: Some(rsl),
                        });
                    }
                }
            }
            "atr_wide" | "atr_scalp" | "quant_v2" | "quantum_1m" => {
                let is_scalp = is_scalp_family(&cfg.trail_strategy);
                let is_q2 = cfg.trail_strategy == "quant_v2";
                let is_q1m = cfg.trail_strategy == "quantum_1m";
                let max_hold = if is_q1m {
                    leg.q1m_max_hold_bars
                } else if is_scalp {
                    cfg.scalp_max_hold_bars
                } else {
                    cfg.atr_max_hold_bars
                };
                let cb_mult = if is_q1m {
                    leg.q1m_cb_mult
                } else if is_scalp {
                    cfg.scalp_cb_mult
                } else {
                    cfg.atr_cb_mult
                };
                let label_tag = if is_q1m {
                    "Q1M-HFT"
                } else if is_q2 {
                    "QUANT-V2"
                } else if is_scalp {
                    "ATR-SCALP"
                } else {
                    "ATR-WIDE"
                };
                let close_why = if is_q1m {
                    "quantum_1m_trail"
                } else if is_scalp {
                    "atr_scalp_runner"
                } else {
                    "atr_wide_trail"
                };

                if max_hold > 0
                    && eng.closed_bars_count.saturating_sub(leg.opened_bar) >= max_hold
                {
                    leg.closing = true;
                    leg.trail_lock_price = Some(price);
                    close_cmds.push(CloseCmd {
                        ps: leg.ps.clone(),
                        why: "max_hold".into(),
                        lock_price: Some(price),
                    });
                    continue;
                }

                if is_scalp && !leg.tp1_done {
                    if let Some(tp1_px) = leg.tp1_price {
                        let tp_hit = (leg.side == 1 && price >= tp1_px) || (leg.side == -1 && price <= tp1_px);
                        if tp_hit {
                            if leg.is_full_runner || leg.tp1_oid.is_none() {
                                leg.tp1_done = true;
                                leg.tp1_bar_open_time = Some(cur_bar_open);
                                let be_raw = if leg.side == 1 { leg.entry * 1.0012 } else { leg.entry * 0.9988 };
                                let q_be = quantize_f64(be_raw, &info.tick, RoundingStrategy::MidpointNearestEven);
                                leg.runner_sl_price = Some(q_be);
                                logs.push(LogLine {
                                    msg: format!(
                                        "★ {} {} ATR-Scalp TP1 trigger @ {}! Kunci BE @ {}",
                                        sym, tag, fmt_price(decimals, Some(price)), fmt_price(decimals, Some(q_be))
                                    ),
                                    style: "bright_green",
                                    level: "info",
                                });
                            } else if (now_ts_ms - leg.tp1_last_chk_ms) >= 700 {
                                leg.tp1_last_chk_ms = now_ts_ms;
                                verify_tps.push(VerifyTpCmd {
                                    ps: leg.ps.clone(),
                                    idx: 1,
                                });
                            }
                        }
                    }
                }

                if let Some(act_px) = leg.act_price {
                    if !leg.trail_active
                        && ((leg.side == 1 && leg.peak >= act_px)
                            || (leg.side == -1 && leg.peak <= act_px))
                    {
                        leg.trail_active = true;
                        logs.push(LogLine {
                            msg: format!(
                                "📈 {} {} {} TRAIL AKTIF @ peak {} (Cb {:.2}x Step)",
                                sym,
                                tag,
                                label_tag,
                                fmt_price(decimals, Some(leg.peak)),
                                cb_mult
                            ),
                            style: "bright_green",
                            level: "info",
                        });
                    }
                }

                if leg.trail_active && cb_mult > 0.0 && leg.atr_vv > 0.0 {
                    let raw_stop = leg.peak - (leg.side as f64) * cb_mult * leg.atr_vv;
                    let q_stop = quantize_f64(raw_stop, &info.tick, RoundingStrategy::MidpointNearestEven);
                    if leg.runner_sl_price.is_none_or(|prev| {
                        (leg.side == 1 && q_stop > prev) || (leg.side == -1 && q_stop < prev)
                    }) {
                        leg.runner_sl_price = Some(q_stop);
                    }
                }

                let check_runner_sl = !is_scalp
                    || leg.trail_active
                    || (leg.tp1_done && leg.tp1_bar_open_time.is_some_and(|t1| cur_bar_open > t1));
                if check_runner_sl {
                    if let Some(rsl) = leg.runner_sl_price {
                        if (leg.side == 1 && price <= rsl) || (leg.side == -1 && price >= rsl) {
                            leg.closing = true;
                            leg.trail_lock_price = Some(rsl);
                            close_cmds.push(CloseCmd {
                                ps: leg.ps.clone(),
                                why: if leg.trail_active { close_why.into() } else { "tp_be".into() },
                                lock_price: Some(rsl),
                            });
                        }
                    }
                }
            }
            "sr_flip" | "fvg_er_quant" => {}
            _ => {
                if leg.trail_algo.is_some() {
                    continue;
                }
                if let Some(act_px) = leg.act_price {
                    if (leg.side == 1 && leg.peak >= act_px)
                        || (leg.side == -1 && leg.peak <= act_px)
                    {
                        leg.trail_active = true;
                    }
                    if leg.trail_active {
                        if let Some(lvl) = trail_level(cfg, leg) {
                            if (leg.side == 1 && price <= lvl) || (leg.side == -1 && price >= lvl) {
                                leg.closing = true;
                                leg.trail_lock_price = Some(lvl);
                                close_cmds.push(CloseCmd {
                                    ps: leg.ps.clone(),
                                    why: "trail".into(),
                                    lock_price: Some(lvl),
                                });
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Return display label for an exchange-native SL algo order, distinguishing strategy SLs from Emergency SL.
pub fn native_sl_label(cfg: &StratCfg, leg: &Leg) -> &'static str {
    let strat_lbl = match cfg.trail_strategy.as_str() {
        "atr_wide" => Some("SL ATR"),
        "atr_scalp" => Some("SL ATR-Scalp"),
        "quant_v2" => Some("SL Quant V2"),
        "quantum_1m" => Some("SL Q1M"),
        "auto_quant" | "auto_quant_v2" => Some("AQ AutoSL"),
        _ => None,
    };
    let Some(lbl) = strat_lbl else {
        return "SL Darurat";
    };
    if cfg.emergency_sl <= 0.0 {
        return lbl;
    }
    if let Some(sl_px) = leg.sl_price {
        if leg.entry > 0.0 {
            let esl = leg.entry * (1.0 - (leg.side as f64) * cfg.emergency_sl);
            let strat_tighter = (leg.side == 1 && sl_px > esl * 1.0005)
                || (leg.side == -1 && sl_px < esl * 0.9995);
            if strat_tighter {
                return lbl;
            }
        }
    }
    "SL Darurat"
}

pub fn format_close_reason(cfg: &StratCfg, leg: &Leg, why: &str, suffix: &str, fund_rate_pct: f64) -> String {
    let strat = cfg.trail_strategy.as_str();
    match why {
        "next" => {
            if strat == "tp_runner" && leg.tp1_done {
                "Rem (Opp S/R)".into()
            } else if leg.trail_active {
                "Trail (Next S/R)".into()
            } else {
                "SL Next S/R".into()
            }
        }
        "next_same" => {
            if leg.tp2_done {
                "Runner (Next S/R)".into()
            } else {
                "TP1 Rem (Next S/R)".into()
            }
        }
        "live_sl" => "SL Live S/R".into(),
        "trail" => format!("Trail{}", if suffix.is_empty() { " (sw)" } else { suffix }),
        s if s.starts_with("StepTrail") => format!("{}{}", s, suffix),
        "hyb_runner" => format!("Hybrid Runner{}", suffix),
        "tp_be" => {
            let lbl = if leg.tp2_done {
                "Runner BE"
            } else {
                "BE (Post-TP1)"
            };
            format!("{}{}", lbl, suffix)
        }
        "follow_sr" => format!(
            "{}{}",
            if leg.trail_active { "SR Trail SL" } else { "SR Init SL" },
            suffix
        ),
        "fvg_mitigated" => format!("FVG Cut (Mitigated){}", suffix),
        "fvg_opp_tp" => format!("FVG Opp TP{}", suffix),
        "atr_wide_trail" => format!("ATR-Wide Trail{}", suffix),
        "atr_scalp_runner" => format!("ATR-Scalp Runner{}", suffix),
        "max_hold" => format!("Max Hold Exit{}", suffix),
        "aq_floor" => format!("AQ Floor{}", suffix),
        "aq_flow" => format!("AQ Flow Exit{}", suffix),
        "aq_reject" => "AQ Flow Reject".into(),
        "aq_sl" => "AQ SL Cap".into(),
        "stop" => "Stop Bot".into(),
        "emergency" => native_sl_label(cfg, leg).into(),
        "emergency_ui" => "Tutup Manual UI".into(),
        "funding_protect" => format!("Funding Protect ({:+.4}%)", fund_rate_pct),
        "" => "SL Darurat".into(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn dummy_strat_cfg() -> StratCfg {
        StratCfg {
            is_live: false,
            rest_url: "https://demo-fapi.binance.com".into(),
            hedge: false,
            dual_mode: false,
            leverage: 20,
            leverage_mode: "manual".into(),
            margin_pct: 0.25,
            margin_type: "pct".into(),
            margin_fixed: 5.0,
            coin_mode: "manual".into(),
            max_active_coins: 2,
            trail_strategy: "classic".into(),
            trail_mode_type: "price".into(),
            trail_act: 0.006,
            trail_cb_pct: 0.3,
            taker_fee: 0.0005,
            maker_fee: 0.0002,
            emergency_sl: 0.0,
            step1_act_roi: 0.12,
            step1_cb_roi: 7.0,
            step2_act_roi: 0.25,
            step2_cb_roi: 5.0,
            step3_act_roi: 0.50,
            step3_cb_roi: 3.5,
            hyb_tp_roi: 0.12,
            hyb_runner_be_roi: 0.02,
            hyb_runner_cb_roi: 8.0,
            tp_runner_basis: "roi".into(),
            tp1_size: 0.50,
            tp2_size: 0.25,
            tp1_roi: 0.12,
            tp2_roi: 0.25,
            tp_be_roi: 0.0,
            tp1_px_pct: 0.01,
            tp2_px_pct: 0.02,
            tp_be_px_pct: 0.0,
            be_cover_fee: true,
            be_slippage_pct: 0.0005,
            funding_protect: true,
            funding_threshold_pct: 0.01,
            funding_avoid_entry_sec: 300,
            funding_close_sec: 25,
            funding_settle_wait_sec: 15,
            live_sr_cut_loss: true,
            trail_exec_mode: "market".into(),
            trail_limit_timeout_sec: 1.5,
            aq_max_sl_roi: 0.50,
            sr_shift_mode: "prior".into(),
            sr_sl_buffer_pct: 0.0,
            sr_flip_cooldown_min: 3.0,
            fvg_gap_filter: 0.5,
            fvg_mitigate_mode: "candle_close".into(),
            fvg_min_step_pct: 2.0,
            fvg_regime_bars: 36,
            fvg_signal_tier: "tier_a_combo".into(),
            fvg_allow_retest: true,
            fvg_retest_max_age: 10,
            fvg_allow_sr_inside_opp: false,
            fvg_exit_mode: "sr_reverse".into(),
            fvg_max_hold_bars: 48,
            atr_sl_mult: 1.2,
            atr_act_mult: 1.5,
            atr_cb_mult: 0.6,
            atr_max_hold_bars: 120,
            atr_ml_enabled: true,
            atr_ml_top_pct: 30.0,
            scalp_tp1_size: 0.50,
            scalp_tp1_mult: 0.80,
            scalp_sl_mult: 1.25,
            scalp_act_mult: 1.30,
            scalp_cb_mult: 0.50,
            scalp_max_hold_bars: 120,
            scalp_min_step_bp: 35.0,
            scalp_max_atr_bp: 95.0,
            scalp_max_spread_bp: 9.0,
            scalp_hm_min_rank: 0.35,
            scalp_ml_enabled: true,
            scalp_ml_min_prob: 0.55,
            scalp_ml_min_ret_bp: 2.0,
            scalp_anti_destroyer: false,
            scalp_max_step_bp: 130.0,
            scalp_max_loss_roi_pct: 70.0,
            scalp_min_coin_pf: 0.95,
            scalp_coin_max_dd_mult: 2.0,
            scalp_scan_all_coins: true,
            coin_guard_enabled: false,
            coin_guard_max_dd_mult: 2.0,
            coin_guard_loss_streak: 3,
            coin_guard_scanner_mode: false,
            q1m_capvp_enabled: true,
            q1m_min_atr_bp: 60.0,
            q1m_long_min_slope: 2.0,
            q1m_long_min_d15: 0.15,
            q1m_long_max_vw240_atr: 5.0,
            q1m_long_sl_mult: 2.8,
            q1m_long_act_mult: 3.8,
            q1m_long_cb_mult: 1.4,
            q1m_long_max_hold_bars: 240,
            q1m_short_enabled: true,
            q1m_short_min_er60: 0.35,
            q1m_short_min_slope: 2.5,
            q1m_short_max_d15: -0.25,
            q1m_short_sl_mult: 2.0,
            q1m_short_act_mult: 2.2,
            q1m_short_cb_mult: 0.9,
            q1m_short_max_hold_bars: 90,
            q1m_sl_cooldown_min: 30,
        }
    }

    #[test]
    fn test_quantum_1m_champ3_long_short_capvp_and_vwap_cap() {
        let mut cfg = dummy_strat_cfg();
        cfg.trail_strategy = "quantum_1m".into();

        // Build 300 1m bars with strong steady uptrend (EMA21 > EMA60 > EMA240), then pullback to EMA21.
        let mut up_bars = Vec::with_capacity(300);
        let mut px = 100.0_f64;
        for i in 0..299 {
            px *= 1.0004; // steady +4bp/bar climb so VWAP240 stays within 5 ATR
            up_bars.push(crate::ml_quant::MlBar {
                ts_sec: (i as i64) * 60,
                o: px * 0.997,
                h: px * 1.005,
                l: px * 0.995,
                c: px,
                v: 1000.0,
                tbr: 0.65,
                poc: px,
                tick_cnt: 20.0,
                vol_15s_frac: 0.3,
                delta_15s_ratio: 0.25,
                ..Default::default()
            });
        }
        // Pullback final bar below EMA21/VWAP30 with positive d15 > 0.15
        let prev_c = up_bars.last().unwrap().c;
        let pull_c = prev_c * 0.991;
        up_bars.push(crate::ml_quant::MlBar {
            ts_sec: 299 * 60,
            o: prev_c,
            h: prev_c * 1.002,
            l: pull_c * 0.995,
            c: pull_c,
            v: 1500.0,
            tbr: 0.70,
            poc: pull_c,
            tick_cnt: 25.0,
            vol_15s_frac: 0.35,
            delta_15s_ratio: 0.28,
            ..Default::default()
        });
        let sig = eval_quantum_1m_signal(&cfg, &up_bars).expect("expected Champ#3 Long signal");
        assert_eq!(sig.side, 1);
        assert_eq!(sig.sl_mult, 2.8);
        assert_eq!(sig.act_mult, 3.8);
        assert_eq!(sig.cb_mult, 1.4);
        assert_eq!(sig.max_hold_bars, 240);
        assert!(sig.capvp_mult >= 0.50 && sig.capvp_mult <= 1.50);

        // Weak d15 must block Long entry
        let mut weak_d15 = up_bars.clone();
        weak_d15.last_mut().unwrap().delta_15s_ratio = 0.10;
        assert!(eval_quantum_1m_signal(&cfg, &weak_d15).is_none());

        // Tight VWAP240 exhaustion cap must block late blow-off Long
        let mut capped_cfg = cfg.clone();
        capped_cfg.q1m_long_max_vw240_atr = 0.01;
        assert!(eval_quantum_1m_signal(&capped_cfg, &up_bars).is_none());

        // Strict Short: steady downtrend + high ER60 + bounce above VWAP30/EMA21 + d15 < -0.25
        let mut dn_bars = Vec::with_capacity(300);
        let mut dpx = 200.0_f64;
        for i in 0..299 {
            dpx *= 0.9994;
            dn_bars.push(crate::ml_quant::MlBar {
                ts_sec: (i as i64) * 60,
                o: dpx * 1.003,
                h: dpx * 1.005,
                l: dpx * 0.995,
                c: dpx,
                v: 1000.0,
                tbr: 0.35,
                poc: dpx,
                tick_cnt: 20.0,
                vol_15s_frac: 0.3,
                delta_15s_ratio: -0.35,
                ..Default::default()
            });
        }
        let d_prev = dn_bars.last().unwrap().c;
        let bounce_c = d_prev * 1.009;
        dn_bars.push(crate::ml_quant::MlBar {
            ts_sec: 299 * 60,
            o: d_prev,
            h: bounce_c * 1.005,
            l: d_prev * 0.998,
            c: bounce_c,
            v: 1500.0,
            tbr: 0.30,
            poc: bounce_c,
            tick_cnt: 25.0,
            vol_15s_frac: 0.4,
            delta_15s_ratio: -0.35,
            ..Default::default()
        });
        let s_sig = eval_quantum_1m_signal(&cfg, &dn_bars).expect("expected StrictShort signal");
        assert_eq!(s_sig.side, -1);
        assert_eq!(s_sig.sl_mult, 2.0);
        assert_eq!(s_sig.act_mult, 2.2);
        assert_eq!(s_sig.cb_mult, 0.9);
        assert_eq!(s_sig.max_hold_bars, 90);
        assert!(s_sig.er60 >= 0.35);

        // If ER60 threshold unattainable (e.g. 0.99), StrictShort rejects
        let mut strict_er = cfg.clone();
        strict_er.q1m_short_min_er60 = 0.99;
        assert!(eval_quantum_1m_signal(&strict_er, &dn_bars).is_none());
    }

    #[test]
    fn test_roi_and_be_math() {
        let cfg = dummy_strat_cfg();
        let px = calc_roi_px(&cfg, 100.0, 0.20, 1, None);
        let round_trip = calc_net_roi(&cfg, 100.0, px, 1, None);
        assert!((round_trip - 0.20).abs() < 1e-9);

        let sh_px = calc_roi_px(&cfg, 100.0, 0.20, -1, None);
        let sh_roi = calc_net_roi(&cfg, 100.0, sh_px, -1, None);
        assert!((sh_roi - 0.20).abs() < 1e-9);

        let be_px = calc_tp_runner_be_px(&cfg, 100.0, 0.0, 1);
        assert!(be_px > 100.1);
    }

    #[test]
    fn test_stepped_trail_tick_escalation() {
        let mut cfg = dummy_strat_cfg();
        cfg.trail_strategy = "stepped".into();
        let info = SymbolInfo {
            tick: "0.01".into(),
            step: "0.001".into(),
            min_qty: 0.001,
            max_qty: 1000.0,
            max_market_qty: 120.0,
            min_notional: 5.0,
        };
        let mut eng = VolStepEngine::new("BTCUSDT", "Anchor", "Stdev", 200, 4.0, "1m", 100, 1.0, 20, 0.6);
        let mut legs = std::collections::HashMap::new();
        legs.insert("BOTH".into(), Leg::new("BOTH".into(), 1, 100.0, 1.0, 5.0, 1));
        let mut logs = Vec::new();
        let mut closes = Vec::new();
        let mut tps = Vec::new();

        // Hit +30% net ROI -> activates Tier 2
        let px_t2 = calc_roi_px(&cfg, 100.0, 0.30, 1, None);
        eval_trail_tick("BTCUSDT", &cfg, &info, &mut eng, &mut legs, px_t2, None, None, &mut logs, &mut closes, &mut tps);
        assert!(legs["BOTH"].trail_active);
        assert_eq!(legs["BOTH"].stepped_tier, 2);
        assert!(closes.is_empty());

        // Drop below dynamic SL -> triggers StepTrail T2 close
        eval_trail_tick("BTCUSDT", &cfg, &info, &mut eng, &mut legs, 100.0, None, None, &mut logs, &mut closes, &mut tps);
        assert_eq!(closes.len(), 1);
        assert_eq!(closes[0].why, "StepTrail T2");
    }

    #[test]
    fn test_atr_wide_sl_trail_and_max_hold() {
        let mut cfg = dummy_strat_cfg();
        cfg.trail_strategy = "atr_wide".into();
        let info = SymbolInfo {
            tick: "0.01".into(),
            step: "0.001".into(),
            min_qty: 0.001,
            max_qty: 1000.0,
            max_market_qty: 120.0,
            min_notional: 5.0,
        };
        let mut eng = VolStepEngine::new("BTCUSDT", "Anchor", "ATR", 200, 4.0, "3m", 100, 1.0, 20, 0.6);
        eng.confirmed_vol_value = Some(2.0); // step band = 2.0
        eng.closed_bars_count = 300;

        let mut leg = Leg::new("BOTH".into(), 1, 100.0, 1.0, 5.0, 1);
        leg.opened_bar = 300;
        init_atr_wide_leg(&cfg, &info, &eng, &mut leg);
        assert_eq!(leg.sl_price, Some(97.60)); // 100 - 1.2 * 2.0
        assert_eq!(leg.act_price, Some(103.00)); // 100 + 1.5 * 2.0

        let mut legs = std::collections::HashMap::new();
        legs.insert("BOTH".into(), leg);
        let mut logs = Vec::new();
        let mut closes = Vec::new();
        let mut tps = Vec::new();

        // Peak at 104.0 arms trail and sets runner_sl = 104.0 - 0.6 * 2.0 = 102.80
        eval_trail_tick("BTCUSDT", &cfg, &info, &mut eng, &mut legs, 104.0, None, None, &mut logs, &mut closes, &mut tps);
        assert!(legs["BOTH"].trail_active);
        assert_eq!(legs["BOTH"].runner_sl_price, Some(102.80));
        assert!(closes.is_empty());

        // Callback to 102.70 triggers atr_wide_trail
        eval_trail_tick("BTCUSDT", &cfg, &info, &mut eng, &mut legs, 102.70, None, None, &mut logs, &mut closes, &mut tps);
        assert_eq!(closes.len(), 1);
        assert_eq!(closes[0].why, "atr_wide_trail");

        // MaxHold triggers after 120 bars
        let mut leg2 = Leg::new("BOTH".into(), 1, 100.0, 1.0, 5.0, 2);
        leg2.opened_bar = 300;
        init_atr_wide_leg(&cfg, &info, &eng, &mut leg2);
        legs.clear();
        legs.insert("BOTH".into(), leg2);
        closes.clear();
        eng.closed_bars_count = 420;
        eval_trail_tick("BTCUSDT", &cfg, &info, &mut eng, &mut legs, 100.5, None, None, &mut logs, &mut closes, &mut tps);
        assert_eq!(closes.len(), 1);
        assert_eq!(closes[0].why, "max_hold");
    }

    #[test]
    fn test_small_margin_high_leverage_allowed() {
        let margin = 0.30_f64;
        let lev = 50.0_f64;
        let notional = margin * lev;
        assert!(margin >= MIN_LEG_MARGIN_USDT);
        assert!(notional >= MIN_LEG_NOTIONAL_USDT);
    }

    #[test]
    fn test_atr_scalp_tp1_be_and_runner() {
        let mut cfg = dummy_strat_cfg();
        cfg.trail_strategy = "atr_scalp".into();
        cfg.scalp_tp1_size = 0.50;
        cfg.scalp_tp1_mult = 0.80;
        cfg.scalp_sl_mult = 1.25;
        cfg.scalp_act_mult = 1.30;
        cfg.scalp_cb_mult = 0.50;

        let info = SymbolInfo {
            tick: "0.01".into(),
            step: "0.001".into(),
            min_qty: 0.001,
            max_qty: 1000.0,
            max_market_qty: 120.0,
            min_notional: 5.0,
        };
        let mut eng = VolStepEngine::new("BTCUSDT", "Anchor", "ATR", 100, 2.0, "1m", 100, 1.0, 20, 0.6);
        eng.confirmed_vol_value = Some(2.0);
        eng.closed_bars_count = 300;
        eng.candle_open_time = 10_000;

        let mut leg = Leg::new("BOTH".into(), 1, 100.0, 1.0, 5.0, 2);
        leg.opened_bar = 300;
        leg.is_full_runner = true;
        cfg.scalp_anti_destroyer = false;
        init_atr_scalp_leg(&cfg, &info, &eng, &mut leg);
        assert_eq!(leg.sl_price, Some(97.50));
        assert_eq!(leg.tp1_price, Some(101.60));
        assert_eq!(leg.act_price, Some(102.60));

        // Verify Anti-Perusak high-leverage SL clamp: lev 50x + cap 70% ROI -> max 1.4% move (98.60)
        let mut leg_cap = Leg::new("BOTH".into(), 1, 100.0, 1.0, 5.0, 3);
        let mut cfg_cap = cfg.clone();
        cfg_cap.scalp_anti_destroyer = true;
        cfg_cap.leverage = 50;
        cfg_cap.scalp_max_loss_roi_pct = 70.0;
        init_atr_scalp_leg(&cfg_cap, &info, &eng, &mut leg_cap);
        assert_eq!(leg_cap.sl_price, Some(98.60));

        let mut legs = std::collections::HashMap::new();
        legs.insert("BOTH".into(), leg);
        let (mut logs, mut closes, mut tps) = (Vec::new(), Vec::new(), Vec::new());

        eval_trail_tick("BTCUSDT", &cfg, &info, &mut eng, &mut legs, 101.65, None, None, &mut logs, &mut closes, &mut tps);
        assert!(legs["BOTH"].tp1_done);
        assert!(legs["BOTH"].runner_sl_price.unwrap() >= 100.10);
        assert!(closes.is_empty());

        eng.candle_open_time = 70_000;
        eval_trail_tick("BTCUSDT", &cfg, &info, &mut eng, &mut legs, 100.10, None, None, &mut logs, &mut closes, &mut tps);
        assert_eq!(closes.len(), 1);
        assert_eq!(closes[0].why, "tp_be");
    }

    #[test]
    fn test_native_sl_label_distinguishes_strategy_and_emergency_sl() {
        let mut cfg = dummy_strat_cfg();
        cfg.trail_strategy = "atr_wide".into();
        cfg.emergency_sl = 0.0;
        let mut leg = Leg::new("BOTH".into(), 1, 100.0, 1.0, 5.0, 1);
        leg.sl_price = Some(97.60);
        assert_eq!(native_sl_label(&cfg, &leg), "SL ATR");

        cfg.trail_strategy = "atr_scalp".into();
        assert_eq!(native_sl_label(&cfg, &leg), "SL ATR-Scalp");

        cfg.emergency_sl = 0.05; // 5% -> 95.0 (looser than 97.60 strategy SL)
        assert_eq!(native_sl_label(&cfg, &leg), "SL ATR-Scalp");

        cfg.emergency_sl = 0.01; // 1% -> 99.0 (tighter than strategy SL)
        leg.sl_price = Some(99.0);
        assert_eq!(native_sl_label(&cfg, &leg), "SL Darurat");

        cfg.trail_strategy = "classic".into();
        cfg.emergency_sl = 0.0;
        assert_eq!(native_sl_label(&cfg, &leg), "SL Darurat");
    }
}
