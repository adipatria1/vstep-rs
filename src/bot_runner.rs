#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use reqwest::Method;
use rust_decimal::RoundingStrategy;
use serde_json::{Map, Value};
use tokio::sync::{Mutex, RwLock};
use tokio::task::AbortHandle;

use crate::arbitrage_engine::{
    arb_feed_worker, arb_trade_loop, arb_user_stream_worker, detect_arb_venue_fee_bps,
    discover_cross_pairs, discover_dual_usdc_pairs, ensure_multi_assets_margin,
    ArbOrderWatchers, PairArbCfg, PairArbEngine, PairArbTrader,
};
use crate::binance_rest::BinanceClient;
use crate::config::{parse_arb_stat_pairs, resolve_max_loss_usd, BotConfig};
use crate::fvg_quant::{
    evaluate_fvg_er_coin, scan_all_coin_shortlist_with_rest_fallback, scan_fvg_er_candidates,
    scan_top_symbols_with_filter,
};
use crate::market_workers::{
    account_loop, fast_close_and_fallback_worker, fetch_funding_info, fetch_open_interest_info,
    fetch_warmup_klines, fetch_warmup_klines_limit, funding_fee_worker, open_interest_worker,
    setup_symbol, sync_server_time, trade_loop, websocket_worker, MarketSlot, SharedMarketRegistry,
};
use crate::ml_quant::{
    compute_live_heatmap_rows, evaluate_coin_scalp_quality, parse_klines_to_ml_bars_with_er,
    train_atr_ml_from_histories, train_quant_v2_from_histories, train_scalp_ml_from_histories,
    HeatmapEvalCfg, MlBar,
};
use crate::state::{dstr, now_ms, quantize, BotContext, DEMO_REST_URL, LIVE_REST_URL};
use crate::trader_engine::SymbolTrader;
use crate::trader_strategies::{is_aq_strategy, StratCfg, HEDGE_MAX_MARGIN_PCT};
use crate::volstep_engine::{initialize_engine_from_klines, VolStepEngine};

struct RunnerState {
    is_running: bool,
    worker_handles: Vec<AbortHandle>,
    client: Option<Arc<BinanceClient>>,
    registry: Option<SharedMarketRegistry>,
}

pub struct BotRunner {
    http: reqwest::Client,
    ctx: Arc<RwLock<BotContext>>,
    op_lock: Mutex<()>,
    state: Mutex<RunnerState>,
}

fn parse_csv_upper(raw: &str) -> Vec<String> {
    raw.split([',', ';', ' ', '\n', '\r'])
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty())
        .collect()
}

fn ensure_usdt_suffix(mut s: String) -> String {
    if !(s.ends_with("USDT") || s.ends_with("USDC") || s.ends_with("BUSD")) {
        s.push_str("USDT");
    }
    s
}

fn ov_str<'a>(ov: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    ov.get(key).and_then(|v| v.as_str()).map(|s| s.trim())
}

fn ov_f64(ov: &Map<String, Value>, key: &str) -> Option<f64> {
    match ov.get(key) {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn ov_usize(ov: &Map<String, Value>, key: &str) -> Option<usize> {
    match ov.get(key) {
        Some(Value::Number(n)) => n.as_u64().map(|x| x as usize),
        Some(Value::String(s)) => s.trim().parse::<usize>().ok(),
        _ => None,
    }
}

fn ov_i64(ov: &Map<String, Value>, key: &str) -> Option<i64> {
    match ov.get(key) {
        Some(Value::Number(n)) => n.as_i64(),
        Some(Value::String(s)) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

fn ov_bool(ov: &Map<String, Value>, key: &str) -> Option<bool> {
    ov.get(key).and_then(|v| v.as_bool())
}

fn resolve_ind(ind_type: &str, def_lm: &str, def_vt: &str) -> (String, String) {
    match ind_type.trim().to_ascii_lowercase().as_str() {
        "adaptive_er" | "er" => ("Anchor".into(), "ER".into()),
        "anchor_stdev" => ("Anchor".into(), "Stdev".into()),
        "anchor_atr" => ("Anchor".into(), "ATR".into()),
        "stdev" => ("Without".into(), "Stdev".into()),
        "atr" => ("Without".into(), "ATR".into()),
        _ => (def_lm.to_string(), def_vt.to_string()),
    }
}

fn build_global_strat_cfg(
    cfg: &BotConfig,
    is_live: bool,
    is_fvg_er: bool,
    is_atr_wide_mode: bool,
    is_atr_scalp_mode: bool,
    is_quant_v2_mode: bool,
    is_quantum_1m_mode: bool,
    coin_mode: &str,
) -> StratCfg {
    let base_url = if is_live { LIVE_REST_URL } else { DEMO_REST_URL };
    let hedge = !is_quantum_1m_mode && cfg.pos_mode.eq_ignore_ascii_case("hedge");
    let leverage_mode = if cfg.leverage_mode.eq_ignore_ascii_case("auto_max") {
        "auto_max"
    } else {
        "manual"
    };
    let mut margin_pct = cfg.margin_pct / 100.0;
    if hedge && margin_pct > HEDGE_MAX_MARGIN_PCT {
        margin_pct = HEDGE_MAX_MARGIN_PCT;
    }

    let raw_strat = if is_fvg_er {
        "fvg_er_quant"
    } else if is_quantum_1m_mode {
        "quantum_1m"
    } else if is_atr_wide_mode {
        "atr_wide"
    } else if is_quant_v2_mode {
        "quant_v2"
    } else if is_atr_scalp_mode {
        "atr_scalp"
    } else {
        cfg.trail_strategy.trim()
    };
    let trail_strategy = match raw_strat.to_ascii_lowercase().as_str() {
        "classic" | "single" | "stepped" | "hybrid" | "tp_runner" | "auto_quant"
        | "auto_quant_v2" | "follow_sr" | "sr_flip" | "fvg_er_quant" | "atr_wide"
        | "atr_scalp" | "quant_v2" | "quantum_1m" => raw_strat.to_ascii_lowercase(),
        _ => "classic".into(),
    };
    let sr_shift_mode = if cfg.sr_shift_mode.eq_ignore_ascii_case("current") {
        "current".into()
    } else {
        "prior".into()
    };
    let tp_runner_basis: String = if cfg.tp_runner_basis.eq_ignore_ascii_case("price") {
        "price".into()
    } else {
        "roi".into()
    };
    let tp1_size = (cfg.tp1_size_pct / 100.0).clamp(0.05, 0.95);
    let tp2_size = (cfg.tp2_size_pct / 100.0).clamp(0.0, 1.0 - tp1_size);
    let tp1_roi = cfg.tp1_roi / 100.0;
    let tp2_roi = cfg.tp2_roi / 100.0;
    let tp_be_roi = cfg.tp_be_roi / 100.0;
    let tp1_px_pct = cfg.tp1_px_pct / 100.0;
    let tp2_px_pct = cfg.tp2_px_pct / 100.0;
    let tp_be_px_pct = cfg.tp_be_px_pct / 100.0;

    let mut trail_mode_type = if cfg.trail_mode_type.eq_ignore_ascii_case("roi") {
        "roi".to_string()
    } else {
        "price".to_string()
    };
    let (trail_act, trail_cb_pct) = if trail_strategy == "classic" {
        trail_mode_type = "price".into();
        (cfg.trail_act_pct / 100.0, (cfg.trail_cb_pct * 10.0).round() / 10.0)
    } else if trail_strategy == "single" && trail_mode_type == "roi" {
        (cfg.trail_act_roi / 100.0, cfg.trail_cb_roi)
    } else if trail_strategy == "tp_runner" {
        trail_mode_type = tp_runner_basis.clone();
        let act = if tp_runner_basis == "price" { tp1_px_pct } else { tp1_roi };
        (act, 0.0)
    } else {
        (cfg.trail_act_pct / 100.0, (cfg.trail_cb_pct * 10.0).round() / 10.0)
    };

    let trail_exec_mode = if cfg.trail_exec_mode.eq_ignore_ascii_case("smart_limit") {
        "smart_limit".into()
    } else {
        "market".into()
    };

    StratCfg {
        is_live,
        rest_url: base_url.to_string(),
        hedge,
        dual_mode: hedge,
        leverage: cfg.leverage,
        leverage_mode: leverage_mode.into(),
        margin_pct,
        margin_type: cfg.margin_type.clone(),
        margin_fixed: cfg.margin_fixed,
        coin_mode: coin_mode.to_string(),
        max_active_coins: if is_quantum_1m_mode {
            cfg.q1m_max_active_coins
        } else if is_quant_v2_mode {
            cfg.q2_max_active_coins
        } else {
            cfg.max_active_coins
        },
        trail_strategy,
        trail_mode_type,
        trail_act,
        trail_cb_pct,
        taker_fee: cfg.taker_fee_pct / 100.0,
        maker_fee: cfg.maker_fee_pct / 100.0,
        emergency_sl: cfg.emergency_sl_pct / 100.0,
        step1_act_roi: cfg.step1_act_roi / 100.0,
        step1_cb_roi: cfg.step1_cb_roi,
        step2_act_roi: cfg.step2_act_roi / 100.0,
        step2_cb_roi: cfg.step2_cb_roi,
        step3_act_roi: cfg.step3_act_roi / 100.0,
        step3_cb_roi: cfg.step3_cb_roi,
        hyb_tp_roi: cfg.hyb_tp_roi / 100.0,
        hyb_runner_be_roi: cfg.hyb_runner_be_roi / 100.0,
        hyb_runner_cb_roi: cfg.hyb_runner_cb_roi,
        tp_runner_basis,
        tp1_size,
        tp2_size,
        tp1_roi,
        tp2_roi,
        tp_be_roi,
        tp1_px_pct,
        tp2_px_pct,
        tp_be_px_pct,
        be_cover_fee: cfg.be_cover_fee,
        be_slippage_pct: cfg.be_slippage_pct.max(0.0) / 100.0,
        funding_protect: cfg.funding_protect_enabled,
        funding_threshold_pct: cfg.funding_rate_threshold,
        funding_avoid_entry_sec: cfg.funding_avoid_entry_min * 60,
        funding_close_sec: cfg.funding_close_sec,
        funding_settle_wait_sec: cfg.funding_settle_wait_sec,
        live_sr_cut_loss: if is_atr_wide_mode {
            cfg.atr_live_sr_cut_loss
        } else if is_atr_scalp_mode || is_quant_v2_mode || is_fvg_er || is_quantum_1m_mode {
            false
        } else {
            cfg.live_sr_cut_loss
        },
        trail_exec_mode,
        trail_limit_timeout_sec: cfg.trail_limit_timeout_sec.max(0.0),
        aq_max_sl_roi: cfg.aq_max_sl_roi.clamp(10.0, 200.0) / 100.0,
        sr_shift_mode,
        sr_sl_buffer_pct: cfg.sr_sl_buffer_pct.clamp(0.0, 5.0) / 100.0,
        sr_flip_cooldown_min: cfg.sr_flip_cooldown_min.clamp(0.0, 120.0),
        fvg_gap_filter: cfg.fvg_gap_filter,
        fvg_mitigate_mode: cfg.fvg_mitigate_mode.clone(),
        fvg_min_step_pct: cfg.fvg_min_step_pct,
        fvg_regime_bars: cfg.fvg_regime_bars,
        fvg_signal_tier: cfg.fvg_signal_tier.clone(),
        fvg_allow_retest: cfg.fvg_allow_retest,
        fvg_retest_max_age: cfg.fvg_retest_max_age,
        fvg_allow_sr_inside_opp: cfg.fvg_allow_sr_inside_opp,
        fvg_exit_mode: cfg.fvg_exit_mode.clone(),
        fvg_max_hold_bars: cfg.fvg_max_hold_bars,
        atr_sl_mult: cfg.atr_sl_mult.clamp(0.0, 10.0),
        atr_act_mult: cfg.atr_act_mult.clamp(0.0, 20.0),
        atr_cb_mult: cfg.atr_cb_mult.clamp(0.0, 10.0),
        atr_max_hold_bars: cfg.atr_max_hold_bars.min(5000),
        atr_ml_enabled: cfg.atr_ml_enabled,
        atr_ml_top_pct: cfg.atr_ml_top_pct.clamp(5.0, 95.0),
        scalp_tp1_size: ((if is_quant_v2_mode { cfg.q2_tp1_size_pct } else { cfg.scalp_tp1_size_pct }) / 100.0).clamp(0.10, 0.90),
        scalp_tp1_mult: (if is_quant_v2_mode { cfg.q2_tp1_mult } else { cfg.scalp_tp1_mult }).clamp(0.10, 5.0),
        scalp_sl_mult: (if is_quant_v2_mode { cfg.q2_sl_mult } else { cfg.scalp_sl_mult }).clamp(0.20, 10.0),
        scalp_act_mult: (if is_quant_v2_mode { cfg.q2_act_mult } else { cfg.scalp_act_mult }).clamp(0.20, 10.0),
        scalp_cb_mult: (if is_quant_v2_mode { cfg.q2_cb_mult } else { cfg.scalp_cb_mult }).clamp(0.05, 5.0),
        scalp_max_hold_bars: (if is_quant_v2_mode { cfg.q2_max_hold_bars } else { cfg.scalp_max_hold_bars }).min(5000),
        scalp_min_step_bp: (if is_quant_v2_mode { cfg.q2_min_step_bp } else { cfg.scalp_min_step_bp }).clamp(0.0, 500.0),
        scalp_max_atr_bp: (if is_quant_v2_mode { cfg.q2_max_atr_bp } else { cfg.scalp_max_atr_bp }).clamp(5.0, 2000.0),
        scalp_max_spread_bp: (if is_quant_v2_mode { cfg.q2_max_spread_bp } else { cfg.scalp_max_spread_bp }).clamp(1.0, 200.0),
        scalp_hm_min_rank: (if is_quant_v2_mode { cfg.q2_hm_min_rank } else { cfg.scalp_hm_min_rank }).clamp(0.0, 1.0),
        scalp_ml_enabled: if is_quant_v2_mode { cfg.q2_ml_enabled } else { cfg.scalp_ml_enabled },
        scalp_ml_min_prob: (if is_quant_v2_mode { cfg.q2_ml_min_prob } else { cfg.scalp_ml_min_prob }).clamp(0.30, 0.95),
        scalp_ml_min_ret_bp: (if is_quant_v2_mode { cfg.q2_ml_min_ret_bp } else { cfg.scalp_ml_min_ret_bp }).clamp(-50.0, 500.0),
        scalp_anti_destroyer: if is_quant_v2_mode { cfg.q2_anti_destroyer } else { cfg.scalp_anti_destroyer },
        scalp_max_step_bp: (if is_quant_v2_mode { cfg.q2_max_step_bp } else { cfg.scalp_max_step_bp }).clamp(0.0, 1000.0),
        scalp_max_loss_roi_pct: (if is_quant_v2_mode { cfg.q2_max_loss_roi_pct } else { cfg.scalp_max_loss_roi_pct }).clamp(0.0, 500.0),
        scalp_min_coin_pf: (if is_quant_v2_mode { cfg.q2_min_coin_pf } else { cfg.scalp_min_coin_pf }).clamp(0.0, 5.0),
        scalp_coin_max_dd_mult: (if is_quant_v2_mode { cfg.q2_coin_max_dd_mult } else { cfg.scalp_coin_max_dd_mult }).clamp(0.0, 20.0),
        scalp_scan_all_coins: if is_quant_v2_mode { cfg.q2_scan_all_coins } else { cfg.scalp_scan_all_coins },
        coin_guard_enabled: cfg.coin_guard_enabled,
        coin_guard_max_dd_mult: cfg.coin_guard_max_dd_mult.clamp(0.0, 20.0),
        coin_guard_loss_streak: cfg.coin_guard_loss_streak.min(20),
        coin_guard_scanner_mode: !coin_mode.eq_ignore_ascii_case("manual"),
        q1m_capvp_enabled: cfg.q1m_capvp_enabled,
        q1m_min_atr_bp: cfg.q1m_min_atr_bp.clamp(5.0, 500.0),
        q1m_long_min_slope: cfg.q1m_long_min_slope.clamp(0.1, 20.0),
        q1m_long_min_d15: cfg.q1m_long_min_d15.clamp(-1.0, 1.0),
        q1m_long_max_vw240_atr: cfg.q1m_long_max_vw240_atr.clamp(0.5, 30.0),
        q1m_long_sl_mult: cfg.q1m_long_sl_mult.clamp(0.3, 15.0),
        q1m_long_act_mult: cfg.q1m_long_act_mult.clamp(0.3, 20.0),
        q1m_long_cb_mult: cfg.q1m_long_cb_mult.clamp(0.1, 10.0),
        q1m_long_max_hold_bars: cfg.q1m_long_max_hold_bars.min(5000),
        q1m_short_enabled: cfg.q1m_short_enabled,
        q1m_short_min_er60: cfg.q1m_short_min_er60.clamp(0.0, 1.0),
        q1m_short_min_slope: cfg.q1m_short_min_slope.clamp(0.1, 20.0),
        q1m_short_max_d15: cfg.q1m_short_max_d15.clamp(-1.0, 1.0),
        q1m_short_sl_mult: cfg.q1m_short_sl_mult.clamp(0.3, 15.0),
        q1m_short_act_mult: cfg.q1m_short_act_mult.clamp(0.3, 20.0),
        q1m_short_cb_mult: cfg.q1m_short_cb_mult.clamp(0.1, 10.0),
        q1m_short_max_hold_bars: cfg.q1m_short_max_hold_bars.min(5000),
        q1m_sl_cooldown_min: cfg.q1m_sl_cooldown_min.min(1440),
    }
}

fn apply_coin_override_strat(
    global: &StratCfg,
    ov: &Map<String, Value>,
    lev: i64,
    s_lev_mode: &str,
) -> StratCfg {
    let mut s = global.clone();
    s.leverage = lev;
    s.leverage_mode = s_lev_mode.to_string();
    if let Some(mt) = ov_str(ov, "margin_type") {
        s.margin_type = mt.to_string();
    }
    if let Some(mf) = ov_f64(ov, "margin_fixed") {
        s.margin_fixed = mf;
    }
    if let Some(mp) = ov_f64(ov, "margin_pct") {
        s.margin_pct = mp / 100.0;
    }
    if let Some(pm) = ov_str(ov, "pos_mode") {
        if !pm.eq_ignore_ascii_case("global") && !pm.is_empty() {
            s.hedge = pm.eq_ignore_ascii_case("hedge");
        }
    }
    if s.hedge && s.margin_pct > HEDGE_MAX_MARGIN_PCT {
        s.margin_pct = HEDGE_MAX_MARGIN_PCT;
    }
    if let Some(ts) = ov_str(ov, "trail_strategy") {
        let low = ts.to_ascii_lowercase();
        if matches!(
            low.as_str(),
            "classic" | "single" | "stepped" | "hybrid" | "tp_runner" | "auto_quant"
            | "auto_quant_v2" | "follow_sr" | "sr_flip" | "fvg_er_quant" | "atr_wide"
            | "atr_scalp"
        ) {
            s.trail_strategy = low;
        }
    }
    if let Some(v) = ov_f64(ov, "atr_sl_mult") { s.atr_sl_mult = v.clamp(0.0, 10.0); }
    if let Some(v) = ov_f64(ov, "atr_act_mult") { s.atr_act_mult = v.clamp(0.0, 20.0); }
    if let Some(v) = ov_f64(ov, "atr_cb_mult") { s.atr_cb_mult = v.clamp(0.0, 10.0); }
    if let Some(v) = ov_usize(ov, "atr_max_hold_bars") { s.atr_max_hold_bars = v.min(5000); }
    if let Some(v) = ov_bool(ov, "atr_ml_enabled") { s.atr_ml_enabled = v; }
    if let Some(v) = ov_f64(ov, "atr_ml_top_pct") { s.atr_ml_top_pct = v.clamp(5.0, 95.0); }
    if let Some(v) = ov_f64(ov, "scalp_tp1_size_pct") { s.scalp_tp1_size = (v / 100.0).clamp(0.10, 0.90); }
    if let Some(v) = ov_f64(ov, "scalp_tp1_mult") { s.scalp_tp1_mult = v.clamp(0.10, 5.0); }
    if let Some(v) = ov_f64(ov, "scalp_sl_mult") { s.scalp_sl_mult = v.clamp(0.20, 10.0); }
    if let Some(v) = ov_f64(ov, "scalp_act_mult") { s.scalp_act_mult = v.clamp(0.20, 10.0); }
    if let Some(v) = ov_f64(ov, "scalp_cb_mult") { s.scalp_cb_mult = v.clamp(0.05, 5.0); }
    if let Some(v) = ov_usize(ov, "scalp_max_hold_bars") { s.scalp_max_hold_bars = v.min(5000); }
    if let Some(v) = ov_f64(ov, "scalp_min_step_bp") { s.scalp_min_step_bp = v.clamp(0.0, 500.0); }
    if let Some(v) = ov_f64(ov, "scalp_max_atr_bp") { s.scalp_max_atr_bp = v.clamp(5.0, 2000.0); }
    if let Some(v) = ov_f64(ov, "scalp_max_spread_bp") { s.scalp_max_spread_bp = v.clamp(1.0, 200.0); }
    if let Some(v) = ov_f64(ov, "scalp_hm_min_rank") { s.scalp_hm_min_rank = v.clamp(0.0, 1.0); }
    if let Some(v) = ov_bool(ov, "scalp_ml_enabled") { s.scalp_ml_enabled = v; }
    if let Some(v) = ov_f64(ov, "scalp_ml_min_prob") { s.scalp_ml_min_prob = v.clamp(0.30, 0.95); }
    if let Some(v) = ov_f64(ov, "scalp_ml_min_ret_bp") { s.scalp_ml_min_ret_bp = v.clamp(-50.0, 500.0); }
    if let Some(v) = ov_bool(ov, "scalp_anti_destroyer") { s.scalp_anti_destroyer = v; }
    if let Some(v) = ov_f64(ov, "scalp_max_step_bp") { s.scalp_max_step_bp = v.clamp(0.0, 1000.0); }
    if let Some(v) = ov_f64(ov, "scalp_max_loss_roi_pct") { s.scalp_max_loss_roi_pct = v.clamp(0.0, 500.0); }
    if let Some(v) = ov_f64(ov, "scalp_min_coin_pf") { s.scalp_min_coin_pf = v.clamp(0.0, 5.0); }
    if let Some(v) = ov_f64(ov, "scalp_coin_max_dd_mult") { s.scalp_coin_max_dd_mult = v.clamp(0.0, 20.0); }
    if let Some(v) = ov_bool(ov, "scalp_scan_all_coins") { s.scalp_scan_all_coins = v; }
    if let Some(v) = ov_bool(ov, "coin_guard_enabled") { s.coin_guard_enabled = v; }
    if let Some(v) = ov_f64(ov, "coin_guard_max_dd_mult") { s.coin_guard_max_dd_mult = v.clamp(0.0, 20.0); }
    if let Some(v) = ov_usize(ov, "coin_guard_loss_streak") { s.coin_guard_loss_streak = v.min(20); }
    if let Some(sm) = ov_str(ov, "sr_shift_mode") {
        if sm.eq_ignore_ascii_case("prior") || sm.eq_ignore_ascii_case("current") {
            s.sr_shift_mode = sm.to_ascii_lowercase();
        }
    }
    if let Some(sb) = ov_f64(ov, "sr_sl_buffer_pct") {
        s.sr_sl_buffer_pct = sb.clamp(0.0, 5.0) / 100.0;
    }
    if let Some(cd) = ov_f64(ov, "sr_flip_cooldown_min") {
        s.sr_flip_cooldown_min = cd.clamp(0.0, 120.0);
    }
    if let Some(aq_sl) = ov_f64(ov, "aq_max_sl_roi") {
        s.aq_max_sl_roi = aq_sl.clamp(10.0, 200.0) / 100.0;
    }
    if let Some(b) = ov_str(ov, "tp_runner_basis") {
        if b.eq_ignore_ascii_case("roi") || b.eq_ignore_ascii_case("price") {
            s.tp_runner_basis = b.to_ascii_lowercase();
        }
    }
    if let Some(t1s) = ov_f64(ov, "tp1_size_pct") {
        s.tp1_size = (t1s / 100.0).clamp(0.05, 0.95);
    }
    if let Some(t2s) = ov_f64(ov, "tp2_size_pct") {
        s.tp2_size = (t2s / 100.0).clamp(0.0, 1.0 - s.tp1_size);
    }
    if let Some(v) = ov_f64(ov, "tp1_roi") { s.tp1_roi = v / 100.0; }
    if let Some(v) = ov_f64(ov, "tp2_roi") { s.tp2_roi = v / 100.0; }
    if let Some(v) = ov_f64(ov, "tp_be_roi") { s.tp_be_roi = v / 100.0; }
    if let Some(v) = ov_f64(ov, "tp1_px_pct") { s.tp1_px_pct = v / 100.0; }
    if let Some(v) = ov_f64(ov, "tp2_px_pct") { s.tp2_px_pct = v / 100.0; }
    if let Some(v) = ov_f64(ov, "tp_be_px_pct") { s.tp_be_px_pct = v / 100.0; }
    if let Some(v) = ov_bool(ov, "be_cover_fee") { s.be_cover_fee = v; }
    if let Some(v) = ov_f64(ov, "be_slippage_pct") { s.be_slippage_pct = v.max(0.0) / 100.0; }
    if let Some(v) = ov_f64(ov, "hyb_tp_roi") { s.hyb_tp_roi = v / 100.0; }
    if let Some(v) = ov_f64(ov, "hyb_runner_be_roi") { s.hyb_runner_be_roi = v / 100.0; }
    if let Some(v) = ov_f64(ov, "hyb_runner_cb_roi") { s.hyb_runner_cb_roi = v; }
    if let Some(v) = ov_f64(ov, "step1_act_roi") { s.step1_act_roi = v / 100.0; }
    if let Some(v) = ov_f64(ov, "step1_cb_roi") { s.step1_cb_roi = v; }
    if let Some(v) = ov_f64(ov, "step2_act_roi") { s.step2_act_roi = v / 100.0; }
    if let Some(v) = ov_f64(ov, "step2_cb_roi") { s.step2_cb_roi = v; }
    if let Some(v) = ov_f64(ov, "step3_act_roi") { s.step3_act_roi = v / 100.0; }
    if let Some(v) = ov_f64(ov, "step3_cb_roi") { s.step3_cb_roi = v; }
    if let Some(v) = ov_bool(ov, "live_sr_cut_loss") { s.live_sr_cut_loss = v; }
    if let Some(em) = ov_str(ov, "trail_exec_mode") {
        if em.eq_ignore_ascii_case("market") || em.eq_ignore_ascii_case("smart_limit") {
            s.trail_exec_mode = em.to_ascii_lowercase();
        }
    }
    if let Some(to) = ov_f64(ov, "trail_limit_timeout_sec") {
        s.trail_limit_timeout_sec = to.max(0.0);
    }

    if s.trail_strategy == "classic" {
        s.trail_mode_type = "price".into();
        if let Some(v) = ov_f64(ov, "trail_act_pct") { s.trail_act = v / 100.0; }
        if let Some(v) = ov_f64(ov, "trail_cb_pct") { s.trail_cb_pct = v; }
    } else if s.trail_strategy == "tp_runner" {
        s.trail_mode_type = s.tp_runner_basis.clone();
        s.trail_act = if s.tp_runner_basis == "price" { s.tp1_px_pct } else { s.tp1_roi };
        s.trail_cb_pct = 0.0;
    } else {
        let mode_str = ov_str(ov, "trail_mode_type").unwrap_or("roi");
        if mode_str.eq_ignore_ascii_case("price") && ov.contains_key("trail_act_pct") {
            s.trail_mode_type = "price".into();
            if let Some(v) = ov_f64(ov, "trail_act_pct") { s.trail_act = v / 100.0; }
            if let Some(v) = ov_f64(ov, "trail_cb_pct") { s.trail_cb_pct = v; }
        } else {
            s.trail_mode_type = "roi".into();
            if let Some(v) = ov_f64(ov, "trail_act_roi") { s.trail_act = v / 100.0; }
            if let Some(v) = ov_f64(ov, "trail_cb_roi") { s.trail_cb_pct = v; }
        }
    }
    s
}

impl BotRunner {
    pub fn new(http: reqwest::Client, ctx: Arc<RwLock<BotContext>>) -> Arc<Self> {
        Arc::new(Self {
            http,
            ctx,
            op_lock: Mutex::new(()),
            state: Mutex::new(RunnerState {
                is_running: false,
                worker_handles: Vec::new(),
                client: None,
                registry: None,
            }),
        })
    }

    pub async fn start_bot(self: &Arc<Self>, cfg: BotConfig) -> (bool, String) {
        let _op = self.op_lock.lock().await;
        if self.state.lock().await.is_running {
            return (false, "Bot sudah berjalan!".into());
        }
        let is_arb = cfg.app_mode.trim().eq_ignore_ascii_case("arbitrage");

        {
            let mut st = self.state.lock().await;
            st.is_running = true;
            st.worker_handles.clear();
        }
        {
            let mut c = self.ctx.write().await;
            c.init_view_from_config(&cfg);
            c.status = "STARTING".into();
            c.status_msg = "Menginisialisasi koneksi Binance & warmup...".into();
        }

        let runner_clone = Arc::clone(self);
        tokio::spawn(async move {
            if is_arb {
                runner_clone.async_start_arbitrage(cfg).await;
            } else {
                runner_clone.async_start_trade(cfg).await;
            }
        });

        (true, "Memulai bot...".into())
    }

    async fn async_start_arbitrage(self: &Arc<Self>, cfg: BotConfig) {
        if let Err(err_msg) = self.async_start_arbitrage_inner(cfg).await {
            {
                let mut st = self.state.lock().await;
                for h in st.worker_handles.drain(..) {
                    h.abort();
                }
                st.is_running = false;
                st.client = None;
                st.registry = None;
            }
            let mut c = self.ctx.write().await;
            c.arb_traders.clear();
            c.arb_cfg = None;
            c.infos.clear();
            c.status = "ERROR".into();
            c.status_msg = format!("Inisialisasi Arbitrage gagal: {}", err_msg);
            c.add_log(format!("Gagal memulai Mode Arbitrage: {}", err_msg), "bright_red", "error");
        }
    }

    async fn async_start_arbitrage_inner(self: &Arc<Self>, cfg: BotConfig) -> Result<(), String> {
        let max_loss_usd = resolve_max_loss_usd(&cfg);
        {
            let mut c = self.ctx.write().await;
            c.reset_for_run(max_loss_usd);
        }

        let trading_env = cfg.trading_env.trim().to_ascii_lowercase();
        let is_live = trading_env == "live";
        let base_url = if is_live { LIVE_REST_URL } else { DEMO_REST_URL };
        let env_label = if is_live { "Live Trading" } else { "Demo Trading" };

        let (api_key, api_secret) = if is_live {
            (cfg.live_api_key.trim().to_string(), cfg.live_api_secret.trim().to_string())
        } else {
            (cfg.demo_api_key.trim().to_string(), cfg.demo_api_secret.trim().to_string())
        };
        if api_key.is_empty() || api_secret.is_empty() {
            return Err(format!("API Key / Secret ({}) tidak boleh kosong.", env_label));
        }

        let client = Arc::new(BinanceClient::new(
            self.http.clone(),
            base_url,
            &api_key,
            &api_secret,
        ));
        {
            self.state.lock().await.client = Some(Arc::clone(&client));
        }

        client.sync_time().await.map_err(|e| e.msg)?;
        let cur_hedge = client.get_dual_mode().await.map_err(|e| e.msg)?;
        if cur_hedge {
            self.ctx.write().await.add_log(
                "Menyesuaikan Position Mode akun ke One-way untuk Arbitrage...",
                "cyan",
                "info",
            );
            match client
                .request(
                    Method::POST,
                    "/fapi/v1/positionSide/dual",
                    &[("dualSidePosition", "false".to_string())],
                    true,
                )
                .await
            {
                Ok(_) => {}
                Err(exc) if exc.code == Some(-4059) => {}
                Err(exc) if matches!(exc.code, Some(-4067 | -4068)) => {
                    return Err("Masih ada posisi/order aktif di akun (misal Mode Hedge). Untuk Arbitrage, akun wajib Single Mode (One-Way).".into());
                }
                Err(exc) => return Err(format!("Gagal mengubah position mode: {}", exc.msg)),
            }
        }
        self.ctx.write().await.dual_mode = false;

        ensure_multi_assets_margin(&self.ctx, &client).await;
        let (wallet, avail, upnl, equity) = client.fetch_account_balance().await.map_err(|e| e.msg)?;
        let Some(wallet_val) = wallet else {
            return Err(format!("Gagal membaca saldo dari Binance ({}).", env_label));
        };

        {
            let mut c = self.ctx.write().await;
            c.trading_env = trading_env.clone();
            c.account.wallet = Some(wallet_val);
            c.account.available = avail;
            c.account.upnl = upnl;
            c.account.equity_usd = equity;
            c.record_equity_snapshot(true);
            c.init_view_from_config(&cfg);
            c.arm_session_guard(max_loss_usd);
            if max_loss_usd > 0.0 {
                c.add_log(
                    format!(
                        "Proteksi Max Loss Sesi aktif: Auto-Stop & Tutup Semua Posisi pada -{:.2} USDT",
                        max_loss_usd
                    ),
                    "cyan",
                    "info",
                );
            }
        }

        let strategy = if cfg.arb_strategy.eq_ignore_ascii_case("dual_quote") {
            "dual_quote".to_string()
        } else {
            "cross_pair_ols".to_string()
        };
        let is_ols = strategy == "cross_pair_ols";

        struct SeedRow {
            coin: String,
            usdc_sym: String,
            usdt_sym: String,
            klines_a: Vec<(i64, f64)>,
            klines_b: Vec<(i64, f64)>,
        }

        let mut seed_rows: Vec<SeedRow> = Vec::new();
        if is_ols {
            let specs = parse_arb_stat_pairs(&cfg.arb_stat_pairs);
            let rows = discover_cross_pairs(&self.http, &specs, is_live, &cfg.arb_ols_tf, cfg.arb_ols_bars).await;
            if rows.is_empty() {
                return Err(format!("Tidak ada Cross-Pair Perpetual valid ditemukan di Binance ({}).", env_label));
            }
            for r in rows {
                seed_rows.push(SeedRow {
                    coin: r.coin,
                    usdc_sym: r.usdc_sym,
                    usdt_sym: r.usdt_sym,
                    klines_a: r.klines_a,
                    klines_b: r.klines_b,
                });
            }
        } else {
            let coins_filter: Option<Vec<String>> = if cfg.arb_coin_source.eq_ignore_ascii_case("manual") {
                Some(parse_csv_upper(&cfg.arb_coins))
            } else {
                None
            };
            let rows = discover_dual_usdc_pairs(
                &self.http,
                is_live,
                coins_filter.as_deref(),
                0.0,
                cfg.arb_scan_limit,
            )
            .await;
            if rows.is_empty() {
                return Err(format!("Tidak ada pair dual USDT+USDC yang ditemukan di Binance ({}).", env_label));
            }
            for r in rows {
                seed_rows.push(SeedRow {
                    coin: r.coin,
                    usdc_sym: r.usdc_sym,
                    usdt_sym: r.usdt_sym,
                    klines_a: Vec::new(),
                    klines_b: Vec::new(),
                });
            }
        }

        let mut sym_set = HashSet::new();
        for r in &seed_rows {
            sym_set.insert(r.usdc_sym.clone());
            sym_set.insert(r.usdt_sym.clone());
        }
        let mut all_syms: Vec<String> = sym_set.into_iter().collect();
        all_syms.sort();
        let infos = client.load_symbol_info(&all_syms).await.map_err(|e| e.msg)?;

        let leverage_mode = if cfg.leverage_mode.eq_ignore_ascii_case("auto_max") {
            "auto_max".to_string()
        } else {
            "manual".to_string()
        };
        let margin_type = if cfg.margin_type.eq_ignore_ascii_case("fixed") {
            "fixed".to_string()
        } else {
            "pct".to_string()
        };
        let margin_pct = cfg.margin_pct.min(HEDGE_MAX_MARGIN_PCT * 200.0) / 100.0;

        let mut arb_cfg = PairArbCfg {
            is_live,
            rest_url: base_url.to_string(),
            leverage: cfg.leverage,
            strategy: strategy.clone(),
            ols_tf: cfg.arb_ols_tf.clone(),
            ols_bars: cfg.arb_ols_bars,
            entry_z: cfg.arb_entry_z,
            exit_z: cfg.arb_exit_z,
            min_corr: cfg.arb_min_corr,
            leverage_mode: leverage_mode.clone(),
            margin_type,
            margin_pct,
            margin_fixed: cfg.margin_fixed,
            max_active_pairs: cfg.arb_max_active_pairs,
            window_sec: cfg.arb_window_sec,
            min_samples: cfg.arb_min_samples,
            entry_dev_bps: cfg.arb_entry_dev_bps,
            exit_dev_bps: cfg.arb_exit_dev_bps,
            min_net_bps: cfg.arb_min_net_bps,
            est_fee_bps: cfg.arb_est_fee_bps,
            sl_bps: cfg.arb_sl_bps,
            max_hold_sec: cfg.arb_max_hold_sec,
            cooldown_sec: cfg.arb_cooldown_sec,
            exec_mode: cfg.arb_exec_mode.clone(),
            maker_timeout_ms: cfg.arb_maker_timeout_ms,
            allow_short_usdc: cfg.arb_allow_short_usdc,
            tp_bps: cfg.arb_tp_bps,
            trail_act_bps: cfg.arb_trail_act_bps,
            trail_cb_bps: cfg.arb_trail_cb_bps,
            exit_exec_mode: cfg.arb_exit_exec_mode.clone(),
            exit_maker_timeout_ms: cfg.arb_exit_maker_timeout_ms,
        };

        let mut lev_cache: HashMap<String, i64> = HashMap::new();
        let watchers = ArbOrderWatchers::new();
        let mut prepared: Vec<(SeedRow, Arc<RwLock<PairArbEngine>>, i64)> = Vec::new();

        for r in seed_rows {
            if !infos.contains_key(&r.usdc_sym) || !infos.contains_key(&r.usdt_sym) {
                continue;
            }
            if !lev_cache.contains_key(&r.usdc_sym) {
                let lv = setup_symbol(&self.ctx, &client, &r.usdc_sym, cfg.leverage, &leverage_mode).await;
                lev_cache.insert(r.usdc_sym.clone(), lv);
            }
            if !lev_cache.contains_key(&r.usdt_sym) {
                let lv = setup_symbol(&self.ctx, &client, &r.usdt_sym, cfg.leverage, &leverage_mode).await;
                lev_cache.insert(r.usdt_sym.clone(), lv);
            }
            let pair_lev = lev_cache[&r.usdc_sym].min(lev_cache[&r.usdt_sym]);
            let mut eng = PairArbEngine::new(
                &r.coin,
                arb_cfg.window_sec,
                Some(&r.usdc_sym),
                Some(&r.usdt_sym),
                &arb_cfg.strategy,
                &arb_cfg.ols_tf,
                arb_cfg.ols_bars,
            );
            if is_ols {
                eng.seed_ols_klines(&r.klines_a, &r.klines_b);
            }
            prepared.push((r, Arc::new(RwLock::new(eng)), pair_lev));
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }

        if prepared.is_empty() {
            return Err("Gagal menyiapkan pasangan kontrak arbitrage dari exchangeInfo.".into());
        }

        if let Some(fee_info) = detect_arb_venue_fee_bps(
            &client,
            &prepared[0].0.usdc_sym,
            &prepared[0].0.usdt_sym,
            &arb_cfg,
        )
        .await
        {
            let prev_fee = arb_cfg.est_fee_bps;
            let actual_rt = fee_info.actual_rt_bps;
            let adj_msg = if actual_rt > prev_fee {
                arb_cfg.est_fee_bps = actual_rt;
                format!("dinaikkan {} -> {:.2} bps sesuai tarif {}", prev_fee, actual_rt, env_label)
            } else if cfg.arb_preset != "custom" && prev_fee > (actual_rt + 1.5) {
                arb_cfg.est_fee_bps = ((actual_rt + 0.5) * 100.0).round() / 100.0;
                format!("disesuaikan {} -> {:.2} bps sesuai tarif {}", prev_fee, arb_cfg.est_fee_bps, env_label)
            } else {
                format!("pakai {} bps", prev_fee)
            };
            let bnb_lbl = if fee_info.bnb_active {
                format!("ON ({:.4} BNB)", fee_info.bnb_bal)
            } else {
                "OFF (BNB=0)".into()
            };
            self.ctx.write().await.add_log(
                format!(
                    "[ARB FEE] {}: Est RT riil {:.2} bps (LegA M={:.2} | LegB M={:.2} | BNB {}) -> {}",
                    env_label, actual_rt, fee_info.usdc_m, fee_info.usdt_m, bnb_lbl, adj_msg
                ),
                "cyan",
                "info",
            );
        }

        let mut traders = Vec::with_capacity(prepared.len());
        for (r, eng_arc, pair_lev) in prepared {
            let tr = PairArbTrader::new(
                r.coin,
                eng_arc,
                Arc::clone(&client),
                infos[&r.usdc_sym].clone(),
                infos[&r.usdt_sym].clone(),
                arb_cfg.clone(),
                pair_lev,
                Arc::clone(&self.ctx),
                watchers.clone(),
            );
            traders.push(tr);
        }

        let pair_names: Vec<String> = traders.iter().map(|t| t.coin.clone()).collect();
        {
            let mut c = self.ctx.write().await;
            c.infos = infos;
            c.arb_traders = traders.clone();
            c.arb_cfg = Some(arb_cfg.clone());
        }

        let handles = vec![
            tokio::spawn(arb_feed_worker(
                self.http.clone(),
                Arc::clone(&self.ctx),
                traders.clone(),
                is_live,
            ))
            .abort_handle(),
            tokio::spawn(arb_user_stream_worker(Arc::clone(&client), watchers, is_live))
                .abort_handle(),
            tokio::spawn(arb_trade_loop(traders.clone(), Arc::clone(&client))).abort_handle(),
            tokio::spawn(account_loop(Arc::clone(&self.ctx), client)).abort_handle(),
            tokio::spawn(Arc::clone(self).session_guard_worker()).abort_handle(),
        ];

        self.state.lock().await.worker_handles = handles;

        let mut c = self.ctx.write().await;
        c.status = "RUNNING".into();
        let feed_lbl = if is_live { "WS Live" } else { "Demo Poll 250ms" };
        let trig_desc = if is_ols {
            c.mode = format!("STAT-ARB OLS ({} Pair)", traders.len());
            c.status_msg = format!(
                "Memantau Rolling OLS Z-Score ({} x {}) | {}",
                arb_cfg.ols_tf, arb_cfg.ols_bars, feed_lbl
            );
            format!("Z>={} (r>={:.2})", arb_cfg.entry_z, arb_cfg.min_corr)
        } else {
            c.mode = format!("ARBITRAGE ({} Pair)", traders.len());
            c.status_msg = format!("Memantau spread tick USDC/USDT ({})", feed_lbl);
            format!("Entry>={} bps", arb_cfg.entry_dev_bps)
        };
        c.add_log(
            format!(
                "Mode Arbitrage aktif ({}). Pair: {} | Exec: {} | {}",
                env_label,
                pair_names.join(", "),
                arb_cfg.exec_mode,
                trig_desc
            ),
            "bright_green",
            "success",
        );

        Ok(())
    }

    async fn async_start_trade(self: &Arc<Self>, cfg: BotConfig) {
        if let Err(err_msg) = self.async_start_trade_inner(cfg).await {
            {
                let mut st = self.state.lock().await;
                for h in st.worker_handles.drain(..) {
                    h.abort();
                }
                st.is_running = false;
                st.client = None;
                st.registry = None;
            }
            let mut c = self.ctx.write().await;
            c.traders.clear();
            c.infos.clear();
            c.funding.clear();
            c.oi.clear();
            c.strat_cfg = None;
            c.status = "ERROR".into();
            c.status_msg = format!("Inisialisasi gagal: {}", err_msg);
            c.add_log(format!("Gagal memulai bot: {}", err_msg), "bright_red", "error");
        }
    }

    async fn async_start_trade_inner(self: &Arc<Self>, cfg: BotConfig) -> Result<(), String> {
        let max_loss_usd = resolve_max_loss_usd(&cfg);
        {
            let mut c = self.ctx.write().await;
            c.reset_for_run(max_loss_usd);
        }

        let trading_env = cfg.trading_env.trim().to_ascii_lowercase();
        let is_live = trading_env == "live";
        let base_url = if is_live { LIVE_REST_URL } else { DEMO_REST_URL };
        let env_label = if is_live { "Live Trading" } else { "Demo Trading" };

        let (api_key, api_secret) = if is_live {
            (cfg.live_api_key.trim().to_string(), cfg.live_api_secret.trim().to_string())
        } else {
            (cfg.demo_api_key.trim().to_string(), cfg.demo_api_secret.trim().to_string())
        };

        if api_key.is_empty() || api_secret.is_empty() {
            return Err(format!("API Key / Secret ({}) tidak boleh kosong.", env_label));
        }

        let is_fvg_er = cfg.bot_mode.trim().eq_ignore_ascii_case("fvg_er_quant");
        let is_atr_wide_mode = cfg.bot_mode.trim().eq_ignore_ascii_case("atr_wide_ml");
        let is_atr_scalp_mode = cfg.bot_mode.trim().eq_ignore_ascii_case("atr_scalp_ml");
        let is_quant_v2_mode = cfg.bot_mode.trim().eq_ignore_ascii_case("quant_ml_v2");
        let is_quantum_1m_mode = cfg.bot_mode.trim().eq_ignore_ascii_case("quantum_1m_hft");
        let is_scalp_pool_mode = is_atr_scalp_mode || is_quant_v2_mode;
        let custom_active_symbols: Vec<String> = cfg
            .coin_overrides
            .iter()
            .filter_map(|(s, v)| {
                let obj = v.as_object()?;
                if obj.get("custom").and_then(|b| b.as_bool()).unwrap_or(false) {
                    Some(s.trim().to_ascii_uppercase())
                } else {
                    None
                }
            })
            .collect();

        let exec_profile = {
            let p = cfg.execution_profile.trim().to_ascii_lowercase();
            if p == "global" || p == "custom" {
                p
            } else if !custom_active_symbols.is_empty() {
                "custom".into()
            } else {
                "global".into()
            }
        };
        let use_custom_profile = !is_fvg_er && !is_atr_wide_mode && !is_scalp_pool_mode && !is_quantum_1m_mode && exec_profile == "custom";

        let mut coin_mode = if is_fvg_er {
            cfg.fvg_coin_source.trim().to_ascii_lowercase()
        } else if is_quantum_1m_mode {
            cfg.q1m_coin_mode.trim().to_ascii_lowercase()
        } else if is_quant_v2_mode {
            cfg.q2_coin_mode.trim().to_ascii_lowercase()
        } else {
            cfg.coin_mode.trim().to_ascii_lowercase()
        };
        let eff_manual_symbols = if is_quantum_1m_mode {
            cfg.q1m_manual_symbols.clone()
        } else if is_quant_v2_mode {
            cfg.q2_manual_symbols.clone()
        } else {
            cfg.symbols.clone()
        };
        let max_active_coins = if is_quantum_1m_mode {
            cfg.q1m_max_active_coins
        } else if is_quant_v2_mode {
            cfg.q2_max_active_coins
        } else {
            cfg.max_active_coins
        };
        let scanner_rescan_min = if is_quantum_1m_mode {
            cfg.q1m_scanner_rescan_min.clamp(0.0, 1440.0)
        } else if is_quant_v2_mode {
            cfg.q2_scanner_rescan_min.clamp(0.0, 1440.0)
        } else {
            cfg.scanner_rescan_min.clamp(0.0, 1440.0)
        };

        let mut kline_cache: HashMap<String, Vec<Value>> = HashMap::new();
        let mut symbols: Vec<String>;
        if is_fvg_er {
            let ex_lbl = if cfg.fvg_exit_mode == "fvg_cut_zone_or_sr" {
                "FVG Cut Zone / Opp TP / SR"
            } else {
                "SR Reverse (Panduan)"
            };
            self.ctx.write().await.add_log(
                format!(
                    "🚀 Sistem FVG+ER Quant | Preset: {} ({}, ER {}/{}x) | Sumber: {} (Vol>=${}M, Chg>={}%) | Exit: {}",
                    cfg.fvg_preset, cfg.interval, cfg.er_tr_len, cfg.er_base_mult, coin_mode,
                    cfg.fvg_min_vol_m, cfg.fvg_min_chg_pct, ex_lbl
                ),
                "cyan",
                "info",
            );
            let manual_syms: Vec<String> = parse_csv_upper(&cfg.fvg_manual_symbols)
                .into_iter()
                .map(ensure_usdt_suffix)
                .collect();
            let excl_syms: HashSet<String> = parse_csv_upper(&cfg.fvg_exclude_symbols).into_iter().collect();
            let rows = scan_fvg_er_candidates(
                &self.http,
                &coin_mode,
                cfg.fvg_min_vol_m,
                cfg.fvg_min_chg_pct,
                cfg.fvg_scan_pool,
                &manual_syms,
                &excl_syms,
            )
            .await;
            if !rows.is_empty() {
                symbols = rows.iter().map(|r| r.symbol.clone()).collect();
                let preview: Vec<String> = rows
                    .iter()
                    .take(6)
                    .map(|r| format!("{}({:+.1}%)", r.symbol, r.chg_pct))
                    .collect();
                let more = if symbols.len() > 6 {
                    format!(" +{} lainnya", symbols.len() - 6)
                } else {
                    String::new()
                };
                self.ctx.write().await.add_log(
                    format!(
                        "🎯 Tahap 1 Screener FVG+ER ({} koin): {}{} | Max Koin Aktif: {}",
                        symbols.len(),
                        preview.join(", "),
                        more,
                        max_active_coins
                    ),
                    "bright_green",
                    "info",
                );
            } else {
                self.ctx.write().await.add_log(
                    "⚠️ Tahap 1 Screener FVG+ER kosong, beralih ke Daftar Manual...",
                    "yellow",
                    "warning",
                );
                symbols = if manual_syms.is_empty() {
                    vec!["BTCUSDT".into()]
                } else {
                    manual_syms
                };
            }
        } else {
            if use_custom_profile {
                coin_mode = "manual".into();
                if !custom_active_symbols.is_empty() {
                    self.ctx.write().await.add_log(
                        format!(
                            "Profil Eksekusi: Kustom Koin Aktif ({} koin): {}",
                            custom_active_symbols.len(),
                            custom_active_symbols.join(", ")
                        ),
                        "cyan",
                        "info",
                    );
                } else {
                    self.ctx.write().await.add_log(
                        "Profil Eksekusi: Kustom Koin (belum ada koin custom aktif, memakai daftar manual).",
                        "yellow",
                        "warning",
                    );
                }
            } else {
                self.ctx.write().await.add_log(
                    format!("Profil Eksekusi: Global Default (Mode: {})", coin_mode),
                    "cyan",
                    "info",
                );
            }

            if is_scalp_pool_mode && coin_mode != "manual" {
                let pool_lim = scanner_limit_for_mode(&coin_mode, true, is_atr_wide_mode, false, max_active_coins);
                let tmp_strat = build_global_strat_cfg(
                    &cfg,
                    is_live,
                    is_fvg_er,
                    is_atr_wide_mode,
                    is_atr_scalp_mode,
                    is_quant_v2_mode,
                    false,
                    &coin_mode,
                );
                let tmp_iv = if is_quant_v2_mode {
                    cfg.q2_interval.trim().to_ascii_lowercase()
                } else {
                    cfg.interval.trim().to_ascii_lowercase()
                };
                let tmp_vt = if is_quant_v2_mode && cfg.q2_chop_buf > 0.0 {
                    "HybridAtrEr"
                } else {
                    "ATR"
                };
                let scanned = self
                    .select_atr_scalp_pool(
                        &cfg,
                        &tmp_strat,
                        &coin_mode,
                        &tmp_iv,
                        "Anchor",
                        tmp_vt,
                        pool_lim,
                        &mut kline_cache,
                        None,
                    )
                    .await;
                if !scanned.is_empty() {
                    symbols = scanned;
                } else {
                    symbols = parse_csv_upper(&eff_manual_symbols)
                        .into_iter()
                        .map(ensure_usdt_suffix)
                        .collect();
                    if symbols.is_empty() {
                        symbols.push("BTCUSDT".into());
                    }
                }
            } else if matches!(coin_mode.as_str(), "all_coins" | "top_gainers" | "top_losers" | "top_gainers_losers") {
                self.ctx.write().await.add_log(
                    format!("🔍 Menjalankan Scanner Binance Futures: Mode {}...", coin_mode),
                    "cyan",
                    "info",
                );
                let scan_lim = scanner_limit_for_mode(
                    &coin_mode,
                    is_scalp_pool_mode,
                    is_atr_wide_mode,
                    is_quantum_1m_mode,
                    max_active_coins,
                );
                let min_vol = if cfg.coin_guard_enabled { 10_000_000.0 } else { 3_000_000.0 };
                let scanned = if coin_mode == "all_coins" {
                    scan_all_coin_shortlist_with_rest_fallback(&self.http, &self.ctx, 12.0, scan_lim).await
                } else {
                    scan_top_symbols_with_filter(&self.http, &coin_mode, scan_lim, min_vol, None).await
                };
                if !scanned.is_empty() {
                    symbols = scanned;
                    self.ctx.write().await.add_log(
                        format!(
                            "🎯 Hasil Scanner [{}] ({} koin): {} | Max Koin Aktif: {}",
                            coin_mode,
                            symbols.len(),
                            symbols.join(", "),
                            max_active_coins
                        ),
                        "bright_green",
                        "info",
                    );
                } else {
                    symbols = parse_csv_upper(&eff_manual_symbols)
                        .into_iter()
                        .map(ensure_usdt_suffix)
                        .collect();
                    if symbols.is_empty() {
                        symbols.push("BTCUSDT".into());
                    }
                }
            } else {
                let mut seen = HashSet::new();
                let mut list = Vec::new();
                for s in parse_csv_upper(&eff_manual_symbols) {
                    let sym_u = ensure_usdt_suffix(s);
                    if seen.insert(sym_u.clone()) {
                        list.push(sym_u);
                    }
                }
                if use_custom_profile {
                    for s in &custom_active_symbols {
                        let sym_u = ensure_usdt_suffix(s.clone());
                        if seen.insert(sym_u.clone()) {
                            list.push(sym_u);
                        }
                    }
                }
                if list.is_empty() {
                    list.push("BTCUSDT".into());
                }
                symbols = list;
            }
        }

        let interval = if is_quantum_1m_mode {
            "1m".into()
        } else if is_quant_v2_mode {
            cfg.q2_interval.trim().to_ascii_lowercase()
        } else {
            cfg.interval.trim().to_ascii_lowercase()
        };
        let (line_mode, vol_type) = if is_fvg_er {
            ("Anchor".into(), "ER".into())
        } else if is_quant_v2_mode {
            ("Anchor".into(), if cfg.q2_chop_buf > 0.0 { "HybridAtrEr".into() } else { "ATR".into() })
        } else if is_atr_wide_mode || is_atr_scalp_mode || is_quantum_1m_mode {
            ("Anchor".into(), "ATR".into())
        } else {
            resolve_ind(&cfg.ind_type, &cfg.line_mode, &cfg.vol_type)
        };

        let hedge = !is_quantum_1m_mode && cfg.pos_mode.eq_ignore_ascii_case("hedge");
        if hedge && cfg.margin_pct > HEDGE_MAX_MARGIN_PCT * 100.0 {
            self.ctx.write().await.add_log(
                format!(
                    "Hedge Mode: margin per leg dibatasi {}% (sama dengan Pine)",
                    HEDGE_MAX_MARGIN_PCT * 100.0
                ),
                "yellow",
                "warning",
            );
        }

        let mut global_strat = build_global_strat_cfg(
            &cfg,
            is_live,
            is_fvg_er,
            is_atr_wide_mode,
            is_atr_scalp_mode,
            is_quant_v2_mode,
            is_quantum_1m_mode,
            &coin_mode,
        );

        let any_custom_hedge = use_custom_profile
            && cfg.coin_overrides.values().any(|v| {
                v.as_object().is_some_and(|ov| {
                    ov.get("custom").and_then(|b| b.as_bool()).unwrap_or(false)
                        && ov.get("pos_mode").and_then(|p| p.as_str()) == Some("Hedge")
                })
            });
        let need_dual_mode = hedge || any_custom_hedge;
        global_strat.dual_mode = need_dual_mode;

        let client = Arc::new(BinanceClient::new(
            self.http.clone(),
            base_url,
            &api_key,
            &api_secret,
        ));
        {
            self.state.lock().await.client = Some(Arc::clone(&client));
        }

        client.sync_time().await.map_err(|e| e.msg)?;
        let cur_hedge = client.get_dual_mode().await.map_err(|e| e.msg)?;
        let (wallet, avail, upnl, equity) = client.fetch_account_balance().await.map_err(|e| e.msg)?;

        let Some(wallet_val) = wallet else {
            return Err(format!("Gagal membaca saldo USDT dari Binance ({}).", env_label));
        };

        {
            let mut c = self.ctx.write().await;
            c.trading_env = trading_env.clone();
            c.dual_mode = need_dual_mode;
            c.strat_cfg = Some(global_strat.clone());
            c.account.wallet = Some(wallet_val);
            c.account.available = avail;
            c.account.upnl = upnl;
            c.account.equity_usd = equity;
            c.record_equity_snapshot(true);
            c.init_view_from_config(&cfg);
            c.arm_session_guard(max_loss_usd);
            c.add_log(
                format!("Terhubung ke Binance ({}). Saldo: {:.2} USDT", env_label, wallet_val),
                "bright_green",
                "info",
            );
            if max_loss_usd > 0.0 {
                c.add_log(
                    format!(
                        "Proteksi Max Loss Sesi aktif: Auto-Stop & Tutup Semua Posisi pada -{:.2} USDT",
                        max_loss_usd
                    ),
                    "cyan",
                    "info",
                );
            }
        }

        if cur_hedge != need_dual_mode {
            self.ctx.write().await.add_log(
                format!(
                    "Menyesuaikan Position Mode akun ke {}...",
                    if need_dual_mode { "Hedge" } else { "One-way" }
                ),
                "cyan",
                "info",
            );
            match client
                .request(
                    Method::POST,
                    "/fapi/v1/positionSide/dual",
                    &[(
                        "dualSidePosition",
                        if need_dual_mode { "true" } else { "false" }.to_string(),
                    )],
                    true,
                )
                .await
            {
                Ok(_) => {
                    self.ctx.write().await.add_log(
                        format!(
                            "Position Mode berhasil diubah ke {}",
                            if need_dual_mode { "Hedge" } else { "One-way" }
                        ),
                        "bright_green",
                        "info",
                    );
                }
                Err(exc) if exc.code == Some(-4059) => {}
                Err(exc) if matches!(exc.code, Some(-4067 | -4068)) => {
                    return Err("Masih ada posisi/order aktif di akun (misal dari server/bot lain).".into());
                }
                Err(exc) => {
                    return Err(format!("Gagal mengubah position mode: {}", exc.msg));
                }
            }
        }

        let infos = client.load_symbol_info(&symbols).await.map_err(|e| e.msg)?;
        let invalid: Vec<String> = symbols.iter().filter(|s| !infos.contains_key(*s)).cloned().collect();
        if !invalid.is_empty() {
            self.ctx.write().await.add_log(
                format!(
                    "⚠️ Koin dilewati karena tidak ditemukan di Binance Futures ({}): {}",
                    env_label,
                    invalid.join(", ")
                ),
                "yellow",
                "warning",
            );
        }
        symbols.retain(|s| infos.contains_key(s));
        if symbols.is_empty() {
            return Err(format!("Tidak ada simbol yang valid / sedang diperdagangkan di Binance ({}).", env_label));
        }

        let mut levs: HashMap<String, i64> = HashMap::new();
        let mut sym_lev_modes: HashMap<String, String> = HashMap::new();
        for sym in &symbols {
            let ov_opt = cfg.coin_overrides.get(sym).and_then(|v| v.as_object());
            let use_custom = use_custom_profile
                && ov_opt.is_some_and(|ov| ov.get("custom").and_then(|b| b.as_bool()).unwrap_or(false));
            let s_lev_mode = if use_custom {
                let raw = ov_opt.and_then(|o| ov_str(o, "leverage_mode")).unwrap_or("global");
                if raw == "manual" || raw == "auto_max" {
                    raw.to_string()
                } else {
                    global_strat.leverage_mode.clone()
                }
            } else {
                global_strat.leverage_mode.clone()
            };
            let req_lev = if use_custom {
                ov_opt.and_then(|o| ov_i64(o, "leverage")).unwrap_or(cfg.leverage)
            } else {
                cfg.leverage
            };
            let actual_lev = setup_symbol(&self.ctx, &client, sym, req_lev, &s_lev_mode).await;
            levs.insert(sym.clone(), actual_lev);
            sym_lev_modes.insert(sym.clone(), s_lev_mode);
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }

        let existing_pos = client.fetch_positions().await.unwrap_or_default();
        sync_server_time(&self.http, &self.ctx).await;

        let mut engines: HashMap<String, Arc<RwLock<VolStepEngine>>> = HashMap::new();
        let mut coin_intervals: HashMap<String, String> = HashMap::new();
        let server_offset_ms = self.ctx.read().await.server_offset_ms;

        for sym in &symbols {
            let ov_opt = cfg.coin_overrides.get(sym).and_then(|v| v.as_object());
            let use_custom = use_custom_profile
                && ov_opt.is_some_and(|ov| ov.get("custom").and_then(|b| b.as_bool()).unwrap_or(false));

            let s_iv = if use_custom {
                ov_opt.and_then(|o| ov_str(o, "interval")).unwrap_or(&interval).to_ascii_lowercase()
            } else {
                interval.clone()
            };
            let (s_lm, s_vt) = if use_custom {
                let s_ind = ov_opt.and_then(|o| ov_str(o, "ind_type")).unwrap_or("");
                if !s_ind.is_empty() {
                    resolve_ind(s_ind, &line_mode, &vol_type)
                } else {
                    let lm = ov_opt.and_then(|o| ov_str(o, "line_mode")).unwrap_or(&line_mode);
                    let vt = ov_opt.and_then(|o| ov_str(o, "vol_type")).unwrap_or(&vol_type);
                    (lm.to_string(), vt.to_string())
                }
            } else {
                (line_mode.clone(), vol_type.clone())
            };

            let (base_vl, base_vm, base_bm, base_er, base_cb) = if is_quant_v2_mode {
                (cfg.q2_vol_len, cfg.q2_vol_mult, cfg.q2_vol_mult, cfg.q2_er_len, cfg.q2_chop_buf)
            } else {
                (cfg.vol_len, cfg.vol_mult, cfg.er_base_mult, cfg.er_len, cfg.er_chop_buffer)
            };
            let s_vl = if use_custom { ov_opt.and_then(|o| ov_usize(o, "vol_len")).unwrap_or(base_vl) } else { base_vl };
            let s_vm = if use_custom { ov_opt.and_then(|o| ov_f64(o, "vol_mult")).unwrap_or(base_vm) } else { base_vm };
            let s_tr = if use_custom { ov_opt.and_then(|o| ov_usize(o, "er_tr_len")).unwrap_or(cfg.er_tr_len) } else { cfg.er_tr_len };
            let s_bm = if use_custom { ov_opt.and_then(|o| ov_f64(o, "er_base_mult")).unwrap_or(base_bm) } else { base_bm };
            let s_er = if use_custom { ov_opt.and_then(|o| ov_usize(o, "er_len")).unwrap_or(base_er) } else { base_er };
            let s_cb = if use_custom { ov_opt.and_then(|o| ov_f64(o, "er_chop_buffer")).unwrap_or(base_cb) } else { base_cb };

            let mut eng = VolStepEngine::new(sym, &s_lm, &s_vt, s_vl, s_vm, &s_iv, s_tr, s_bm, s_er, s_cb);
            if is_fvg_er {
                eng.fvg_gap_filter = cfg.fvg_gap_filter;
                eng.fvg_mitigate_mode = cfg.fvg_mitigate_mode.clone();
            }
            let klines = fetch_warmup_klines(&self.http, &self.ctx, sym, &s_iv).await?;
            initialize_engine_from_klines(&mut eng, &klines, &s_iv, server_offset_ms);
            coin_intervals.insert(sym.clone(), s_iv);
            engines.insert(sym.clone(), Arc::new(RwLock::new(eng)));
            if symbols.len() > 1 {
                tokio::time::sleep(std::time::Duration::from_millis(80)).await;
            }
        }

        if is_fvg_er {
            let mut eval_pairs = Vec::with_capacity(symbols.len());
            for sym in &symbols {
                let ev = {
                    let eng = engines[sym].read().await;
                    evaluate_fvg_er_coin(&eng, None, cfg.fvg_min_step_pct, cfg.fvg_regime_bars)
                };
                eval_pairs.push((sym.clone(), ev));
            }
            eval_pairs.sort_by(|a, b| b.1.rank_score.total_cmp(&a.1.rank_score));
            symbols = eval_pairs.iter().map(|(s, _)| s.clone()).collect();
            let clean_list: Vec<String> = eval_pairs
                .iter()
                .filter(|(_, ev)| ev.passed)
                .map(|(s, ev)| format!("{} [{} {}/3 | Step {:.1}%]", s, ev.regime, ev.top_score, ev.step_pct))
                .collect();
            let skip_cnt = eval_pairs.len().saturating_sub(clean_list.len());
            let mut c = self.ctx.write().await;
            if !clean_list.is_empty() {
                let top5: Vec<_> = clean_list.iter().take(5).cloned().collect();
                c.add_log(
                    format!("📊 Screener Tahap 2-4 Clean ({}/{}): {}", clean_list.len(), eval_pairs.len(), top5.join(", ")),
                    "bright_green",
                    "info",
                );
                if skip_cnt > 0 {
                    c.add_log(
                        format!("⏭️ Tahap 2-3 Filter: {} koin sementara berstatus Choppy/Mixed/Sempit.", skip_cnt),
                        "dim",
                        "info",
                    );
                }
            } else {
                c.add_log(
                    format!("📊 Screener Tahap 2-4: 0/{} koin Clean saat ini (Chop/MIXED), menunggu bar/step baru...", eval_pairs.len()),
                    "yellow",
                    "warning",
                );
            }
        }

        fetch_funding_info(&self.http, &self.ctx, &symbols).await;
        fetch_open_interest_info(&self.http, &self.ctx, &symbols).await;

        let needs_atr_ml = (global_strat.trail_strategy == "atr_wide" && global_strat.atr_ml_enabled)
            || cfg.coin_overrides.values().any(|v| {
                v.as_object().is_some_and(|ov| {
                    ov.get("custom").and_then(|b| b.as_bool()).unwrap_or(false)
                        && ov_str(ov, "trail_strategy").is_some_and(|t| t.eq_ignore_ascii_case("atr_wide"))
                        && ov_bool(ov, "atr_ml_enabled").unwrap_or(global_strat.atr_ml_enabled)
                })
            });
        let needs_scalp_ml = (global_strat.trail_strategy == "atr_scalp" && global_strat.scalp_ml_enabled)
            || cfg.coin_overrides.values().any(|v| {
                v.as_object().is_some_and(|ov| {
                    ov.get("custom").and_then(|b| b.as_bool()).unwrap_or(false)
                        && ov_str(ov, "trail_strategy").is_some_and(|t| t.eq_ignore_ascii_case("atr_scalp"))
                        && ov_bool(ov, "scalp_ml_enabled").unwrap_or(global_strat.scalp_ml_enabled)
                })
            });
        let needs_quant_v2_ml = global_strat.trail_strategy == "quant_v2" && global_strat.scalp_ml_enabled;

        let use_heatmap = is_scalp_pool_mode
            || (use_custom_profile
                && cfg.coin_overrides.values().any(|v| {
                    v.as_object().is_some_and(|ov| {
                        ov.get("custom").and_then(|b| b.as_bool()).unwrap_or(false)
                            && ov_str(ov, "trail_strategy")
                                .is_some_and(|t| t.eq_ignore_ascii_case("atr_scalp") || t.eq_ignore_ascii_case("quant_v2"))
                    })
                }));

        if needs_atr_ml || needs_scalp_ml || needs_quant_v2_ml {
            self.refresh_ml_models(
                &cfg,
                &global_strat,
                &line_mode,
                &vol_type,
                &interval,
                None,
                Some(&engines),
                needs_atr_ml,
                needs_scalp_ml,
                needs_quant_v2_ml,
            )
            .await;
        }
        if use_heatmap {
            self.refresh_heatmap_snapshot(&global_strat, None, Some(&engines)).await;
        }

        let registry: SharedMarketRegistry = Arc::new(RwLock::new(HashMap::new()));
        let mut traders: Vec<Arc<SymbolTrader>> = Vec::with_capacity(symbols.len());

        for sym in &symbols {
            let ov_opt = cfg.coin_overrides.get(sym).and_then(|v| v.as_object());
            let use_custom = use_custom_profile
                && ov_opt.is_some_and(|ov| ov.get("custom").and_then(|b| b.as_bool()).unwrap_or(false));
            let s_lev = levs.get(sym).copied().unwrap_or(cfg.leverage);
            let s_lmode = sym_lev_modes.get(sym).map(|s| s.as_str()).unwrap_or(&global_strat.leverage_mode);
            let sym_cfg = if let (true, Some(ov)) = (use_custom, ov_opt) {
                apply_coin_override_strat(&global_strat, ov, s_lev, s_lmode)
            } else {
                let mut s = global_strat.clone();
                s.leverage = s_lev;
                s.leverage_mode = s_lmode.to_string();
                s
            };

            let eng_arc = Arc::clone(&engines[sym]);
            let armed_after = eng_arc.read().await.last_closed_open_time;
            let tr = SymbolTrader::new(
                sym.clone(),
                Arc::clone(&eng_arc),
                Arc::clone(&client),
                infos[sym].clone(),
                sym_cfg.clone(),
                s_lev,
                Arc::clone(&self.ctx),
                armed_after,
            );

            if is_aq_strategy(&sym_cfg.trail_strategy) {
                let mut e = eng_arc.write().await;
                let prof = e.get_step_profile();
                let aq_tag = if sym_cfg.trail_strategy == "auto_quant_v2" { "Auto Quant v2" } else { "Auto Quant" };
                let extra_v2 = if sym_cfg.trail_strategy == "auto_quant_v2" {
                    let oi_d = self.ctx.read().await.oi.get(sym).map(|o| o.delta_pct);
                    let v2s = e.get_quant_v2_signals(None, oi_d);
                    format!(" | Bias {} (Vol/bar ${:.0}, Skew {:.0}%)", v2s.bias_label, v2s.base_bar_vol, v2s.up_vol_pct)
                } else {
                    String::new()
                };
                self.ctx.write().await.add_log(
                    format!(
                        "{} [{}] {} S/R (1500 bar): MFE P50 +{:.2}%, P75 +{:.2}%, P90 +{:.2}% | WinMAE P85 -{:.2}%{}",
                        sym, aq_tag, prof.cycles, prof.mfe_p50, prof.mfe_p75, prof.mfe_p90, prof.win_mae_p85, extra_v2
                    ),
                    "cyan",
                    "info",
                );
            }

            let has_old_pos = existing_pos.iter().any(|((s, _), p)| s == sym && p.amt.abs() > 0.0);
            if has_old_pos {
                tr.inner.write().await.blocked = Some("Posisi lama di akun".into());
                self.ctx.write().await.add_log(
                    format!("{}: Ada posisi lama di akun, koin ini tidak ditrading otomatis.", sym),
                    "yellow",
                    "warning",
                );
            }

            registry.write().await.insert(
                sym.clone(),
                MarketSlot {
                    sym: sym.clone(),
                    interval: coin_intervals[sym].clone(),
                    eng: eng_arc,
                    trader: Arc::clone(&tr),
                },
            );
            traders.push(tr);
        }

        {
            let mut c = self.ctx.write().await;
            c.traders = traders;
            c.infos = infos;
        }

        let mut handles: Vec<AbortHandle> = Vec::new();
        handles.push(tokio::spawn(websocket_worker(Arc::clone(&self.ctx), Arc::clone(&registry))).abort_handle());
        handles.push(tokio::spawn(fast_close_and_fallback_worker(self.http.clone(), Arc::clone(&self.ctx), Arc::clone(&registry))).abort_handle());
        handles.push(tokio::spawn(trade_loop(Arc::clone(&self.ctx), Arc::clone(&registry), Arc::clone(&client))).abort_handle());
        handles.push(tokio::spawn(account_loop(Arc::clone(&self.ctx), Arc::clone(&client))).abort_handle());
        handles.push(tokio::spawn(funding_fee_worker(self.http.clone(), Arc::clone(&self.ctx), Arc::clone(&registry))).abort_handle());
        handles.push(tokio::spawn(open_interest_worker(self.http.clone(), Arc::clone(&self.ctx), Arc::clone(&registry))).abort_handle());
        handles.push(tokio::spawn(Arc::clone(self).session_guard_worker()).abort_handle());

        if needs_atr_ml || needs_scalp_ml || needs_quant_v2_ml {
            handles.push(
                tokio::spawn(Arc::clone(self).ml_refresh_worker(
                    cfg.clone(),
                    global_strat.clone(),
                    line_mode.clone(),
                    vol_type.clone(),
                    interval.clone(),
                    registry.clone(),
                    needs_atr_ml,
                    needs_scalp_ml,
                    needs_quant_v2_ml,
                ))
                .abort_handle(),
            );
        }
        if use_heatmap {
            self.refresh_heatmap_snapshot(&global_strat, Some(&registry), None).await;
            handles.push(
                tokio::spawn(Arc::clone(self).heatmap_refresh_worker(
                    global_strat.clone(),
                    registry.clone(),
                ))
                .abort_handle(),
            );
        }

        if (matches!(coin_mode.as_str(), "all_coins" | "top_gainers" | "top_losers" | "top_gainers_losers")
            || (is_scalp_pool_mode && coin_mode != "manual")
            || (is_fvg_er && coin_mode == "all_liquid"))
            && scanner_rescan_min > 0.0
        {
            handles.push(
                tokio::spawn(Arc::clone(self).scanner_rescan_worker(
                    cfg.clone(),
                    coin_mode,
                    scanner_rescan_min,
                    is_fvg_er,
                    is_atr_wide_mode,
                    is_scalp_pool_mode,
                    interval.clone(),
                    line_mode,
                    vol_type,
                    global_strat,
                    registry.clone(),
                    client,
                    kline_cache,
                ))
                .abort_handle(),
            );
        }

        {
            let mut st = self.state.lock().await;
            st.worker_handles = handles;
            st.registry = Some(registry);
        }

        let sym_tf_summary: Vec<String> = symbols
            .iter()
            .map(|s| format!("{} ({})", s, coin_intervals.get(s).map(|x| x.as_str()).unwrap_or(&interval)))
            .collect();
        {
            let mut c = self.ctx.write().await;
            c.status = "RUNNING".into();
            c.status_msg = "Bot aktif memantau sinyal real-time".into();
            c.add_log(
                format!("Bot berhasil berjalan! Memantau: {}", sym_tf_summary.join(", ")),
                "bright_green",
                "success",
            );
        }

        Ok(())
    }

    async fn refresh_heatmap_snapshot(
        &self,
        strat: &StratCfg,
        registry: Option<&SharedMarketRegistry>,
        engines: Option<&HashMap<String, Arc<RwLock<VolStepEngine>>>>,
    ) {
        let oi_deltas: HashMap<String, f64>;
        let muted_syms: HashSet<String>;
        let liq_5m_map: HashMap<String, f64>;
        {
            let cur_t = now_ms();
            let c = self.ctx.read().await;
            oi_deltas = c.oi.iter().map(|(k, v)| (k.clone(), v.delta_pct)).collect();
            muted_syms = c
                .scalp_coin_muted_until
                .iter()
                .filter_map(|(k, &until)| if until > cur_t { Some(k.clone()) } else { None })
                .chain(c.coin_banned_session.iter().cloned())
                .collect();
            liq_5m_map = c
                .all_coin_ticks
                .iter()
                .map(|(k, v)| (k.clone(), v.burst_15m_metrics(cur_t).2))
                .collect();
        }

        struct SymSnap {
            sym: String,
            last_px: f64,
            chg_24h: f64,
            bars: Vec<MlBar>,
            step_vv: f64,
            oi_d: f64,
            spread_fb: f64,
            live_liq: f64,
        }

        fn bars_per_day(iv: &str) -> usize {
            match iv.trim() {
                "1m" => 1440,
                "3m" => 480,
                "5m" => 288,
                "15m" => 96,
                "30m" => 48,
                "1h" => 24,
                "2h" => 12,
                "4h" => 6,
                "1d" => 1,
                _ => 1440,
            }
        }

        let mut snaps: Vec<SymSnap> = Vec::new();
        if let Some(engs) = engines {
            for (sym, earc) in engs {
                let e = earc.read().await;
                let bars: Vec<MlBar> = e.closed_ml_bars.iter().copied().collect();
                let last_px = e.live_close.or_else(|| bars.last().map(|b| b.c)).unwrap_or(0.0);
                let ref_idx = bars.len().saturating_sub(bars_per_day(&e.interval));
                let chg_24h = if bars.len() > 1 && bars[ref_idx].c > 0.0 && last_px > 0.0 {
                    (last_px / bars[ref_idx].c - 1.0) * 100.0
                } else {
                    0.0
                };
                snaps.push(SymSnap {
                    sym: sym.clone(),
                    last_px,
                    chg_24h,
                    bars,
                    step_vv: e.confirmed_vol_value.or(e.live_vol_value).unwrap_or(0.0),
                    oi_d: *oi_deltas.get(sym).unwrap_or(&0.0),
                    spread_fb: e.last_spread_bp,
                    live_liq: e.live_liq_usd().max(*liq_5m_map.get(sym).unwrap_or(&0.0)),
                });
            }
        } else if let Some(reg) = registry {
            let slots: Vec<MarketSlot> = reg.read().await.values().cloned().collect();
            for s in slots {
                let e = s.eng.read().await;
                let bars: Vec<MlBar> = e.closed_ml_bars.iter().copied().collect();
                let last_px = e.live_close.or_else(|| bars.last().map(|b| b.c)).unwrap_or(0.0);
                let ref_idx = bars.len().saturating_sub(bars_per_day(&e.interval));
                let chg_24h = if bars.len() > 1 && bars[ref_idx].c > 0.0 && last_px > 0.0 {
                    (last_px / bars[ref_idx].c - 1.0) * 100.0
                } else {
                    0.0
                };
                snaps.push(SymSnap {
                    sym: s.sym.clone(),
                    last_px,
                    chg_24h,
                    bars,
                    step_vv: e.confirmed_vol_value.or(e.live_vol_value).unwrap_or(0.0),
                    oi_d: *oi_deltas.get(&s.sym).unwrap_or(&0.0),
                    spread_fb: e.last_spread_bp,
                    live_liq: e.live_liq_usd().max(*liq_5m_map.get(&s.sym).unwrap_or(&0.0)),
                });
            }
        }

        if snaps.is_empty() {
            return;
        }
        let refs: Vec<(&str, f64, f64, &[MlBar], f64, f64, f64, f64)> = snaps
            .iter()
            .map(|s| {
                (
                    s.sym.as_str(),
                    s.last_px,
                    s.chg_24h,
                    s.bars.as_slice(),
                    s.step_vv,
                    s.oi_d,
                    s.spread_fb,
                    s.live_liq,
                )
            })
            .collect();
        let eval_cfg = HeatmapEvalCfg {
            line_mode: "Anchor",
            tp1_size_frac: strat.scalp_tp1_size,
            tp1_mult: strat.scalp_tp1_mult,
            sl_mult: strat.scalp_sl_mult,
            act_mult: strat.scalp_act_mult,
            cb_mult: strat.scalp_cb_mult,
            max_hold: strat.scalp_max_hold_bars,
            min_step_bp: strat.scalp_min_step_bp,
            max_step_bp: strat.scalp_max_step_bp,
            max_atr_bp: strat.scalp_max_atr_bp,
            max_spread_bp: strat.scalp_max_spread_bp,
            min_coin_pf: strat.scalp_min_coin_pf,
            anti_destroyer: strat.scalp_anti_destroyer,
            muted_syms: &muted_syms,
        };
        let rows = compute_live_heatmap_rows(&refs, &eval_cfg);
        self.ctx.write().await.heatmap_rows = rows;
    }

    #[allow(clippy::too_many_arguments)]
    async fn select_atr_scalp_pool(
        &self,
        cfg: &BotConfig,
        strat: &StratCfg,
        coin_mode: &str,
        interval: &str,
        line_mode: &str,
        vol_type: &str,
        pool_size: usize,
        kline_cache: &mut HashMap<String, Vec<Value>>,
        registry: Option<&SharedMarketRegistry>,
    ) -> Vec<String> {
        let (muted_syms, banned_syms, used_w) = {
            let cur_t = now_ms();
            let c = self.ctx.read().await;
            let mut m = HashSet::new();
            for (k, &until) in &c.scalp_coin_muted_until {
                if until > cur_t {
                    m.insert(k.clone());
                }
            }
            (m, c.coin_banned_session.clone(), c.used_weight_1m)
        };
        let min_vol = if strat.coin_guard_enabled { 10_000_000.0 } else { 3_000_000.0 };
        let shortlist = if coin_mode == "all_coins" {
            scan_all_coin_shortlist_with_rest_fallback(&self.http, &self.ctx, 12.0, 35).await
        } else {
            scan_top_symbols_with_filter(&self.http, coin_mode, pool_size.max(1), min_vol, Some(&banned_syms)).await
        };
        if shortlist.is_empty() {
            return Vec::new();
        }

        let mut incumbent_bars: HashMap<String, Vec<MlBar>> = HashMap::new();
        if let Some(reg) = registry {
            let slots: Vec<MarketSlot> = reg.read().await.values().cloned().collect();
            for s in slots {
                if banned_syms.contains(&s.sym) && s.trader.inner.read().await.legs.is_empty() {
                    continue;
                }
                let e = s.eng.read().await;
                let bv: Vec<MlBar> = e.closed_ml_bars.iter().copied().collect();
                if !bv.is_empty() {
                    incumbent_bars.insert(s.sym.clone(), bv);
                }
            }
        }

        let mut candidates_order: Vec<String> = Vec::with_capacity(55);
        let mut seen = HashSet::new();
        for s in incumbent_bars.keys() {
            if seen.insert(s.clone()) {
                candidates_order.push(s.clone());
            }
        }
        for s in shortlist {
            if !banned_syms.contains(&s) && seen.insert(s.clone()) {
                candidates_order.push(s);
            }
        }

        // (sym, eligible, score, coin_pf, coin_wr_pct)
        let mut scored: Vec<(String, bool, f64, f64, f64)> = Vec::new();
        let mut rej_cnt = 0usize;
        for sym in &candidates_order {
            let is_muted = strat.scalp_anti_destroyer && muted_syms.contains(sym);
            let is_incumbent = incumbent_bars.contains_key(sym);
            let bars = if let Some(bv) = incumbent_bars.get(sym) {
                bv.clone()
            } else {
                let cur_weight = self.ctx.read().await.used_weight_1m.max(used_w);
                let has_cached = kline_cache.get(sym).is_some_and(|v| v.len() >= 300);
                if cur_weight < 1200 {
                    if has_cached {
                        if let Ok(fresh) = fetch_warmup_klines_limit(&self.http, &self.ctx, sym, interval, 15, true).await {
                            if let Some(existing) = kline_cache.get_mut(sym) {
                                let last_ot = existing
                                    .last()
                                    .and_then(|r| r.as_array())
                                    .and_then(|a| a.first())
                                    .and_then(|v| v.as_i64())
                                    .unwrap_or(-1);
                                for row in fresh {
                                    let ot = row.as_array().and_then(|a| a.first()).and_then(|v| v.as_i64()).unwrap_or(-1);
                                    if ot > last_ot {
                                        existing.push(row);
                                    }
                                }
                                if existing.len() > 1500 {
                                    let cut = existing.len() - 1500;
                                    existing.drain(..cut);
                                }
                            }
                        }
                    } else if let Ok(kl) = fetch_warmup_klines_limit(&self.http, &self.ctx, sym, interval, 499, true).await {
                        if !kl.is_empty() {
                            kline_cache.insert(sym.clone(), kl);
                        }
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(55)).await;
                }
                let Some(kl) = kline_cache.get(sym) else {
                    continue;
                };
                let (p_vl, p_vm, p_er, p_cb) = if strat.trail_strategy == "quant_v2" {
                    (cfg.q2_vol_len, cfg.q2_vol_mult, cfg.q2_er_len, cfg.q2_chop_buf)
                } else {
                    (cfg.vol_len, cfg.vol_mult, cfg.er_len, cfg.er_chop_buffer)
                };
                parse_klines_to_ml_bars_with_er(kl, line_mode, vol_type, p_vl, p_vm, p_er, p_cb)
            };

            let cq = evaluate_coin_scalp_quality(
                &bars,
                line_mode,
                strat.scalp_tp1_size,
                strat.scalp_tp1_mult,
                strat.scalp_sl_mult,
                strat.scalp_act_mult,
                strat.scalp_cb_mult,
                strat.scalp_max_hold_bars,
            );
            let bad_anti = strat.scalp_anti_destroyer
                && ((strat.scalp_min_step_bp > 0.0 && cq.step_bp < strat.scalp_min_step_bp)
                    || (strat.scalp_max_step_bp > 0.0 && cq.step_bp > strat.scalp_max_step_bp)
                    || (strat.scalp_max_atr_bp > 0.0 && cq.atr14_bp > strat.scalp_max_atr_bp)
                    || (strat.scalp_min_coin_pf > 0.0 && cq.valid_signals >= 4 && cq.coin_pf < strat.scalp_min_coin_pf));
            let is_eligible = !is_muted && !bad_anti;
            if !is_eligible {
                rej_cnt += 1;
            }
            // Keep eligible (OK) coins ahead of SKIP runner-ups so Heatmap stays full without bypassing entry gates
            let hyst_bonus = if is_incumbent { 0.20 } else { 0.0 };
            scored.push((sym.clone(), is_eligible, cq.quality_score + hyst_bonus, cq.coin_pf, cq.coin_wr_pct));
        }

        if kline_cache.len() > 80 {
            let keep: HashSet<String> = candidates_order.iter().cloned().collect();
            kline_cache.retain(|k, _| keep.contains(k));
        }

        scored.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.2.total_cmp(&a.2)));
        let selected: Vec<String> = scored.iter().take(pool_size.max(1)).map(|x| x.0.clone()).collect();
        let ok_selected = scored.iter().take(pool_size.max(1)).filter(|x| x.1).count();
        let top_prev: Vec<String> = scored
            .iter()
            .take(4)
            .map(|x| {
                let tag = if x.1 { "" } else { " SKIP" };
                format!("{}(PF{:.2}/WR{:.0}%{})", x.0, x.3, x.4, tag)
            })
            .collect();
        let pool_lbl = if strat.trail_strategy == "quant_v2" { "Quant V2" } else { "ATR-Scalp" };
        self.ctx.write().await.add_log(
            format!(
                "🔎 Screener ({}): {} dievaluasi | {} lolos OK, {} SKIP Anti-Perusak (Pool Heatmap: {}) | Top: {}",
                pool_lbl,
                candidates_order.len(),
                ok_selected,
                rej_cnt,
                selected.len(),
                top_prev.join(", ")
            ),
            "cyan",
            "info",
        );
        selected
    }

    async fn heatmap_refresh_worker(
        self: Arc<Self>,
        strat: StratCfg,
        registry: SharedMarketRegistry,
    ) {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            self.refresh_heatmap_snapshot(&strat, Some(&registry), None).await;
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn refresh_ml_models(
        &self,
        cfg: &BotConfig,
        strat: &StratCfg,
        line_mode: &str,
        vol_type: &str,
        interval: &str,
        registry: Option<&SharedMarketRegistry>,
        engines: Option<&HashMap<String, Arc<RwLock<VolStepEngine>>>>,
        train_wide: bool,
        train_scalp: bool,
        train_quant_v2: bool,
    ) {
        let mut loaded_syms = HashSet::new();
        let mut histories: Vec<Vec<MlBar>> = Vec::new();
        let mut btc_bars: Option<Vec<MlBar>> = None;

        if let Some(engs) = engines {
            for (sym, earc) in engs {
                let e = earc.read().await;
                let bv: Vec<MlBar> = e.closed_ml_bars.iter().copied().collect();
                if sym == "BTCUSDT" {
                    btc_bars = Some(bv.clone());
                }
                if !bv.is_empty() {
                    loaded_syms.insert(sym.clone());
                    histories.push(bv);
                }
            }
        } else if let Some(reg) = registry {
            let slots: Vec<MarketSlot> = reg.read().await.values().cloned().collect();
            for s in slots {
                let e = s.eng.read().await;
                let bv: Vec<MlBar> = e.closed_ml_bars.iter().copied().collect();
                if s.sym == "BTCUSDT" {
                    btc_bars = Some(bv.clone());
                }
                if !bv.is_empty() {
                    loaded_syms.insert(s.sym.clone());
                    histories.push(bv);
                }
            }
        }

        let (m_vl, m_vm, m_er, m_cb) = if train_quant_v2 {
            (cfg.q2_vol_len, cfg.q2_vol_mult, cfg.q2_er_len, cfg.q2_chop_buf)
        } else {
            (cfg.vol_len, cfg.vol_mult, cfg.er_len, cfg.er_chop_buffer)
        };
        if btc_bars.is_none() {
            if let Ok(klines) = fetch_warmup_klines(&self.http, &self.ctx, "BTCUSDT", interval).await {
                let bv = parse_klines_to_ml_bars_with_er(&klines, line_mode, vol_type, m_vl, m_vm, m_er, m_cb);
                btc_bars = Some(bv);
            }
        }

        // Pool across active anchor coins if fewer than 6 coins are active so Ridge/ML never overfits on 1-3 symbols
        let anchors = ["ETHUSDT", "SOLUSDT", "AVAXUSDT", "ADAUSDT", "DOGEUSDT", "SUIUSDT"];
        for sym in anchors {
            if histories.len() >= 6 {
                break;
            }
            if loaded_syms.contains(sym) {
                continue;
            }
            if let Ok(klines) = fetch_warmup_klines(&self.http, &self.ctx, sym, interval).await {
                let bv = parse_klines_to_ml_bars_with_er(&klines, line_mode, vol_type, m_vl, m_vm, m_er, m_cb);
                if bv.len() >= 160 {
                    loaded_syms.insert(sym.to_string());
                    histories.push(bv);
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(60)).await;
        }

        let btc_ref = btc_bars.unwrap_or_default();
        if train_wide {
            if let Some(trained) = train_atr_ml_from_histories(
                &histories,
                &btc_ref,
                line_mode,
                strat.atr_sl_mult,
                strat.atr_act_mult,
                strat.atr_cb_mult,
                strat.atr_max_hold_bars,
                strat.atr_ml_top_pct,
                now_ms(),
            ) {
                let n_samp = trained.n_samples;
                let cut = trained.threshold_bp;
                let top_p = trained.top_pct;
                let btc_r5 = trained.latest_btc_r5;
                let mut c = self.ctx.write().await;
                c.atr_ml_model = Some(trained);
                c.add_log(
                    format!(
                        "🧠 ATR-Wide ML Ridge aktif ({} koin, {} sampel S/R | Cutoff Top-{:.0}% >= {:+.1}bp | BTC r5={:+.1}bp)",
                        histories.len(), n_samp, top_p, cut, btc_r5
                    ),
                    "bright_green",
                    "info",
                );
            } else {
                self.ctx.write().await.add_log(
                    "⚠️ ATR-Wide ML: sampel S/R historis < 30, menunggu data cukup (entry ATR-Wide tetap aktif).",
                    "yellow",
                    "warning",
                );
            }
        }

        if train_scalp {
            if let Some(trained) = train_scalp_ml_from_histories(
                &histories,
                &btc_ref,
                line_mode,
                strat.scalp_tp1_size,
                strat.scalp_tp1_mult,
                strat.scalp_sl_mult,
                strat.scalp_act_mult,
                strat.scalp_cb_mult,
                strat.scalp_max_hold_bars,
                now_ms(),
            ) {
                let n_samp = trained.n_samples;
                let btc_r5 = trained.latest_btc_r5;
                let btc_r15 = trained.latest_btc_r15;
                let min_p = strat.scalp_ml_min_prob * 100.0;
                let min_r = strat.scalp_ml_min_ret_bp;
                let mut c = self.ctx.write().await;
                c.scalp_ml_model = Some(trained);
                c.add_log(
                    format!(
                        "🎯 ATR-Scalp Dual-ML (Ridge+GBDT) aktif ({} koin, {} sampel TP1 | Gate P>={:.0}%, E[r]>={:+.1}bp | BTC 5m={:+.1}bp 15m={:+.1}bp)",
                        histories.len(), n_samp, min_p, min_r, btc_r5, btc_r15
                    ),
                    "bright_green",
                    "info",
                );
            } else {
                self.ctx.write().await.add_log(
                    "⚠️ ATR-Scalp Dual-ML: sampel S/R historis < 30, menunggu data cukup (Anti-Gap + Heatmap tetap aktif).",
                    "yellow",
                    "warning",
                );
            }
        }

        if train_quant_v2 {
            if let Some(trained) = train_quant_v2_from_histories(
                &histories,
                &btc_ref,
                line_mode,
                cfg.q2_use_dl,
                cfg.q2_er_len,
                strat.scalp_tp1_size,
                strat.scalp_tp1_mult,
                strat.scalp_sl_mult,
                strat.scalp_act_mult,
                strat.scalp_cb_mult,
                strat.scalp_max_hold_bars,
                strat.scalp_min_step_bp,
                strat.scalp_max_step_bp,
                strat.scalp_max_atr_bp,
                strat.scalp_hm_min_rank,
                now_ms(),
            ) {
                let n_samp = trained.n_samples;
                let btc_r5 = trained.latest_btc_r5;
                let btc_r15 = trained.latest_btc_r15;
                let min_p = strat.scalp_ml_min_prob * 100.0;
                let min_r = strat.scalp_ml_min_ret_bp;
                let arch = if trained.use_dl_1m {
                    "1m Hybrid ATR+ER + Bag5-ResMLP DL + EW"
                } else {
                    "5m Adaptive EW-ML (LogReg+Ridge HL=12h)"
                };
                let mut c = self.ctx.write().await;
                c.quant_v2_ml_model = Some(trained);
                c.add_log(
                    format!(
                        "🧠 Quant V2 [{}] aktif ({} koin, {} sampel TP1 | Gate P>={:.0}%, E[r]>={:+.1}bp | BTC r5={:+.1}bp r15={:+.1}bp)",
                        arch, histories.len(), n_samp, min_p, min_r, btc_r5, btc_r15
                    ),
                    "bright_green",
                    "info",
                );
            } else {
                self.ctx.write().await.add_log(
                    "⚠️ Quant V2 ML/DL: sampel S/R historis < 30, menunggu data cukup (Anti-Gap + Heatmap tetap aktif).",
                    "yellow",
                    "warning",
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn ml_refresh_worker(
        self: Arc<Self>,
        cfg: BotConfig,
        strat: StratCfg,
        line_mode: String,
        vol_type: String,
        interval: String,
        registry: SharedMarketRegistry,
        train_wide: bool,
        train_scalp: bool,
        train_quant_v2: bool,
    ) {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(1800)).await;
            self.refresh_ml_models(
                &cfg,
                &strat,
                &line_mode,
                &vol_type,
                &interval,
                Some(&registry),
                None,
                train_wide,
                train_scalp,
                train_quant_v2,
            )
            .await;
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn scanner_rescan_worker(
        self: Arc<Self>,
        cfg: BotConfig,
        coin_mode: String,
        rescan_min: f64,
        is_fvg_er: bool,
        is_atr_wide_mode: bool,
        is_atr_scalp_mode: bool,
        interval: String,
        line_mode: String,
        vol_type: String,
        global_strat: StratCfg,
        registry: SharedMarketRegistry,
        client: Arc<BinanceClient>,
        mut kline_cache: HashMap<String, Vec<Value>>,
    ) {
        let wait_sec = (rescan_min * 60.0).max(60.0) as u64;
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(wait_sec)).await;
            let banned_syms = self.ctx.read().await.coin_banned_session.clone();
            let scanned = if is_fvg_er {
                let manual_syms: Vec<String> = parse_csv_upper(&cfg.fvg_manual_symbols)
                    .into_iter()
                    .map(ensure_usdt_suffix)
                    .collect();
                let mut excl_syms: HashSet<String> = parse_csv_upper(&cfg.fvg_exclude_symbols).into_iter().collect();
                if global_strat.coin_guard_enabled {
                    excl_syms.extend(banned_syms.iter().cloned());
                }
                scan_fvg_er_candidates(
                    &self.http,
                    &coin_mode,
                    cfg.fvg_min_vol_m,
                    cfg.fvg_min_chg_pct,
                    cfg.fvg_scan_pool,
                    &manual_syms,
                    &excl_syms,
                )
                .await
                .into_iter()
                .map(|r| r.symbol)
                .collect()
            } else if is_atr_scalp_mode && coin_mode != "manual" {
                let pool_lim = scanner_limit_for_mode(&coin_mode, true, is_atr_wide_mode, false, global_strat.max_active_coins);
                self.select_atr_scalp_pool(
                    &cfg,
                    &global_strat,
                    &coin_mode,
                    &interval,
                    &line_mode,
                    &vol_type,
                    pool_lim,
                    &mut kline_cache,
                    Some(&registry),
                )
                .await
            } else {
                let is_q1m_rescan = cfg.bot_mode.trim().eq_ignore_ascii_case("quantum_1m_hft");
                let lim = scanner_limit_for_mode(
                    &coin_mode,
                    is_atr_scalp_mode,
                    is_atr_wide_mode,
                    is_q1m_rescan,
                    global_strat.max_active_coins,
                );
                let min_vol = if global_strat.coin_guard_enabled { 10_000_000.0 } else { 3_000_000.0 };
                let ban_filter = if global_strat.coin_guard_enabled { Some(&banned_syms) } else { None };
                if coin_mode == "all_coins" {
                    let mut list = scan_all_coin_shortlist_with_rest_fallback(&self.http, &self.ctx, 12.0, lim + banned_syms.len()).await;
                    if global_strat.coin_guard_enabled && !banned_syms.is_empty() {
                        list.retain(|s| !banned_syms.contains(s));
                    }
                    list.truncate(lim);
                    list
                } else {
                    scan_top_symbols_with_filter(&self.http, &coin_mode, lim, min_vol, ban_filter).await
                }
            };

            if scanned.is_empty() {
                self.ctx.write().await.add_log(
                    format!("⚠️ Auto Re-Scan ({}m): Gagal ambil ticker screener, pertahankan daftar aktif.", rescan_min),
                    "yellow",
                    "warning",
                );
                continue;
            }

            let scanned_set: HashSet<String> = scanned.iter().cloned().collect();
            let current_slots: Vec<MarketSlot> = registry.read().await.values().cloned().collect();
            let mut protected_syms: HashSet<String> = HashSet::new();
            let mut existing_keys: HashSet<String> = HashSet::new();
            for s in &current_slots {
                existing_keys.insert(s.sym.clone());
                let inn = s.trader.inner.read().await;
                if !inn.legs.is_empty() || inn.blocked.is_some() {
                    protected_syms.insert(s.sym.clone());
                }
            }

            let new_to_add: Vec<String> = scanned.iter().filter(|s| !existing_keys.contains(*s)).cloned().collect();
            let cand_remove: Vec<String> = existing_keys
                .iter()
                .filter(|s| (!scanned_set.contains(*s) || banned_syms.contains(*s)) && !protected_syms.contains(*s))
                .cloned()
                .collect();

            if new_to_add.is_empty() && cand_remove.is_empty() {
                continue;
            }

            let mut added_ok: Vec<String> = Vec::new();
            if !new_to_add.is_empty() {
                let added_infos = client.load_symbol_info(&new_to_add).await.unwrap_or_default();
                let existing_pos = client.fetch_positions().await.unwrap_or_default();
                let off_ms = self.ctx.read().await.server_offset_ms;
                for sym in &new_to_add {
                    let Some(s_info) = added_infos.get(sym) else { continue; };
                    let lev = setup_symbol(&self.ctx, &client, sym, global_strat.leverage, &global_strat.leverage_mode).await;
                    let is_q2_rescan = cfg.bot_mode.trim().eq_ignore_ascii_case("quant_ml_v2");
                    let (r_vl, r_vm, r_bm, r_er, r_cb) = if is_q2_rescan {
                        (cfg.q2_vol_len, cfg.q2_vol_mult, cfg.q2_vol_mult, cfg.q2_er_len, cfg.q2_chop_buf)
                    } else {
                        (cfg.vol_len, cfg.vol_mult, cfg.er_base_mult, cfg.er_len, cfg.er_chop_buffer)
                    };
                    let mut eng = VolStepEngine::new(
                        sym,
                        &line_mode,
                        &vol_type,
                        r_vl,
                        r_vm,
                        &interval,
                        cfg.er_tr_len,
                        r_bm,
                        r_er,
                        r_cb,
                    );
                    if is_fvg_er {
                        eng.fvg_gap_filter = cfg.fvg_gap_filter;
                        eng.fvg_mitigate_mode = cfg.fvg_mitigate_mode.clone();
                    }
                    if let Ok(klines) = fetch_warmup_klines(&self.http, &self.ctx, sym, &interval).await {
                        initialize_engine_from_klines(&mut eng, &klines, &interval, off_ms);
                        let eng_arc = Arc::new(RwLock::new(eng));
                        let armed_after = eng_arc.read().await.last_closed_open_time;
                        let mut sym_cfg = global_strat.clone();
                        sym_cfg.leverage = lev;
                        let tr = SymbolTrader::new(
                            sym.clone(),
                            Arc::clone(&eng_arc),
                            Arc::clone(&client),
                            s_info.clone(),
                            sym_cfg,
                            lev,
                            Arc::clone(&self.ctx),
                            armed_after,
                        );
                        if existing_pos.iter().any(|((s, _), p)| s == sym && p.amt.abs() > 0.0) {
                            tr.inner.write().await.blocked = Some("Posisi lama di akun".into());
                        }
                        registry.write().await.insert(
                            sym.clone(),
                            MarketSlot {
                                sym: sym.clone(),
                                interval: interval.clone(),
                                eng: eng_arc,
                                trader: tr.clone(),
                            },
                        );
                        let mut c = self.ctx.write().await;
                        c.infos.insert(sym.clone(), s_info.clone());
                        c.traders.push(tr);
                        added_ok.push(sym.clone());
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
                }
                if !added_ok.is_empty() {
                    fetch_funding_info(&self.http, &self.ctx, &added_ok).await;
                    fetch_open_interest_info(&self.http, &self.ctx, &added_ok).await;
                }
            }

            let mut actual_removed: Vec<String> = Vec::new();
            for s in cand_remove {
                let slot_opt = registry.read().await.get(&s).cloned();
                let still_prot = if let Some(slot) = slot_opt {
                    let inn = slot.trader.inner.read().await;
                    !inn.legs.is_empty() || inn.blocked.is_some()
                } else {
                    false
                };
                if !still_prot {
                    registry.write().await.remove(&s);
                    actual_removed.push(s);
                }
            }
            if !actual_removed.is_empty() {
                let rem_set: HashSet<String> = actual_removed.iter().cloned().collect();
                let mut c = self.ctx.write().await;
                c.traders.retain(|t| !rem_set.contains(&t.sym));
                for s in &actual_removed {
                    c.infos.remove(s);
                    c.funding.remove(s);
                    c.oi.remove(s);
                }
            }

            let mut parts: Vec<String> = Vec::new();
            if !added_ok.is_empty() {
                parts.push(format!("+Masuk: {}", added_ok.join(", ")));
            }
            if !actual_removed.is_empty() {
                parts.push(format!("-Keluar: {}", actual_removed.join(", ")));
            }
            if !parts.is_empty() {
                self.ctx.write().await.add_log(
                    format!("🔄 Auto Re-Scan ({}m): Top 10 BERUBAH! {}", rescan_min, parts.join(" | ")),
                    "bright_green",
                    "info",
                );
            }
        }
    }

    pub async fn compute_session_run_pnl(&self) -> f64 {
        let (traders, arb_traders, sess_pnl, start_trade_pnl, arb_net_usd, start_arb_net) = {
            let c = self.ctx.read().await;
            (
                c.traders.clone(),
                c.arb_traders.clone(),
                c.session.pnl,
                c.session_guard.start_trade_pnl,
                c.arb_summary.net_usd,
                c.session_guard.start_arb_net_usd,
            )
        };
        let run_pnl = if !arb_traders.is_empty() {
            let realized_delta = arb_net_usd - start_arb_net;
            let mut open_net = 0.0;
            for atr in arb_traders {
                open_net += atr.est_net_usd_live().await;
            }
            realized_delta + open_net
        } else {
            let realized_delta = sess_pnl - start_trade_pnl;
            let mut open_upnl = 0.0;
            for tr in traders {
                let legs_snap: Vec<_> = tr.inner.read().await.legs.values().cloned().collect();
                for leg in legs_snap {
                    open_upnl += tr.upnl_live(&leg).await;
                }
            }
            realized_delta + open_upnl
        };
        self.ctx.write().await.session_guard.live_run_pnl = run_pnl;
        run_pnl
    }

    async fn session_guard_worker(self: Arc<Self>) {
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            let run_pnl = self.compute_session_run_pnl().await;
            let (limit, triggered, status) = {
                let c = self.ctx.read().await;
                (
                    c.session_guard.max_loss_usd,
                    c.session_guard.triggered,
                    c.status.clone(),
                )
            };
            if limit <= 0.0 || triggered || status != "RUNNING" {
                continue;
            }
            if run_pnl <= -limit {
                let reason = format!(
                    "Auto-Stop Max Loss: PnL sesi menyentuh {:+.2} USDT (batas -{:.2} USDT). Semua posisi ditutup.",
                    run_pnl, limit
                );
                let mut pre_blocked = HashSet::new();
                let (traders_snap, arb_snap) = {
                    let c = self.ctx.read().await;
                    (c.traders.clone(), c.arb_traders.clone())
                };
                for t in &traders_snap {
                    let mut inn = t.inner.write().await;
                    if inn.blocked.as_deref() == Some("Posisi lama di akun") {
                        pre_blocked.insert(t.sym.clone());
                    } else if inn.blocked.is_none() {
                        inn.blocked = Some("Auto-Stop Max Loss".into());
                    }
                }
                let cd_until = crate::state::now_ms() + 3_600_000;
                for atr in &arb_snap {
                    atr.inner.write().await.cooldown_until_ms = cd_until;
                }
                {
                    let mut c = self.ctx.write().await;
                    if c.session_guard.triggered {
                        break;
                    }
                    c.session_guard.triggered = true;
                    c.session_guard.reason = reason.clone();
                    c.status = "STOPPING".into();
                    c.mode = "AUTO-STOP".into();
                    c.status_msg = reason.clone();
                    c.add_log(reason.clone(), "bright_red", "error");
                }
                let runner_clone = Arc::clone(&self);
                tokio::spawn(async move {
                    runner_clone
                        .async_stop_internal(true, Some(reason), true, pre_blocked)
                        .await;
                });
                break;
            }
        }
    }

    pub async fn stop_bot(self: &Arc<Self>, close_legs: bool) -> (bool, String) {
        let _op = self.op_lock.lock().await;
        if !self.state.lock().await.is_running {
            return (false, "Bot tidak sedang berjalan.".into());
        }
        {
            let mut c = self.ctx.write().await;
            c.status = "STOPPING".into();
            c.status_msg = if close_legs {
                "Menutup semua posisi dan menghentikan bot...".into()
            } else {
                "Menghentikan bot...".into()
            };
        }
        let runner_clone = Arc::clone(self);
        tokio::spawn(async move {
            runner_clone
                .async_stop_internal(close_legs, None, false, HashSet::new())
                .await;
        });
        (true, "Menghentikan bot...".into())
    }

    pub async fn close_all_legs(self: &Arc<Self>) -> (bool, String) {
        let _op = self.op_lock.lock().await;
        if !self.state.lock().await.is_running {
            return (false, "Bot tidak aktif.".into());
        }
        self.async_close_all(false, &HashSet::new()).await;
        (true, "Instruksi penutupan semua posisi dieksekusi!".into())
    }

    async fn async_stop_internal(
        &self,
        close_legs: bool,
        final_msg: Option<String>,
        sweep_exchange: bool,
        pre_blocked: HashSet<String>,
    ) {
        {
            self.ctx
                .write()
                .await
                .add_log("Menghentikan background workers...", "cyan", "info");
            let mut st = self.state.lock().await;
            for h in st.worker_handles.drain(..) {
                h.abort();
            }
        }

        if close_legs {
            self.async_close_all(sweep_exchange, &pre_blocked).await;
            tokio::time::sleep(std::time::Duration::from_millis(800)).await;
        }

        {
            let mut st = self.state.lock().await;
            st.is_running = false;
            st.client = None;
            st.registry = None;
        }
        {
            let mut c = self.ctx.write().await;
            c.traders.clear();
            c.arb_traders.clear();
            c.arb_cfg = None;
            c.infos.clear();
            c.funding.clear();
            c.oi.clear();
            c.prices.clear();
            c.heatmap_rows.clear();
            c.all_coin_ticks.clear();
            c.atr_ml_model = None;
            c.scalp_ml_model = None;
            c.quant_v2_ml_model = None;
            c.scalp_coin_pnl.clear();
            c.scalp_coin_muted_until.clear();
            c.coin_loss_streaks.clear();
            c.coin_mute_strikes.clear();
            c.coin_banned_session.clear();
            c.scalp_mute_events.clear();
            c.market_chop_until_ms = 0;
            c.strat_cfg = None;
            c.ws_connected = false;
            c.status = "STOPPED".into();
            c.status_msg = final_msg.unwrap_or_else(|| "Bot dihentikan oleh pengguna".into());
            c.mode = "STANDBY".into();
            c.server_offset_ms = 0;
            c.used_weight_1m = 0;
            c.add_log("Bot berhasil dihentikan.", "bright_red", "info");
        }
    }

    async fn async_close_all(&self, sweep_exchange: bool, skip_blocked: &HashSet<String>) {
        let (traders, arb_traders, client_opt, dual_mode, infos) = {
            let c = self.ctx.read().await;
            let cl = self.state.lock().await.client.clone();
            (
                c.traders.clone(),
                c.arb_traders.clone(),
                cl,
                c.dual_mode,
                c.infos.clone(),
            )
        };

        let mut pre_blocked = skip_blocked.clone();
        let mut open_traders = Vec::new();
        for t in &traders {
            let inn = t.inner.read().await;
            if inn.blocked.as_deref() == Some("Posisi lama di akun") {
                pre_blocked.insert(t.sym.clone());
            }
            if !inn.legs.is_empty() {
                open_traders.push(Arc::clone(t));
            }
        }

        let mut open_arbs = Vec::new();
        for atr in &arb_traders {
            if atr.inner.read().await.pos.is_some() {
                open_arbs.push(Arc::clone(atr));
            }
        }

        if !open_traders.is_empty() {
            self.ctx.write().await.add_log(
                format!("Menutup posisi terbuka ({} koin) di market...", open_traders.len()),
                "yellow",
                "warning",
            );
            let reason = if sweep_exchange { "stop" } else { "emergency_ui" };
            for t in &open_traders {
                t.force_close_all_legs(reason).await;
            }
            self.ctx
                .write()
                .await
                .add_log("Semua posisi berhasil dieksekusi penutupan.", "bright_green", "success");
        }

        if !open_arbs.is_empty() {
            self.ctx.write().await.add_log(
                format!("Menutup {} pair arbitrage terbuka...", open_arbs.len()),
                "yellow",
                "warning",
            );
            let reason = if sweep_exchange { "stop" } else { "manual_close" };
            for atr in &open_arbs {
                let p_opt = atr.inner.read().await.pos.clone();
                if let Some(p) = p_opt {
                    let (gap_bps, g_usd, g_bps, n_bps) = {
                        let e = atr.eng.read().await;
                        let snap = e.snapshot();
                        let (gu, gb, nb) = atr.calc_pair_pnl_sync(&p, &e);
                        (snap.gap_bps.unwrap_or(0.0), gu, gb, nb)
                    };
                    atr.close_pair(reason, gap_bps, g_usd, g_bps, n_bps).await;
                }
            }
        }

        if open_traders.is_empty() && open_arbs.is_empty() && !sweep_exchange {
            self.ctx
                .write()
                .await
                .add_log("Tidak ada posisi terbuka untuk ditutup.", "yellow", "info");
        }

        if let Some(client) = client_opt {
            for t in &traders {
                if pre_blocked.contains(&t.sym) {
                    continue;
                }
                let _ = client
                    .request(
                        Method::DELETE,
                        "/fapi/v1/allOpenOrders",
                        &[("symbol", t.sym.clone())],
                        true,
                    )
                    .await;
            }
            for atr in &arb_traders {
                let (sa, sb) = {
                    let e = atr.eng.read().await;
                    (e.usdc_sym.clone(), e.usdt_sym.clone())
                };
                for sym in [sa, sb] {
                    let _ = client
                        .request(Method::DELETE, "/fapi/v1/allOpenOrders", &[("symbol", sym)], true)
                        .await;
                }
            }

            if sweep_exchange {
                if let Ok(pos_map) = client.fetch_positions().await {
                    let mut owned_syms: HashSet<String> = traders
                        .iter()
                        .map(|t| t.sym.clone())
                        .filter(|s| !pre_blocked.contains(s))
                        .collect();
                    for atr in &arb_traders {
                        let e = atr.eng.read().await;
                        if !pre_blocked.contains(&e.usdc_sym) {
                            owned_syms.insert(e.usdc_sym.clone());
                        }
                        if !pre_blocked.contains(&e.usdt_sym) {
                            owned_syms.insert(e.usdt_sym.clone());
                        }
                    }
                    for ((sym, pos_side), p) in pos_map {
                        if p.amt.abs() <= 0.0 || !owned_syms.contains(&sym) {
                            continue;
                        }
                        let _ = client
                            .request(
                                Method::DELETE,
                                "/fapi/v1/allOpenOrders",
                                &[("symbol", sym.clone())],
                                true,
                            )
                            .await;
                        let close_side = if p.amt > 0.0 { "SELL" } else { "BUY" };
                        let abs_amt = p.amt.abs();
                        let qty_str = if let Some(si) = infos.get(&sym) {
                            quantize(abs_amt, &si.step, RoundingStrategy::ToZero)
                                .map(dstr)
                                .unwrap_or_else(|_| format!("{}", abs_amt))
                        } else {
                            format!("{}", abs_amt)
                        };
                        if qty_str.parse::<f64>().unwrap_or(0.0) <= 0.0 {
                            continue;
                        }
                        let mut params = vec![
                            ("symbol", sym),
                            ("side", close_side.to_string()),
                            ("type", "MARKET".to_string()),
                            ("quantity", qty_str),
                        ];
                        if dual_mode && (pos_side == "LONG" || pos_side == "SHORT") {
                            params.push(("positionSide", pos_side));
                        } else {
                            params.push(("reduceOnly", "true".to_string()));
                        }
                        let _ = client.request(Method::POST, "/fapi/v1/order", &params, true).await;
                    }
                }
            }
        }
    }
}

/// Computes target scanner pool size so Top 10 Gainers/Losers each scan 10 and combined scans 20.
pub(crate) fn scanner_limit_for_mode(
    coin_mode: &str,
    is_atr_scalp_mode: bool,
    is_atr_wide_mode: bool,
    is_quantum_1m_mode: bool,
    max_active_coins: usize,
) -> usize {
    if is_atr_wide_mode && max_active_coins > 0 {
        max_active_coins.clamp(1, 20)
    } else if is_quantum_1m_mode
        && matches!(
            coin_mode,
            "top_gainers" | "top_losers" | "top_gainers_losers" | "all_coins"
        )
    {
        20
    } else if coin_mode == "top_gainers_losers" {
        20
    } else if coin_mode == "top_gainers" || coin_mode == "top_losers" {
        10
    } else if is_atr_scalp_mode {
        20
    } else {
        10
    }
}

#[cfg(test)]
mod tests {
    use super::{build_global_strat_cfg, scanner_limit_for_mode};
    use crate::config::BotConfig;

    #[test]
    fn test_scanner_limit_for_mode_counts() {
        assert_eq!(scanner_limit_for_mode("top_gainers", false, false, false, 2), 10);
        assert_eq!(scanner_limit_for_mode("top_losers", false, false, false, 2), 10);
        assert_eq!(scanner_limit_for_mode("top_gainers_losers", false, false, false, 2), 20);
        assert_eq!(scanner_limit_for_mode("top_gainers", true, false, false, 3), 10);
        assert_eq!(scanner_limit_for_mode("top_losers", true, false, false, 3), 10);
        assert_eq!(scanner_limit_for_mode("top_gainers_losers", true, false, false, 3), 20);
        assert_eq!(scanner_limit_for_mode("all_coins", true, false, false, 3), 20);
        assert_eq!(scanner_limit_for_mode("top_gainers", false, true, false, 5), 5);
        assert_eq!(scanner_limit_for_mode("top_gainers", false, false, true, 8), 20);
        assert_eq!(scanner_limit_for_mode("top_gainers_losers", false, false, true, 8), 20);
    }

    #[test]
    fn test_cross_card_isolation_atr_cut_and_q1m_single_mode() {
        let mut cfg = BotConfig::default();
        cfg.live_sr_cut_loss = true;
        cfg.atr_live_sr_cut_loss = false;
        cfg.pos_mode = "Hedge".into();

        let atr_strat = build_global_strat_cfg(&cfg, false, false, true, false, false, false, "top_gainers");
        assert!(!atr_strat.live_sr_cut_loss);
        assert!(atr_strat.hedge);

        cfg.atr_live_sr_cut_loss = true;
        let atr_strat_on = build_global_strat_cfg(&cfg, false, false, true, false, false, false, "top_gainers");
        assert!(atr_strat_on.live_sr_cut_loss);

        let q1m_strat = build_global_strat_cfg(&cfg, false, false, false, false, false, true, "top_gainers");
        assert!(!q1m_strat.hedge);
        assert!(!q1m_strat.dual_mode);
        assert!(!q1m_strat.live_sr_cut_loss);

        let scalp_card = build_global_strat_cfg(&cfg, false, false, false, true, false, false, "top_gainers");
        assert!(!scalp_card.live_sr_cut_loss);

        let q2_card = build_global_strat_cfg(&cfg, false, false, false, false, true, false, "top_gainers");
        assert!(!q2_card.live_sr_cut_loss);

        let fvg_card = build_global_strat_cfg(&cfg, false, true, false, false, false, false, "top_gainers");
        assert!(!fvg_card.live_sr_cut_loss);

        cfg.trail_strategy = "atr_scalp".into();
        let global_scalp = build_global_strat_cfg(&cfg, false, false, false, false, false, false, "manual");
        assert!(global_scalp.live_sr_cut_loss);
        assert_eq!(global_scalp.trail_strategy, "atr_scalp");
    }
}
