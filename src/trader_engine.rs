#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use reqwest::Method;
use rust_decimal::RoundingStrategy;
use serde_json::{json, Value};
use tokio::sync::{Mutex, RwLock};

use crate::binance_rest::{BinanceClient, BinanceError, ExchangePos, SymbolInfo};
use crate::fvg_quant::{detect_fvg_er_entry_signal, evaluate_fvg_er_coin};
use crate::state::{dstr, fmt_usd, format_utc_hms_and_full, now_ms, quantize, BotContext};
use crate::trader_strategies::{
    aq_allow_sr_exit, aq_v2_allow_entry, calc_act_price, calc_cb_price_pct,
    calc_follow_sr_sl, calc_funding_condition, calc_net_roi, calc_roi_px, calc_tp_runner_be_px,
    calc_tp_runner_target_px, clamp_scalp_risk_sl, eval_quantum_1m_signal, eval_trail_tick,
    fmt_price, format_close_reason, fvg_leg_exit_reason, get_funding_snapshot, init_atr_scalp_leg,
    init_atr_wide_leg, init_auto_quant_leg, init_quantum_1m_leg, is_aq_strategy, is_scalp_family,
    quantize_f64, Leg, LogLine, PendingFvgMeta, Q1mSignal, StratCfg, HEDGE_MAX_MARGIN_PCT,
    MIN_LEG_MARGIN_USDT, MIN_LEG_NOTIONAL_USDT,
};
use crate::volstep_engine::VolStepEngine;

#[derive(Debug)]
pub struct TraderInner {
    pub blocked: Option<String>,
    pub legs: HashMap<String, Leg>,
    pub exec_bid: Option<f64>,
    pub exec_ask: Option<f64>,
    pub exec_price: Option<f64>,
    pub exec_ts_ms: i64,
    pub sr_flip_cooldown_until_ms: i64,
    pub sr_flip_skip_bar_time: i64,
    pub fvg_traded_ids: HashSet<u64>,
    pub pending_fvg_meta: Option<PendingFvgMeta>,
    pub pending_q1m_sig: Option<Q1mSignal>,
    pub armed_after: i64,
}

pub struct SymbolTrader {
    pub sym: String,
    pub eng: Arc<RwLock<VolStepEngine>>,
    pub client: Arc<BinanceClient>,
    pub info: SymbolInfo,
    pub cfg: StratCfg,
    pub lev: i64,
    pub ctx: Arc<RwLock<BotContext>>,
    pub exec_lock: Mutex<()>,
    pub inner: RwLock<TraderInner>,
}

fn parse_val_f64(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) => s.parse::<f64>().unwrap_or(0.0),
        _ => 0.0,
    }
}

fn parse_val_i64(v: Option<&Value>) -> Option<i64> {
    match v {
        Some(Value::Number(n)) => n.as_i64(),
        Some(Value::String(s)) => s.parse::<i64>().ok(),
        _ => None,
    }
}

impl SymbolTrader {
    pub fn new(
        sym: String,
        eng: Arc<RwLock<VolStepEngine>>,
        client: Arc<BinanceClient>,
        info: SymbolInfo,
        cfg: StratCfg,
        lev: i64,
        ctx: Arc<RwLock<BotContext>>,
        armed_after: i64,
    ) -> Arc<Self> {
        Arc::new(Self {
            sym,
            eng,
            client,
            info,
            cfg,
            lev,
            ctx,
            exec_lock: Mutex::new(()),
            inner: RwLock::new(TraderInner {
                blocked: None,
                legs: HashMap::new(),
                exec_bid: None,
                exec_ask: None,
                exec_price: None,
                exec_ts_ms: 0,
                sr_flip_cooldown_until_ms: 0,
                sr_flip_skip_bar_time: -1,
                fvg_traded_ids: HashSet::new(),
                pending_fvg_meta: None,
                pending_q1m_sig: None,
                armed_after,
            }),
        })
    }

    async fn push_log(&self, msg: impl Into<String>, style: &str, level: &str) {
        self.ctx.write().await.add_log(msg, style, level);
    }

    async fn flush_logs(&self, logs: Vec<LogLine>) {
        if logs.is_empty() {
            return;
        }
        let mut c = self.ctx.write().await;
        for l in logs {
            c.add_log(l.msg, l.style, l.level);
        }
    }

    fn order_params(&self, side_str: &str, qty: f64, ps: &str, reduce: bool) -> Vec<(&'static str, String)> {
        let q_str = quantize(qty, &self.info.step, RoundingStrategy::ToZero)
            .map(dstr)
            .unwrap_or_else(|_| format!("{}", qty));
        let mut p = vec![
            ("symbol", self.sym.clone()),
            ("side", side_str.to_string()),
            ("type", "MARKET".to_string()),
            ("quantity", q_str),
            ("newOrderRespType", "RESULT".to_string()),
        ];
        if self.cfg.dual_mode || self.cfg.hedge {
            p.push(("positionSide", ps.to_string()));
        } else if reduce {
            p.push(("reduceOnly", "true".to_string()));
        }
        p
    }

    pub fn exec_mark_price_from(
        &self,
        inner: &TraderInner,
        eng_live_close: Option<f64>,
        side: i32,
        allow_ws_fallback: bool,
    ) -> Option<f64> {
        if !self.cfg.is_live {
            let is_fresh = (now_ms() - inner.exec_ts_ms) < 5_000;
            if is_fresh {
                if side == 1 {
                    if let Some(b) = inner.exec_bid.filter(|&x| x > 0.0) {
                        return Some(b);
                    }
                } else if side == -1 {
                    if let Some(a) = inner.exec_ask.filter(|&x| x > 0.0) {
                        return Some(a);
                    }
                }
                if let Some(p) = inner.exec_price.filter(|&x| x > 0.0) {
                    return Some(p);
                }
            }
            if allow_ws_fallback {
                return eng_live_close;
            }
            return None;
        }
        eng_live_close
    }

    pub fn upnl_from(&self, inner: &TraderInner, eng_live_close: Option<f64>, leg: &Leg) -> f64 {
        let now = now_ms();
        if let Some(u) = leg.exchange_upnl {
            if (now - leg.exchange_ts_ms) < 5_000 {
                return u;
            }
        }
        if leg.mark_price > 0.0 && (now - leg.exchange_ts_ms) < 5_000 {
            return (leg.side as f64) * (leg.mark_price - leg.entry) * leg.qty;
        }
        match self.exec_mark_price_from(inner, eng_live_close, leg.side, true) {
            Some(px) => (leg.side as f64) * (px - leg.entry) * leg.qty,
            None => 0.0,
        }
    }

    pub async fn upnl_live(&self, leg: &Leg) -> f64 {
        let live_close = self.eng.read().await.live_close;
        let inner = self.inner.read().await;
        self.upnl_from(&inner, live_close, leg)
    }

    async fn check_entry_guards(&self, side: i32, tag: &str) -> (bool, String) {
        let (blocked, has_legs) = {
            let inner = self.inner.read().await;
            (inner.blocked.clone(), !inner.legs.is_empty())
        };
        if let Some(b) = blocked {
            return (false, format!("Simbol diblokir: {}", b));
        }

        if self.cfg.trail_strategy == "quantum_1m" && self.cfg.q1m_sl_cooldown_min > 0 {
            let cur_ms = now_ms();
            let cd_until = self
                .ctx
                .read()
                .await
                .q1m_sl_cooldown_until
                .get(&self.sym)
                .copied()
                .unwrap_or(0);
            if cd_until > cur_ms {
                let rem_m = ((cd_until - cur_ms) / 60_000).max(1);
                return (false, format!("SL Cooldown Q1M aktif ~{}m", rem_m));
            }
        }

        if self.cfg.coin_guard_active() {
            let cur_ms = now_ms();
            let (is_banned, muted_until, chop_until) = {
                let c = self.ctx.read().await;
                (
                    c.coin_banned_session.contains(&self.sym),
                    c.scalp_coin_muted_until.get(&self.sym).copied().unwrap_or(0),
                    c.market_chop_until_ms,
                )
            };
            if is_banned {
                let msg = "Koin dibuang dari sesi ini (Banned Anti-Perusak)".to_string();
                self.push_log(format!("⛔ {} step {} skip: {}", self.sym, tag, msg), "yellow", "info")
                    .await;
                return (false, msg);
            }
            if chop_until > cur_ms {
                let rem_m = ((chop_until - cur_ms) / 60_000).max(1);
                let msg = format!("Market Chop Brake aktif ~{}m", rem_m);
                self.push_log(format!("🛑 {} step {} tahan ({})", self.sym, tag, msg), "yellow", "info")
                    .await;
                return (false, msg);
            }
            if muted_until > cur_ms {
                let rem_m = ((muted_until - cur_ms) / 60_000).max(1);
                let msg = format!("Koin cooldown ~{}m", rem_m);
                self.push_log(
                    format!("🛑 {} step {} skip Anti-Perusak ({})", self.sym, tag, msg),
                    "yellow",
                    "info",
                )
                .await;
                return (false, msg);
            }
            if self.cfg.coin_guard_enabled && self.cfg.coin_guard_scanner_mode && !is_scalp_family(&self.cfg.trail_strategy) {
                let cur_spread = self.eng.read().await.last_spread_bp;
                if cur_spread > 12.0 {
                    let msg = format!("Spread {:.1}bp > 12.0bp", cur_spread);
                    self.push_log(
                        format!("🚫 {} step {} skip Spread Guard ({})", self.sym, tag, msg),
                        "yellow",
                        "info",
                    )
                    .await;
                    return (false, msg);
                }
            }
        }

        if self.cfg.funding_protect {
            let (fund_entry, offset_ms) = {
                let c = self.ctx.read().await;
                (c.funding.get(&self.sym).cloned(), c.server_offset_ms)
            };
            let fund = get_funding_snapshot(&self.cfg, fund_entry.as_ref(), side, offset_ms);
            if fund.is_settling {
                let msg = "Tunggu konfirmasi settlement funding Binance (cooldown 15s)".to_string();
                self.push_log(format!("{} step {} ditunda: {}", self.sym, tag, msg), "yellow", "warning")
                    .await;
                return (false, msg);
            }
            if fund.countdown_sec <= (self.cfg.funding_avoid_entry_sec as f64) {
                let (cond, desc) = calc_funding_condition(&self.cfg, side, fund.rate);
                if cond == "AVOID_PAYING" {
                    let msg = format!(
                        "Funding Protection aktif ({}, {}s sebelum settlement)",
                        desc,
                        fund.countdown_sec as i64
                    );
                    self.push_log(format!("🛡️ {} skip entry {}: {}", self.sym, tag, msg), "yellow", "warning")
                        .await;
                    return (false, msg);
                }
            }
        }

        if self.cfg.max_active_coins > 0 && !has_legs {
            let traders_snapshot = {
                let c = self.ctx.read().await;
                c.traders.clone()
            };
            let mut active_coins = 0usize;
            for t in traders_snapshot {
                if !t.inner.read().await.legs.is_empty() {
                    active_coins += 1;
                }
            }
            if active_coins >= self.cfg.max_active_coins {
                let msg = format!(
                    "Batas maksimal koin aktif tercapai ({}/{} koin)",
                    active_coins, self.cfg.max_active_coins
                );
                self.push_log(format!("⏸️ {} step {} dilewati: {}", self.sym, tag, msg), "yellow", "info")
                    .await;
                return (false, msg);
            }
        }

        (true, String::new())
    }

    pub fn sr_flip_is_cooling_sync(&self, inner: &TraderInner, last_closed_open_time: i64) -> (bool, String) {
        if self.cfg.trail_strategy != "sr_flip" {
            return (false, String::new());
        }
        let now = now_ms();
        if now < inner.sr_flip_cooldown_until_ms {
            let rem = ((inner.sr_flip_cooldown_until_ms - now) / 1000).max(1);
            return (true, format!("Cooldown pasca profit ({}s tersisa)", rem));
        }
        if last_closed_open_time >= 0 && last_closed_open_time <= inner.sr_flip_skip_bar_time {
            return (true, "Cooldown bar flip pasca profit".into());
        }
        (false, String::new())
    }

    async fn sr_flip_on_close(&self, closed_legs: &[Leg], ref_px: f64, is_live_bar: bool) -> bool {
        if self.cfg.trail_strategy != "sr_flip" || closed_legs.is_empty() {
            return false;
        }
        let (eng_live_close, bar_t) = {
            let e = self.eng.read().await;
            (
                e.live_close,
                if is_live_bar {
                    e.candle_open_time
                } else {
                    e.last_closed_open_time
                },
            )
        };
        let mut tot_pnl = 0.0;
        {
            let inner = self.inner.read().await;
            for leg in closed_legs {
                let px = if ref_px > 0.0 {
                    ref_px
                } else {
                    self.exec_mark_price_from(&inner, eng_live_close, leg.side, true)
                        .unwrap_or(leg.entry)
                };
                tot_pnl += calc_net_roi(&self.cfg, leg.entry, px, leg.side, None) * leg.margin.max(1.0);
            }
        }
        if tot_pnl > 0.0 {
            let cd_min = self.cfg.sr_flip_cooldown_min.max(0.0);
            {
                let mut inner = self.inner.write().await;
                inner.sr_flip_cooldown_until_ms = now_ms() + ((cd_min * 60_000.0) as i64);
                if bar_t > 0 {
                    inner.sr_flip_skip_bar_time = inner.sr_flip_skip_bar_time.max(bar_t);
                }
            }
            self.push_log(
                format!(
                    "⏸️ {} [Pure S/R Flip] Tutup PROFIT -> Cooldown {}m aktif (tahan switch)",
                    self.sym, cd_min
                ),
                "cyan",
                "info",
            )
            .await;
            return true;
        }
        false
    }

    pub async fn on_candle_close(
        self: &Arc<Self>,
        open_p: f64,
        high_p: f64,
        low_p: f64,
        close_p: f64,
        is_step: bool,
        step_dir: i32,
        open_time: i64,
    ) {
        let armed_after = self.inner.read().await.armed_after;
        if open_time <= armed_after {
            return;
        }
        if self.cfg.trail_strategy == "quantum_1m" {
            self.handle_quantum_1m_bar().await;
            return;
        }
        if self.cfg.trail_strategy == "fvg_er_quant" {
            self.handle_fvg_er_bar(open_p, high_p, low_p, close_p, is_step, step_dir)
                .await;
            return;
        }
        if !is_step || step_dir == 0 {
            return;
        }
        self.handle_step(step_dir, close_p).await;
    }

    pub async fn on_tick(self: &Arc<Self>, price: f64, hi: Option<f64>, lo: Option<f64>) {
        if self.inner.read().await.legs.is_empty() {
            return;
        }

        if self.cfg.is_live {
            let (logs, close_cmds, verify_tps) = {
                let oi_delta = self.ctx.read().await.oi.get(&self.sym).map(|o| o.delta_pct);
                let mut eng = self.eng.write().await;
                let mut inner = self.inner.write().await;
                let mut logs = Vec::new();
                let mut close_cmds = Vec::new();
                let mut verify_tps = Vec::new();
                eval_trail_tick(
                    &self.sym,
                    &self.cfg,
                    &self.info,
                    &mut eng,
                    &mut inner.legs,
                    price,
                    None,
                    oi_delta,
                    &mut logs,
                    &mut close_cmds,
                    &mut verify_tps,
                );
                (logs, close_cmds, verify_tps)
            };
            self.flush_logs(logs).await;
            for tp in verify_tps {
                let this = Arc::clone(self);
                tokio::spawn(async move {
                    let _guard = this.exec_lock.lock().await;
                    this.verify_tp_order(&tp.ps, tp.idx).await;
                });
            }
            for cmd in close_cmds {
                let this = Arc::clone(self);
                tokio::spawn(async move {
                    let _guard = this.exec_lock.lock().await;
                    this.close_leg(&cmd.ps, &cmd.why, cmd.lock_price).await;
                });
            }
        }

        if self.cfg.trail_strategy == "quantum_1m" {
            self.handle_quantum_1m_bar().await;
            return;
        }
        if self.cfg.trail_strategy == "fvg_er_quant" {
            if self.cfg.fvg_exit_mode == "fvg_cut_zone_or_sr"
                && self.cfg.fvg_mitigate_mode == "realtime_wick"
            {
                let chk_lo = lo.filter(|&x| x > 0.0).unwrap_or(price);
                let chk_hi = hi.filter(|&x| x > 0.0).unwrap_or(price);
                let decimals = self.eng.read().await.price_decimals;
                let mut to_close: Vec<(String, String)> = Vec::new();
                {
                    let mut inner = self.inner.write().await;
                    for leg in inner.legs.values_mut() {
                        if leg.closing || leg.fvg_trigger_id.is_none() {
                            continue;
                        }
                        let mit = (leg.side == 1
                            && leg.fvg_trigger_bot.is_some_and(|b| chk_lo < b))
                            || (leg.side == -1
                                && leg.fvg_trigger_top.is_some_and(|t| chk_hi > t));
                        if mit {
                            leg.abort_limit_wait = true;
                            leg.closing = true;
                            let tid = leg.fvg_trigger_id.unwrap_or(0);
                            let px_trig = if leg.side == 1 { chk_lo } else { chk_hi };
                            let msg = format!(
                                "⚡ {} {} FVG Realtime Wick Cut: Zone #{} termitigasi @ {}",
                                self.sym,
                                leg.tag(&self.cfg),
                                tid,
                                fmt_price(decimals, Some(px_trig))
                            );
                            to_close.push((leg.ps.clone(), msg));
                        }
                    }
                }
                for (ps, msg) in to_close {
                    self.push_log(msg, "bright_red", "warning").await;
                    let this = Arc::clone(self);
                    tokio::spawn(async move {
                        let _guard = this.exec_lock.lock().await;
                        this.close_leg(&ps, "fvg_mitigated", None).await;
                    });
                }
            }
            return;
        }

        if !self.cfg.live_sr_cut_loss || is_scalp_family(&self.cfg.trail_strategy) {
            return;
        }

        let (next_sr_active, next_sr_dir, next_sr_price, eng_live_close, decimals) = {
            let e = self.eng.read().await;
            (
                e.next_sr_active,
                e.next_sr_dir.clone(),
                e.next_sr_price,
                e.live_close,
                e.price_decimals,
            )
        };
        if !next_sr_active {
            return;
        }
        let Some(ref dir_str) = next_sr_dir else {
            return;
        };

        let is_aq = is_aq_strategy(&self.cfg.trail_strategy);
        let oi_delta = if is_aq {
            self.ctx.read().await.oi.get(&self.sym).map(|o| o.delta_pct)
        } else {
            None
        };

        let mut close_list: Vec<(String, String)> = Vec::new();
        {
            let mut eng = self.eng.write().await;
            let mut inner = self.inner.write().await;
            let keys: Vec<String> = inner.legs.keys().cloned().collect();
            for ps in keys {
                let (closing, side, leg_snapshot, upnl) = {
                    let leg = inner.legs.get(&ps).unwrap();
                    let u = self.upnl_from(&inner, eng_live_close, leg);
                    (leg.closing, leg.side, leg.clone(), u)
                };
                if closing {
                    continue;
                }
                let is_opposing = (side == -1 && dir_str == "LONG") || (side == 1 && dir_str == "SHORT");
                if !is_opposing {
                    continue;
                }
                if is_aq {
                    let (allow_exit, skip_msg) =
                        aq_allow_sr_exit(&self.cfg, &mut eng, &leg_snapshot, true, price, oi_delta);
                    if !allow_exit {
                        if let Some(leg_mut) = inner.legs.get_mut(&ps) {
                            leg_mut.aq_reason = skip_msg;
                        }
                        continue;
                    }
                }
                if let Some(leg_mut) = inner.legs.get_mut(&ps) {
                    leg_mut.abort_limit_wait = true;
                    leg_mut.closing = true;
                    let msg = format!(
                        "⚡ {} {} SL Live S/R: Terdeteksi S/R {} live @ {} (uPnL: {}) -> Cut loss instan tanpa tunggu bar close!",
                        self.sym,
                        leg_mut.tag(&self.cfg),
                        dir_str,
                        fmt_price(decimals, next_sr_price),
                        fmt_usd(upnl)
                    );
                    close_list.push((ps, msg));
                }
            }
        }
        for (ps, msg) in close_list {
            self.push_log(msg, "bright_red", "warning").await;
            let this = Arc::clone(self);
            tokio::spawn(async move {
                let _guard = this.exec_lock.lock().await;
                this.close_leg(&ps, "live_sl", None).await;
            });
        }
    }

    pub async fn handle_step(self: &Arc<Self>, step_dir: i32, close_p: f64) {
        let tag = if step_dir == 1 { "LONG" } else { "SHORT" };
        let _guard = self.exec_lock.lock().await;

        if self.inner.read().await.blocked.is_some() {
            return;
        }

        if self.cfg.hedge {
            let (ok_guard, _) = self.check_entry_guards(step_dir, tag).await;
            if !ok_guard {
                return;
            }
            let (legs_to_close, non_closing_snapshot): (Vec<String>, Vec<Leg>) = {
                let inner = self.inner.read().await;
                let ps_list: Vec<String> = inner
                    .legs
                    .values()
                    .filter(|l| !l.closing)
                    .map(|l| l.ps.clone())
                    .collect();
                let snaps: Vec<Leg> = inner
                    .legs
                    .values()
                    .filter(|l| !l.closing)
                    .cloned()
                    .collect();
                (ps_list, snaps)
            };
            if !legs_to_close.is_empty() {
                for ps in &legs_to_close {
                    self.close_leg(ps, "next", None).await;
                }
            }
            if !self.inner.read().await.legs.is_empty() {
                self.push_log(
                    format!(
                        "{} step {}: leg gagal ditutup atau sedang proses penutupan, entry baru ditunda",
                        self.sym, tag
                    ),
                    "yellow",
                    "info",
                )
                .await;
                return;
            }
            if self.sr_flip_on_close(&non_closing_snapshot, close_p, false).await {
                return;
            }
            let last_closed = self.eng.read().await.last_closed_open_time;
            let (cooling, cd_msg) = {
                let inner = self.inner.read().await;
                self.sr_flip_is_cooling_sync(&inner, last_closed)
            };
            if cooling {
                self.push_log(format!("⏸️ {} step {} dilewati: {}", self.sym, tag, cd_msg), "cyan", "info")
                    .await;
                return;
            }
            self.open_hedge(close_p).await;
            return;
        }

        // Single / One-Way Mode
        let cur_opt: Option<Leg> = self.inner.read().await.legs.values().next().cloned();
        let mut closed_profit = false;
        if let Some(cur) = cur_opt {
            if cur.closing {
                self.push_log(
                    format!(
                        "{} step {} dilewati (posisi sedang dalam proses penutupan oleh SL/Trailing)",
                        self.sym, tag
                    ),
                    "yellow",
                    "info",
                )
                .await;
                return;
            }
            if cur.side == step_dir {
                let strat = self.cfg.trail_strategy.as_str();
                if strat == "follow_sr" {
                    let shift_mode = self.cfg.sr_shift_mode.as_str();
                    let (ref_eq, decimals) = {
                        let e = self.eng.read().await;
                        let eq = if shift_mode == "current" {
                            e.confirmed_sr
                        } else {
                            e.prev_level.or(e.confirmed_sr)
                        };
                        (eq, e.price_decimals)
                    };
                    if let Some(eq) = ref_eq.filter(|&x| x > 0.0) {
                        let new_sl = calc_follow_sr_sl(&self.cfg, &self.info, cur.side, eq);
                        let moved = cur.runner_sl_price.is_none_or(|prev| {
                            (cur.side == 1 && new_sl > prev) || (cur.side == -1 && new_sl < prev)
                        });
                        if moved {
                            let tag_cur = cur.tag(&self.cfg);
                            let sl_roi = calc_net_roi(&self.cfg, cur.entry, new_sl, cur.side, None) * 100.0;
                            let lbl = if cur.side == 1 { "L" } else { "S" };
                            if let Some(leg_mut) = self.inner.write().await.legs.get_mut(&cur.ps) {
                                leg_mut.runner_sl_price = Some(new_sl);
                                leg_mut.trail_active = true;
                            }
                            self.push_log(
                                format!(
                                    "★ {} {} SR SL SHIFT ({}) @ {} ({:+.1}% Net ROI | {})",
                                    self.sym,
                                    tag_cur,
                                    lbl,
                                    fmt_price(decimals, Some(new_sl)),
                                    sl_roi,
                                    shift_mode
                                ),
                                if sl_roi >= 0.0 { "bright_green" } else { "cyan" },
                                "info",
                            )
                            .await;
                        }
                    }
                    return;
                } else if strat == "tp_runner" && cur.tp1_done {
                    self.close_leg(&cur.ps, "next_same", None).await;
                    if !self.inner.read().await.legs.is_empty() {
                        self.push_log(
                            format!("{} step {}: runner gagal ditutup, re-entry ditunda", self.sym, tag),
                            "bright_red",
                            "error",
                        )
                        .await;
                        return;
                    }
                } else {
                    self.push_log(
                        format!("{} step {} dilewati (posisi searah aktif)", self.sym, tag),
                        "dim",
                        "info",
                    )
                    .await;
                    return;
                }
            } else {
                if self.cfg.trail_strategy == "atr_wide" || is_scalp_family(&self.cfg.trail_strategy) {
                    let lbl = if self.cfg.trail_strategy == "quant_v2" {
                        "Quant V2"
                    } else if self.cfg.trail_strategy == "atr_scalp" {
                        "ATR-Scalp"
                    } else {
                        "ATR-Wide"
                    };
                    self.push_log(
                        format!("{} step {} diabaikan ({} hold sampai TP1/SL/Trail/MaxHold)", self.sym, tag, lbl),
                        "dim",
                        "info",
                    )
                    .await;
                    return;
                }
                if is_aq_strategy(&self.cfg.trail_strategy) {
                    let oi_delta = self.ctx.read().await.oi.get(&self.sym).map(|o| o.delta_pct);
                    let (allow_flip, hold_msg) = {
                        let mut eng = self.eng.write().await;
                        aq_allow_sr_exit(&self.cfg, &mut eng, &cur, false, close_p, oi_delta)
                    };
                    if !allow_flip {
                        let cur_tag = cur.tag(&self.cfg);
                        if let Some(leg_mut) = self.inner.write().await.legs.get_mut(&cur.ps) {
                            leg_mut.aq_state = "HOLD".into();
                            leg_mut.aq_reason = hold_msg.clone();
                        }
                        self.push_log(
                            format!("{} {} {} (abaikan flip S/R lemah)", self.sym, cur_tag, hold_msg),
                            "bright_green",
                            "info",
                        )
                        .await;
                        return;
                    }
                }
                self.close_leg(&cur.ps, "next", None).await;
                if !self.inner.read().await.legs.is_empty() {
                    self.push_log(
                        format!("{} step {}: posisi gagal ditutup, flip dibatalkan", self.sym, tag),
                        "bright_red",
                        "error",
                    )
                    .await;
                    return;
                }
                closed_profit = self.sr_flip_on_close(&[cur], close_p, false).await;
            }
        }

        if closed_profit {
            return;
        }
        let last_closed = self.eng.read().await.last_closed_open_time;
        let (cooling, cd_msg) = {
            let inner = self.inner.read().await;
            self.sr_flip_is_cooling_sync(&inner, last_closed)
        };
        if cooling {
            self.push_log(format!("⏸️ {} step {} dilewati: {}", self.sym, tag, cd_msg), "cyan", "info")
                .await;
            return;
        }
        let (ok_guard, _) = self.check_entry_guards(step_dir, tag).await;
        if !ok_guard {
            return;
        }
        if self.cfg.trail_strategy == "auto_quant_v2" {
            let oi_delta = self.ctx.read().await.oi.get(&self.sym).map(|o| o.delta_pct);
            let (ok_v2, v2_msg) = {
                let mut eng = self.eng.write().await;
                aq_v2_allow_entry(&mut eng, step_dir, close_p, oi_delta)
            };
            if !ok_v2 {
                self.push_log(format!("{} step {}: {}", self.sym, tag, v2_msg), "yellow", "info")
                    .await;
                return;
            }
        }
        if self.cfg.trail_strategy == "atr_wide" && self.cfg.atr_ml_enabled {
            let ml_opt = self.ctx.read().await.atr_ml_model.clone();
            if let Some(m) = ml_opt {
                let (bars_vec, step_vv, jump_vv, consec, dur) = {
                    let eng = self.eng.read().await;
                    let bv: Vec<_> = eng.closed_ml_bars.iter().copied().collect();
                    (
                        bv,
                        eng.confirmed_vol_value.or(eng.live_vol_value).unwrap_or(0.0),
                        eng.ml_last_step_jump_vv,
                        eng.ml_consec_cnt,
                        eng.ml_last_step_dur,
                    )
                };
                if let Some(score) = m.score_bar_list(&bars_vec, step_dir, step_vv, jump_vv, consec, dur) {
                    if score < m.threshold_bp {
                        self.push_log(
                            format!(
                                "🚫 {} step {} dilewati ML ({:+.1}bp < cutoff {:+.1}bp Top-{:.0}% | N={})",
                                self.sym, tag, score, m.threshold_bp, m.top_pct, m.n_samples
                            ),
                            "yellow",
                            "info",
                        )
                        .await;
                        return;
                    }
                    self.push_log(
                        format!(
                            "🧠 {} step {} LOLOS ML ({:+.1}bp >= {:+.1}bp Top-{:.0}% | N={})",
                            self.sym, tag, score, m.threshold_bp, m.top_pct, m.n_samples
                        ),
                        "bright_green",
                        "info",
                    )
                    .await;
                }
            } else {
                self.push_log(
                    format!("⚠️ {} step {}: model ML belum siap (<30 sampel), entry ATR-Wide tetap jalan", self.sym, tag),
                    "yellow",
                    "info",
                )
                .await;
            }
        } else if is_scalp_family(&self.cfg.trail_strategy) {
            let is_q2 = self.cfg.trail_strategy == "quant_v2";
            let mode_lbl = if is_q2 { "Quant V2" } else { "ATR-Scalp" };
            let (bars_vec, step_vv, cur_spread) = {
                let eng = self.eng.read().await;
                let bv: Vec<_> = eng.closed_ml_bars.iter().copied().collect();
                (
                    bv,
                    eng.confirmed_vol_value.or(eng.live_vol_value).unwrap_or(0.0),
                    eng.last_spread_bp,
                )
            };
            let step_bp = if close_p > 0.0 && step_vv > 0.0 {
                (step_vv / close_p) * 10_000.0
            } else {
                0.0
            };
            if self.cfg.scalp_min_step_bp > 0.0 && step_bp < self.cfg.scalp_min_step_bp {
                self.push_log(
                    format!(
                        "🚫 {} step {} skip {} (Step {:.1}bp < min {:.0}bp)",
                        self.sym, tag, mode_lbl, step_bp, self.cfg.scalp_min_step_bp
                    ),
                    "dim",
                    "info",
                )
                .await;
                return;
            }
            if self.cfg.scalp_max_spread_bp > 0.0 && cur_spread > self.cfg.scalp_max_spread_bp {
                self.push_log(
                    format!(
                        "🚫 {} step {} skip {} AntiGap (Spread {:.1}bp > max {:.1}bp)",
                        self.sym, tag, mode_lbl, cur_spread, self.cfg.scalp_max_spread_bp
                    ),
                    "yellow",
                    "info",
                )
                .await;
                return;
            }

            let (hm_rank, hm_atr14_bp, hm_pf, hm_eligible, hm_reason, oi_delta, scalp_ml_opt, q2_ml_opt) = {
                let c = self.ctx.read().await;
                let hm_r = c.heatmap_rows.iter().find(|r| r.symbol == self.sym);
                (
                    hm_r.map_or(0.5, |r| r.hm_rank),
                    hm_r.map_or(0.0, |r| r.atr14_bp),
                    hm_r.map_or(1.0, |r| r.coin_pf),
                    hm_r.is_none_or(|r| r.eligible),
                    hm_r.map_or_else(String::new, |r| r.reason.clone()),
                    c.oi.get(&self.sym).map(|o| o.delta_pct),
                    if !is_q2 { c.scalp_ml_model.clone() } else { None },
                    if is_q2 { c.quant_v2_ml_model.clone() } else { None },
                )
            };
            if self.cfg.scalp_anti_destroyer {
                if self.cfg.scalp_max_step_bp > 0.0 && step_bp > self.cfg.scalp_max_step_bp {
                    self.push_log(
                        format!(
                            "🚫 {} step {} skip Anti-Perusak (Step {:.1}bp > max {:.0}bp)",
                            self.sym, tag, step_bp, self.cfg.scalp_max_step_bp
                        ),
                        "yellow",
                        "info",
                    )
                    .await;
                    return;
                }
                if self.cfg.scalp_min_coin_pf > 0.0 && hm_pf < self.cfg.scalp_min_coin_pf && !hm_eligible {
                    self.push_log(
                        format!(
                            "🚫 {} step {} skip Anti-Perusak ({} | PF {:.2})",
                            self.sym, tag, hm_reason, hm_pf
                        ),
                        "yellow",
                        "info",
                    )
                    .await;
                    return;
                }
            }
            if self.cfg.scalp_max_atr_bp > 0.0 && hm_atr14_bp > self.cfg.scalp_max_atr_bp {
                self.push_log(
                    format!(
                        "🚫 {} step {} skip {} AntiGap (ATR14 {:.1}bp > max {:.0}bp)",
                        self.sym, tag, mode_lbl, hm_atr14_bp, self.cfg.scalp_max_atr_bp
                    ),
                    "yellow",
                    "info",
                )
                .await;
                return;
            }
            if self.cfg.scalp_hm_min_rank > 0.0 && hm_rank < self.cfg.scalp_hm_min_rank {
                self.push_log(
                    format!(
                        "🚫 {} step {} skip Heatmap (Rank {:.2} < min {:.2} | {})",
                        self.sym, tag, hm_rank, self.cfg.scalp_hm_min_rank, hm_reason
                    ),
                    "dim",
                    "info",
                )
                .await;
                return;
            }
            if !hm_eligible && !hm_reason.is_empty() && hm_reason != "OK" {
                self.push_log(
                    format!("🚫 {} step {} skip Heatmap ({})", self.sym, tag, hm_reason),
                    "dim",
                    "info",
                )
                .await;
                return;
            }

            if self.cfg.scalp_ml_enabled {
                if is_q2 {
                    if let Some(qm) = q2_ml_opt {
                        if let Some(sc) = qm.score_bar_list(&bars_vec, step_dir, hm_rank, oi_delta) {
                            let pass_prob = sc.p_win >= self.cfg.scalp_ml_min_prob;
                            let pass_mlp = !qm.use_dl_1m || sc.p_mlp >= 0.52;
                            let pass_ret = self.cfg.scalp_ml_min_ret_bp <= -900.0 || sc.e_ret_bp >= self.cfg.scalp_ml_min_ret_bp;
                            let ml_kind = if qm.use_dl_1m { "1m DL-ResMLP+EW" } else { "5m EW-ML" };
                            if !pass_prob || !pass_mlp || !pass_ret {
                                self.push_log(
                                    format!(
                                        "🚫 {} step {} skip {} (P={:.1}% MLP={:.1}% Log={:.1}% [min {:.0}%] | E={:+.1}bp [min {:+.1}bp] | HM={:.2})",
                                        self.sym,
                                        tag,
                                        ml_kind,
                                        sc.p_win * 100.0,
                                        sc.p_mlp * 100.0,
                                        sc.p_log * 100.0,
                                        self.cfg.scalp_ml_min_prob * 100.0,
                                        sc.e_ret_bp,
                                        self.cfg.scalp_ml_min_ret_bp,
                                        hm_rank
                                    ),
                                    "yellow",
                                    "info",
                                )
                                .await;
                                return;
                            }
                            self.push_log(
                                format!(
                                    "🧠 {} step {} LOLOS {} (P={:.1}% MLP={:.1}% | E={:+.1}bp | HM={:.2} | Step {:.0}bp | N={})",
                                    self.sym,
                                    tag,
                                    ml_kind,
                                    sc.p_win * 100.0,
                                    sc.p_mlp * 100.0,
                                    sc.e_ret_bp,
                                    hm_rank,
                                    step_bp,
                                    qm.n_samples
                                ),
                                "bright_green",
                                "info",
                            )
                            .await;
                        }
                    } else {
                        self.push_log(
                            format!("⚠️ {} step {}: model Quant V2 belum siap (<30 sampel), entry tetap jalan", self.sym, tag),
                            "yellow",
                            "info",
                        )
                        .await;
                    }
                } else if let Some(sm) = scalp_ml_opt {
                    if let Some((e_ret, p_win)) = sm.score_bar_list(&bars_vec, step_dir, hm_rank, oi_delta) {
                        let pass_prob = p_win >= self.cfg.scalp_ml_min_prob;
                        let pass_ret = self.cfg.scalp_ml_min_ret_bp <= -900.0 || e_ret >= self.cfg.scalp_ml_min_ret_bp;
                        if !pass_prob || !pass_ret {
                            self.push_log(
                                format!(
                                    "🚫 {} step {} skip Dual-ML (P={:.1}% [min {:.0}%] | E={:+.1}bp [min {:+.1}bp] | HM={:.2})",
                                    self.sym,
                                    tag,
                                    p_win * 100.0,
                                    self.cfg.scalp_ml_min_prob * 100.0,
                                    e_ret,
                                    self.cfg.scalp_ml_min_ret_bp,
                                    hm_rank
                                ),
                                "yellow",
                                "info",
                            )
                            .await;
                            return;
                        }
                        self.push_log(
                            format!(
                                "🧠 {} step {} LOLOS Dual-ML (P={:.1}% | E={:+.1}bp | HM={:.2} | Step {:.0}bp | N={})",
                                self.sym,
                                tag,
                                p_win * 100.0,
                                e_ret,
                                hm_rank,
                                step_bp,
                                sm.n_samples
                            ),
                            "bright_green",
                            "info",
                        )
                        .await;
                    }
                } else {
                    self.push_log(
                        format!("⚠️ {} step {}: model Dual-ML belum siap (<30 sampel), entry ATR-Scalp tetap jalan", self.sym, tag),
                        "yellow",
                        "info",
                    )
                    .await;
                }
            }
        }
        self.open_single(step_dir, close_p).await;
    }

    pub async fn handle_fvg_er_bar(
        self: &Arc<Self>,
        _open_p: f64,
        high_p: f64,
        low_p: f64,
        close_p: f64,
        is_step: bool,
        step_dir: i32,
    ) {
        let _guard = self.exec_lock.lock().await;
        let cur_bar = self.eng.read().await.closed_bars_count;
        let exit_mode = self.cfg.fvg_exit_mode.as_str();
        let max_hold = self.cfg.fvg_max_hold_bars;
        let is_hedge = self.cfg.hedge;

        let existing_legs: Vec<Leg> = self.inner.read().await.legs.values().cloned().collect();
        if !existing_legs.is_empty() {
            let mut exits: Vec<(String, String)> = Vec::new();
            let mut has_closing = false;
            {
                let eng = self.eng.read().await;
                for leg in &existing_legs {
                    if leg.closing {
                        has_closing = true;
                        continue;
                    }
                    if let Some(reason) = fvg_leg_exit_reason(
                        &self.cfg, &eng, leg, high_p, low_p, close_p, is_step, step_dir, cur_bar,
                        exit_mode, max_hold,
                    ) {
                        exits.push((leg.ps.clone(), reason.to_string()));
                    }
                }
            }
            if !exits.is_empty() {
                for (ps, rsn) in &exits {
                    self.close_leg(ps, rsn, None).await;
                }
                let inner_after = self.inner.read().await;
                let failed = exits.iter().any(|(ps, _)| inner_after.legs.contains_key(ps));
                if failed {
                    let rsn_str: Vec<&str> = exits.iter().map(|(_, r)| r.as_str()).collect();
                    drop(inner_after);
                    self.push_log(
                        format!(
                            "{} FVG+ER gagal ditutup ({}), batalkan entry bar ini",
                            self.sym,
                            rsn_str.join(", ")
                        ),
                        "bright_red",
                        "error",
                    )
                    .await;
                    return;
                }
                if !inner_after.legs.is_empty() || exits.iter().any(|(_, r)| r != "next") {
                    return;
                }
            } else if has_closing
                || !is_hedge
                || (existing_legs.iter().any(|l| l.ps == "LONG")
                    && existing_legs.iter().any(|l| l.ps == "SHORT"))
            {
                return;
            }
        }

        if self.inner.read().await.legs.values().any(|l| l.closing) {
            return;
        }

        let (eval_res, sig_name, trig_fvg) = {
            let eng = self.eng.read().await;
            let traded_ids = self.inner.read().await.fvg_traded_ids.clone();
            let ev = evaluate_fvg_er_coin(
                &eng,
                Some(close_p),
                self.cfg.fvg_min_step_pct,
                self.cfg.fvg_regime_bars,
            );
            let (sig, fz) = detect_fvg_er_entry_signal(
                &eng,
                &ev,
                is_step,
                step_dir,
                close_p,
                high_p,
                low_p,
                &self.cfg.fvg_signal_tier,
                self.cfg.fvg_allow_retest,
                self.cfg.fvg_retest_max_age,
                self.cfg.fvg_allow_sr_inside_opp,
                &traded_ids,
            );
            (ev, sig, fz)
        };

        let Some(sig_name) = sig_name else {
            return;
        };
        let reg_dir = eval_res.regime_dir;
        self.inner.write().await.pending_fvg_meta = Some(PendingFvgMeta {
            signal: sig_name.to_string(),
            fvg: trig_fvg,
            dir: reg_dir,
        });

        if is_hedge {
            let missing_sides: Vec<i32> = {
                let inner = self.inner.read().await;
                [(1, "LONG"), (-1, "SHORT")]
                    .into_iter()
                    .filter(|(_, ps)| !inner.legs.contains_key(*ps))
                    .map(|(s, _)| s)
                    .collect()
            };
            if missing_sides.is_empty() {
                self.inner.write().await.pending_fvg_meta = None;
                return;
            }
            if missing_sides.len() == 2 {
                let (ok_guard, _) = self.check_entry_guards(reg_dir, "HEDGE").await;
                if ok_guard {
                    self.push_log(
                        format!(
                            "🎯 {} FVG+ER HEDGE (LONG+SHORT): {} | Rezim {} ({}/3) | Step {:.2}% | Rank {:.0}",
                            self.sym, sig_name, eval_res.regime, eval_res.top_score, eval_res.step_pct, eval_res.rank_score
                        ),
                        "cyan",
                        "info",
                    )
                    .await;
                    self.open_hedge(close_p).await;
                }
                self.inner.write().await.pending_fvg_meta = None;
                return;
            }
            let side_to_open = missing_sides[0];
            let guard_tag = if side_to_open == 1 { "H-LONG" } else { "H-SHORT" };
            let (ok_guard, _) = self.check_entry_guards(side_to_open, guard_tag).await;
            if ok_guard {
                self.push_log(
                    format!(
                        "🎯 {} FVG+ER RE-HEDGE {}: {} | Rezim {} ({}/3) | Step {:.2}% | Rank {:.0}",
                        self.sym, guard_tag, sig_name, eval_res.regime, eval_res.top_score, eval_res.step_pct, eval_res.rank_score
                    ),
                    if side_to_open == 1 { "bright_green" } else { "bright_red" },
                    "info",
                )
                .await;
                self.open_single(side_to_open, close_p).await;
            }
        } else {
            let guard_tag = if reg_dir == 1 { "LONG" } else { "SHORT" };
            let (ok_guard, _) = self.check_entry_guards(reg_dir, guard_tag).await;
            if ok_guard {
                self.push_log(
                    format!(
                        "🎯 {} FVG+ER {}: {} | Rezim {} ({}/3) | Step {:.2}% | Rank {:.0}",
                        self.sym, guard_tag, sig_name, eval_res.regime, eval_res.top_score, eval_res.step_pct, eval_res.rank_score
                    ),
                    if reg_dir == 1 { "bright_green" } else { "bright_red" },
                    "info",
                )
                .await;
                self.open_single(reg_dir, close_p).await;
            }
        }

        self.inner.write().await.pending_fvg_meta = None;
    }

    async fn sync_account_to_ctx(&self) -> Result<(f64, Option<f64>), BinanceError> {
        let (wallet, avail, upnl, equity) = self.client.fetch_account_balance().await?;
        let mut c = self.ctx.write().await;
        if let Some(w) = wallet {
            c.account.wallet = Some(w);
        }
        if let Some(a) = avail {
            c.account.available = Some(a);
        }
        if let Some(u) = upnl {
            c.account.upnl = Some(u);
        }
        if let Some(eq) = equity {
            c.account.equity_usd = Some(eq);
        }
        c.record_equity_snapshot(false);
        c.used_weight_1m = self.client.used_weight();
        Ok((c.account.wallet.unwrap_or(0.0), c.account.available))
    }

    async fn calc_qty(&self, close_p: f64, n_legs: usize, tag: &str) -> Option<f64> {
        self.calc_qty_scaled(close_p, n_legs, tag, 1.0).await
    }

    async fn calc_qty_scaled(
        &self,
        close_p: f64,
        n_legs: usize,
        tag: &str,
        scale: f64,
    ) -> Option<f64> {
        let (wallet, avail) = match self.sync_account_to_ctx().await {
            Ok(v) => v,
            Err(e) => {
                self.push_log(format!("{} calc_qty error: {}", self.sym, e.msg), "yellow", "warning")
                    .await;
                return None;
            }
        };
        let base_margin = if self.cfg.margin_type == "fixed" {
            self.cfg.margin_fixed
        } else {
            let pct = if self.cfg.hedge {
                self.cfg.margin_pct.min(HEDGE_MAX_MARGIN_PCT)
            } else {
                self.cfg.margin_pct
            };
            wallet * pct
        };
        let margin = base_margin * scale.clamp(0.25, 2.0);
        let notional = margin * (self.lev as f64);
        let min_not = self.info.min_notional.max(MIN_LEG_NOTIONAL_USDT);
        if !(margin >= MIN_LEG_MARGIN_USDT && notional >= min_not) {
            self.push_log(
                format!(
                    "{} step {} skip: margin {:.2} / notional {:.2} terlalu kecil (min notional {:.2})",
                    self.sym, tag, margin, notional, min_not
                ),
                "yellow",
                "warning",
            )
            .await;
            return None;
        }
        if let Some(av) = avail {
            if av < margin * (n_legs as f64) {
                self.push_log(
                    format!(
                        "{} step {} skip: available {:.2} < margin {:.2}",
                        self.sym,
                        tag,
                        av,
                        margin * (n_legs as f64)
                    ),
                    "yellow",
                    "warning",
                )
                .await;
                return None;
            }
        }
        let mut qty = quantize_f64(notional / close_p, &self.info.step, RoundingStrategy::ToZero);
        let max_mkt = self.info.max_market_qty;
        if max_mkt.is_finite() && max_mkt > 0.0 && qty > max_mkt {
            let capped = quantize_f64(max_mkt, &self.info.step, RoundingStrategy::ToZero);
            self.push_log(
                format!(
                    "⚠️ {} step {} qty {} melebihi max MARKET_LOT_SIZE ({}) -> otomatis cap ke {} (~${:.2})",
                    self.sym, tag, qty, max_mkt, capped, capped * close_p
                ),
                "yellow",
                "warning",
            )
            .await;
            qty = capped;
        }
        if qty < self.info.min_qty || (qty * close_p) < self.info.min_notional {
            self.push_log(
                format!("{} step {} skip: qty/notional di bawah minimum", self.sym, tag),
                "yellow",
                "warning",
            )
            .await;
            return None;
        }
        Some(qty)
    }

    async fn handle_quantum_1m_bar(self: &Arc<Self>) {
        let _guard = self.exec_lock.lock().await;
        {
            let inn = self.inner.read().await;
            if !inn.legs.is_empty() || inn.blocked.is_some() {
                return;
            }
        }
        let bars: Vec<_> = self.eng.read().await.closed_ml_bars.iter().copied().collect();
        let Some(sig) = eval_quantum_1m_signal(&self.cfg, &bars) else {
            return;
        };
        let tag = if sig.side == 1 { "LONG" } else { "SHORT" };
        let (ok_guard, _) = self.check_entry_guards(sig.side, tag).await;
        if !ok_guard {
            return;
        }
        let Some(qty) = self
            .calc_qty_scaled(sig.close_px, 1, tag, sig.capvp_mult)
            .await
        else {
            return;
        };
        self.inner.write().await.pending_q1m_sig = Some(sig);
        if let Err(exc) = self.open_leg(sig.side, qty).await {
            self.inner.write().await.pending_q1m_sig = None;
            self.push_log(
                format!("{} entry {} gagal: {}", self.sym, tag, exc.msg),
                "bright_red",
                "error",
            )
            .await;
        }
    }

    async fn open_single(self: &Arc<Self>, side: i32, close_p: f64) {
        let tag = if side == 1 { "LONG" } else { "SHORT" };
        let Some(qty) = self.calc_qty(close_p, 1, tag).await else {
            return;
        };
        if let Err(exc) = self.open_leg(side, qty).await {
            self.push_log(format!("{} entry {} gagal: {}", self.sym, tag, exc.msg), "bright_red", "error")
                .await;
        }
    }

    async fn open_hedge(self: &Arc<Self>, close_p: f64) {
        let Some(qty) = self.calc_qty(close_p, 2, "HEDGE").await else {
            return;
        };
        let (r_long, r_short) = tokio::join!(self.open_leg(1, qty), self.open_leg(-1, qty));
        if let Err(e) = r_long {
            self.push_log(format!("{} entry H-LONG gagal: {}", self.sym, e.msg), "bright_red", "error")
                .await;
        }
        if let Err(e) = r_short {
            self.push_log(format!("{} entry H-SHORT gagal: {}", self.sym, e.msg), "bright_red", "error")
                .await;
        }
        if self.inner.read().await.legs.len() == 1 {
            self.push_log(
                format!("{} hedge tidak lengkap: hanya 1 leg terbuka", self.sym),
                "yellow",
                "warning",
            )
            .await;
        }
    }

    async fn wait_fill(&self, mut resp: Value) -> Result<(i64, f64, f64), BinanceError> {
        let oid = parse_val_i64(resp.get("orderId")).ok_or_else(|| BinanceError {
            code: None,
            msg: "Missing orderId in response".into(),
            status: None,
        })?;
        for _ in 0..4 {
            let status = resp.get("status").and_then(|v| v.as_str()).unwrap_or("");
            let avg = parse_val_f64(resp.get("avgPrice"));
            let exq = parse_val_f64(resp.get("executedQty"));
            if status == "FILLED" && avg > 0.0 {
                return Ok((oid, avg, exq));
            }
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            resp = self
                .client
                .request(
                    Method::GET,
                    "/fapi/v1/order",
                    &[("symbol", self.sym.clone()), ("orderId", oid.to_string())],
                    true,
                )
                .await?;
        }
        let avg = parse_val_f64(resp.get("avgPrice"));
        let exq = parse_val_f64(resp.get("executedQty"));
        if exq > 0.0 && avg > 0.0 {
            return Ok((oid, avg, exq));
        }
        Err(BinanceError {
            code: None,
            msg: "market order tidak terkonfirmasi".into(),
            status: None,
        })
    }

    async fn open_leg(self: &Arc<Self>, side: i32, qty: f64) -> Result<(), BinanceError> {
        let ps = if self.cfg.hedge || self.cfg.dual_mode {
            if side == 1 { "LONG" } else { "SHORT" }
        } else {
            "BOTH"
        };
        let mut params = self.order_params(if side == 1 { "BUY" } else { "SELL" }, qty, ps, false);
        let sym_prefix: String = self.sym.chars().take(8).collect();
        let cid = format!("vt{}{}{}", now_ms(), if side == 1 { 'L' } else { 'S' }, sym_prefix);
        params.push(("newClientOrderId", cid.clone()));

        let resp = match self
            .client
            .request(Method::POST, "/fapi/v1/order", &params, true)
            .await
        {
            Ok(v) => v,
            Err(exc) => {
                if exc.code.is_some() {
                    return Err(exc);
                }
                self.client
                    .request(
                        Method::GET,
                        "/fapi/v1/order",
                        &[("symbol", self.sym.clone()), ("origClientOrderId", cid)],
                        true,
                    )
                    .await?
            }
        };

        let (oid, avg, exq) = self.wait_fill(resp).await?;
        let mut leg = Leg::new(
            ps.to_string(),
            side,
            avg,
            exq,
            exq * avg / (self.lev.max(1) as f64),
            oid,
        );

        let (decimals, closed_bars_cnt, prev_level, conf_sr, conf_vol, live_vol, cur_pct, eng_live_close) = {
            let e = self.eng.read().await;
            (
                e.price_decimals,
                e.closed_bars_count,
                e.prev_level,
                e.confirmed_sr,
                e.confirmed_vol_value,
                e.live_vol_value,
                e.cur_pct,
                e.live_close,
            )
        };
        leg.opened_bar = closed_bars_cnt;

        let strat = self.cfg.trail_strategy.as_str();
        let mode_hint: String;
        match strat {
            "stepped" => {
                let raw = calc_roi_px(&self.cfg, avg, self.cfg.step1_act_roi, side, None);
                leg.act_price = Some(quantize_f64(raw, &self.info.tick, RoundingStrategy::MidpointNearestEven));
                leg.cb_price_pct = ((self.cfg.step1_cb_roi / (self.lev.max(1) as f64)) * 10.0).round() / 10.0;
                leg.cb_price_pct = leg.cb_price_pct.clamp(0.1, 10.0);
                leg.trail_mode = "soft".into();
                mode_hint = format!("Step T1 +{}% ROI", self.cfg.step1_act_roi * 100.0);
            }
            "hybrid" => {
                let raw = calc_roi_px(&self.cfg, avg, self.cfg.hyb_tp_roi, side, Some(self.cfg.maker_fee));
                leg.act_price = Some(quantize_f64(raw, &self.info.tick, RoundingStrategy::MidpointNearestEven));
                leg.cb_price_pct = ((self.cfg.hyb_runner_cb_roi / (self.lev.max(1) as f64)) * 10.0).round() / 10.0;
                leg.cb_price_pct = leg.cb_price_pct.clamp(0.1, 10.0);
                leg.trail_mode = "soft".into();
                mode_hint = format!("Hyb TP1 +{}% ROI", self.cfg.hyb_tp_roi * 100.0);
            }
            "tp_runner" => {
                let tp1_val = if self.cfg.tp_runner_basis == "price" {
                    self.cfg.tp1_px_pct
                } else {
                    self.cfg.tp1_roi
                };
                let raw = calc_tp_runner_target_px(&self.cfg, avg, tp1_val, side);
                leg.act_price = Some(quantize_f64(raw, &self.info.tick, RoundingStrategy::MidpointNearestEven));
                leg.cb_price_pct = 0.0;
                leg.trail_mode = "soft".into();
                let unit = if self.cfg.tp_runner_basis == "price" { "Px" } else { "ROI" };
                mode_hint = format!("TP1 +{}% {}", tp1_val * 100.0, unit);
            }
            s if is_aq_strategy(s) => {
                let mut eng = self.eng.write().await;
                let is_str = if let Some(pct) = cur_pct {
                    let qa_tmp = eng.get_quant_analysis(Some(avg), side, Some(avg));
                    pct.abs() > (qa_tmp.p50 * 2.0)
                } else {
                    false
                };
                init_auto_quant_leg(&self.cfg, &self.info, &mut eng, &mut leg, is_str);
                let sl_hint = calc_net_roi(&self.cfg, leg.entry, leg.aq_sl_px.unwrap_or(avg), leg.side, None) * 100.0;
                let aq_lbl = if strat == "auto_quant_v2" { "AutoQuantV2" } else { "AutoQuant" };
                mode_hint = format!("{} WinMAE SL {:.0}% ROI", aq_lbl, sl_hint);
            }
            "follow_sr" => {
                let vol_v = conf_vol.or(live_vol).unwrap_or(0.0);
                let ref_eq = if prev_level.is_some_and(|pe| (side == 1 && pe < avg) || (side == -1 && pe > avg)) {
                    prev_level.unwrap()
                } else if vol_v > 0.0 {
                    conf_sr.unwrap_or(avg) - (side as f64) * vol_v
                } else {
                    avg * (1.0 - (side as f64) * 0.005)
                };
                let sl_px = calc_follow_sr_sl(&self.cfg, &self.info, side, ref_eq);
                leg.runner_sl_price = Some(sl_px);
                leg.act_price = None;
                leg.cb_price_pct = 0.0;
                leg.trail_mode = "soft".into();
                let sl_r = calc_net_roi(&self.cfg, avg, sl_px, side, None) * 100.0;
                mode_hint = format!("Follow Step SR (SL Awal {} / {:+.1}%)", fmt_price(decimals, Some(sl_px)), sl_r);
            }
            "sr_flip" => {
                leg.act_price = None;
                leg.cb_price_pct = 0.0;
                leg.trail_mode = "soft".into();
                mode_hint = format!("Pure S/R Hold (Cooldown Profit {}m)", self.cfg.sr_flip_cooldown_min);
            }
            "atr_wide" => {
                let eng = self.eng.read().await;
                init_atr_wide_leg(&self.cfg, &self.info, &eng, &mut leg);
                let sl_str = fmt_price(decimals, leg.sl_price);
                let act_str = fmt_price(decimals, leg.act_price);
                let ml_tag = if self.cfg.atr_ml_enabled {
                    format!("ML Top-{:.0}%", self.cfg.atr_ml_top_pct)
                } else {
                    "No-ML".into()
                };
                mode_hint = format!(
                    "ATR-Wide [{}] SL={} Act={} (Cb {:.1}x | Hold {})",
                    ml_tag, sl_str, act_str, self.cfg.atr_cb_mult, self.cfg.atr_max_hold_bars
                );
            }
            "atr_scalp" | "quant_v2" => {
                let eng = self.eng.read().await;
                init_atr_scalp_leg(&self.cfg, &self.info, &eng, &mut leg);
                let sl_str = fmt_price(decimals, leg.sl_price);
                let tp1_str = fmt_price(decimals, leg.tp1_price);
                let act_str = fmt_price(decimals, leg.act_price);
                let tag_lbl = if self.cfg.trail_strategy == "quant_v2" { "Quant V2" } else { "ATR-Scalp" };
                mode_hint = format!(
                    "{} TP1={:.0}%@{} SL={} Act={} (Cb {:.2}x)",
                    tag_lbl,
                    self.cfg.scalp_tp1_size * 100.0,
                    tp1_str,
                    sl_str,
                    act_str,
                    self.cfg.scalp_cb_mult
                );
            }
            "quantum_1m" => {
                let maybe_sig = self.inner.write().await.pending_q1m_sig.take();
                let sig = maybe_sig.unwrap_or(Q1mSignal {
                    side,
                    close_px: avg,
                    atr14_px: live_vol.filter(|&v| v > 0.0).unwrap_or(avg * 0.008),
                    atr14_bp: 80.0,
                    slope_atr: 0.0,
                    er60: 0.0,
                    d15: 0.0,
                    vw240_dist_atr: 0.0,
                    sl_mult: if side == 1 { self.cfg.q1m_long_sl_mult } else { self.cfg.q1m_short_sl_mult },
                    act_mult: if side == 1 { self.cfg.q1m_long_act_mult } else { self.cfg.q1m_short_act_mult },
                    cb_mult: if side == 1 { self.cfg.q1m_long_cb_mult } else { self.cfg.q1m_short_cb_mult },
                    max_hold_bars: if side == 1 { self.cfg.q1m_long_max_hold_bars } else { self.cfg.q1m_short_max_hold_bars },
                    capvp_mult: 1.0,
                });
                let eng = self.eng.read().await;
                init_quantum_1m_leg(&self.info, &eng, &sig, &mut leg);
                let sl_str = fmt_price(decimals, leg.sl_price);
                let act_str = fmt_price(decimals, leg.act_price);
                mode_hint = format!(
                    "Q1M-HFT [ATR {:.0}bp | Slope {:+.1} | d15 {:+.2} | CapVP {:.2}x] SL={} Act={} (Cb {:.1}x | MH {})",
                    sig.atr14_bp, sig.slope_atr, sig.d15, sig.capvp_mult, sl_str, act_str, sig.cb_mult, sig.max_hold_bars
                );
            }
            "fvg_er_quant" => {
                leg.act_price = None;
                leg.cb_price_pct = 0.0;
                leg.trail_mode = "soft".into();
                let mut inner = self.inner.write().await;
                let meta = inner.pending_fvg_meta.clone();
                let sig_name = meta.as_ref().map_or_else(|| "FVG_ER".into(), |m| m.signal.clone());
                let is_counter = meta.as_ref().is_some_and(|m| (m.dir == 1 || m.dir == -1) && side != m.dir);
                leg.fvg_entry_signal = if is_counter {
                    format!("{} (Hedge)", sig_name)
                } else {
                    sig_name.clone()
                };
                if !is_counter {
                    if let Some(fz) = meta.and_then(|m| m.fvg) {
                        leg.fvg_trigger_id = Some(fz.fvg_id);
                        leg.fvg_trigger_bot = Some(fz.bot);
                        leg.fvg_trigger_top = Some(fz.top);
                        inner.fvg_traded_ids.insert(fz.fvg_id);
                        if inner.fvg_traded_ids.len() > 200 {
                            let mut sorted_ids: Vec<u64> = inner.fvg_traded_ids.iter().copied().collect();
                            sorted_ids.sort_unstable();
                            inner.fvg_traded_ids = sorted_ids.into_iter().rev().take(100).collect();
                        }
                    }
                }
                let ex_lbl = if self.cfg.fvg_exit_mode == "fvg_cut_zone_or_sr" {
                    "FVG Cut/OppTP"
                } else {
                    "SR Reverse"
                };
                mode_hint = format!("FVG+ER [{}] ({})", sig_name, ex_lbl);
            }
            "classic" => {
                leg.act_price = Some(calc_act_price(&self.cfg, &self.info, avg, side));
                leg.cb_price_pct = calc_cb_price_pct(&self.cfg);
                mode_hint = format!("+{}% (Classic Price)", self.cfg.trail_act * 100.0);
            }
            _ => {
                leg.act_price = Some(calc_act_price(&self.cfg, &self.info, avg, side));
                leg.cb_price_pct = calc_cb_price_pct(&self.cfg);
                mode_hint = if self.cfg.trail_mode_type == "roi" {
                    format!("+{}% ROI", self.cfg.trail_act * 100.0)
                } else {
                    format!("+{}%", self.cfg.trail_act * 100.0)
                };
            }
        }

        if self.cfg.emergency_sl > 0.0 {
            let esl = avg * (1.0 - (side as f64) * self.cfg.emergency_sl);
            let q_esl = quantize_f64(esl, &self.info.tick, RoundingStrategy::MidpointNearestEven);
            leg.sl_price = Some(match leg.sl_price {
                Some(prev) => if side == 1 { prev.max(q_esl) } else { prev.min(q_esl) },
                None => q_esl,
            });
        }
        if is_scalp_family(&self.cfg.trail_strategy)
            && self.cfg.scalp_anti_destroyer
            && self.cfg.scalp_max_loss_roi_pct > 0.0
        {
            leg.sl_price = clamp_scalp_risk_sl(
                avg,
                side,
                leg.sl_price,
                self.lev,
                self.cfg.scalp_max_loss_roi_pct,
                &self.info.tick,
            );
        }
        {
            let inner = self.inner.read().await;
            if let Some(live) = self.exec_mark_price_from(&inner, eng_live_close, side, self.cfg.is_live) {
                if live > 0.0 {
                    leg.peak = if side == 1 { avg.max(live) } else { avg.min(live) };
                }
            }
        }
        leg.trail_active = leg
            .act_price
            .is_some_and(|ap| if side == 1 { leg.peak >= ap } else { leg.peak <= ap });

        let qty_str = quantize(exq, &self.info.step, RoundingStrategy::ToZero)
            .map(dstr)
            .unwrap_or_else(|_| format!("{}", exq));
        let tag = leg.tag(&self.cfg);
        let log_msg = format!(
            "{} {} MARKET {} @ {} | Act {} ({}) CB {}%",
            self.sym,
            tag,
            qty_str,
            fmt_price(decimals, Some(avg)),
            fmt_price(decimals, leg.act_price),
            mode_hint,
            leg.cb_price_pct
        );

        self.inner.write().await.legs.insert(ps.to_string(), leg.clone());
        self.push_log(
            log_msg,
            if side == 1 { "bright_green" } else { "bright_red" },
            "success",
        )
        .await;

        // Place Hybrid / TP1+TP2 Limit Orders
        if strat == "hybrid" {
            let half_qty = quantize_f64(leg.qty * 0.5, &self.info.step, RoundingStrategy::ToZero);
            let rem_qty = quantize_f64(leg.qty - half_qty, &self.info.step, RoundingStrategy::ToZero);
            let tp1_px = quantize_f64(
                calc_roi_px(&self.cfg, avg, self.cfg.hyb_tp_roi, side, Some(self.cfg.maker_fee)),
                &self.info.tick,
                RoundingStrategy::MidpointNearestEven,
            );
            let min_not = self.info.min_notional.max(5.0);
            let mut can_split_50 = half_qty >= self.info.min_qty
                && rem_qty >= self.info.min_qty
                && (half_qty * tp1_px) >= min_not
                && (rem_qty * avg) >= min_not;

            if can_split_50 {
                let lbl = format!("HYBRID 50% TP1 (+{}% Net ROI)", self.cfg.hyb_tp_roi * 100.0);
                if let Some(oid1) = self.place_tp_limit_order(&leg, tp1_px, half_qty, &lbl).await {
                    if let Some(l) = self.inner.write().await.legs.get_mut(ps) {
                        l.tp1_price = Some(tp1_px);
                        l.tp1_qty = half_qty;
                        l.tp1_oid = Some(oid1);
                    }
                } else {
                    can_split_50 = false;
                }
            }

            if !can_split_50 {
                let be_px = quantize_f64(
                    calc_roi_px(&self.cfg, avg, self.cfg.hyb_runner_be_roi, side, Some(self.cfg.taker_fee)),
                    &self.info.tick,
                    RoundingStrategy::MidpointNearestEven,
                );
                if let Some(l) = self.inner.write().await.legs.get_mut(ps) {
                    l.tp1_oid = None;
                    l.tp1_done = false;
                    l.is_full_runner = true;
                    l.trail_active = false;
                    l.runner_sl_price = None;
                }
                self.push_log(
                    format!(
                        "ℹ️ {} {} Berjalan sebagai 100% Full Runner (Lock BE @ {} setelah ROI +{}%).",
                        self.sym, tag, fmt_price(decimals, Some(be_px)), self.cfg.hyb_runner_be_roi * 100.0
                    ),
                    "yellow",
                    "info",
                )
                .await;
            }
        } else if strat == "tp_runner" {
            let is_px = self.cfg.tp_runner_basis == "price";
            let tp1_val = if is_px { self.cfg.tp1_px_pct } else { self.cfg.tp1_roi };
            let tp2_val = if is_px { self.cfg.tp2_px_pct } else { self.cfg.tp2_roi };
            let be_val = if is_px { self.cfg.tp_be_px_pct } else { self.cfg.tp_be_roi };
            let unit_lbl = if is_px { "Harga" } else { "Net ROI" };

            let tp1_px = quantize_f64(
                calc_tp_runner_target_px(&self.cfg, avg, tp1_val, side),
                &self.info.tick,
                RoundingStrategy::MidpointNearestEven,
            );
            let tp2_px = quantize_f64(
                calc_tp_runner_target_px(&self.cfg, avg, tp2_val, side),
                &self.info.tick,
                RoundingStrategy::MidpointNearestEven,
            );
            let min_not = self.info.min_notional.max(5.0);
            let q1 = quantize_f64(leg.qty * self.cfg.tp1_size, &self.info.step, RoundingStrategy::ToZero);
            let q2_raw = quantize_f64(leg.qty * self.cfg.tp2_size, &self.info.step, RoundingStrategy::ToZero);
            let q2 = quantize_f64(
                q2_raw.min(leg.qty - q1).max(0.0),
                &self.info.step,
                RoundingStrategy::ToZero,
            );
            let rem = quantize_f64((leg.qty - q1 - q2).max(0.0), &self.info.step, RoundingStrategy::ToZero);

            let q1_ok = q1 >= self.info.min_qty && (q1 * tp1_px) >= min_not;
            let q2_ok = q2 >= self.info.min_qty && (q2 * tp2_px) >= min_not;
            let rem_after_1 = quantize_f64((leg.qty - q1).max(0.0), &self.info.step, RoundingStrategy::ToZero);
            let rem_ok = rem == 0.0 || (rem >= self.info.min_qty && (rem * avg) >= min_not);
            let rem1_ok = rem_after_1 == 0.0 || (rem_after_1 >= self.info.min_qty && (rem_after_1 * avg) >= min_not);

            if let Some(l) = self.inner.write().await.legs.get_mut(ps) {
                l.tp1_price = Some(tp1_px);
                l.tp2_price = Some(tp2_px);
            }

            let mut placed_tp1 = false;
            if q1_ok && ((q2_ok && rem_ok) || (!q2_ok && rem1_ok)) {
                let lbl1 = format!("TP1 {}% (+{}% {})", self.cfg.tp1_size * 100.0, tp1_val * 100.0, unit_lbl);
                if let Some(oid1) = self.place_tp_limit_order(&leg, tp1_px, q1, &lbl1).await {
                    if let Some(l) = self.inner.write().await.legs.get_mut(ps) {
                        l.tp1_qty = q1;
                        l.tp1_oid = Some(oid1);
                    }
                    placed_tp1 = true;
                }
            }
            if placed_tp1 && q2_ok && rem_ok {
                let lbl2 = format!("TP2 {}% (+{}% {})", self.cfg.tp2_size * 100.0, tp2_val * 100.0, unit_lbl);
                if let Some(oid2) = self.place_tp_limit_order(&leg, tp2_px, q2, &lbl2).await {
                    if let Some(l) = self.inner.write().await.legs.get_mut(ps) {
                        l.tp2_qty = q2;
                        l.tp2_oid = Some(oid2);
                    }
                }
            }
            if !placed_tp1 {
                let be_px = quantize_f64(
                    calc_tp_runner_be_px(&self.cfg, avg, be_val, side),
                    &self.info.tick,
                    RoundingStrategy::MidpointNearestEven,
                );
                if let Some(l) = self.inner.write().await.legs.get_mut(ps) {
                    l.is_full_runner = true;
                }
                self.push_log(
                    format!(
                        "ℹ️ {} {} Porsi split di bawah minimum bursa -> Full Runner (TP1 trigger @ {}, BE Next Bar @ {}).",
                        self.sym,
                        tag,
                        fmt_price(decimals, Some(tp1_px)),
                        fmt_price(decimals, Some(be_px))
                    ),
                    "yellow",
                    "info",
                )
                .await;
            }
        } else if is_scalp_family(strat) {
            let tp1_px_opt = self.inner.read().await.legs.get(ps).and_then(|l| l.tp1_price);
            if let Some(tp1_px) = tp1_px_opt {
                let min_not = self.info.min_notional.max(5.0);
                let q1 = quantize_f64(leg.qty * self.cfg.scalp_tp1_size, &self.info.step, RoundingStrategy::ToZero);
                let rem = quantize_f64((leg.qty - q1).max(0.0), &self.info.step, RoundingStrategy::ToZero);
                let can_split = q1 >= self.info.min_qty
                    && (q1 * tp1_px) >= min_not
                    && (rem == 0.0 || (rem >= self.info.min_qty && (rem * avg) >= min_not));
                let mut placed = false;
                if can_split {
                    let lbl = format!("ATR-SCALP TP1 ({:.0}% @ {:.2}x)", self.cfg.scalp_tp1_size * 100.0, self.cfg.scalp_tp1_mult);
                    if let Some(oid1) = self.place_tp_limit_order(&leg, tp1_px, q1, &lbl).await {
                        if let Some(l) = self.inner.write().await.legs.get_mut(ps) {
                            l.tp1_qty = q1;
                            l.tp1_oid = Some(oid1);
                        }
                        placed = true;
                    }
                }
                if !placed {
                    if let Some(l) = self.inner.write().await.legs.get_mut(ps) {
                        l.is_full_runner = true;
                    }
                    self.push_log(
                        format!(
                            "ℹ️ {} {} Porsi split ATR-Scalp di bawah min bursa -> Full Runner (TP1 BE trigger @ {})",
                            self.sym, tag, fmt_price(decimals, Some(tp1_px))
                        ),
                        "yellow",
                        "info",
                    )
                    .await;
                }
            }
        }

        self.place_protection(ps, true).await;
        Ok(())
    }

    async fn place_tp_limit_order(&self, leg: &Leg, px: f64, qty: f64, tp_label: &str) -> Option<i64> {
        let decimals = self.eng.read().await.price_decimals;
        let px_str = quantize(px, &self.info.tick, RoundingStrategy::MidpointNearestEven)
            .map(dstr)
            .unwrap_or_else(|_| format!("{}", px));
        let q_str = quantize(qty, &self.info.step, RoundingStrategy::ToZero)
            .map(dstr)
            .unwrap_or_else(|_| format!("{}", qty));

        let mut params = vec![
            ("symbol", self.sym.clone()),
            ("side", if leg.side == 1 { "SELL" } else { "BUY" }.to_string()),
            ("type", "LIMIT".to_string()),
            ("timeInForce", "GTC".to_string()),
            ("price", px_str),
            ("quantity", q_str.clone()),
            ("newOrderRespType", "RESULT".to_string()),
        ];
        if self.cfg.hedge || self.cfg.dual_mode {
            params.push(("positionSide", leg.ps.clone()));
        } else {
            params.push(("reduceOnly", "true".to_string()));
        }

        match self.client.request(Method::POST, "/fapi/v1/order", &params, true).await {
            Ok(resp) => {
                let oid = parse_val_i64(resp.get("orderId"));
                self.push_log(
                    format!(
                        "🎯 {} {} {} Limit @ {} | Qty: {} (ID: {:?})",
                        self.sym,
                        leg.tag(&self.cfg),
                        tp_label,
                        fmt_price(decimals, Some(px)),
                        q_str,
                        oid
                    ),
                    "cyan",
                    "info",
                )
                .await;
                oid
            }
            Err(exc) => {
                self.push_log(
                    format!(
                        "⚠️ {} {} Gagal pasang Limit {}: {}",
                        self.sym,
                        leg.tag(&self.cfg),
                        tp_label,
                        exc.msg
                    ),
                    "yellow",
                    "warning",
                )
                .await;
                None
            }
        }
    }

    async fn order_trades(&self, oid: i64) -> Result<Vec<Value>, BinanceError> {
        let data = self
            .client
            .request(
                Method::GET,
                "/fapi/v1/userTrades",
                &[("symbol", self.sym.clone()), ("orderId", oid.to_string())],
                true,
            )
            .await?;
        Ok(data.as_array().cloned().unwrap_or_default())
    }

    async fn record_order_fills(&self, ps: &str, oid: i64) {
        if let Ok(trs) = self.order_trades(oid).await {
            if !trs.is_empty() {
                if let Some(leg) = self.inner.write().await.legs.get_mut(ps) {
                    leg.limit_exit_trades.extend(trs);
                }
            }
        }
    }

    async fn verify_tp_order(self: &Arc<Self>, ps: &str, idx: u8) {
        let (oid, done, verifying) = {
            let mut inner = self.inner.write().await;
            let Some(leg) = inner.legs.get_mut(ps) else {
                return;
            };
            let ver = if idx == 1 { leg.tp1_verifying } else { leg.tp2_verifying };
            let oid = if idx == 1 { leg.tp1_oid } else { leg.tp2_oid };
            let done = if idx == 1 { leg.tp1_done } else { leg.tp2_done };
            if ver || done || oid.is_none() {
                return;
            }
            if idx == 1 {
                leg.tp1_verifying = true;
            } else {
                leg.tp2_verifying = true;
            }
            (oid.unwrap(), done, ver)
        };
        let _ = (done, verifying);

        let res = self
            .client
            .request(
                Method::GET,
                "/fapi/v1/order",
                &[("symbol", self.sym.clone()), ("orderId", oid.to_string())],
                true,
            )
            .await;

        if let Ok(resp) = res {
            let status = resp.get("status").and_then(|v| v.as_str()).unwrap_or("");
            if status == "FILLED" {
                let (cur_bar_open, decimals) = {
                    let e = self.eng.read().await;
                    (e.candle_open_time, e.price_decimals)
                };
                let (planned_q, target_px) = {
                    let inner = self.inner.read().await;
                    if let Some(l) = inner.legs.get(ps) {
                        if (idx == 1 && l.tp1_done) || (idx == 2 && l.tp2_done) {
                            (0.0, None)
                        } else if idx == 1 {
                            (l.tp1_qty, l.tp1_price)
                        } else {
                            (l.tp2_qty, l.tp2_price)
                        }
                    } else {
                        (0.0, None)
                    }
                };
                if target_px.is_some() || planned_q > 0.0 {
                    let ex_q = {
                        let v = parse_val_f64(resp.get("executedQty"));
                        if v > 0.0 { v } else { planned_q }
                    };
                    let avg_p = {
                        let v = parse_val_f64(resp.get("avgPrice"));
                        if v > 0.0 { v } else { target_px.unwrap_or(0.0) }
                    };
                    self.record_order_fills(ps, oid).await;

                    let (rem_qty_after, log_opt, tag_str) = {
                        let mut inner = self.inner.write().await;
                        if let Some(leg) = inner.legs.get_mut(ps) {
                            if idx == 1 {
                                leg.tp1_done = true;
                                leg.tp1_filled_qty = ex_q;
                                leg.tp1_bar_open_time = Some(cur_bar_open);
                            } else {
                                leg.tp2_done = true;
                                leg.tp2_filled_qty = ex_q;
                            }
                            let tot_tp = leg.tp1_filled_qty + leg.tp2_filled_qty;
                            let base_q = if leg.init_qty > 0.0 { leg.init_qty } else { leg.qty };
                            leg.qty = quantize_f64((base_q - tot_tp).max(0.0), &self.info.step, RoundingStrategy::ToZero);
                            leg.margin = if leg.init_qty > 0.0 {
                                leg.init_margin * (leg.qty / leg.init_qty)
                            } else {
                                0.0
                            };
                            leg.trail_active = true;
                            let tg = leg.tag(&self.cfg);
                            let ex_str = dstr(quantize(ex_q, &self.info.step, RoundingStrategy::ToZero).unwrap_or_default());
                            let rem_str = dstr(quantize(leg.qty, &self.info.step, RoundingStrategy::ToZero).unwrap_or_default());
                            let msg = if idx == 1 {
                                let be_px = if self.cfg.trail_strategy == "tp_runner" {
                                    let be_v = if self.cfg.tp_runner_basis == "price" {
                                        self.cfg.tp_be_px_pct
                                    } else {
                                        self.cfg.tp_be_roi
                                    };
                                    calc_tp_runner_be_px(&self.cfg, leg.entry, be_v, leg.side)
                                } else if is_scalp_family(&self.cfg.trail_strategy) {
                                    if leg.side == 1 { leg.entry * 1.0012 } else { leg.entry * 0.9988 }
                                } else {
                                    calc_roi_px(&self.cfg, leg.entry, self.cfg.hyb_runner_be_roi, leg.side, Some(self.cfg.taker_fee))
                                };
                                let q_be = quantize_f64(be_px, &self.info.tick, RoundingStrategy::MidpointNearestEven);
                                leg.runner_sl_price = Some(q_be);
                                let be_note = if self.cfg.trail_strategy == "tp_runner" {
                                    format!("BE Next Bar @ {}", fmt_price(decimals, Some(q_be)))
                                } else {
                                    format!("Lock BE @ {}", fmt_price(decimals, Some(q_be)))
                                };
                                format!(
                                    "★ {} {} TP1 FILLED ({}) @ {}! Sisa {} ({})",
                                    self.sym, tg, ex_str, fmt_price(decimals, Some(avg_p)), rem_str, be_note
                                )
                            } else {
                                format!(
                                    "★★ {} {} TP2 FILLED ({}) @ {}! Sisa Runner {}",
                                    self.sym, tg, ex_str, fmt_price(decimals, Some(avg_p)), rem_str
                                )
                            };
                            (leg.qty, Some(msg), tg)
                        } else {
                            (1.0, None, String::new())
                        }
                    };

                    if let Some(m) = log_opt {
                        self.push_log(m, "bright_green", "success").await;
                    }

                    if rem_qty_after <= 0.0 {
                        let mut still_open = false;
                        if let Ok(pos_chk) = self.client.fetch_positions().await {
                            if let Some(p_now) = pos_chk.get(&(self.sym.clone(), ps.to_string())) {
                                let amt_now = p_now.amt.abs();
                                if amt_now > 0.0 {
                                    still_open = true;
                                    if let Some(leg) = self.inner.write().await.legs.get_mut(ps) {
                                        leg.qty = amt_now;
                                        if leg.init_qty > 0.0 {
                                            leg.margin = leg.init_margin * (amt_now / leg.init_qty);
                                        }
                                    }
                                    self.push_log(
                                        format!(
                                            "⚠️ {} {} TP{} FILLED tapi posisi masih ada di bursa ({}), lanjut pantau runner.",
                                            self.sym, tag_str, idx, amt_now
                                        ),
                                        "yellow",
                                        "warning",
                                    )
                                    .await;
                                }
                            }
                        }
                        if !still_open {
                            self.cancel_pending_tps(ps).await;
                            let detached = self.inner.write().await.legs.remove(ps);
                            if let Some(dl) = detached {
                                let full_lbl = if idx == 2 { "TP2 Full" } else { "TP1 Full" }.to_string();
                                let this = Arc::clone(self);
                                tokio::spawn(async move {
                                    this.finalize_leg(dl, Some(oid), Some(full_lbl)).await;
                                });
                            }
                        }
                    }
                }
            }
        }

        if let Some(leg) = self.inner.write().await.legs.get_mut(ps) {
            if idx == 1 {
                leg.tp1_verifying = false;
            } else {
                leg.tp2_verifying = false;
            }
        }
    }

    async fn place_protection(self: &Arc<Self>, ps: &str, allow_close: bool) {
        let Some(leg_snap) = self.inner.read().await.legs.get(ps).cloned() else {
            return;
        };
        let close_side = if leg_snap.side == 1 { "SELL" } else { "BUY" };
        let mut base = vec![
            ("algoType", "CONDITIONAL".to_string()),
            ("symbol", self.sym.clone()),
            ("side", close_side.to_string()),
            ("workingType", "CONTRACT_PRICE".to_string()),
        ];
        if (self.cfg.hedge || self.cfg.dual_mode) && (ps == "LONG" || ps == "SHORT") {
            base.push(("positionSide", ps.to_string()));
        }

        if let Some(sl_px) = leg_snap.sl_price {
            let sl_str = quantize(sl_px, &self.info.tick, RoundingStrategy::MidpointNearestEven)
                .map(dstr)
                .unwrap_or_else(|_| format!("{}", sl_px));
            let mut ok = false;
            for _ in 0..3 {
                let mut req_p = base.clone();
                req_p.push(("type", "STOP_MARKET".into()));
                req_p.push(("triggerPrice", sl_str.clone()));
                req_p.push(("closePosition", "true".into()));
                match self.client.request(Method::POST, "/fapi/v1/algoOrder", &req_p, true).await {
                    Ok(r) => {
                        if let Some(aid) = parse_val_i64(r.get("algoId")) {
                            if let Some(l) = self.inner.write().await.legs.get_mut(ps) {
                                l.sl_algo = Some(aid);
                            }
                        }
                        ok = true;
                        break;
                    }
                    Err(e) if e.code == Some(-2021) => break,
                    Err(_) => tokio::time::sleep(std::time::Duration::from_millis(300)).await,
                }
            }
            if !ok {
                if allow_close {
                    self.push_log(
                        format!("{} SL darurat gagal dipasang -> tutup market", self.sym),
                        "bright_red",
                        "error",
                    )
                    .await;
                    self.close_leg(ps, "emergency", None).await;
                } else {
                    self.push_log(
                        format!("{} SL darurat gagal dipasang ulang", self.sym),
                        "bright_red",
                        "error",
                    )
                    .await;
                }
                return;
            }
        }

        let strat = self.cfg.trail_strategy.as_str();
        if is_aq_strategy(strat)
            || matches!(
                strat,
                "stepped" | "hybrid" | "tp_runner" | "follow_sr" | "sr_flip" | "fvg_er_quant" | "atr_wide" | "atr_scalp" | "quant_v2" | "quantum_1m"
            )
            || self.cfg.trail_exec_mode == "smart_limit"
        {
            if let Some(l) = self.inner.write().await.legs.get_mut(ps) {
                l.trail_mode = "soft".into();
            }
            return;
        }

        let qty_str = quantize(leg_snap.qty, &self.info.step, RoundingStrategy::ToZero)
            .map(dstr)
            .unwrap_or_else(|_| format!("{}", leg_snap.qty));
        let cb_str = format!("{:.1}", leg_snap.cb_price_pct);
        let mut params = base;
        params.push(("type", "TRAILING_STOP_MARKET".into()));
        params.push(("quantity", qty_str));
        params.push(("callbackRate", cb_str));
        if !(self.cfg.hedge || self.cfg.dual_mode) {
            params.push(("reduceOnly", "true".into()));
        }

        let mut with_act = params.clone();
        if let Some(ap) = leg_snap.act_price {
            let ap_str = quantize(ap, &self.info.tick, RoundingStrategy::MidpointNearestEven)
                .map(dstr)
                .unwrap_or_else(|_| format!("{}", ap));
            with_act.push(("activatePrice", ap_str));
        }

        let mut placed = false;
        match self.client.request(Method::POST, "/fapi/v1/algoOrder", &with_act, true).await {
            Ok(r) => {
                if let Some(aid) = parse_val_i64(r.get("algoId")) {
                    if let Some(l) = self.inner.write().await.legs.get_mut(ps) {
                        l.trail_algo = Some(aid);
                    }
                }
                placed = true;
            }
            Err(e) if e.code == Some(-2021) => {
                if let Ok(r) = self.client.request(Method::POST, "/fapi/v1/algoOrder", &params, true).await {
                    if let Some(aid) = parse_val_i64(r.get("algoId")) {
                        if let Some(l) = self.inner.write().await.legs.get_mut(ps) {
                            l.trail_algo = Some(aid);
                        }
                    }
                    placed = true;
                }
            }
            Err(_) => {}
        }

        if !placed {
            if let Some(l) = self.inner.write().await.legs.get_mut(ps) {
                l.trail_mode = "soft".into();
            }
            self.push_log(
                format!(
                    "{} {} trailing native gagal -> trailing software aktif",
                    self.sym,
                    leg_snap.tag(&self.cfg)
                ),
                "yellow",
                "warning",
            )
            .await;
        }
    }

    async fn cancel_algos_for(&self, trail_algo: Option<i64>, sl_algo: Option<i64>) {
        for aid in [trail_algo, sl_algo].into_iter().flatten() {
            let _ = self
                .client
                .request(Method::DELETE, "/fapi/v1/algoOrder", &[("algoId", aid.to_string())], true)
                .await;
        }
    }

    async fn leg_amt(&self, ps: &str) -> Result<f64, BinanceError> {
        let pos = self.client.fetch_positions().await?;
        Ok(pos.get(&(self.sym.clone(), ps.to_string())).map_or(0.0, |p| p.amt.abs()))
    }

    async fn get_best_limit_close_price(&self, leg: &Leg, lock_price: Option<f64>) -> (f64, bool) {
        let eng_live_close = self.eng.read().await.live_close;
        let fallback = {
            let inner = self.inner.read().await;
            self.exec_mark_price_from(&inner, eng_live_close, leg.side, true)
                .unwrap_or(leg.entry)
        };
        let mut raw_px = fallback;
        if let Ok(book) = self
            .client
            .request(Method::GET, "/fapi/v1/ticker/bookTicker", &[("symbol", self.sym.clone())], false)
            .await
        {
            let px = if leg.side == 1 {
                parse_val_f64(book.get("askPrice"))
            } else {
                parse_val_f64(book.get("bidPrice"))
            };
            if px > 0.0 {
                raw_px = px;
            }
        }

        let mut limit_px = quantize_f64(raw_px, &self.info.tick, RoundingStrategy::MidpointNearestEven);
        let mut floor_clamped = false;
        if let Some(lp) = lock_price.filter(|&p| p > 0.0) {
            if leg.side == 1 {
                let lock_px = quantize_f64(lp, &self.info.tick, RoundingStrategy::AwayFromZero);
                if limit_px < lock_px {
                    limit_px = lock_px;
                    floor_clamped = true;
                }
            } else {
                let lock_px = quantize_f64(lp, &self.info.tick, RoundingStrategy::ToZero);
                if limit_px > lock_px {
                    limit_px = lock_px;
                    floor_clamped = true;
                }
            }
        }
        (limit_px, floor_clamped)
    }

    async fn cancel_limit_exit(&self, ps: &str) -> (f64, bool) {
        let oid = {
            let inner = self.inner.read().await;
            inner.legs.get(ps).and_then(|l| l.limit_exit_oid)
        };
        let Some(oid) = oid else {
            return (0.0, false);
        };
        let _ = self
            .client
            .request(
                Method::DELETE,
                "/fapi/v1/order",
                &[("symbol", self.sym.clone()), ("orderId", oid.to_string())],
                true,
            )
            .await;
        let mut executed_qty = 0.0;
        let mut fully_filled = false;
        if let Ok(info) = self
            .client
            .request(
                Method::GET,
                "/fapi/v1/order",
                &[("symbol", self.sym.clone()), ("orderId", oid.to_string())],
                true,
            )
            .await
        {
            executed_qty = parse_val_f64(info.get("executedQty"));
            fully_filled = info.get("status").and_then(|v| v.as_str()) == Some("FILLED");
        }
        if executed_qty > 0.0 {
            self.record_order_fills(ps, oid).await;
        }
        if let Some(l) = self.inner.write().await.legs.get_mut(ps) {
            l.limit_exit_oid = None;
        }
        (executed_qty, fully_filled)
    }

    async fn cancel_pending_tps(&self, ps: &str) {
        for idx in [1_u8, 2_u8] {
            let (oid, tag) = {
                let mut inner = self.inner.write().await;
                let Some(leg) = inner.legs.get_mut(ps) else {
                    return;
                };
                let o = if idx == 1 { leg.tp1_oid.take() } else { leg.tp2_oid.take() };
                (o, leg.tag(&self.cfg))
            };
            let Some(oid) = oid else {
                continue;
            };
            if let Ok(chk) = self
                .client
                .request(
                    Method::GET,
                    "/fapi/v1/order",
                    &[("symbol", self.sym.clone()), ("orderId", oid.to_string())],
                    true,
                )
                .await
            {
                if parse_val_f64(chk.get("executedQty")) > 0.0 {
                    self.record_order_fills(ps, oid).await;
                }
                let st = chk.get("status").and_then(|v| v.as_str()).unwrap_or("");
                if !matches!(st, "FILLED" | "CANCELED" | "EXPIRED" | "REJECTED") {
                    if self
                        .client
                        .request(
                            Method::DELETE,
                            "/fapi/v1/order",
                            &[("symbol", self.sym.clone()), ("orderId", oid.to_string())],
                            true,
                        )
                        .await
                        .is_ok()
                    {
                        self.push_log(
                            format!("🧹 {} {} Order Limit TP{} (ID: {}) dibatalkan.", self.sym, tag, idx, oid),
                            "yellow",
                            "info",
                        )
                        .await;
                    }
                }
            } else {
                let _ = self
                    .client
                    .request(
                        Method::DELETE,
                        "/fapi/v1/order",
                        &[("symbol", self.sym.clone()), ("orderId", oid.to_string())],
                        true,
                    )
                    .await;
            }
        }
    }

    async fn funding_rate_pct_for_reason(&self) -> f64 {
        let (fe, off) = {
            let c = self.ctx.read().await;
            (c.funding.get(&self.sym).cloned(), c.server_offset_ms)
        };
        get_funding_snapshot(&self.cfg, fe.as_ref(), 0, off).rate_pct
    }

    pub async fn close_leg(self: &Arc<Self>, ps: &str, why: &str, lock_price: Option<f64>) -> bool {
        let already_closing = {
            let mut inner = self.inner.write().await;
            let Some(leg) = inner.legs.get_mut(ps) else {
                return true;
            };
            if leg.in_close_routine {
                if matches!(
                    why,
                    "next" | "next_same" | "live_sl" | "emergency" | "emergency_ui" | "stop" | "funding_protect"
                ) {
                    leg.abort_limit_wait = true;
                }
                return true;
            }
            leg.in_close_routine = true;
            leg.closing = true;
            leg.abort_limit_wait = false;
            false
        };
        if already_closing {
            return true;
        }

        if why == "live_sl" && self.cfg.trail_strategy == "sr_flip" {
            let (eng_live, snap_opt) = (
                self.eng.read().await.live_close,
                self.inner.read().await.legs.get(ps).cloned(),
            );
            if let Some(leg_s) = snap_opt {
                let px = {
                    let inner = self.inner.read().await;
                    self.exec_mark_price_from(&inner, eng_live, leg_s.side, true)
                        .unwrap_or(leg_s.entry)
                };
                self.sr_flip_on_close(&[leg_s], px, true).await;
            }
        }

        let (trail_a, sl_a) = {
            let inner = self.inner.read().await;
            inner
                .legs
                .get(ps)
                .map_or((None, None), |l| (l.trail_algo, l.sl_algo))
        };
        self.cancel_algos_for(trail_a, sl_a).await;
        self.cancel_pending_tps(ps).await;

        let mut leg_qty = self.inner.read().await.legs.get(ps).map_or(0.0, |l| l.qty);
        if leg_qty <= 0.0 {
            if let Ok(amt) = self.leg_amt(ps).await {
                leg_qty = amt;
                if let Some(l) = self.inner.write().await.legs.get_mut(ps) {
                    l.qty = amt;
                }
            }
        }
        if leg_qty <= 0.0 {
            let frp = self.funding_rate_pct_for_reason().await;
            if let Some(dl) = self.inner.write().await.legs.remove(ps) {
                let rsn = format_close_reason(&self.cfg, &dl, why, "", frp);
                let this = Arc::clone(self);
                tokio::spawn(async move {
                    this.finalize_leg(dl, None, Some(rsn)).await;
                });
            }
            return true;
        }

        let leg_snap = match self.inner.read().await.legs.get(ps).cloned() {
            Some(l) => l,
            None => return true,
        };
        let close_side = if leg_snap.side == 1 { "SELL" } else { "BUY" };
        let mut qty = quantize_f64(leg_qty, &self.info.step, RoundingStrategy::ToZero);
        let mut pre_filled_oid: Option<i64> = None;

        if let Some(pre_oid) = leg_snap.limit_exit_oid {
            let (ex_q, full_f) = self.cancel_limit_exit(ps).await;
            if full_f {
                if let Some(dl) = self.inner.write().await.legs.remove(ps) {
                    let lbl = dl.limit_exit_reason.clone().unwrap_or_else(|| why.to_string());
                    let this = Arc::clone(self);
                    tokio::spawn(async move {
                        this.finalize_leg(dl, Some(pre_oid), Some(format!("{} (Pure Limit)", lbl)))
                            .await;
                    });
                }
                return true;
            }
            if ex_q > 0.0 {
                pre_filled_oid = Some(pre_oid);
                qty = quantize_f64((qty - ex_q).max(0.0), &self.info.step, RoundingStrategy::ToZero);
                if qty <= 0.0 {
                    if let Some(dl) = self.inner.write().await.legs.remove(ps) {
                        let lbl = dl.limit_exit_reason.clone().unwrap_or_else(|| why.to_string());
                        let this = Arc::clone(self);
                        tokio::spawn(async move {
                            this.finalize_leg(dl, Some(pre_oid), Some(format!("{} (Pure Limit)", lbl)))
                                .await;
                        });
                    }
                    return true;
                }
            }
        }

        // Smart Limit trailing exit
        let is_trail_exit = matches!(
            why,
            "trail" | "atr_wide_trail" | "hyb_runner" | "tp_be" | "aq_floor" | "aq_flow"
        ) || why.starts_with("StepTrail");
        let timeout_sec = self.cfg.trail_limit_timeout_sec;
        let mut exit_suffix = "";
        let decimals = self.eng.read().await.price_decimals;
        let frp = self.funding_rate_pct_for_reason().await;

        if is_trail_exit && self.cfg.trail_exec_mode == "smart_limit" && qty > 0.0 {
            let eff_lock = lock_price.or(leg_snap.trail_lock_price);
            let (limit_px, floor_clamped) = self.get_best_limit_close_price(&leg_snap, eff_lock).await;
            let floor_tag = if floor_clamped && eff_lock.is_some() {
                format!(" 🔒(FloorLock @ {})", fmt_price(decimals, eff_lock))
            } else {
                String::new()
            };
            let lim_px_str = quantize(limit_px, &self.info.tick, RoundingStrategy::MidpointNearestEven)
                .map(dstr)
                .unwrap_or_else(|_| format!("{}", limit_px));
            let lim_q_str = quantize(qty, &self.info.step, RoundingStrategy::ToZero)
                .map(dstr)
                .unwrap_or_else(|_| format!("{}", qty));

            let mut lim_params = vec![
                ("symbol", self.sym.clone()),
                ("side", close_side.to_string()),
                ("type", "LIMIT".to_string()),
                ("timeInForce", "GTC".to_string()),
                ("price", lim_px_str),
                ("quantity", lim_q_str.clone()),
                ("newOrderRespType", "RESULT".to_string()),
            ];
            if self.cfg.dual_mode || self.cfg.hedge {
                lim_params.push(("positionSide", ps.to_string()));
            } else {
                lim_params.push(("reduceOnly", "true".to_string()));
            }

            let lim_resp = match self
                .client
                .request(Method::POST, "/fapi/v1/order", &lim_params, true)
                .await
            {
                Ok(v) => Some(v),
                Err(exc) => {
                    let flat = self.leg_amt(ps).await.is_ok_and(|a| a == 0.0);
                    if flat {
                        if let Some(dl) = self.inner.write().await.legs.remove(ps) {
                            let this = Arc::clone(self);
                            tokio::spawn(async move {
                                this.finalize_leg(dl, pre_filled_oid, None).await;
                            });
                        }
                        return true;
                    }
                    self.push_log(
                        format!(
                            "⚠️ {} {} Smart Limit ditolak ({}) -> fallback Market",
                            self.sym,
                            leg_snap.tag(&self.cfg),
                            exc.msg
                        ),
                        "yellow",
                        "warning",
                    )
                    .await;
                    None
                }
            };

            if let Some(resp_val) = lim_resp {
                if let Some(lim_oid) = parse_val_i64(resp_val.get("orderId")) {
                    if resp_val.get("status").and_then(|v| v.as_str()) == Some("FILLED") {
                        self.record_order_fills(ps, lim_oid).await;
                        if let Some(dl) = self.inner.write().await.legs.remove(ps) {
                            let lbl_mode = if timeout_sec <= 0.0 { " (Pure Limit)" } else { " (Limit)" };
                            let rsn = format_close_reason(&self.cfg, &dl, why, lbl_mode, frp);
                            let this = Arc::clone(self);
                            tokio::spawn(async move {
                                this.finalize_leg(dl, Some(lim_oid), Some(rsn)).await;
                            });
                        }
                        return true;
                    }

                    if let Some(l) = self.inner.write().await.legs.get_mut(ps) {
                        l.limit_exit_oid = Some(lim_oid);
                        l.limit_exit_price = Some(limit_px);
                        l.limit_exit_reason = Some(why.to_string());
                        l.limit_exit_placed_at_ms = now_ms();
                    }

                    if timeout_sec <= 0.0 {
                        self.push_log(
                            format!(
                                "🎯 {} {} PURE LIMIT EXIT dipasang @ {}{} | Qty: {} (ID: {})",
                                self.sym,
                                leg_snap.tag(&self.cfg),
                                fmt_price(decimals, Some(limit_px)),
                                floor_tag,
                                lim_q_str,
                                lim_oid
                            ),
                            "cyan",
                            "info",
                        )
                        .await;
                        if let Some(l) = self.inner.write().await.legs.get_mut(ps) {
                            l.in_close_routine = false;
                            l.closing = false;
                        }
                        return true;
                    }

                    self.push_log(
                        format!(
                            "⏳ {} {} SMART LIMIT @ {}{} | Qty: {} (tunggu {}s)...",
                            self.sym,
                            leg_snap.tag(&self.cfg),
                            fmt_price(decimals, Some(limit_px)),
                            floor_tag,
                            lim_q_str,
                            timeout_sec
                        ),
                        "cyan",
                        "info",
                    )
                    .await;

                    let deadline_ms = now_ms() + ((timeout_sec * 1000.0) as i64);
                    while now_ms() < deadline_ms {
                        let aborted = self
                            .inner
                            .read()
                            .await
                            .legs
                            .get(ps)
                            .is_some_and(|l| l.abort_limit_wait);
                        if aborted {
                            break;
                        }
                        let rem_ms = (deadline_ms - now_ms()).clamp(50, 250) as u64;
                        tokio::time::sleep(std::time::Duration::from_millis(rem_ms)).await;
                        if let Ok(chk) = self
                            .client
                            .request(
                                Method::GET,
                                "/fapi/v1/order",
                                &[("symbol", self.sym.clone()), ("orderId", lim_oid.to_string())],
                                true,
                            )
                            .await
                        {
                            if chk.get("status").and_then(|v| v.as_str()) == Some("FILLED") {
                                self.record_order_fills(ps, lim_oid).await;
                                if let Some(mut dl) = self.inner.write().await.legs.remove(ps) {
                                    dl.limit_exit_oid = None;
                                    let rsn = format_close_reason(&self.cfg, &dl, why, " (Limit)", frp);
                                    let this = Arc::clone(self);
                                    tokio::spawn(async move {
                                        this.finalize_leg(dl, Some(lim_oid), Some(rsn)).await;
                                    });
                                }
                                return true;
                            }
                        }
                    }

                    let (ex_q, full_f) = self.cancel_limit_exit(ps).await;
                    if full_f {
                        if let Some(dl) = self.inner.write().await.legs.remove(ps) {
                            let rsn = format_close_reason(&self.cfg, &dl, why, " (Limit)", frp);
                            let this = Arc::clone(self);
                            tokio::spawn(async move {
                                this.finalize_leg(dl, Some(lim_oid), Some(rsn)).await;
                            });
                        }
                        return true;
                    }
                    if ex_q > 0.0 {
                        qty = quantize_f64((qty - ex_q).max(0.0), &self.info.step, RoundingStrategy::ToZero);
                        exit_suffix = " (Limit+Mkt)";
                        if qty <= 0.0 {
                            if let Some(dl) = self.inner.write().await.legs.remove(ps) {
                                let rsn = format_close_reason(&self.cfg, &dl, why, " (Limit)", frp);
                                let this = Arc::clone(self);
                                tokio::spawn(async move {
                                    this.finalize_leg(dl, Some(lim_oid), Some(rsn)).await;
                                });
                            }
                            return true;
                        }
                    } else {
                        exit_suffix = " (Fallback Mkt)";
                    }

                    let q_rem_str = quantize(qty, &self.info.step, RoundingStrategy::ToZero)
                        .map(dstr)
                        .unwrap_or_else(|_| format!("{}", qty));
                    self.push_log(
                        format!(
                            "⚡ {} {} Smart Limit timeout ({}s) -> Fallback MARKET sisa {}",
                            self.sym,
                            leg_snap.tag(&self.cfg),
                            timeout_sec,
                            q_rem_str
                        ),
                        "yellow",
                        "warning",
                    )
                    .await;
                }
            }
        }

        let max_mkt = self.info.max_market_qty;
        let chunk_cap = if max_mkt.is_finite() && max_mkt > 0.0 {
            quantize_f64(max_mkt, &self.info.step, RoundingStrategy::ToZero).max(self.info.min_qty)
        } else {
            qty
        };
        let mut rem_close = qty;
        let mut last_resp: Option<Value> = None;
        while rem_close > 0.0 {
            let slice_q = if rem_close > chunk_cap {
                chunk_cap
            } else {
                rem_close
            };
            let params = self.order_params(close_side, slice_q, ps, true);
            let mut slice_resp: Option<Value> = None;
            for attempt in 0..3 {
                match self.client.request(Method::POST, "/fapi/v1/order", &params, true).await {
                    Ok(v) => {
                        slice_resp = Some(v);
                        break;
                    }
                    Err(exc) => {
                        let flat = self.leg_amt(ps).await.is_ok_and(|a| a == 0.0);
                        if flat {
                            if let Some(dl) = self.inner.write().await.legs.remove(ps) {
                                let this = Arc::clone(self);
                                tokio::spawn(async move {
                                    this.finalize_leg(dl, pre_filled_oid, None).await;
                                });
                            }
                            return true;
                        }
                        if attempt == 2 {
                            self.push_log(
                                format!(
                                    "{} {} gagal ditutup: {}",
                                    self.sym,
                                    leg_snap.tag(&self.cfg),
                                    exc.msg
                                ),
                                "bright_red",
                                "error",
                            )
                            .await;
                            if let Some(l) = self.inner.write().await.legs.get_mut(ps) {
                                l.in_close_routine = false;
                                l.closing = false;
                            }
                            Box::pin(self.place_protection(ps, false)).await;
                            return false;
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                    }
                }
            }
            last_resp = slice_resp;
            rem_close = quantize_f64((rem_close - slice_q).max(0.0), &self.info.step, RoundingStrategy::ToZero);
            if rem_close < self.info.min_qty {
                break;
            }
        }

        let resp_val = last_resp.unwrap_or(Value::Null);
        let oid = match self.wait_fill(resp_val.clone()).await {
            Ok((o, _, _)) => Some(o),
            Err(_) => parse_val_i64(resp_val.get("orderId")),
        };

        if let Some(dl) = self.inner.write().await.legs.remove(ps) {
            let reason = format_close_reason(&self.cfg, &dl, why, exit_suffix, frp);
            let this = Arc::clone(self);
            tokio::spawn(async move {
                this.finalize_leg(dl, oid, Some(reason)).await;
            });
        }
        true
    }

    async fn find_native_exit(&self, leg: &Leg) -> (Option<i64>, Option<String>) {
        for (kind, aid_opt) in [("Trail", leg.trail_algo), ("SL Darurat", leg.sl_algo)] {
            let Some(aid) = aid_opt else {
                continue;
            };
            let Ok(a) = self
                .client
                .request(Method::GET, "/fapi/v1/algoOrder", &[("algoId", aid.to_string())], true)
                .await
            else {
                continue;
            };
            if let Some(aoid) = parse_val_i64(a.get("actualOrderId")).filter(|&x| x != 0) {
                return (Some(aoid), Some(kind.to_string()));
            }
        }
        (None, None)
    }

    async fn find_exit_trades(
        &self,
        leg: &Leg,
        mut exit_oid: Option<i64>,
        mut reason: Option<String>,
    ) -> (Option<i64>, String, Vec<Value>) {
        if let Some(oid) = exit_oid {
            for _ in 0..4 {
                if let Ok(tr) = self.order_trades(oid).await {
                    if !tr.is_empty() {
                        return (Some(oid), reason.unwrap_or_else(|| "Market Close".into()), tr);
                    }
                }
                tokio::time::sleep(std::time::Duration::from_millis(400)).await;
            }
        }

        for _ in 0..6 {
            let (found_oid, algo_reason) = self.find_native_exit(leg).await;
            if let Some(foid) = found_oid {
                exit_oid = Some(foid);
                if reason.is_none() {
                    reason = algo_reason;
                }
                if let Ok(tr) = self.order_trades(foid).await {
                    if !tr.is_empty() {
                        return (exit_oid, reason.unwrap_or_else(|| "Trail".into()), tr);
                    }
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        }

        for _ in 0..5 {
            if let Ok(data) = self
                .client
                .request(
                    Method::GET,
                    "/fapi/v1/userTrades",
                    &[("symbol", self.sym.clone()), ("limit", "30".to_string())],
                    true,
                )
                .await
            {
                let recent = data.as_array().cloned().unwrap_or_default();
                let mut candidates: Vec<Value> = recent
                    .into_iter()
                    .filter(|t| {
                        let oid = parse_val_i64(t.get("orderId")).unwrap_or(0);
                        if oid <= leg.entry_oid {
                            return false;
                        }
                        let ps_t = t.get("positionSide").and_then(|v| v.as_str()).unwrap_or("");
                        if leg.ps == "LONG" || leg.ps == "SHORT" {
                            if ps_t != leg.ps {
                                return false;
                            }
                        } else if leg.ps == "BOTH" {
                            let expected_side = if leg.side == 1 { "SELL" } else { "BUY" };
                            if t.get("side").and_then(|v| v.as_str()) != Some(expected_side) {
                                return false;
                            }
                        }
                        true
                    })
                    .collect();

                if !candidates.is_empty() {
                    candidates.sort_by_key(|x| parse_val_i64(x.get("time")).unwrap_or(0));
                    let cand_oid = parse_val_i64(candidates[0].get("orderId")).unwrap_or(0);
                    let exit_tr: Vec<Value> = candidates
                        .into_iter()
                        .filter(|t| parse_val_i64(t.get("orderId")).unwrap_or(0) == cand_oid)
                        .collect();
                    let final_reason = reason.unwrap_or_else(|| {
                        if leg.trail_algo.is_some() {
                            "Trail".into()
                        } else if leg.sl_algo.is_some() {
                            "SL Darurat".into()
                        } else {
                            "Native Exit".into()
                        }
                    });
                    return (Some(cand_oid), final_reason, exit_tr);
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }

        (exit_oid, reason.unwrap_or_else(|| "Ditutup (manual/liq)".into()), Vec::new())
    }

    pub async fn finalize_leg(self: &Arc<Self>, leg: Leg, exit_oid: Option<i64>, reason_in: Option<String>) {
        let (final_exit_oid, mut reason, mut exit_tr) = self.find_exit_trades(&leg, exit_oid, reason_in).await;
        if !leg.limit_exit_trades.is_empty() {
            let mut seen: HashSet<i64> = exit_tr
                .iter()
                .filter_map(|t| parse_val_i64(t.get("id")))
                .collect();
            for lt in &leg.limit_exit_trades {
                if let Some(tid) = parse_val_i64(lt.get("id")) {
                    if seen.insert(tid) {
                        exit_tr.push(lt.clone());
                    }
                } else {
                    exit_tr.push(lt.clone());
                }
            }
            exit_tr.sort_by_key(|x| parse_val_i64(x.get("time")).unwrap_or(0));
        }

        self.cancel_algos_for(leg.trail_algo, leg.sl_algo).await;

        let mut entry_tr: Vec<Value> = Vec::new();
        for _ in 0..5 {
            if let Ok(tr) = self.order_trades(leg.entry_oid).await {
                if !tr.is_empty() {
                    entry_tr = tr;
                    break;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        }

        let wavg = |ts: &[Value]| -> f64 {
            let tq: f64 = ts.iter().map(|t| parse_val_f64(t.get("qty"))).sum();
            if tq > 0.0 {
                ts.iter()
                    .map(|t| parse_val_f64(t.get("price")) * parse_val_f64(t.get("qty")))
                    .sum::<f64>()
                    / tq
            } else {
                0.0
            }
        };

        let entry_px = {
            let w = wavg(&entry_tr);
            if w > 0.0 { w } else { leg.entry }
        };
        let entry_fee: f64 = entry_tr
            .iter()
            .filter(|t| t.get("commissionAsset").and_then(|v| v.as_str()) == Some("USDT"))
            .map(|t| parse_val_f64(t.get("commission")))
            .sum();

        let (sym_iv, decimals, eng_live_close) = {
            let e = self.eng.read().await;
            (e.interval.clone(), e.price_decimals, e.live_close)
        };

        let (exit_px, gross_pnl, exit_fee, total_fee, net_pnl, exit_ms, fills_count, fills_str, estimated) =
            if !exit_tr.is_empty() {
                let ep = wavg(&exit_tr);
                let gp: f64 = exit_tr.iter().map(|t| parse_val_f64(t.get("realizedPnl"))).sum();
                let ef: f64 = exit_tr
                    .iter()
                    .filter(|t| t.get("commissionAsset").and_then(|v| v.as_str()) == Some("USDT"))
                    .map(|t| parse_val_f64(t.get("commission")))
                    .sum();
                let tf = entry_fee + ef;
                let np = gp - tf;
                let ems = exit_tr
                    .iter()
                    .filter_map(|t| parse_val_i64(t.get("time")))
                    .max()
                    .unwrap_or_else(now_ms);
                let fc = exit_tr.len();
                let fs = if fc > 1 {
                    exit_tr
                        .iter()
                        .map(|t| format!("{:+.2}", parse_val_f64(t.get("realizedPnl"))))
                        .collect::<Vec<_>>()
                        .join(" + ")
                } else {
                    String::new()
                };
                (ep, gp, ef, tf, np, ems, fc, fs, false)
            } else {
                let ep = eng_live_close.unwrap_or(entry_px);
                let gp = (leg.side as f64) * (ep - entry_px) * leg.qty;
                let np = gp - entry_fee;
                (ep, gp, 0.0, entry_fee, np, now_ms(), 1, String::new(), true)
            };

        if estimated {
            reason.push('~');
        }
        let move_pct = if entry_px > 0.0 {
            (leg.side as f64) * (exit_px / entry_px - 1.0) * 100.0
        } else {
            0.0
        };
        let base_margin = if leg.init_margin > 0.0 { leg.init_margin } else { leg.margin };
        let roi = if base_margin > 0.0 {
            net_pnl / base_margin * 100.0
        } else {
            0.0
        };
        let tg = leg.tag(&self.cfg);
        let strat_name = self.cfg.trail_strategy.to_ascii_uppercase();
        let margin_info = if self.cfg.margin_type == "fixed" {
            format!("${} Fixed", self.cfg.margin_fixed)
        } else {
            format!("{}% Pct", self.cfg.margin_pct * 100.0)
        };
        let (time_hms, _) = format_utc_hms_and_full(exit_ms / 1000);

        let trade_row = json!({
            "time": time_hms,
            "sym": self.sym,
            "side": tg,
            "entry": entry_px,
            "exit": exit_px,
            "reason": reason,
            "move": move_pct,
            "pnl": gross_pnl,
            "realized_pnl": gross_pnl,
            "gross_pnl": gross_pnl,
            "net_pnl": net_pnl,
            "fee": total_fee,
            "entry_fee": entry_fee,
            "exit_fee": exit_fee,
            "fills_count": fills_count,
            "fills_str": fills_str,
            "order_id": final_exit_oid,
            "roi": roi,
            "entry_str": fmt_price(decimals, Some(entry_px)),
            "exit_str": fmt_price(decimals, Some(exit_px)),
            "interval": sym_iv,
            "strategy": strat_name,
            "margin_info": margin_info,
        });

        let fills_note = if fills_str.is_empty() {
            String::new()
        } else {
            format!(" ({} fills: {})", fills_count, fills_str)
        };
        let fee_note = if total_fee != 0.0 {
            format!("-{:.2} (Buka: {:.2}, Tutup: {:.2})", total_fee.abs(), entry_fee, exit_fee)
        } else {
            "0.00".into()
        };

        let mut c = self.ctx.write().await;
        if c.trades.len() >= 200 {
            c.trades.pop_back();
        }
        c.trades.push_front(trade_row);
        c.session.pnl += net_pnl;
        c.session.realized_pnl += gross_pnl;
        c.session.fees += total_fee;
        if net_pnl > 0.0 {
            c.session.wins += 1;
        } else {
            c.session.losses += 1;
        }
        c.record_equity_snapshot(true);
        if self.cfg.trail_strategy == "quantum_1m" && self.cfg.q1m_sl_cooldown_min > 0 {
            let r_low = reason.to_ascii_lowercase();
            let is_sl_exit = r_low.starts_with("sl")
                || r_low.contains("live_sl")
                || r_low.contains("emergency_sl")
                || (r_low.starts_with("external") && net_pnl < 0.0);
            if is_sl_exit {
                let cd_ms = (self.cfg.q1m_sl_cooldown_min as i64) * 60_000;
                let until = exit_ms.max(now_ms()) + cd_ms;
                c.q1m_sl_cooldown_until.insert(self.sym.clone(), until);
                c.add_log(
                    format!(
                        "⏸️ {} SL Cooldown Q1M aktif {}m (selesai exit {})",
                        self.sym, self.cfg.q1m_sl_cooldown_min, reason
                    ),
                    "yellow",
                    "info",
                );
            }
        }
        if self.cfg.coin_guard_active() {
            let dd_mult = self.cfg.eff_coin_dd_mult();
            let loss_streak = self.cfg.coin_guard_loss_streak;
            record_coin_guard_outcome(
                &mut c,
                &self.sym,
                net_pnl,
                base_margin,
                dd_mult,
                loss_streak,
                exit_ms.max(now_ms()),
            );
        }
        c.add_log(
            format!(
                "{} CLOSE {} {} | Binance Realized: {} USDT{} | Fee: {} USDT | Net PnL: {} USDT ({:+.1}% ROI)",
                self.sym, tg, reason, fmt_usd(gross_pnl), fills_note, fee_note, fmt_usd(net_pnl), roi
            ),
            if net_pnl > 0.0 { "bright_green" } else { "bright_red" },
            if net_pnl > 0.0 { "success" } else { "error" },
        );
    }

    async fn refresh_demo_exec_price(&self) -> Result<(), BinanceError> {
        if self.cfg.is_live || self.inner.read().await.legs.is_empty() {
            return Ok(());
        }
        let book = self
            .client
            .request(Method::GET, "/fapi/v1/ticker/bookTicker", &[("symbol", self.sym.clone())], false)
            .await?;
        let bid_px = parse_val_f64(book.get("bidPrice"));
        let ask_px = parse_val_f64(book.get("askPrice"));
        let mut inner = self.inner.write().await;
        if bid_px > 0.0 && ask_px > 0.0 {
            inner.exec_bid = Some(bid_px);
            inner.exec_ask = Some(ask_px);
            inner.exec_price = Some((bid_px + ask_px) / 2.0);
            inner.exec_ts_ms = now_ms();
        } else if bid_px > 0.0 || ask_px > 0.0 {
            let px = if bid_px > 0.0 { bid_px } else { ask_px };
            inner.exec_bid = Some(if bid_px > 0.0 { bid_px } else { px });
            inner.exec_ask = Some(if ask_px > 0.0 { ask_px } else { px });
            inner.exec_price = Some(px);
            inner.exec_ts_ms = now_ms();
        }
        Ok(())
    }

    pub async fn tick(
        self: &Arc<Self>,
        pos_map: Option<&HashMap<(String, String), ExchangePos>>,
        pos_ts_ms: i64,
    ) {
        if self.inner.read().await.legs.is_empty() {
            return;
        }
        if !self.cfg.is_live {
            if let Err(exc) = self.refresh_demo_exec_price().await {
                if matches!(exc.status, Some(418 | 429)) {
                    self.push_log(format!("{} rate limit Binance, menunggu", self.sym), "bright_red", "error")
                        .await;
                    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                    return;
                }
            }
        }

        let _guard = self.exec_lock.lock().await;

        // Evaluate Demo real bookTicker trail
        if !self.cfg.is_live {
            let (bid_ask, oi_delta) = {
                let inner = self.inner.read().await;
                let ba = if (now_ms() - inner.exec_ts_ms) < 5_000 {
                    inner.exec_bid.zip(inner.exec_ask)
                } else {
                    None
                };
                let oi = self.ctx.read().await.oi.get(&self.sym).map(|o| o.delta_pct);
                (ba, oi)
            };
            if let Some((bid, ask)) = bid_ask {
                let (logs, close_cmds, verify_tps) = {
                    let mut eng = self.eng.write().await;
                    let mut inner = self.inner.write().await;
                    let mut logs = Vec::new();
                    let mut close_cmds = Vec::new();
                    let mut verify_tps = Vec::new();
                    eval_trail_tick(
                        &self.sym,
                        &self.cfg,
                        &self.info,
                        &mut eng,
                        &mut inner.legs,
                        bid,
                        Some(ask),
                        oi_delta,
                        &mut logs,
                        &mut close_cmds,
                        &mut verify_tps,
                    );
                    (logs, close_cmds, verify_tps)
                };
                self.flush_logs(logs).await;
                for tp in verify_tps {
                    self.verify_tp_order(&tp.ps, tp.idx).await;
                }
                for cmd in close_cmds {
                    self.close_leg(&cmd.ps, &cmd.why, cmd.lock_price).await;
                }
            }
        }

        // Funding Fee Close Protection
        if self.cfg.funding_protect && !self.inner.read().await.legs.is_empty() {
            let (fund_entry, off_ms) = {
                let c = self.ctx.read().await;
                (c.funding.get(&self.sym).cloned(), c.server_offset_ms)
            };
            let fund = get_funding_snapshot(&self.cfg, fund_entry.as_ref(), 0, off_ms);
            let close_sec = self.cfg.funding_close_sec as f64;
            if fund.countdown_sec >= 4.0 && fund.countdown_sec <= close_sec {
                let legs_snap: Vec<Leg> = self.inner.read().await.legs.values().cloned().collect();
                for leg in legs_snap {
                    let (cond, _) = calc_funding_condition(&self.cfg, leg.side, fund.rate);
                    if cond == "AVOID_PAYING" {
                        self.push_log(
                            format!(
                                "🛡️ {} {}: AVOID_PAYING funding close! Menutup posisi sebelum settlement ({:+.4}%, {}s tersisa)",
                                self.sym,
                                leg.tag(&self.cfg),
                                fund.rate_pct,
                                fund.countdown_sec as i64
                            ),
                            "yellow",
                            "warning",
                        )
                        .await;
                        self.close_leg(&leg.ps, "funding_protect", None).await;
                    }
                }
            }
        }

        // Poll each active leg
        let keys: Vec<String> = self.inner.read().await.legs.keys().cloned().collect();
        for ps in keys {
            self.poll_leg(&ps, pos_map, pos_ts_ms).await;
        }
    }

    async fn poll_leg(
        self: &Arc<Self>,
        ps: &str,
        pos_map: Option<&HashMap<(String, String), ExchangePos>>,
        pos_ts_ms: i64,
    ) {
        let leg_opt = self.inner.read().await.legs.get(ps).cloned();
        let Some(leg) = leg_opt else {
            return;
        };
        if leg.closing || leg.in_close_routine {
            return;
        }

        if let Some(lim_oid) = leg.limit_exit_oid {
            if let Ok(chk) = self
                .client
                .request(
                    Method::GET,
                    "/fapi/v1/order",
                    &[("symbol", self.sym.clone()), ("orderId", lim_oid.to_string())],
                    true,
                )
                .await
            {
                let st = chk.get("status").and_then(|v| v.as_str()).unwrap_or("");
                if st == "FILLED" {
                    self.record_order_fills(ps, lim_oid).await;
                    let frp = self.funding_rate_pct_for_reason().await;
                    if let Some(mut dl) = self.inner.write().await.legs.remove(ps) {
                        dl.limit_exit_oid = None;
                        let why_lbl = dl.limit_exit_reason.clone().unwrap_or_else(|| "trail".into());
                        let rsn = format_close_reason(&self.cfg, &dl, &why_lbl, " (Pure Limit)", frp);
                        let this = Arc::clone(self);
                        tokio::spawn(async move {
                            this.finalize_leg(dl, Some(lim_oid), Some(rsn)).await;
                        });
                    }
                    return;
                } else if matches!(st, "CANCELED" | "EXPIRED" | "REJECTED") {
                    if parse_val_f64(chk.get("executedQty")) > 0.0 {
                        self.record_order_fills(ps, lim_oid).await;
                    }
                    if let Some(l) = self.inner.write().await.legs.get_mut(ps) {
                        l.limit_exit_oid = None;
                    }
                }
            }
        }

        if leg.tp1_oid.is_some() && !leg.tp1_done {
            self.verify_tp_order(ps, 1).await;
        }
        let leg_after_1 = self.inner.read().await.legs.get(ps).cloned();
        let Some(leg_a1) = leg_after_1 else { return; };
        if leg_a1.closing {
            return;
        }
        if leg_a1.tp1_done && leg_a1.tp2_oid.is_some() && !leg_a1.tp2_done {
            self.verify_tp_order(ps, 2).await;
        }
        let leg_after_2 = self.inner.read().await.legs.get(ps).cloned();
        let Some(leg_a2) = leg_after_2 else { return; };
        if leg_a2.closing {
            return;
        }

        if leg_a2.soft_trigger {
            if let Some(l) = self.inner.write().await.legs.get_mut(ps) {
                l.soft_trigger = false;
            }
            self.close_leg(ps, "trail", None).await;
            return;
        }

        let Some(pm) = pos_map else {
            return;
        };
        if pos_ts_ms < leg_a2.opened_at_ms {
            return;
        }

        if let Some(p) = pm.get(&(self.sym.clone(), ps.to_string())) {
            let amt = p.amt.abs();
            if amt > 0.0 {
                if let Some(l) = self.inner.write().await.legs.get_mut(ps) {
                    l.flat_seen = 0;
                    l.qty = amt;
                    if p.entry > 0.0 {
                        l.entry = p.entry;
                    }
                    if l.init_qty > 0.0 {
                        l.margin = l.init_margin * (amt / l.init_qty);
                    }
                    if p.mark > 0.0 {
                        l.mark_price = p.mark;
                    }
                    l.exchange_upnl = Some(p.upnl);
                    l.exchange_ts_ms = pos_ts_ms;
                }
                return;
            }
        }

        let should_finalize = {
            let mut inner = self.inner.write().await;
            if let Some(l) = inner.legs.get_mut(ps) {
                l.flat_seen += 1;
                l.flat_seen >= 2 && (now_ms() - l.opened_at_ms) > 2_000
            } else {
                false
            }
        };
        if should_finalize {
            if let Some(dl) = self.inner.write().await.legs.remove(ps) {
                let this = Arc::clone(self);
                tokio::spawn(async move {
                    this.finalize_leg(dl, None, None).await;
                });
            }
        }
    }

    pub async fn force_close_all_legs(self: &Arc<Self>, why: &str) {
        let _guard = self.exec_lock.lock().await;
        let ps_list: Vec<String> = self.inner.read().await.legs.keys().cloned().collect();
        for ps in ps_list {
            self.close_leg(&ps, why, None).await;
        }
    }
}

/// Applies 2-stage Anti-Perusak tracking: Strike 1 cools down 45m, Strike 2 bans the coin for the session.
pub(crate) fn record_coin_guard_outcome(
    c: &mut BotContext,
    sym: &str,
    net_pnl: f64,
    base_margin: f64,
    dd_mult: f64,
    loss_streak_lim: usize,
    cur_t: i64,
) {
    let net_val = {
        let entry = c.scalp_coin_pnl.entry(sym.to_string()).or_insert(0.0);
        *entry += net_pnl;
        *entry
    };
    let streak_val = {
        let streak = c.coin_loss_streaks.entry(sym.to_string()).or_insert(0);
        if net_pnl > 0.0 {
            *streak = 0;
        } else if net_pnl < 0.0 {
            *streak += 1;
        }
        *streak
    };
    let dd_limit = -(base_margin.max(0.5) * dd_mult);
    let dd_hit = dd_mult > 0.0 && net_val <= dd_limit;
    let streak_hit = loss_streak_lim > 0 && streak_val >= loss_streak_lim;
    if !dd_hit && !streak_hit {
        return;
    }

    c.scalp_coin_pnl.insert(sym.to_string(), 0.0);
    c.coin_loss_streaks.insert(sym.to_string(), 0);
    let strikes = {
        let st = c.coin_mute_strikes.entry(sym.to_string()).or_insert(0);
        *st += 1;
        *st
    };
    let reason = if dd_hit {
        format!("rugi kumulatif {:.2} <= {:.2} USDT", net_val, dd_limit)
    } else {
        format!("kalah {}x beruntun", streak_val)
    };
    if strikes >= 2 {
        c.coin_banned_session.insert(sym.to_string());
        c.scalp_coin_muted_until.insert(sym.to_string(), i64::MAX);
        c.add_log(
            format!(
                "⛔ Buang Koin: {} dibuang dari sesi ini ({}, kambuh ke-2x — otomatis diganti saat re-scan).",
                sym, reason
            ),
            "bright_red",
            "warning",
        );
    } else {
        c.scalp_coin_muted_until.insert(sym.to_string(), cur_t + 2_700_000);
        c.add_log(
            format!("🛡️ Anti-Perusak: {} didinginkan 45m ({}).", sym, reason),
            "yellow",
            "warning",
        );
    }

    c.scalp_mute_events.push_back(cur_t);
    while let Some(&t0) = c.scalp_mute_events.front() {
        if cur_t - t0 > 1_800_000 {
            c.scalp_mute_events.pop_front();
        } else {
            break;
        }
    }
    if c.scalp_mute_events.len() >= 2 && c.market_chop_until_ms < cur_t + 900_000 {
        c.market_chop_until_ms = cur_t + 900_000;
        c.add_log(
            "🛑 Market Chop Brake aktif 15m (>= 2 koin rugi berdekatan — tahan entry baru).",
            "bright_red",
            "warning",
        );
    }
}

#[cfg(test)]
mod tests {
    use super::record_coin_guard_outcome;
    use crate::config::BotConfig;
    use crate::state::BotContext;

    #[test]
    fn test_coin_guard_two_stage_cooldown_then_ban_and_streak_reset() {
        let mut ctx = BotContext::new(&BotConfig::default());
        // Two losses followed by one win must reset the consecutive loss streak
        record_coin_guard_outcome(&mut ctx, "TESTUSDT", -0.5, 10.0, 2.0, 3, 1_000);
        record_coin_guard_outcome(&mut ctx, "TESTUSDT", -0.5, 10.0, 2.0, 3, 2_000);
        assert_eq!(ctx.coin_loss_streaks.get("TESTUSDT").copied(), Some(2));
        record_coin_guard_outcome(&mut ctx, "TESTUSDT", 0.2, 10.0, 2.0, 3, 3_000);
        assert_eq!(ctx.coin_loss_streaks.get("TESTUSDT").copied(), Some(0));

        // Strike 1 via 3 consecutive losses -> 45m cooldown, not banned yet
        record_coin_guard_outcome(&mut ctx, "TESTUSDT", -0.5, 10.0, 2.0, 3, 4_000);
        record_coin_guard_outcome(&mut ctx, "TESTUSDT", -0.5, 10.0, 2.0, 3, 5_000);
        record_coin_guard_outcome(&mut ctx, "TESTUSDT", -0.5, 10.0, 2.0, 3, 6_000);
        assert_eq!(ctx.coin_mute_strikes.get("TESTUSDT").copied(), Some(1));
        assert_eq!(ctx.scalp_coin_muted_until.get("TESTUSDT").copied(), Some(6_000 + 2_700_000));
        assert!(!ctx.coin_banned_session.contains("TESTUSDT"));

        // Strike 2 via cumulative loss >= 2.0x margin -> banned for the session
        record_coin_guard_outcome(&mut ctx, "TESTUSDT", -20.0, 10.0, 2.0, 3, 3_000_000);
        assert_eq!(ctx.coin_mute_strikes.get("TESTUSDT").copied(), Some(2));
        assert!(ctx.coin_banned_session.contains("TESTUSDT"));
    }
}
