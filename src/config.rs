use std::collections::{BTreeMap, HashSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FvgPreset {
    pub label: String,
    pub interval: String,
    pub tr_len: usize,
    pub base_mult: f64,
    pub er_len: usize,
    pub chop_buffer: f64,
    pub gap_filter: f64,
    pub min_step_pct: f64,
    pub regime_bars: usize,
    pub allow_retest: bool,
    pub retest_max_age: usize,
    pub allow_sr_inside_opp: bool,
    pub exit_mode: String,
    pub max_hold_bars: usize,
}

pub fn fvg_er_presets() -> BTreeMap<&'static str, FvgPreset> {
    let mut m = BTreeMap::new();
    m.insert(
        "scalp_5m",
        FvgPreset {
            label: "Scalping Altcoin 5m (ER 100/2.5 | Step >= 2% | PF 2.65)".into(),
            interval: "5m".into(),
            tr_len: 100,
            base_mult: 2.5,
            er_len: 20,
            chop_buffer: 0.6,
            gap_filter: 0.5,
            min_step_pct: 2.0,
            regime_bars: 36,
            allow_retest: true,
            retest_max_age: 10,
            allow_sr_inside_opp: false,
            exit_mode: "sr_reverse".into(),
            max_hold_bars: 48,
        },
    );
    m.insert(
        "scalp_3m",
        FvgPreset {
            label: "Intraday Aktif Altcoin 3m (ER 100/2.5 | Step >= 2% | PF 2.73)".into(),
            interval: "3m".into(),
            tr_len: 100,
            base_mult: 2.5,
            er_len: 20,
            chop_buffer: 0.6,
            gap_filter: 0.5,
            min_step_pct: 2.0,
            regime_bars: 60,
            allow_retest: true,
            retest_max_age: 10,
            allow_sr_inside_opp: false,
            exit_mode: "sr_reverse".into(),
            max_hold_bars: 80,
        },
    );
    m.insert(
        "all_15m_200",
        FvgPreset {
            label: "All-Rounder 15m Stabil (ER 200/2.5 | Alt+Major | PF 2.85)".into(),
            interval: "15m".into(),
            tr_len: 200,
            base_mult: 2.5,
            er_len: 20,
            chop_buffer: 0.6,
            gap_filter: 0.5,
            min_step_pct: 1.0,
            regime_bars: 96,
            allow_retest: true,
            retest_max_age: 10,
            allow_sr_inside_opp: true,
            exit_mode: "sr_reverse".into(),
            max_hold_bars: 96,
        },
    );
    m.insert(
        "all_15m_100",
        FvgPreset {
            label: "All-Rounder 15m Agresif (ER 100/2.5 | PF 3.11)".into(),
            interval: "15m".into(),
            tr_len: 100,
            base_mult: 2.5,
            er_len: 20,
            chop_buffer: 0.6,
            gap_filter: 0.5,
            min_step_pct: 1.0,
            regime_bars: 96,
            allow_retest: true,
            retest_max_age: 10,
            allow_sr_inside_opp: true,
            exit_mode: "sr_reverse".into(),
            max_hold_bars: 96,
        },
    );
    m.insert(
        "swing_30m",
        FvgPreset {
            label: "Swing Major BTC/ETH 30m (ER 300/2.0 | FVG->SR Only | PF 3.23)".into(),
            interval: "30m".into(),
            tr_len: 300,
            base_mult: 2.0,
            er_len: 20,
            chop_buffer: 0.6,
            gap_filter: 0.5,
            min_step_pct: 1.0,
            regime_bars: 48,
            allow_retest: false,
            retest_max_age: 10,
            allow_sr_inside_opp: false,
            exit_mode: "sr_reverse".into(),
            max_hold_bars: 0,
        },
    );
    m
}

pub const CENSOR_MASK: &str = "••••••••••••";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct BotConfig {
    pub trading_env: String,
    pub demo_api_key: String,
    pub demo_api_secret: String,
    pub live_api_key: String,
    pub live_api_secret: String,
    pub execution_profile: String,
    pub coin_mode: String,
    pub max_active_coins: usize,
    pub scanner_rescan_min: f64,
    pub symbols: String,
    pub interval: String,
    pub line_mode: String,
    pub vol_type: String,
    pub ind_type: String,
    pub vol_len: usize,
    pub vol_mult: f64,
    pub er_tr_len: usize,
    pub er_base_mult: f64,
    pub er_len: usize,
    pub er_chop_buffer: f64,
    pub pos_mode: String,
    pub leverage: i64,
    pub leverage_mode: String,
    pub margin_type: String,
    pub margin_pct: f64,
    pub margin_fixed: f64,
    pub trail_strategy: String,
    pub trail_mode_type: String,
    pub trail_exec_mode: String,
    pub trail_limit_timeout_sec: f64,
    pub trail_act_pct: f64,
    pub trail_cb_pct: f64,
    pub trail_act_roi: f64,
    pub trail_cb_roi: f64,
    pub taker_fee_pct: f64,
    pub maker_fee_pct: f64,
    pub emergency_sl_pct: f64,
    pub max_session_loss_usd: f64,
    pub step1_act_roi: f64,
    pub step1_cb_roi: f64,
    pub step2_act_roi: f64,
    pub step2_cb_roi: f64,
    pub step3_act_roi: f64,
    pub step3_cb_roi: f64,
    pub hyb_tp_roi: f64,
    pub hyb_runner_be_roi: f64,
    pub hyb_runner_cb_roi: f64,
    pub tp_runner_basis: String,
    pub tp1_size_pct: f64,
    pub tp2_size_pct: f64,
    pub tp1_roi: f64,
    pub tp2_roi: f64,
    pub tp_be_roi: f64,
    pub tp1_px_pct: f64,
    pub tp2_px_pct: f64,
    pub tp_be_px_pct: f64,
    pub be_cover_fee: bool,
    pub be_slippage_pct: f64,
    pub funding_protect_enabled: bool,
    pub funding_rate_threshold: f64,
    pub funding_avoid_entry_min: i64,
    pub funding_close_sec: i64,
    pub funding_settle_wait_sec: i64,
    pub live_sr_cut_loss: bool,
    pub aq_max_sl_roi: f64,
    pub sr_shift_mode: String,
    pub sr_sl_buffer_pct: f64,
    pub sr_flip_cooldown_min: f64,
    pub atr_sl_mult: f64,
    pub atr_act_mult: f64,
    pub atr_cb_mult: f64,
    pub atr_max_hold_bars: usize,
    pub atr_ml_enabled: bool,
    pub atr_ml_top_pct: f64,
    pub atr_live_sr_cut_loss: bool,
    pub scalp_tp1_size_pct: f64,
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
    pub q2_preset: String,
    pub q2_interval: String,
    pub q2_vol_len: usize,
    pub q2_vol_mult: f64,
    pub q2_er_len: usize,
    pub q2_chop_buf: f64,
    pub q2_use_dl: bool,
    pub q2_coin_mode: String,
    pub q2_manual_symbols: String,
    pub q2_max_active_coins: usize,
    pub q2_scanner_rescan_min: f64,
    pub q2_tp1_size_pct: f64,
    pub q2_tp1_mult: f64,
    pub q2_sl_mult: f64,
    pub q2_act_mult: f64,
    pub q2_cb_mult: f64,
    pub q2_max_hold_bars: usize,
    pub q2_min_step_bp: f64,
    pub q2_max_step_bp: f64,
    pub q2_max_atr_bp: f64,
    pub q2_max_spread_bp: f64,
    pub q2_hm_min_rank: f64,
    pub q2_ml_enabled: bool,
    pub q2_ml_min_prob: f64,
    pub q2_ml_min_ret_bp: f64,
    pub q2_anti_destroyer: bool,
    pub q2_max_loss_roi_pct: f64,
    pub q2_min_coin_pf: f64,
    pub q2_coin_max_dd_mult: f64,
    pub q2_scan_all_coins: bool,
    pub q1m_preset: String,
    pub q1m_coin_mode: String,
    pub q1m_manual_symbols: String,
    pub q1m_max_active_coins: usize,
    pub q1m_scanner_rescan_min: f64,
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
    pub coin_guard_enabled: bool,
    pub coin_guard_max_dd_mult: f64,
    pub coin_guard_loss_streak: usize,
    pub bot_mode: String,
    pub fvg_preset: String,
    pub fvg_coin_source: String,
    pub fvg_manual_symbols: String,
    pub fvg_min_vol_m: f64,
    pub fvg_min_chg_pct: f64,
    pub fvg_scan_pool: usize,
    pub fvg_exclude_symbols: String,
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
    pub app_mode: String,
    pub arb_strategy: String,
    pub arb_preset: String,
    pub arb_stat_pairs: String,
    pub arb_ols_tf: String,
    pub arb_ols_bars: usize,
    pub arb_entry_z: f64,
    pub arb_exit_z: f64,
    pub arb_min_corr: f64,
    pub arb_coin_source: String,
    pub arb_coins: String,
    pub arb_scan_limit: usize,
    pub arb_window_sec: f64,
    pub arb_min_samples: usize,
    pub arb_entry_dev_bps: f64,
    pub arb_exit_dev_bps: f64,
    pub arb_min_net_bps: f64,
    pub arb_est_fee_bps: f64,
    pub arb_sl_bps: f64,
    pub arb_tp_bps: f64,
    pub arb_trail_act_bps: f64,
    pub arb_trail_cb_bps: f64,
    pub arb_max_hold_sec: f64,
    pub arb_cooldown_sec: f64,
    pub arb_exec_mode: String,
    pub arb_maker_timeout_ms: u64,
    pub arb_exit_exec_mode: String,
    pub arb_exit_maker_timeout_ms: u64,
    pub arb_max_active_pairs: usize,
    pub arb_allow_short_usdc: bool,
    pub coin_overrides: Map<String, Value>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for BotConfig {
    fn default() -> Self {
        Self {
            trading_env: "demo".into(),
            demo_api_key: String::new(),
            demo_api_secret: String::new(),
            live_api_key: String::new(),
            live_api_secret: String::new(),
            execution_profile: "global".into(),
            coin_mode: "manual".into(),
            max_active_coins: 2,
            scanner_rescan_min: 10.0,
            symbols: "BTCUSDT".into(),
            interval: "1m".into(),
            line_mode: "Anchor".into(),
            vol_type: "Stdev".into(),
            ind_type: "anchor_stdev".into(),
            vol_len: 200,
            vol_mult: 4.0,
            er_tr_len: 100,
            er_base_mult: 1.0,
            er_len: 20,
            er_chop_buffer: 0.6,
            pos_mode: "Single".into(),
            leverage: 15,
            leverage_mode: "manual".into(),
            margin_type: "pct".into(),
            margin_pct: 25.0,
            margin_fixed: 5.0,
            trail_strategy: "classic".into(),
            trail_mode_type: "price".into(),
            trail_exec_mode: "market".into(),
            trail_limit_timeout_sec: 1.5,
            trail_act_pct: 0.6,
            trail_cb_pct: 0.3,
            trail_act_roi: 10.0,
            trail_cb_roi: 5.0,
            taker_fee_pct: 0.05,
            maker_fee_pct: 0.02,
            emergency_sl_pct: 0.0,
            max_session_loss_usd: 0.0,
            step1_act_roi: 12.0,
            step1_cb_roi: 7.0,
            step2_act_roi: 25.0,
            step2_cb_roi: 5.0,
            step3_act_roi: 50.0,
            step3_cb_roi: 3.5,
            hyb_tp_roi: 12.0,
            hyb_runner_be_roi: 2.0,
            hyb_runner_cb_roi: 8.0,
            tp_runner_basis: "roi".into(),
            tp1_size_pct: 50.0,
            tp2_size_pct: 25.0,
            tp1_roi: 12.0,
            tp2_roi: 25.0,
            tp_be_roi: 0.0,
            tp1_px_pct: 1.0,
            tp2_px_pct: 2.0,
            tp_be_px_pct: 0.0,
            be_cover_fee: true,
            be_slippage_pct: 0.05,
            funding_protect_enabled: true,
            funding_rate_threshold: 0.01,
            funding_avoid_entry_min: 5,
            funding_close_sec: 25,
            funding_settle_wait_sec: 15,
            live_sr_cut_loss: true,
            aq_max_sl_roi: 50.0,
            sr_shift_mode: "prior".into(),
            sr_sl_buffer_pct: 0.0,
            sr_flip_cooldown_min: 3.0,
            atr_sl_mult: 1.2,
            atr_act_mult: 1.5,
            atr_cb_mult: 0.6,
            atr_max_hold_bars: 120,
            atr_ml_enabled: true,
            atr_ml_top_pct: 30.0,
            atr_live_sr_cut_loss: false,
            scalp_tp1_size_pct: 50.0,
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
            q2_preset: "q2_5m_ew".into(),
            q2_interval: "5m".into(),
            q2_vol_len: 100,
            q2_vol_mult: 2.0,
            q2_er_len: 150,
            q2_chop_buf: 0.0,
            q2_use_dl: false,
            q2_coin_mode: "all_coins".into(),
            q2_manual_symbols: "BTCUSDT,ETHUSDT,SOLUSDT,DOGEUSDT,SUIUSDT,BNBUSDT".into(),
            q2_max_active_coins: 3,
            q2_scanner_rescan_min: 10.0,
            q2_tp1_size_pct: 50.0,
            q2_tp1_mult: 1.30,
            q2_sl_mult: 1.00,
            q2_act_mult: 1.50,
            q2_cb_mult: 0.45,
            q2_max_hold_bars: 36,
            q2_min_step_bp: 50.0,
            q2_max_step_bp: 220.0,
            q2_max_atr_bp: 150.0,
            q2_max_spread_bp: 9.0,
            q2_hm_min_rank: 0.35,
            q2_ml_enabled: true,
            q2_ml_min_prob: 0.55,
            q2_ml_min_ret_bp: 2.0,
            q2_anti_destroyer: false,
            q2_max_loss_roi_pct: 150.0,
            q2_min_coin_pf: 0.0,
            q2_coin_max_dd_mult: 2.0,
            q2_scan_all_coins: true,
            q1m_preset: "q1m_champ3".into(),
            q1m_coin_mode: "top_gainers".into(),
            q1m_manual_symbols: "BTCUSDT,ETHUSDT,SOLUSDT,DOGEUSDT,SUIUSDT,BNBUSDT".into(),
            q1m_max_active_coins: 8,
            q1m_scanner_rescan_min: 10.0,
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
            coin_guard_enabled: false,
            coin_guard_max_dd_mult: 2.0,
            coin_guard_loss_streak: 3,
            bot_mode: "classic_volstep".into(),
            fvg_preset: "scalp_5m".into(),
            fvg_coin_source: "top_gainers_losers".into(),
            fvg_manual_symbols: "BTCUSDT,SOLUSDT,ETHUSDT".into(),
            fvg_min_vol_m: 30.0,
            fvg_min_chg_pct: 8.0,
            fvg_scan_pool: 15,
            fvg_exclude_symbols: String::new(),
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
            app_mode: "trade".into(),
            arb_strategy: "cross_pair_ols".into(),
            arb_preset: "statarb_vip0_champ".into(),
            arb_stat_pairs: "DOGEUSDC/1000SHIBUSDT, BTCUSDC/ETHUSDT, BNBUSDC/ETHUSDT".into(),
            arb_ols_tf: "15m".into(),
            arb_ols_bars: 48,
            arb_entry_z: 2.0,
            arb_exit_z: 0.25,
            arb_min_corr: 0.70,
            arb_coin_source: "manual".into(),
            arb_coins: "NEAR, 1000SHIB".into(),
            arb_scan_limit: 12,
            arb_window_sec: 90.0,
            arb_min_samples: 20,
            arb_entry_dev_bps: 5.0,
            arb_exit_dev_bps: 0.5,
            arb_min_net_bps: 4.0,
            arb_est_fee_bps: 4.5,
            arb_sl_bps: 150.0,
            arb_tp_bps: 0.0,
            arb_trail_act_bps: 0.0,
            arb_trail_cb_bps: 2.0,
            arb_max_hold_sec: 28800.0,
            arb_cooldown_sec: 15.0,
            arb_exec_mode: "dual_maker".into(),
            arb_maker_timeout_ms: 800,
            arb_exit_exec_mode: "maker_both_fallback".into(),
            arb_exit_maker_timeout_ms: 1200,
            arb_max_active_pairs: 2,
            arb_allow_short_usdc: true,
            coin_overrides: Map::new(),
            extra: Map::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ArbStatPair {
    pub label: String,
    pub leg_a: String,
    pub leg_b: String,
}

pub fn parse_arb_stat_pairs(raw: &str) -> Vec<ArbStatPair> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let norm = raw.replace([';', '\n'], ",");
    for token in norm.split(',') {
        let t = token.trim().to_ascii_uppercase();
        if let Some((a, b)) = t.split_once('/') {
            let la = a.trim().to_string();
            let lb = b.trim().to_string();
            if la.is_empty() || lb.is_empty() || la == lb {
                continue;
            }
            let lbl = format!("{}/{}", la, lb);
            if seen.insert(lbl.clone()) {
                out.push(ArbStatPair {
                    label: lbl,
                    leg_a: la,
                    leg_b: lb,
                });
            }
        }
    }
    out
}

#[allow(dead_code)]
pub fn resolve_max_loss_usd(cfg: &BotConfig) -> f64 {
    cfg.max_session_loss_usd.abs().max(0.0)
}

pub fn resolve_config_path() -> PathBuf {
    let data_dir = env::var("TRADEBOT_DATA_DIR").unwrap_or_default();
    if !data_dir.trim().is_empty() {
        return PathBuf::from(data_dir.trim()).join("bot_config.json");
    }
    PathBuf::from("bot_config.json")
}

pub fn load_saved_config(path: &Path) -> BotConfig {
    let mut cfg = BotConfig::default();
    if path.exists() {
        if let Ok(raw) = fs::read_to_string(path) {
            if let Ok(parsed) = serde_json::from_str::<BotConfig>(&raw) {
                cfg = parsed;
            }
        }
    }

    if cfg.demo_api_key.is_empty() {
        if let Some(Value::String(k)) = cfg.extra.get("api_key") {
            if !k.is_empty() {
                cfg.demo_api_key = k.clone();
            }
        }
    }
    if cfg.demo_api_secret.is_empty() {
        if let Some(Value::String(s)) = cfg.extra.get("api_secret") {
            if !s.is_empty() {
                cfg.demo_api_secret = s.clone();
            }
        }
    }

    if cfg.demo_api_key.is_empty() {
        cfg.demo_api_key = env::var("BINANCE_DEMO_API_KEY")
            .ok()
            .filter(|v| !v.is_empty())
            .or_else(|| env::var("BINANCE_API_KEY").ok())
            .unwrap_or_default();
    }
    if cfg.demo_api_secret.is_empty() {
        cfg.demo_api_secret = env::var("BINANCE_DEMO_API_SECRET")
            .ok()
            .filter(|v| !v.is_empty())
            .or_else(|| env::var("BINANCE_API_SECRET").ok())
            .unwrap_or_default();
    }
    if cfg.live_api_key.is_empty() {
        cfg.live_api_key = env::var("BINANCE_LIVE_API_KEY").unwrap_or_default();
    }
    if cfg.live_api_secret.is_empty() {
        cfg.live_api_secret = env::var("BINANCE_LIVE_API_SECRET").unwrap_or_default();
    }
    cfg
}

pub fn save_config_file(path: &Path, cfg: &BotConfig) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    let body = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    fs::write(path, body).map_err(|e| e.to_string())
}

pub fn merge_and_normalize_config(current: &BotConfig, patch: &Map<String, Value>) -> Result<BotConfig, String> {
    let mut base = serde_json::to_value(current).map_err(|e| e.to_string())?;
    let obj = base
        .as_object_mut()
        .ok_or_else(|| "Internal config error".to_string())?;

    let censored: HashSet<&str> = [
        "demo_api_key",
        "demo_api_secret",
        "live_api_key",
        "live_api_secret",
        "api_key",
        "api_secret",
    ]
    .into_iter()
    .collect();

    for (k, v) in patch {
        if censored.contains(k.as_str()) {
            let s = v.as_str().unwrap_or("");
            if s.is_empty() || s == CENSOR_MASK {
                continue;
            }
        }
        obj.insert(k.clone(), v.clone());
    }

    let mut new_cfg: BotConfig = serde_json::from_value(base).map_err(|e| e.to_string())?;
    if new_cfg.bot_mode.eq_ignore_ascii_case("fvg_er_quant") {
        let presets = fvg_er_presets();
        let p_key = new_cfg.fvg_preset.trim().to_ascii_lowercase();
        if let Some(p) = if p_key != "custom" { presets.get(p_key.as_str()) } else { None } {
            new_cfg.interval = p.interval.clone();
            new_cfg.er_tr_len = p.tr_len;
            new_cfg.er_base_mult = p.base_mult;
            new_cfg.er_len = p.er_len;
            new_cfg.er_chop_buffer = p.chop_buffer;
            new_cfg.fvg_gap_filter = p.gap_filter;
            new_cfg.fvg_min_step_pct = p.min_step_pct;
            new_cfg.fvg_regime_bars = p.regime_bars;
            new_cfg.fvg_allow_retest = p.allow_retest;
            new_cfg.fvg_retest_max_age = p.retest_max_age;
        }
        new_cfg.ind_type = "adaptive_er".into();
        new_cfg.line_mode = "Anchor".into();
        new_cfg.vol_type = "ER".into();
        new_cfg.trail_strategy = "fvg_er_quant".into();
    } else if new_cfg.bot_mode.eq_ignore_ascii_case("atr_wide_ml") {
        new_cfg.ind_type = "anchor_atr".into();
        new_cfg.line_mode = "Anchor".into();
        new_cfg.vol_type = "ATR".into();
        new_cfg.trail_strategy = "atr_wide".into();
        new_cfg.execution_profile = "global".into();
    } else if new_cfg.bot_mode.eq_ignore_ascii_case("atr_scalp_ml") {
        new_cfg.ind_type = "anchor_atr".into();
        new_cfg.line_mode = "Anchor".into();
        new_cfg.vol_type = "ATR".into();
        new_cfg.trail_strategy = "atr_scalp".into();
        new_cfg.execution_profile = "global".into();
    } else if new_cfg.bot_mode.eq_ignore_ascii_case("quant_ml_v2") {
        let preset = new_cfg.q2_preset.trim().to_ascii_lowercase();
        new_cfg.q2_preset = match preset.as_str() {
            "q2_1m_dl" | "custom" => preset,
            _ => "q2_5m_ew".into(),
        };
        new_cfg.q2_use_dl = if new_cfg.q2_preset == "q2_1m_dl" {
            true
        } else if new_cfg.q2_preset == "custom" {
            new_cfg.q2_use_dl || new_cfg.q2_interval.trim().eq_ignore_ascii_case("1m")
        } else {
            false
        };
        new_cfg.line_mode = "Anchor".into();
        if new_cfg.q2_chop_buf > 0.0 {
            new_cfg.ind_type = "hybrid_atr_er".into();
            new_cfg.vol_type = "HybridAtrEr".into();
        } else {
            new_cfg.ind_type = "anchor_atr".into();
            new_cfg.vol_type = "ATR".into();
        }
        new_cfg.trail_strategy = "quant_v2".into();
        new_cfg.execution_profile = "global".into();
    } else if new_cfg.bot_mode.eq_ignore_ascii_case("quantum_1m_hft") {
        let preset = new_cfg.q1m_preset.trim().to_ascii_lowercase();
        new_cfg.q1m_preset = match preset.as_str() {
            "q1m_balanced55" | "custom" => preset,
            _ => "q1m_champ3".into(),
        };
        if new_cfg.q1m_preset == "q1m_champ3" {
            new_cfg.q1m_min_atr_bp = 60.0;
            new_cfg.q1m_long_min_slope = 2.0;
            new_cfg.q1m_long_min_d15 = 0.15;
            new_cfg.q1m_long_max_vw240_atr = 5.0;
            new_cfg.q1m_long_sl_mult = 2.8;
            new_cfg.q1m_long_act_mult = 3.8;
            new_cfg.q1m_long_cb_mult = 1.4;
            new_cfg.q1m_long_max_hold_bars = 240;
            new_cfg.q1m_short_enabled = true;
            new_cfg.q1m_short_min_er60 = 0.35;
            new_cfg.q1m_short_min_slope = 2.5;
            new_cfg.q1m_short_max_d15 = -0.25;
            new_cfg.q1m_short_sl_mult = 2.0;
            new_cfg.q1m_short_act_mult = 2.2;
            new_cfg.q1m_short_cb_mult = 0.9;
            new_cfg.q1m_short_max_hold_bars = 90;
            new_cfg.q1m_sl_cooldown_min = 30;
            new_cfg.q1m_capvp_enabled = true;
        } else if new_cfg.q1m_preset == "q1m_balanced55" {
            new_cfg.q1m_min_atr_bp = 55.0;
            new_cfg.q1m_long_min_slope = 1.8;
            new_cfg.q1m_long_min_d15 = 0.13;
            new_cfg.q1m_long_max_vw240_atr = 5.5;
            new_cfg.q1m_long_sl_mult = 2.8;
            new_cfg.q1m_long_act_mult = 3.8;
            new_cfg.q1m_long_cb_mult = 1.4;
            new_cfg.q1m_long_max_hold_bars = 240;
            new_cfg.q1m_short_enabled = true;
            new_cfg.q1m_short_min_er60 = 0.35;
            new_cfg.q1m_short_min_slope = 2.5;
            new_cfg.q1m_short_max_d15 = -0.25;
            new_cfg.q1m_short_sl_mult = 2.0;
            new_cfg.q1m_short_act_mult = 2.2;
            new_cfg.q1m_short_cb_mult = 0.9;
            new_cfg.q1m_short_max_hold_bars = 90;
            new_cfg.q1m_sl_cooldown_min = 20;
            new_cfg.q1m_capvp_enabled = true;
        }
        new_cfg.ind_type = "anchor_atr".into();
        new_cfg.line_mode = "Anchor".into();
        new_cfg.vol_type = "ATR".into();
        new_cfg.trail_strategy = "quantum_1m".into();
        new_cfg.execution_profile = "global".into();
    } else {
        match new_cfg.ind_type.trim().to_ascii_lowercase().as_str() {
            "adaptive_er" | "er" => {
                new_cfg.line_mode = "Anchor".into();
                new_cfg.vol_type = "ER".into();
            }
            "anchor_stdev" => {
                new_cfg.line_mode = "Anchor".into();
                new_cfg.vol_type = "Stdev".into();
            }
            "anchor_atr" => {
                new_cfg.line_mode = "Anchor".into();
                new_cfg.vol_type = "ATR".into();
            }
            "stdev" => {
                new_cfg.line_mode = "Without Anchor".into();
                new_cfg.vol_type = "Stdev".into();
            }
            "atr" => {
                new_cfg.line_mode = "Without Anchor".into();
                new_cfg.vol_type = "ATR".into();
            }
            _ => {}
        }
    }

    Ok(new_cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_censored_mask_preserved_on_merge() {
        let mut cfg = BotConfig::default();
        cfg.demo_api_key = "real_key".into();
        cfg.demo_api_secret = "real_sec".into();

        let mut patch = Map::new();
        patch.insert("demo_api_key".into(), Value::String(CENSOR_MASK.into()));
        patch.insert("demo_api_secret".into(), Value::String(String::new()));
        patch.insert("app_mode".into(), Value::String("arbitrage".into()));

        let merged = merge_and_normalize_config(&cfg, &patch).unwrap();
        assert_eq!(merged.demo_api_key, "real_key");
        assert_eq!(merged.demo_api_secret, "real_sec");
        assert_eq!(merged.app_mode, "arbitrage");
    }

    #[test]
    fn test_parse_arb_pairs() {
        let pairs = parse_arb_stat_pairs("dogeusdc/1000shibusdt; BTCUSDC/ETHUSDT, invalid, AAA/AAA");
        assert_eq!(pairs.len(), 2);
        assert_eq!(pairs[0].label, "DOGEUSDC/1000SHIBUSDT");
        assert_eq!(pairs[1].leg_a, "BTCUSDC");
        assert_eq!(pairs[1].leg_b, "ETHUSDT");
    }
}
