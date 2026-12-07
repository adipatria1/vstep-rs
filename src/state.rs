use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use rust_decimal::prelude::FromPrimitive;
use rust_decimal::{Decimal, RoundingStrategy};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::RwLock;

use crate::arbitrage_engine::{PairArbCfg, PairArbTrader};
use crate::binance_rest::SymbolInfo;
use crate::bot_runner::BotRunner;
use crate::config::{load_saved_config, BotConfig};
use crate::fvg_quant::evaluate_fvg_er_coin;
use crate::trader_engine::SymbolTrader;
use crate::trader_strategies::{
    calc_net_roi, fmt_price, get_funding_snapshot, is_aq_strategy, trail_level, StratCfg,
};

#[allow(dead_code)]
pub const DEMO_REST_URL: &str = "https://demo-fapi.binance.com";
#[allow(dead_code)]
pub const LIVE_REST_URL: &str = "https://fapi.binance.com";
#[allow(dead_code)]
pub const FAPI_REST_URL: &str = "https://fapi.binance.com/fapi/v1/klines";

pub fn interval_ms(iv: &str) -> i64 {
    match iv {
        "1m" => 60_000,
        "3m" => 180_000,
        "5m" => 300_000,
        "15m" => 900_000,
        "30m" => 1_800_000,
        "1h" => 3_600_000,
        "2h" => 7_200_000,
        "4h" => 14_400_000,
        "6h" => 21_600_000,
        "8h" => 28_800_000,
        "12h" => 43_200_000,
        "1d" => 86_400_000,
        _ => 60_000,
    }
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Format epoch seconds into ("HH:MM:SS", "YYYY-MM-DD HH:MM:SS") UTC cleanly without external datetime crates.
pub fn format_utc_hms_and_full(epoch_sec: i64) -> (String, String) {
    let days = epoch_sec.div_euclid(86_400);
    let rem = epoch_sec.rem_euclid(86_400);
    let hh = rem / 3_600;
    let mm = (rem % 3_600) / 60;
    let ss = rem % 60;

    // Howard Hinnant civil_from_days
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let yr = y + if m <= 2 { 1 } else { 0 };

    let hms = format!("{:02}:{:02}:{:02}", hh, mm, ss);
    let full = format!("{:04}-{:02}-{:02} {}", yr, m, d, hms);
    (hms, full)
}

pub fn quantize(value: f64, step: &str, rounding: RoundingStrategy) -> Result<Decimal, String> {
    let v = Decimal::from_f64(value).ok_or_else(|| "Invalid float for quantize".to_string())?;
    let st: Decimal = step.parse().map_err(|_| format!("Invalid step {}", step))?;
    if st.is_zero() {
        return Err("Zero step in quantize".into());
    }
    let ratio = (v / st).round_dp_with_strategy(0, rounding);
    Ok(ratio * st)
}

pub fn dstr(d: Decimal) -> String {
    let norm = d.normalize();
    let s = norm.to_string();
    if s.is_empty() {
        "0".into()
    } else {
        s
    }
}

pub fn fmt_comma_2(v: f64) -> String {
    let abs = v.abs();
    let raw = format!("{:.2}", abs);
    let (int_part, dec_part) = raw.split_once('.').unwrap_or((&raw, "00"));
    let mut out = String::with_capacity(int_part.len() + 6);
    for (idx, ch) in int_part.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    let formatted_int: String = out.chars().rev().collect();
    format!("{}.{}", formatted_int, dec_part)
}

pub fn fmt_usd(v: f64) -> String {
    let sign = if v >= 0.0 { "+" } else { "-" };
    format!("{}{}", sign, fmt_comma_2(v))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LogEntry {
    pub id: u64,
    pub time: String,
    pub msg: String,
    pub style: String,
    pub level: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AccountState {
    pub wallet: Option<f64>,
    pub available: Option<f64>,
    pub upnl: Option<f64>,
    pub equity_usd: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EquityPoint {
    pub ts_ms: i64,
    pub time: String,
    pub equity: f64,
    pub wallet: f64,
    pub session_pnl: f64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SessionStats {
    pub pnl: f64,
    pub realized_pnl: f64,
    pub fees: f64,
    pub wins: usize,
    pub losses: usize,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SessionGuard {
    pub max_loss_usd: f64,
    pub start_equity_usd: Option<f64>,
    pub start_trade_pnl: f64,
    pub start_arb_net_usd: f64,
    pub live_run_pnl: f64,
    pub triggered: bool,
    pub reason: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ArbSummary {
    pub equity_bps: f64,
    pub total_trades: usize,
    pub wins: usize,
    pub losses: usize,
    pub net_usd: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ViewSummary {
    pub app_mode: String,
    pub interval: String,
    pub ind_type: String,
    pub line_mode: String,
    pub vol_type: String,
    pub vol_len: usize,
    pub vol_mult: f64,
    pub er_tr_len: usize,
    pub er_base_mult: f64,
    pub er_len: usize,
    pub er_chop_buffer: f64,
    pub pos_mode: String,
    pub hedge: bool,
    pub leverage: i64,
    pub leverage_mode: String,
    pub trading_env: String,
    pub trail_strategy: String,
    pub trail_mode_type: String,
    pub trail_act_pct: f64,
    pub trail_cb_pct: f64,
    pub step1_act_roi: f64,
    pub step1_cb_roi: f64,
    pub step2_act_roi: f64,
    pub step2_cb_roi: f64,
    pub step3_act_roi: f64,
    pub step3_cb_roi: f64,
    pub hyb_tp_roi: f64,
    pub hyb_runner_be_roi: f64,
    pub hyb_runner_cb_roi: f64,
    pub taker_fee_pct: f64,
    pub emergency_sl_pct: f64,
    pub funding_protect: bool,
    pub funding_threshold_pct: f64,
    pub funding_avoid_entry_sec: i64,
    pub funding_close_sec: i64,
    pub funding_settle_wait_sec: i64,
    pub live_sr_cut_loss: bool,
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
    pub bot_mode: String,
    pub q2_preset: String,
    pub q2_use_dl: bool,
    pub q1m_preset: String,
    pub q1m_capvp_enabled: bool,
    pub q1m_sl_cooldown_min: usize,
    pub coin_guard_enabled: bool,
    pub coin_guard_max_dd_mult: f64,
    pub coin_guard_loss_streak: usize,
}

impl Default for ViewSummary {
    fn default() -> Self {
        Self {
            app_mode: "trade".into(),
            interval: "1m".into(),
            ind_type: "anchor_stdev".into(),
            line_mode: "Anchor".into(),
            vol_type: "Stdev".into(),
            vol_len: 200,
            vol_mult: 4.0,
            er_tr_len: 100,
            er_base_mult: 1.0,
            er_len: 20,
            er_chop_buffer: 0.6,
            pos_mode: "Single".into(),
            hedge: false,
            leverage: 15,
            leverage_mode: "manual".into(),
            trading_env: "demo".into(),
            trail_strategy: "classic".into(),
            trail_mode_type: "price".into(),
            trail_act_pct: 0.6,
            trail_cb_pct: 0.3,
            step1_act_roi: 12.0,
            step1_cb_roi: 7.0,
            step2_act_roi: 25.0,
            step2_cb_roi: 5.0,
            step3_act_roi: 50.0,
            step3_cb_roi: 3.5,
            hyb_tp_roi: 12.0,
            hyb_runner_be_roi: 2.0,
            hyb_runner_cb_roi: 8.0,
            taker_fee_pct: 0.05,
            emergency_sl_pct: 0.0,
            funding_protect: true,
            funding_threshold_pct: 0.01,
            funding_avoid_entry_sec: 300,
            funding_close_sec: 25,
            funding_settle_wait_sec: 15,
            live_sr_cut_loss: true,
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
            bot_mode: "classic_volstep".into(),
            q2_preset: "q2_5m_ew".into(),
            q2_use_dl: false,
            q1m_preset: "q1m_champ3".into(),
            q1m_capvp_enabled: true,
            q1m_sl_cooldown_min: 30,
            coin_guard_enabled: false,
            coin_guard_max_dd_mult: 2.0,
            coin_guard_loss_streak: 3,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct FundingEntry {
    pub rate: f64,
    pub next_time: i64,
    #[allow(dead_code)]
    pub updated_at_ms: i64,
}

#[derive(Clone, Debug)]
pub struct OiEntry {
    #[allow(dead_code)]
    pub oi: f64,
    pub delta_pct: f64,
    pub hist: VecDeque<(i64, f64)>,
    #[allow(dead_code)]
    pub updated_at_ms: i64,
}

#[derive(Clone, Debug, Default)]
pub struct AllCoinTick {
    pub symbol: String,
    pub last_px: f64,
    pub qvol_24h: f64,
    pub chg_24h_pct: f64,
    pub trades_24h: u64,
    pub liq_events: VecDeque<(i64, f64)>,
    pub checkpoints: VecDeque<(i64, f64, f64, u64)>,
    pub updated_ms: i64,
}

impl AllCoinTick {
    pub fn record_ws_tick(&mut self, sym: &str, ts_ms: i64, px: f64, qvol: f64, chg_pct: f64, trades: u64) {
        if self.symbol.is_empty() {
            self.symbol = sym.to_string();
        }
        self.last_px = px;
        self.qvol_24h = qvol;
        self.chg_24h_pct = chg_pct;
        self.trades_24h = trades;
        self.updated_ms = ts_ms;

        let need_cp = self.checkpoints.back().is_none_or(|&(t, _, _, _)| ts_ms - t >= 15_000);
        if need_cp {
            self.checkpoints.push_back((ts_ms, px, qvol, trades));
            while let Some(&(t, _, _, _)) = self.checkpoints.front() {
                if ts_ms - t > 1_200_000 {
                    self.checkpoints.pop_front();
                } else {
                    break;
                }
            }
        }
        while let Some(&(t, _)) = self.liq_events.front() {
            if ts_ms - t > 300_000 {
                self.liq_events.pop_front();
            } else {
                break;
            }
        }
    }

    pub fn record_liq(&mut self, sym: &str, ts_ms: i64, usd: f64) {
        if self.symbol.is_empty() {
            self.symbol = sym.to_string();
        }
        if usd > 0.0 {
            self.liq_events.push_back((ts_ms, usd));
        }
        while let Some(&(t, _)) = self.liq_events.front() {
            if ts_ms - t > 300_000 {
                self.liq_events.pop_front();
            } else {
                break;
            }
        }
    }

    pub fn burst_15m_metrics(&self, now_ts_ms: i64) -> (f64, f64, f64) {
        let liq_5m: f64 = self
            .liq_events
            .iter()
            .filter(|&&(t, _)| now_ts_ms - t <= 300_000)
            .map(|&(_, u)| u)
            .sum();
        let Some(&(base_t, base_px, base_qv, base_tr)) = self
            .checkpoints
            .iter()
            .find(|&&(t, _, _, _)| now_ts_ms - t <= 900_000)
            .or_else(|| self.checkpoints.front())
        else {
            return (0.0, 0.0, liq_5m);
        };
        let dt_min = ((now_ts_ms - base_t) as f64 / 60_000.0).max(1.0);
        let px_chg_pct = if base_px > 0.0 && self.last_px > 0.0 {
            ((self.last_px / base_px - 1.0) * 100.0).abs()
        } else {
            0.0
        };
        let dv = (self.qvol_24h - base_qv).max(0.0);
        let avg_qv_per_min = (self.qvol_24h / 1440.0).max(1000.0);
        let dtr = self.trades_24h.saturating_sub(base_tr) as f64;
        let avg_tr_per_min = ((self.trades_24h as f64) / 1440.0).max(5.0);
        let vol_burst = ((dv / dt_min) / avg_qv_per_min)
            .max((dtr / dt_min) / avg_tr_per_min)
            .clamp(0.0, 20.0);
        (px_chg_pct, vol_burst, liq_5m)
    }
}

pub struct BotContext {
    pub mode: String,
    pub status: String,
    pub status_msg: String,
    pub total_updates: u64,
    pub server_offset_ms: i64,
    pub used_weight_1m: u32,
    pub last_ws_msg_ms: i64,
    pub ws_connected: bool,
    pub trading_env: String,
    pub margin_pct: f64,
    pub logs: VecDeque<LogEntry>,
    pub log_counter: u64,
    pub trades: VecDeque<Value>,
    pub arb_trades: VecDeque<Value>,
    pub session: SessionStats,
    pub account: AccountState,
    pub session_guard: SessionGuard,
    pub view: ViewSummary,
    pub arb_summary: ArbSummary,
    pub dual_mode: bool,
    pub funding: HashMap<String, FundingEntry>,
    pub oi: HashMap<String, OiEntry>,
    pub prices: HashMap<String, f64>,
    pub infos: HashMap<String, SymbolInfo>,
    pub traders: Vec<Arc<SymbolTrader>>,
    pub strat_cfg: Option<StratCfg>,
    pub arb_traders: Vec<Arc<PairArbTrader>>,
    pub arb_cfg: Option<PairArbCfg>,
    pub atr_ml_model: Option<crate::ml_quant::TrainedAtrMl>,
    pub scalp_ml_model: Option<crate::ml_quant::TrainedScalpMl>,
    pub quant_v2_ml_model: Option<crate::ml_quant::TrainedQuantV2Ml>,
    pub heatmap_rows: Vec<crate::ml_quant::HeatmapRow>,
    pub all_coin_ticks: HashMap<String, AllCoinTick>,
    pub scalp_coin_pnl: HashMap<String, f64>,
    pub scalp_coin_muted_until: HashMap<String, i64>,
    pub q1m_sl_cooldown_until: HashMap<String, i64>,
    pub coin_loss_streaks: HashMap<String, usize>,
    pub coin_mute_strikes: HashMap<String, usize>,
    pub coin_banned_session: HashSet<String>,
    pub scalp_mute_events: VecDeque<i64>,
    pub market_chop_until_ms: i64,
    pub equity_history: VecDeque<EquityPoint>,
}

impl BotContext {
    pub fn new(cfg: &BotConfig) -> Self {
        let mut ctx = Self {
            mode: "STANDBY".into(),
            status: "STOPPED".into(),
            status_msg: "Bot belum dijalankan".into(),
            total_updates: 0,
            server_offset_ms: 0,
            used_weight_1m: 0,
            last_ws_msg_ms: 0,
            ws_connected: false,
            trading_env: cfg.trading_env.clone(),
            margin_pct: cfg.margin_pct,
            logs: VecDeque::with_capacity(256),
            log_counter: 0,
            trades: VecDeque::with_capacity(200),
            arb_trades: VecDeque::with_capacity(200),
            session: SessionStats::default(),
            account: AccountState::default(),
            session_guard: SessionGuard::default(),
            view: ViewSummary::default(),
            arb_summary: ArbSummary::default(),
            dual_mode: false,
            funding: HashMap::new(),
            oi: HashMap::new(),
            prices: HashMap::new(),
            infos: HashMap::new(),
            traders: Vec::new(),
            strat_cfg: None,
            arb_traders: Vec::new(),
            arb_cfg: None,
            atr_ml_model: None,
            scalp_ml_model: None,
            quant_v2_ml_model: None,
            heatmap_rows: Vec::new(),
            all_coin_ticks: HashMap::new(),
            scalp_coin_pnl: HashMap::new(),
            scalp_coin_muted_until: HashMap::new(),
            q1m_sl_cooldown_until: HashMap::new(),
            coin_loss_streaks: HashMap::new(),
            coin_mute_strikes: HashMap::new(),
            coin_banned_session: HashSet::new(),
            scalp_mute_events: VecDeque::new(),
            market_chop_until_ms: 0,
            equity_history: VecDeque::with_capacity(720),
        };
        ctx.init_view_from_config(cfg);
        ctx
    }

    pub fn reset_for_run(&mut self, max_loss_usd: f64) {
        self.total_updates = 0;
        self.server_offset_ms = 0;
        self.used_weight_1m = 0;
        self.last_ws_msg_ms = 0;
        self.ws_connected = false;
        self.funding.clear();
        self.oi.clear();
        self.prices.clear();
        self.infos.clear();
        self.traders.clear();
        self.strat_cfg = None;
        self.arb_traders.clear();
        self.arb_cfg = None;
        self.atr_ml_model = None;
        self.scalp_ml_model = None;
        self.quant_v2_ml_model = None;
        self.heatmap_rows.clear();
        self.all_coin_ticks.clear();
        self.scalp_coin_pnl.clear();
        self.scalp_coin_muted_until.clear();
        self.q1m_sl_cooldown_until.clear();
        self.coin_loss_streaks.clear();
        self.coin_mute_strikes.clear();
        self.coin_banned_session.clear();
        self.scalp_mute_events.clear();
        self.market_chop_until_ms = 0;
        self.session_guard = SessionGuard {
            max_loss_usd: max_loss_usd.max(0.0),
            start_equity_usd: None,
            start_trade_pnl: self.session.pnl,
            start_arb_net_usd: self.arb_summary.net_usd,
            live_run_pnl: 0.0,
            triggered: false,
            reason: String::new(),
        };
    }

    pub fn arm_session_guard(&mut self, max_loss_usd: f64) {
        let eq = self.account.equity_usd.or(self.account.wallet);
        self.session_guard = SessionGuard {
            max_loss_usd: max_loss_usd.max(0.0),
            start_equity_usd: eq,
            start_trade_pnl: self.session.pnl,
            start_arb_net_usd: self.arb_summary.net_usd,
            live_run_pnl: 0.0,
            triggered: false,
            reason: String::new(),
        };
    }

    pub fn record_equity_snapshot(&mut self, force: bool) {
        let usdt_eq = self
            .account
            .wallet
            .map(|w| w + self.account.upnl.unwrap_or(0.0));
        let eq_opt = if self.view.app_mode.eq_ignore_ascii_case("arbitrage") {
            self.account.equity_usd.or(usdt_eq)
        } else {
            usdt_eq.or(self.account.equity_usd)
        };
        let Some(eq_raw) = eq_opt else {
            return;
        };
        if !eq_raw.is_finite() || eq_raw <= 0.0 {
            return;
        }
        let wallet_raw = self.account.wallet.unwrap_or(eq_raw);
        let wallet = if wallet_raw.is_finite() { wallet_raw } else { eq_raw };
        let eq = r2_acc(eq_raw);
        let wl = r2_acc(wallet);
        let sp = r2_acc(self.session.pnl);
        let now = now_ms();
        if !force {
            if let Some(last) = self.equity_history.back() {
                if now.saturating_sub(last.ts_ms) < 15_000
                    && (eq - last.equity).abs() < 0.01
                    && (sp - last.session_pnl).abs() < 0.01
                {
                    return;
                }
            }
        }
        if self.equity_history.len() >= 720 {
            self.equity_history.pop_front();
        }
        let (time_hms, _) = format_utc_hms_and_full(now / 1000);
        self.equity_history.push_back(EquityPoint {
            ts_ms: now,
            time: time_hms,
            equity: eq,
            wallet: wl,
            session_pnl: sp,
        });
    }

    pub fn add_log(&mut self, msg: impl Into<String>, style: &str, level: &str) {
        self.log_counter += 1;
        let sec = now_ms() / 1000;
        let (time_hms, _) = format_utc_hms_and_full(sec);
        if self.logs.len() >= 2000 {
            self.logs.pop_front();
        }
        self.logs.push_back(LogEntry {
            id: self.log_counter,
            time: time_hms,
            msg: msg.into(),
            style: style.to_string(),
            level: level.to_string(),
        });
    }

    pub fn init_view_from_config(&mut self, cfg: &BotConfig) {
        let pos_mode = if cfg.pos_mode.eq_ignore_ascii_case("hedge") {
            "Hedge".to_string()
        } else {
            "Single".to_string()
        };
        let hedge = pos_mode == "Hedge";
        self.trading_env = cfg.trading_env.to_ascii_lowercase();
        self.margin_pct = cfg.margin_pct;

        let is_q2 = cfg.bot_mode.trim().eq_ignore_ascii_case("quant_ml_v2");
        let is_q1m = cfg.bot_mode.trim().eq_ignore_ascii_case("quantum_1m_hft");
        self.view = ViewSummary {
            app_mode: cfg.app_mode.trim().to_ascii_lowercase(),
            interval: if is_q1m {
                "1m".into()
            } else if is_q2 {
                cfg.q2_interval.trim().to_ascii_lowercase()
            } else {
                cfg.interval.trim().to_ascii_lowercase()
            },
            ind_type: cfg.ind_type.trim().to_ascii_lowercase(),
            line_mode: cfg.line_mode.clone(),
            vol_type: cfg.vol_type.clone(),
            vol_len: if is_q2 { cfg.q2_vol_len } else { cfg.vol_len },
            vol_mult: if is_q2 { cfg.q2_vol_mult } else { cfg.vol_mult },
            er_tr_len: cfg.er_tr_len,
            er_base_mult: if is_q2 { cfg.q2_vol_mult } else { cfg.er_base_mult },
            er_len: if is_q2 { cfg.q2_er_len } else { cfg.er_len },
            er_chop_buffer: if is_q2 { cfg.q2_chop_buf } else { cfg.er_chop_buffer },
            pos_mode,
            hedge,
            leverage: cfg.leverage,
            leverage_mode: cfg.leverage_mode.trim().to_ascii_lowercase(),
            trading_env: cfg.trading_env.trim().to_ascii_lowercase(),
            trail_strategy: cfg.trail_strategy.trim().to_ascii_lowercase(),
            trail_mode_type: cfg.trail_mode_type.trim().to_ascii_lowercase(),
            trail_act_pct: cfg.trail_act_pct,
            trail_cb_pct: cfg.trail_cb_pct,
            step1_act_roi: cfg.step1_act_roi,
            step1_cb_roi: cfg.step1_cb_roi,
            step2_act_roi: cfg.step2_act_roi,
            step2_cb_roi: cfg.step2_cb_roi,
            step3_act_roi: cfg.step3_act_roi,
            step3_cb_roi: cfg.step3_cb_roi,
            hyb_tp_roi: cfg.hyb_tp_roi,
            hyb_runner_be_roi: cfg.hyb_runner_be_roi,
            hyb_runner_cb_roi: cfg.hyb_runner_cb_roi,
            taker_fee_pct: cfg.taker_fee_pct,
            emergency_sl_pct: cfg.emergency_sl_pct,
            funding_protect: cfg.funding_protect_enabled,
            funding_threshold_pct: cfg.funding_rate_threshold,
            funding_avoid_entry_sec: cfg.funding_avoid_entry_min * 60,
            funding_close_sec: cfg.funding_close_sec,
            funding_settle_wait_sec: cfg.funding_settle_wait_sec,
            live_sr_cut_loss: cfg.live_sr_cut_loss,
            atr_sl_mult: cfg.atr_sl_mult,
            atr_act_mult: cfg.atr_act_mult,
            atr_cb_mult: cfg.atr_cb_mult,
            atr_max_hold_bars: cfg.atr_max_hold_bars,
            atr_ml_enabled: cfg.atr_ml_enabled,
            atr_ml_top_pct: cfg.atr_ml_top_pct,
            atr_live_sr_cut_loss: cfg.atr_live_sr_cut_loss,
            scalp_tp1_size_pct: if is_q2 { cfg.q2_tp1_size_pct } else { cfg.scalp_tp1_size_pct },
            scalp_tp1_mult: if is_q2 { cfg.q2_tp1_mult } else { cfg.scalp_tp1_mult },
            scalp_sl_mult: if is_q2 { cfg.q2_sl_mult } else { cfg.scalp_sl_mult },
            scalp_act_mult: if is_q2 { cfg.q2_act_mult } else { cfg.scalp_act_mult },
            scalp_cb_mult: if is_q2 { cfg.q2_cb_mult } else { cfg.scalp_cb_mult },
            scalp_max_hold_bars: if is_q2 { cfg.q2_max_hold_bars } else { cfg.scalp_max_hold_bars },
            scalp_min_step_bp: if is_q2 { cfg.q2_min_step_bp } else { cfg.scalp_min_step_bp },
            scalp_max_atr_bp: if is_q2 { cfg.q2_max_atr_bp } else { cfg.scalp_max_atr_bp },
            scalp_max_spread_bp: if is_q2 { cfg.q2_max_spread_bp } else { cfg.scalp_max_spread_bp },
            scalp_hm_min_rank: if is_q2 { cfg.q2_hm_min_rank } else { cfg.scalp_hm_min_rank },
            scalp_ml_enabled: if is_q2 { cfg.q2_ml_enabled } else { cfg.scalp_ml_enabled },
            scalp_ml_min_prob: if is_q2 { cfg.q2_ml_min_prob } else { cfg.scalp_ml_min_prob },
            scalp_ml_min_ret_bp: if is_q2 { cfg.q2_ml_min_ret_bp } else { cfg.scalp_ml_min_ret_bp },
            scalp_anti_destroyer: if is_q2 { cfg.q2_anti_destroyer } else { cfg.scalp_anti_destroyer },
            scalp_max_step_bp: if is_q2 { cfg.q2_max_step_bp } else { cfg.scalp_max_step_bp },
            scalp_max_loss_roi_pct: if is_q2 { cfg.q2_max_loss_roi_pct } else { cfg.scalp_max_loss_roi_pct },
            scalp_min_coin_pf: if is_q2 { cfg.q2_min_coin_pf } else { cfg.scalp_min_coin_pf },
            scalp_coin_max_dd_mult: if is_q2 { cfg.q2_coin_max_dd_mult } else { cfg.scalp_coin_max_dd_mult },
            scalp_scan_all_coins: if is_q2 { cfg.q2_scan_all_coins } else { cfg.scalp_scan_all_coins },
            bot_mode: cfg.bot_mode.trim().to_ascii_lowercase(),
            q2_preset: cfg.q2_preset.trim().to_ascii_lowercase(),
            q2_use_dl: cfg.q2_use_dl,
            q1m_preset: cfg.q1m_preset.trim().to_ascii_lowercase(),
            q1m_capvp_enabled: cfg.q1m_capvp_enabled,
            q1m_sl_cooldown_min: cfg.q1m_sl_cooldown_min,
            coin_guard_enabled: cfg.coin_guard_enabled,
            coin_guard_max_dd_mult: cfg.coin_guard_max_dd_mult,
            coin_guard_loss_streak: cfg.coin_guard_loss_streak,
        };
    }

    pub fn get_dashboard_state(&self) -> Value {
        let iv_ms = interval_ms(&self.view.interval);
        let cur_ms = now_ms() + self.server_offset_ms;
        let expected_open = (cur_ms / iv_ms) * iv_ms;
        let expected_close = expected_open + iv_ms;
        let _rem_sec = ((expected_close - cur_ms).max(0) / 1000) as i64;

        let wallet_str = self
            .account
            .wallet
            .map(fmt_comma_2)
            .unwrap_or_else(|| "-".into());
        let avail_str = self
            .account
            .available
            .map(fmt_comma_2)
            .unwrap_or_else(|| "-".into());
        let display_upnl = if self.status == "STOPPED" {
            0.0
        } else {
            self.account.upnl.unwrap_or(0.0)
        };
        let tot_arb = self.arb_summary.total_trades;
        let arb_wr = if tot_arb > 0 {
            ((self.arb_summary.wins as f64) / (tot_arb as f64) * 1000.0).round() / 10.0
        } else {
            0.0
        };

        let session_guard_json = json!({
            "max_loss_usd": (self.session_guard.max_loss_usd * 100.0).round() / 100.0,
            "live_run_pnl": (self.session_guard.live_run_pnl * 100.0).round() / 100.0,
            "triggered": self.session_guard.triggered,
            "reason": self.session_guard.reason,
        });

        let account_json = json!({
            "wallet": self.account.wallet,
            "wallet_str": wallet_str,
            "available": self.account.available,
            "available_str": avail_str,
            "equity_usd": self.account.equity_usd,
            "upnl": display_upnl,
            "upnl_str": fmt_usd(display_upnl),
            "arb_est_net_usd": 0.0,
            "arb_est_net_str": fmt_usd(0.0),
            "session_pnl": self.session.pnl,
            "session_pnl_str": fmt_usd(self.session.pnl),
            "session_realized_pnl": self.session.realized_pnl,
            "session_realized_pnl_str": fmt_usd(self.session.realized_pnl),
            "session_fees": self.session.fees,
            "session_fees_str": fmt_comma_2(self.session.fees),
            "wins": self.session.wins,
            "losses": self.session.losses,
            "active_legs": 0,
        });

        let mut cfg_sum = serde_json::Map::new();
        cfg_sum.insert("interval".into(), json!(self.view.interval));
        cfg_sum.insert("ind_type".into(), json!(self.view.ind_type));
        cfg_sum.insert("line_mode".into(), json!(self.view.line_mode));
        cfg_sum.insert("vol_type".into(), json!(self.view.vol_type));
        cfg_sum.insert("vol_len".into(), json!(self.view.vol_len));
        cfg_sum.insert("vol_mult".into(), json!(self.view.vol_mult));
        cfg_sum.insert("er_tr_len".into(), json!(self.view.er_tr_len));
        cfg_sum.insert("er_base_mult".into(), json!(self.view.er_base_mult));
        cfg_sum.insert("er_len".into(), json!(self.view.er_len));
        cfg_sum.insert("er_chop_buffer".into(), json!(self.view.er_chop_buffer));
        cfg_sum.insert("hedge".into(), json!(self.view.hedge));
        cfg_sum.insert("mode_str".into(), json!(self.view.pos_mode));
        cfg_sum.insert("leverage".into(), json!(self.view.leverage));
        cfg_sum.insert("leverage_mode".into(), json!(self.view.leverage_mode));
        cfg_sum.insert("margin_pct".into(), json!(self.margin_pct));
        cfg_sum.insert("trail_strategy".into(), json!(self.view.trail_strategy));
        cfg_sum.insert("trail_mode_type".into(), json!(self.view.trail_mode_type));
        cfg_sum.insert("trail_act".into(), json!(self.view.trail_act_pct));
        cfg_sum.insert("trail_cb_pct".into(), json!(self.view.trail_cb_pct));
        cfg_sum.insert("step1_act_roi".into(), json!(self.view.step1_act_roi));
        cfg_sum.insert("step1_cb_roi".into(), json!(self.view.step1_cb_roi));
        cfg_sum.insert("step2_act_roi".into(), json!(self.view.step2_act_roi));
        cfg_sum.insert("step2_cb_roi".into(), json!(self.view.step2_cb_roi));
        cfg_sum.insert("step3_act_roi".into(), json!(self.view.step3_act_roi));
        cfg_sum.insert("step3_cb_roi".into(), json!(self.view.step3_cb_roi));
        cfg_sum.insert("hyb_tp_roi".into(), json!(self.view.hyb_tp_roi));
        cfg_sum.insert("hyb_runner_be_roi".into(), json!(self.view.hyb_runner_be_roi));
        cfg_sum.insert("hyb_runner_cb_roi".into(), json!(self.view.hyb_runner_cb_roi));
        cfg_sum.insert("taker_fee_pct".into(), json!(self.view.taker_fee_pct));
        cfg_sum.insert("emergency_sl".into(), json!(self.view.emergency_sl_pct));
        cfg_sum.insert("funding_protect".into(), json!(self.view.funding_protect));
        cfg_sum.insert("funding_threshold_pct".into(), json!(self.view.funding_threshold_pct));
        cfg_sum.insert("funding_avoid_entry_sec".into(), json!(self.view.funding_avoid_entry_sec));
        cfg_sum.insert("funding_close_sec".into(), json!(self.view.funding_close_sec));
        cfg_sum.insert("funding_settle_wait_sec".into(), json!(self.view.funding_settle_wait_sec));
        cfg_sum.insert("live_sr_cut_loss".into(), json!(self.view.live_sr_cut_loss));
        cfg_sum.insert("atr_sl_mult".into(), json!(self.view.atr_sl_mult));
        cfg_sum.insert("atr_act_mult".into(), json!(self.view.atr_act_mult));
        cfg_sum.insert("atr_cb_mult".into(), json!(self.view.atr_cb_mult));
        cfg_sum.insert("atr_max_hold_bars".into(), json!(self.view.atr_max_hold_bars));
        cfg_sum.insert("atr_ml_enabled".into(), json!(self.view.atr_ml_enabled));
        cfg_sum.insert("atr_ml_top_pct".into(), json!(self.view.atr_ml_top_pct));
        cfg_sum.insert("atr_live_sr_cut_loss".into(), json!(self.view.atr_live_sr_cut_loss));
        cfg_sum.insert("scalp_tp1_size_pct".into(), json!(self.view.scalp_tp1_size_pct));
        cfg_sum.insert("scalp_tp1_mult".into(), json!(self.view.scalp_tp1_mult));
        cfg_sum.insert("scalp_sl_mult".into(), json!(self.view.scalp_sl_mult));
        cfg_sum.insert("scalp_act_mult".into(), json!(self.view.scalp_act_mult));
        cfg_sum.insert("scalp_cb_mult".into(), json!(self.view.scalp_cb_mult));
        cfg_sum.insert("scalp_max_hold_bars".into(), json!(self.view.scalp_max_hold_bars));
        cfg_sum.insert("scalp_min_step_bp".into(), json!(self.view.scalp_min_step_bp));
        cfg_sum.insert("scalp_max_atr_bp".into(), json!(self.view.scalp_max_atr_bp));
        cfg_sum.insert("scalp_max_spread_bp".into(), json!(self.view.scalp_max_spread_bp));
        cfg_sum.insert("scalp_hm_min_rank".into(), json!(self.view.scalp_hm_min_rank));
        cfg_sum.insert("scalp_ml_enabled".into(), json!(self.view.scalp_ml_enabled));
        cfg_sum.insert("scalp_ml_min_prob".into(), json!(self.view.scalp_ml_min_prob));
        cfg_sum.insert("scalp_ml_min_ret_bp".into(), json!(self.view.scalp_ml_min_ret_bp));
        cfg_sum.insert("scalp_anti_destroyer".into(), json!(self.view.scalp_anti_destroyer));
        cfg_sum.insert("scalp_max_step_bp".into(), json!(self.view.scalp_max_step_bp));
        cfg_sum.insert("scalp_max_loss_roi_pct".into(), json!(self.view.scalp_max_loss_roi_pct));
        cfg_sum.insert("scalp_min_coin_pf".into(), json!(self.view.scalp_min_coin_pf));
        cfg_sum.insert("scalp_coin_max_dd_mult".into(), json!(self.view.scalp_coin_max_dd_mult));
        cfg_sum.insert("scalp_scan_all_coins".into(), json!(self.view.scalp_scan_all_coins));
        cfg_sum.insert("bot_mode".into(), json!(self.view.bot_mode));
        cfg_sum.insert("q2_preset".into(), json!(self.view.q2_preset));
        cfg_sum.insert("q2_use_dl".into(), json!(self.view.q2_use_dl));
        cfg_sum.insert("q1m_preset".into(), json!(self.view.q1m_preset));
        cfg_sum.insert("q1m_capvp_enabled".into(), json!(self.view.q1m_capvp_enabled));
        cfg_sum.insert("q1m_sl_cooldown_min".into(), json!(self.view.q1m_sl_cooldown_min));
        cfg_sum.insert("coin_guard_enabled".into(), json!(self.view.coin_guard_enabled));
        cfg_sum.insert("coin_guard_max_dd_mult".into(), json!(self.view.coin_guard_max_dd_mult));
        cfg_sum.insert("coin_guard_loss_streak".into(), json!(self.view.coin_guard_loss_streak));
        let now_t = now_ms();
        let q1m_cd_cnt = self.q1m_sl_cooldown_until.values().filter(|&&t| t > now_t).count();
        cfg_sum.insert("q1m_cooldown_count".into(), json!(q1m_cd_cnt));
        let muted_cnt = self.scalp_coin_muted_until.values().filter(|&&t| t > now_t).count();
        cfg_sum.insert("scalp_muted_count".into(), json!(muted_cnt));
        cfg_sum.insert("coin_banned_count".into(), json!(self.coin_banned_session.len()));
        cfg_sum.insert("market_chop_active".into(), json!(self.market_chop_until_ms > now_t));
        cfg_sum.insert("all_coin_pool_len".into(), json!(self.all_coin_ticks.len()));
        if let Some(ref m) = self.atr_ml_model {
            cfg_sum.insert("atr_ml_samples".into(), json!(m.n_samples));
            cfg_sum.insert("atr_ml_cutoff_bp".into(), json!((m.threshold_bp * 100.0).round() / 100.0));
            cfg_sum.insert("atr_ml_trained_at_ms".into(), json!(m.trained_at_ms));
        }
        if let Some(ref sm) = self.scalp_ml_model {
            cfg_sum.insert("scalp_ml_samples".into(), json!(sm.n_samples));
            cfg_sum.insert("scalp_ml_trained_at_ms".into(), json!(sm.trained_at_ms));
        }
        if let Some(ref qm) = self.quant_v2_ml_model {
            cfg_sum.insert("quant_v2_ml_samples".into(), json!(qm.n_samples));
            cfg_sum.insert("quant_v2_ml_trained_at_ms".into(), json!(qm.trained_at_ms));
            cfg_sum.insert("quant_v2_use_dl".into(), json!(qm.use_dl_1m));
        }

        let arb_summary_json = json!({
            "equity_bps": (self.arb_summary.equity_bps * 100.0).round() / 100.0,
            "total_trades": tot_arb,
            "wins": self.arb_summary.wins,
            "losses": self.arb_summary.losses,
            "net_usd": (self.arb_summary.net_usd * 100.0).round() / 100.0,
            "win_rate": arb_wr,
        });

        json!({
            "app_mode": self.view.app_mode,
            "status": self.status,
            "status_msg": self.status_msg,
            "mode": self.mode,
            "trading_env": self.trading_env,
            "total_updates": self.total_updates,
            "server_offset_ms": self.server_offset_ms,
            "used_weight": self.used_weight_1m,
            "session_guard": session_guard_json,
            "account": account_json,
            "config_summary": Value::Object(cfg_sum),
            "market": [],
            "heatmap": self.heatmap_rows,
            "trades": self.trades.iter().take(30).cloned().collect::<Vec<_>>(),
            "arb_pairs": [],
            "arb_trades": self.arb_trades.iter().take(50).cloned().collect::<Vec<_>>(),
            "arb_summary": arb_summary_json,
            "equity_history": self.equity_history.iter().cloned().collect::<Vec<_>>(),
        })
    }
}

#[derive(Clone)]
pub struct AppState {
    pub ctx: Arc<RwLock<BotContext>>,
    pub runner: Arc<BotRunner>,
    pub config_path: PathBuf,
    pub assets_root: PathBuf,
    pub http: reqwest::Client,
}

impl AppState {
    pub fn new(config_path: PathBuf, assets_root: PathBuf) -> Self {
        let cfg = load_saved_config(&config_path);
        let ctx = Arc::new(RwLock::new(BotContext::new(&cfg)));
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .expect("Failed to initialize reqwest HTTP client");
        let runner = BotRunner::new(http.clone(), Arc::clone(&ctx));
        Self {
            ctx,
            runner,
            config_path,
            assets_root,
            http,
        }
    }
}

pub async fn build_dashboard_state(app: &AppState) -> Value {
    let (
        mut snap,
        status,
        server_offset_ms,
        traders,
        arb_traders,
        arb_cfg_opt,
        funding_map,
        oi_map,
        strat_cfg_opt,
        view_interval,
        avoid_sec,
    ) = {
        let c = app.ctx.read().await;
        (
            c.get_dashboard_state(),
            c.status.clone(),
            c.server_offset_ms,
            c.traders.clone(),
            c.arb_traders.clone(),
            c.arb_cfg.clone(),
            c.funding.clone(),
            c.oi.clone(),
            c.strat_cfg.clone(),
            c.view.interval.clone(),
            c.view.funding_avoid_entry_sec,
        )
    };

    if status == "STOPPED" || status == "ERROR" || (traders.is_empty() && arb_traders.is_empty()) {
        return snap;
    }

    let b_now_ms = now_ms() + server_offset_ms;
    let mut market_rows: Vec<Value> = Vec::with_capacity(traders.len());
    let mut total_upnl = 0.0_f64;
    let mut active_legs_count = 0usize;

    for tr in &traders {
        let (eng_snap, oi_delta) = {
            let mut eng = tr.eng.write().await;
            let pv = eng.live_close;
            let oi_d = oi_map.get(&tr.sym).map(|o| o.delta_pct);
            let qa_live = eng.get_quant_analysis(pv, 0, None);
            let fe_snap = if tr.cfg.trail_strategy == "fvg_er_quant" {
                Some(evaluate_fvg_er_coin(
                    &eng,
                    pv,
                    tr.cfg.fvg_min_step_pct,
                    tr.cfg.fvg_regime_bars,
                ))
            } else {
                None
            };
            (
                (
                    eng.price_decimals,
                    pv,
                    eng.interval.clone(),
                    eng.cur_level,
                    eng.cur_pct,
                    eng.cur_dir.clone(),
                    eng.vol_type.clone(),
                    eng.line_mode.clone(),
                    eng.length,
                    eng.vol_mult,
                    eng.er_len,
                    eng.tr_len,
                    eng.base_mult,
                    eng.chop_buffer,
                    eng.eff_ratio,
                    eng.confirmed_vol_value,
                    eng.next_sr_active,
                    eng.next_sr_dir.clone(),
                    eng.next_sr_price,
                    eng.next_sr_pct,
                    eng.tick_dir,
                    eng.last_closed_open_time,
                    qa_live,
                    fe_snap,
                ),
                oi_d,
            )
        };

        let (
            decimals,
            price_val,
            sym_iv_raw,
            cur_level,
            cur_pct,
            cur_dir,
            vol_type,
            line_mode,
            vol_len,
            vol_mult,
            er_len,
            er_tr_len,
            er_base_mult,
            er_chop_buffer,
            eff_ratio,
            confirmed_vol_val,
            next_sr_active,
            next_sr_dir,
            next_sr_price,
            next_sr_pct,
            tick_dir,
            last_closed_open_time,
            qa_live,
            fe_snap,
        ) = eng_snap;

        let sym_iv = if sym_iv_raw.is_empty() {
            view_interval.clone()
        } else {
            sym_iv_raw
        };
        let sym_iv_ms = interval_ms(&sym_iv);
        let sym_exp_open = (b_now_ms / sym_iv_ms) * sym_iv_ms;
        let sym_exp_close = sym_exp_open + sym_iv_ms;
        let sym_rem_sec = ((sym_exp_close - b_now_ms).max(0) / 1000) as i64;
        let (s_m, s_s) = (sym_rem_sec / 60, sym_rem_sec % 60);
        let (s_h, s_m) = (s_m / 60, s_m % 60);
        let sym_countdown_str = if s_h > 0 {
            format!("{:02}:{:02}:{:02}", s_h, s_m, s_s)
        } else {
            format!("{:02}:{:02}s", s_m, s_s)
        };

        let sr_confirmed = cur_level.map(|lvl| {
            json!({
                "level_str": fmt_price(decimals, Some(lvl)),
                "pct": cur_pct,
                "dir": cur_dir,
                "vol_type": vol_type,
                "eff_ratio": eff_ratio,
                "vol_value_str": fmt_price(decimals, confirmed_vol_val),
            })
        });

        let sr_next = json!({
            "active": next_sr_active,
            "dir": if next_sr_active { next_sr_dir } else { None },
            "price_str": if next_sr_active { Some(fmt_price(decimals, next_sr_price)) } else { None },
            "pct": if next_sr_active { next_sr_pct } else { None },
            "up_dist_pct": qa_live.up_dist_pct,
            "dn_dist_pct": qa_live.dn_dist_pct,
            "corridor_pct": qa_live.corridor_pct,
            "agg_buy_pct": qa_live.agg_buy_pct,
            "oi_delta_pct": oi_delta,
            "p50": qa_live.p50,
            "mae_p80": qa_live.mae_p80,
        });

        let inner = tr.inner.read().await;
        let mut legs_data: Vec<Value> = Vec::new();
        let mut latest_entry_sec = 0.0_f64;
        let mut active_side_for_fund = 0_i32;

        let pos_status = if let Some(ref b) = inner.blocked {
            b.clone()
        } else if inner.legs.is_empty() {
            let (cooling, _) = tr.sr_flip_is_cooling_sync(&inner, last_closed_open_time);
            if cooling && tr.cfg.trail_strategy == "sr_flip" {
                let rem_s = ((inner.sr_flip_cooldown_until_ms - now_ms()) / 1000).max(0);
                if rem_s > 0 {
                    format!("COOLDOWN ({}s)", rem_s)
                } else {
                    "COOLDOWN (Next S/R)".into()
                }
            } else {
                "FLAT".into()
            }
        } else {
            let mut sorted_legs: Vec<_> = inner.legs.values().collect();
            sorted_legs.sort_by_key(|l| -l.side);
            if let Some(first_l) = sorted_legs.first() {
                active_side_for_fund = first_l.side;
            }
            for leg in sorted_legs {
                active_legs_count += 1;
                let u = tr.upnl_from(&inner, price_val, leg);
                total_upnl += u;
                let roi = if leg.margin != 0.0 {
                    u / leg.margin * 100.0
                } else {
                    0.0
                };
                let trl_px = if leg.trail_active {
                    trail_level(&tr.cfg, leg)
                } else {
                    None
                };
                let mut trl_str = trl_px.map(|p| fmt_price(decimals, Some(p)));
                let mut trl_roi_hint = String::new();
                let mut act_hint = String::new();
                let strat = tr.cfg.trail_strategy.as_str();

                match strat {
                    "stepped" => {
                        if leg.trail_active {
                            if let Some(tp) = trl_px {
                                let lck = calc_net_roi(&tr.cfg, leg.entry, tp, leg.side, None) * 100.0;
                                trl_roi_hint = format!(" (T{} {:+.1}%)", leg.stepped_tier, lck);
                            }
                        }
                        act_hint = format!(" (Stepped T1 +{}%)", tr.cfg.step1_act_roi * 100.0);
                    }
                    "hybrid" => {
                        if !leg.tp1_done {
                            act_hint = format!(" (TP1 +{}%)", tr.cfg.hyb_tp_roi * 100.0);
                            trl_roi_hint = " (TP1 Limit Antre)".into();
                        } else {
                            if let Some(tp) = trl_px {
                                let lck = calc_net_roi(&tr.cfg, leg.entry, tp, leg.side, None) * 100.0;
                                trl_roi_hint = format!(" (Runner {:+.1}%)", lck);
                            }
                            act_hint = if leg.tp1_oid.is_none() {
                                " (Full Runner)".into()
                            } else {
                                " (50% Runner)".into()
                            };
                        }
                    }
                    "tp_runner" => {
                        let is_px = tr.cfg.tp_runner_basis == "price";
                        if !leg.tp1_done {
                            let t1_v = (if is_px { tr.cfg.tp1_px_pct } else { tr.cfg.tp1_roi }) * 100.0;
                            act_hint = format!(" (TP1 +{}% {})", t1_v, if is_px { "Px" } else { "ROI" });
                            trl_roi_hint = if leg.is_full_runner {
                                " (Full Runner)".into()
                            } else {
                                " (TP1+TP2 Antre)".into()
                            };
                        } else {
                            if let Some(tp) = trl_px {
                                let lck = calc_net_roi(&tr.cfg, leg.entry, tp, leg.side, None) * 100.0;
                                trl_roi_hint = format!(" (BE Lock {:+.1}%)", lck);
                            }
                            act_hint = if leg.tp2_done {
                                " (Runner | TP2 Done)".into()
                            } else if leg.tp2_oid.is_some() {
                                " (TP2 Antre)".into()
                            } else {
                                " (Runner)".into()
                            };
                        }
                    }
                    "classic" => {
                        if leg.trail_active {
                            trl_roi_hint = format!(" (-{}% CB)", tr.cfg.trail_cb_pct);
                        }
                        act_hint = format!(" (+{}% Px)", tr.cfg.trail_act * 100.0);
                    }
                    s if is_aq_strategy(s) => {
                        if leg.trail_active {
                            if let Some(tp) = trl_px {
                                let lck = calc_net_roi(&tr.cfg, leg.entry, tp, leg.side, None) * 100.0;
                                trl_roi_hint = format!(" ({:+.1}%)", lck);
                            }
                        } else if let Some(aq_sl) = leg.aq_sl_px {
                            let sl_r = calc_net_roi(&tr.cfg, leg.entry, aq_sl, leg.side, None) * 100.0;
                            act_hint = format!(" (AutoSL {:.0}%)", sl_r);
                        }
                    }
                    "follow_sr" => {
                        if let Some(rsl) = leg.runner_sl_price {
                            trl_str = Some(fmt_price(decimals, Some(rsl)));
                            let sl_r = calc_net_roi(&tr.cfg, leg.entry, rsl, leg.side, None) * 100.0;
                            let sh_tag = if leg.trail_active { "SR Shift" } else { "SR Init" };
                            trl_roi_hint = format!(" ({} {:+.1}%)", sh_tag, sl_r);
                            act_hint = format!(" ({})", tr.cfg.sr_shift_mode.to_ascii_uppercase());
                        }
                    }
                    "sr_flip" => {
                        trl_str = Some("OPP S/R".into());
                        trl_roi_hint = format!(" (Profit Cooldown {}m | Loss Switch)", tr.cfg.sr_flip_cooldown_min);
                    }
                    "fvg_er_quant" => {
                        let sig_lbl = if leg.fvg_entry_signal.is_empty() {
                            "FVG_ER"
                        } else {
                            leg.fvg_entry_signal.as_str()
                        };
                        if tr.cfg.fvg_exit_mode == "fvg_cut_zone_or_sr" && leg.fvg_trigger_bot.is_some() {
                            let zpx = if leg.side == 1 { leg.fvg_trigger_bot } else { leg.fvg_trigger_top };
                            trl_str = Some(if zpx.is_some() {
                                fmt_price(decimals, zpx)
                            } else {
                                "FVG Cut".into()
                            });
                            trl_roi_hint = format!(" ({} | FVG Cut/OppTP)", sig_lbl);
                        } else {
                            trl_str = Some("OPP S/R".into());
                            trl_roi_hint = format!(" ({} | SR Reverse)", sig_lbl);
                        }
                    }
                    _ => {
                        if leg.trail_active && tr.cfg.trail_mode_type == "roi" {
                            if let Some(tp) = trl_px {
                                let lck = calc_net_roi(&tr.cfg, leg.entry, tp, leg.side, None) * 100.0;
                                trl_roi_hint = format!(" ({:+.1}% ROI)", lck);
                            }
                        }
                        if tr.cfg.trail_mode_type == "roi" {
                            act_hint = format!(" (+{}% ROI)", tr.cfg.trail_act * 100.0);
                        }
                    }
                }

                let aq_on = is_aq_strategy(strat);
                let aq_target_pct = if aq_on {
                    leg.aq_target_px
                        .filter(|_| leg.entry > 0.0)
                        .map(|tpx| (leg.side as f64) * (tpx / leg.entry - 1.0) * 100.0)
                } else {
                    None
                };
                let opened_sec = ((leg.opened_at_ms as f64 / 1000.0) * 1000.0).round() / 1000.0;
                if opened_sec > latest_entry_sec {
                    latest_entry_sec = opened_sec;
                }
                let q_str = quantize(leg.qty, &tr.info.step, RoundingStrategy::ToZero)
                    .map(dstr)
                    .unwrap_or_else(|_| format!("{}", leg.qty));

                legs_data.push(json!({
                    "tag": leg.tag(&tr.cfg),
                    "side": leg.side,
                    "qty_str": q_str,
                    "entry_str": fmt_price(decimals, Some(leg.entry)),
                    "trail_strategy": strat,
                    "trail_active": leg.trail_active,
                    "trail_level_str": trl_str,
                    "trail_roi_hint": trl_roi_hint,
                    "act_price_str": fmt_price(decimals, leg.act_price),
                    "act_hint": act_hint,
                    "sl_price_str": leg.sl_price.map(|p| fmt_price(decimals, Some(p))),
                    "limit_exit_price_str": if leg.limit_exit_oid.is_some() { leg.limit_exit_price.map(|p| fmt_price(decimals, Some(p))) } else { None },
                    "aq_state": if aq_on { Some(leg.aq_state.clone()) } else { None },
                    "aq_reason": if aq_on { leg.aq_reason.clone() } else { String::new() },
                    "aq_target_label": if aq_on { leg.aq_target_label.clone() } else { String::new() },
                    "aq_target_px_str": if aq_on { leg.aq_target_px.map(|p| fmt_price(decimals, Some(p))) } else { None },
                    "aq_target_pct": aq_target_pct,
                    "aq_floor_str": if aq_on { leg.aq_floor_px.map(|p| fmt_price(decimals, Some(p))) } else { None },
                    "aq_sl_str": if aq_on { leg.aq_sl_px.map(|p| fmt_price(decimals, Some(p))) } else { None },
                    "upnl": u,
                    "upnl_str": fmt_usd(u),
                    "roi": roi,
                    "opened_at": opened_sec,
                }));
            }
            "ACTIVE".into()
        };

        let ref_cfg = strat_cfg_opt.as_ref().unwrap_or(&tr.cfg);
        let fund = get_funding_snapshot(ref_cfg, funding_map.get(&tr.sym), active_side_for_fund, server_offset_ms);
        let is_danger = fund.active_condition == "AVOID_PAYING" && fund.countdown_sec <= (avoid_sec as f64);

        market_rows.push(json!({
            "symbol": tr.sym,
            "interval": sym_iv,
            "leverage": tr.lev,
            "line_mode": line_mode,
            "vol_type": vol_type,
            "vol_len": vol_len,
            "vol_mult": vol_mult,
            "er_len": er_len,
            "er_tr_len": er_tr_len,
            "er_base_mult": er_base_mult,
            "er_chop_buffer": er_chop_buffer,
            "live_sr_cut_loss": tr.cfg.live_sr_cut_loss,
            "price_val": price_val,
            "price_str": fmt_price(decimals, price_val),
            "tick_dir": tick_dir,
            "countdown": sym_countdown_str,
            "countdown_sec": sym_rem_sec,
            "sr_confirmed": sr_confirmed,
            "sr_next": sr_next,
            "fvg_er": fe_snap,
            "pos_status": pos_status,
            "legs": legs_data,
            "latest_entry_ts": latest_entry_sec,
            "funding": {
                "rate": fund.rate,
                "rate_pct": fund.rate_pct,
                "rate_str": format!("{:+.4}%", fund.rate_pct),
                "next_time": fund.next_time,
                "countdown_sec": fund.countdown_sec,
                "countdown_str": fund.countdown_str,
                "condition": fund.active_condition,
                "condition_desc": fund.condition_desc,
                "is_danger": is_danger,
            },
        }));
    }

    let mut arb_rows: Vec<Value> = Vec::with_capacity(arb_traders.len());
    let mut arb_est_net_total = 0.0_f64;
    let mut arb_open_legs = 0usize;
    let mut arb_api_upnl_total = 0.0_f64;
    let mut has_arb_api_upnl = false;

    let fmt_signed_dollar = |v: f64| -> String {
        if v >= 0.0 {
            format!("+${:.2}", v)
        } else {
            format!("-${:.2}", v.abs())
        }
    };

    for atr in &arb_traders {
        let (eng_snap, pos_opt, cd_until_ms) = {
            let e = atr.eng.read().await;
            let inn = atr.inner.read().await;
            let cd = inn.cooldown_until_ms;
            let pos = inn.pos.clone();
            let metrics = pos.as_ref().map(|p| atr.calc_pair_pnl_sync(p, &e));
            (e.snapshot(), pos.zip(metrics), cd)
        };
        let cooldown_sec = ((cd_until_ms - now_ms()).max(0) as f64) / 1000.0;
        let entry_z = arb_cfg_opt.as_ref().map_or(atr.cfg.entry_z, |c| c.entry_z);
        let min_corr = arb_cfg_opt.as_ref().map_or(atr.cfg.min_corr, |c| c.min_corr);
        let entry_dev_bps = arb_cfg_opt
            .as_ref()
            .map_or(atr.cfg.entry_dev_bps, |c| c.entry_dev_bps);
        let r2 = |v: f64| (v * 100.0).round() / 100.0;

        let mut latest_entry_ts = 0.0_f64;
        let pos_json = if let Some((p, (g_usd, _g_bps, n_bps))) = pos_opt {
            arb_open_legs += 2;
            let n_usd = PairArbTrader::est_net_usd_sync(&p, n_bps);
            arb_est_net_total += n_usd;
            let hold_sec = ((now_ms() - p.entry_time_ms).max(0) as f64) / 1000.0;
            latest_entry_ts = ((p.entry_time_ms as f64 / 1000.0) * 1000.0).round() / 1000.0;
            let qb = if p.qty_b > 0.0 { p.qty_b } else { p.qty };
            let qty_str = if eng_snap.strategy == "cross_pair_ols" && (qb - p.qty).abs() > 1e-12 {
                let s1 = quantize(p.qty, &atr.usdc_info.step, RoundingStrategy::ToZero)
                    .map(dstr)
                    .unwrap_or_else(|_| format!("{}", p.qty));
                let s2 = quantize(qb, &atr.usdt_info.step, RoundingStrategy::ToZero)
                    .map(dstr)
                    .unwrap_or_else(|_| format!("{}", qb));
                format!("{}/{}", s1, s2)
            } else {
                quantize(p.qty, &atr.common_step, RoundingStrategy::ToZero)
                    .map(dstr)
                    .unwrap_or_else(|_| format!("{}", p.qty))
            };
            let trail_lock_bps = if p.trail_active {
                Some(r2(p.peak_net_bps - atr.cfg.trail_cb_bps.max(0.0)))
            } else {
                None
            };
            let api_fresh = (now_ms() - p.api_upnl_ts_ms) < 8_000;
            let (api_upnl_usd, api_upnl_str, api_a, api_b) =
                if api_fresh && p.api_usdc_upnl.is_some() && p.api_usdt_upnl.is_some() {
                    let au = p.api_usdc_upnl.unwrap_or(0.0);
                    let bu = p.api_usdt_upnl.unwrap_or(0.0);
                    let tot = au + bu;
                    has_arb_api_upnl = true;
                    arb_api_upnl_total += tot;
                    (Some(r2(tot)), Some(fmt_signed_dollar(tot)), Some(au), Some(bu))
                } else {
                    (None, None, None, None)
                };

            json!({
                "side": p.side,
                "side_label": atr.side_label(p.side, &p.usdc_sym, &p.usdt_sym, &eng_snap.strategy),
                "qty_str": qty_str,
                "entry_gap_bps": r2(p.entry_gap_bps),
                "beta_entry": r2(p.beta_entry),
                "z_entry": r2(p.z_entry),
                "entry_time": latest_entry_ts,
                "hold_sec": (hold_sec * 10.0).round() / 10.0,
                "gross_usd": r2(g_usd),
                "gross_usd_str": fmt_signed_dollar(g_usd),
                "net_bps": r2(n_bps),
                "net_usd": r2(n_usd),
                "net_usd_str": fmt_signed_dollar(n_usd),
                "peak_net_bps": r2(p.peak_net_bps),
                "trail_active": p.trail_active,
                "trail_lock_bps": trail_lock_bps,
                "api_upnl_usd": api_upnl_usd,
                "api_upnl_str": api_upnl_str,
                "api_usdc_upnl": api_a,
                "api_usdt_upnl": api_b,
            })
        } else {
            Value::Null
        };

        arb_rows.push(json!({
            "coin": eng_snap.coin,
            "strategy": eng_snap.strategy,
            "leverage": atr.lev,
            "usdc_str": eng_snap.usdc_str,
            "usdt_str": eng_snap.usdt_str,
            "gap_bps": eng_snap.gap_bps.map(r2),
            "mean_bps": eng_snap.mean_bps.map(r2),
            "dev_bps": eng_snap.dev_bps.map(r2),
            "beta": (eng_snap.beta * 1000.0).round() / 1000.0,
            "corr": (eng_snap.corr * 1000.0).round() / 1000.0,
            "z_score": eng_snap.z_score.map(r2),
            "entry_z": entry_z,
            "min_corr": min_corr,
            "entry_dev_bps": entry_dev_bps,
            "samples": eng_snap.samples,
            "cooldown_sec": (cooldown_sec * 10.0).round() / 10.0,
            "latest_entry_ts": latest_entry_ts,
            "pos": pos_json,
        }));
    }

    if let Some(acc) = snap.get_mut("account").and_then(|v| v.as_object_mut()) {
        let total_legs = active_legs_count + arb_open_legs;
        let display_upnl = if active_legs_count > 0 {
            total_upnl
        } else if has_arb_api_upnl {
            arb_api_upnl_total
        } else {
            acc.get("upnl").and_then(|v| v.as_f64()).unwrap_or(0.0)
        };
        acc.insert("upnl".into(), json!(display_upnl));
        acc.insert("upnl_str".into(), json!(fmt_usd(display_upnl)));
        acc.insert("arb_est_net_usd".into(), json!(r2_acc(arb_est_net_total)));
        acc.insert("arb_est_net_str".into(), json!(fmt_usd(arb_est_net_total)));
        acc.insert("active_legs".into(), json!(total_legs));
    }
    if let Some(obj) = snap.as_object_mut() {
        obj.insert("market".into(), Value::Array(market_rows));
        obj.insert("arb_pairs".into(), Value::Array(arb_rows));
    }
    snap
}

fn r2_acc(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_quantize_and_dstr() {
        let q = quantize(1.239, "0.01", RoundingStrategy::ToZero).unwrap();
        assert_eq!(dstr(q), "1.23");
        let q2 = quantize(100.0, "0.001", RoundingStrategy::ToZero).unwrap();
        assert_eq!(dstr(q2), "100");
    }

    #[test]
    fn test_fmt_usd_and_commas() {
        assert_eq!(fmt_usd(1234.5), "+1,234.50");
        assert_eq!(fmt_usd(-0.394), "-0.39");
        assert_eq!(format_utc_hms_and_full(0).1, "1970-01-01 00:00:00");
    }

    #[test]
    fn test_record_equity_snapshot_throttle_and_state() {
        let cfg = BotConfig::default();
        let mut ctx = BotContext::new(&cfg);
        ctx.record_equity_snapshot(false);
        assert!(ctx.equity_history.is_empty());

        ctx.account.wallet = Some(200.0);
        ctx.account.equity_usd = Some(201.25);
        ctx.record_equity_snapshot(true);
        assert_eq!(ctx.equity_history.len(), 1);

        // Throttled when unchanged within 15s
        ctx.record_equity_snapshot(false);
        assert_eq!(ctx.equity_history.len(), 1);

        // Recorded immediately when wallet/uPnL (trade mode USDT equity) shifts >= $0.01
        ctx.account.wallet = Some(203.25);
        ctx.account.upnl = Some(1.25);
        ctx.account.equity_usd = Some(204.50);
        ctx.session.pnl = 3.25;
        ctx.record_equity_snapshot(false);
        assert_eq!(ctx.equity_history.len(), 2);

        let snap = ctx.get_dashboard_state();
        let arr = snap["equity_history"].as_array().unwrap();
        assert_eq!(arr.len(), 2);
        assert!((arr[1]["equity"].as_f64().unwrap() - 204.50).abs() < 1e-6);

        // Initial point in trade mode tracks USDT wallet + uPnL (not extra USDC collateral)
        assert!((arr[0]["equity"].as_f64().unwrap() - 200.0).abs() < 1e-6);
    }
}
