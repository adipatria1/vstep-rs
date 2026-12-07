#![allow(dead_code)]

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use futures_util::{SinkExt, StreamExt};
use reqwest::Method;
use serde_json::{json, Value};
use tokio::sync::RwLock;
use tokio_tungstenite::{connect_async, tungstenite::Message};

use crate::binance_rest::{BinanceClient, BinanceError};
use crate::state::{interval_ms, now_ms, BotContext, FundingEntry, OiEntry, FAPI_REST_URL};
use crate::trader_engine::SymbolTrader;
use crate::volstep_engine::VolStepEngine;

pub const BALANCE_POLL_SEC: u64 = 5;
pub const POSITION_POLL_SEC: u64 = 2;
pub const FAPI_TIME_URL: &str = "https://fapi.binance.com/fapi/v1/time";
pub const FAPI_PREMIUM_INDEX_URL: &str = "https://fapi.binance.com/fapi/v1/premiumIndex";
pub const FAPI_OPEN_INTEREST_URL: &str = "https://fapi.binance.com/fapi/v1/openInterest";
pub const WSS_ENDPOINTS: [&str; 2] = [
    "wss://fstream.binance.com/stream",
    "wss://fstream.binance.com/ws",
];

#[derive(Clone)]
pub struct MarketSlot {
    pub sym: String,
    pub interval: String,
    pub eng: Arc<RwLock<VolStepEngine>>,
    pub trader: Arc<SymbolTrader>,
}

pub type SharedMarketRegistry = Arc<RwLock<HashMap<String, MarketSlot>>>;

fn val_f64(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) => s.parse::<f64>().unwrap_or(0.0),
        _ => 0.0,
    }
}

fn val_i64(v: Option<&Value>) -> i64 {
    match v {
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
        Some(Value::String(s)) => s.parse::<i64>().unwrap_or(0),
        _ => 0,
    }
}

pub async fn trade_loop(
    ctx: Arc<RwLock<BotContext>>,
    registry: SharedMarketRegistry,
    client: Arc<BinanceClient>,
) {
    let mut last_pos_ms = 0_i64;
    loop {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        let traders: Vec<Arc<SymbolTrader>> = {
            let reg = registry.read().await;
            reg.values().map(|s| Arc::clone(&s.trader)).collect()
        };

        let mut has_tracked = false;
        for t in &traders {
            let inn = t.inner.read().await;
            if !inn.legs.is_empty() || inn.blocked.is_some() {
                has_tracked = true;
                break;
            }
        }
        let poll_gap_ms = if has_tracked {
            (POSITION_POLL_SEC * 1000) as i64
        } else {
            (BALANCE_POLL_SEC * 1000) as i64
        };

        let mut pos_map = None;
        let mut pos_ts_ms = 0_i64;
        let cur_ms = now_ms();
        if cur_ms - last_pos_ms >= poll_gap_ms {
            last_pos_ms = cur_ms;
            pos_ts_ms = cur_ms;
            match client.fetch_positions().await {
                Ok(pm) => {
                    ctx.write().await.used_weight_1m = client.used_weight();
                    pos_map = Some(pm);
                }
                Err(exc) if matches!(exc.status, Some(418 | 429)) => {
                    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                }
                Err(_) => {}
            }
        }

        for t in traders {
            t.tick(pos_map.as_ref(), pos_ts_ms).await;
        }
    }
}

pub async fn account_loop(ctx: Arc<RwLock<BotContext>>, client: Arc<BinanceClient>) {
    let mut last_sync_ms = now_ms();
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(BALANCE_POLL_SEC)).await;
        if let Ok((wallet, avail, upnl, equity)) = client.fetch_account_balance().await {
            let mut c = ctx.write().await;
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
            c.used_weight_1m = client.used_weight();
        }
        if now_ms() - last_sync_ms > 300_000 {
            let _ = client.sync_time().await;
            last_sync_ms = now_ms();
        }
    }
}

pub async fn fetch_funding_info(
    http: &reqwest::Client,
    ctx: &Arc<RwLock<BotContext>>,
    symbols: &[String],
) {
    let Ok(resp) = http
        .get(FAPI_PREMIUM_INDEX_URL)
        .timeout(std::time::Duration::from_secs(8))
        .send()
        .await
    else {
        return;
    };
    if let Some(w) = resp
        .headers()
        .get("x-mbx-used-weight-1m")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u32>().ok())
    {
        ctx.write().await.used_weight_1m = w;
    }
    if matches!(resp.status().as_u16(), 418 | 429) {
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        return;
    }
    if !resp.status().is_success() {
        return;
    }
    let Ok(data) = resp.json::<Value>().await else {
        return;
    };
    let sym_set: HashSet<String> = symbols.iter().map(|s| s.to_ascii_uppercase()).collect();
    let now = now_ms();
    let mut updates: Vec<(String, FundingEntry)> = Vec::new();
    match data {
        Value::Array(items) => {
            for item in items {
                let sym = item
                    .get("symbol")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_ascii_uppercase();
                if sym_set.contains(&sym) {
                    updates.push((
                        sym,
                        FundingEntry {
                            rate: val_f64(item.get("lastFundingRate")),
                            next_time: val_i64(item.get("nextFundingTime")),
                            updated_at_ms: now,
                        },
                    ));
                }
            }
        }
        Value::Object(_) => {
            let sym = data
                .get("symbol")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_ascii_uppercase();
            if sym_set.contains(&sym) {
                updates.push((
                    sym,
                    FundingEntry {
                        rate: val_f64(data.get("lastFundingRate")),
                        next_time: val_i64(data.get("nextFundingTime")),
                        updated_at_ms: now,
                    },
                ));
            }
        }
        _ => {}
    }
    if !updates.is_empty() {
        let mut c = ctx.write().await;
        for (sym, entry) in updates {
            c.funding.insert(sym, entry);
        }
    }
}

pub async fn funding_fee_worker(
    http: reqwest::Client,
    ctx: Arc<RwLock<BotContext>>,
    registry: SharedMarketRegistry,
) {
    loop {
        let symbols: Vec<String> = registry.read().await.keys().cloned().collect();
        if !symbols.is_empty() {
            fetch_funding_info(&http, &ctx, &symbols).await;
        }
        tokio::time::sleep(std::time::Duration::from_secs(10)).await;
    }
}

pub async fn fetch_open_interest_info(
    http: &reqwest::Client,
    ctx: &Arc<RwLock<BotContext>>,
    symbols: &[String],
) {
    let now = now_ms();
    for sym in symbols {
        if ctx.read().await.used_weight_1m >= 1500 {
            break;
        }
        let s_u = sym.to_ascii_uppercase();
        if let Ok(resp) = http
            .get(FAPI_OPEN_INTEREST_URL)
            .query(&[("symbol", s_u.as_str())])
            .timeout(std::time::Duration::from_secs(6))
            .send()
            .await
        {
            if let Some(w) = resp
                .headers()
                .get("x-mbx-used-weight-1m")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<u32>().ok())
            {
                ctx.write().await.used_weight_1m = w;
            }
            if matches!(resp.status().as_u16(), 418 | 429) {
                tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                break;
            }
            if resp.status().is_success() {
                if let Ok(data) = resp.json::<Value>().await {
                    let oi_val = val_f64(data.get("openInterest"));
                    if oi_val > 0.0 {
                        let mut c = ctx.write().await;
                        let entry = c.oi.entry(s_u.clone()).or_insert_with(|| OiEntry {
                            oi: oi_val,
                            delta_pct: 0.0,
                            hist: VecDeque::with_capacity(240),
                            updated_at_ms: now,
                        });
                        entry.oi = oi_val;
                        entry.updated_at_ms = now;
                        if entry.hist.len() >= 240 {
                            entry.hist.pop_front();
                        }
                        entry.hist.push_back((now, oi_val));
                        let mut ref_oi = entry.hist.front().map_or(oi_val, |x| x.1);
                        for &(h_ms, h_oi) in &entry.hist {
                            if (now - h_ms) <= 90_000 {
                                ref_oi = h_oi;
                                break;
                            }
                        }
                        entry.delta_pct = if ref_oi > 0.0 {
                            (oi_val - ref_oi) / ref_oi * 100.0
                        } else {
                            0.0
                        };
                        drop(c);
                        // Also tag the latest closed ML bar with current OI
                        if let Some(tr) = {
                            let c2 = ctx.read().await;
                            c2.traders.iter().find(|t| t.sym == s_u).cloned()
                        } {
                            tr.eng.write().await.set_last_bar_oi(oi_val);
                        }
                    }
                }
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(120)).await;
    }
}

pub async fn open_interest_worker(
    http: reqwest::Client,
    ctx: Arc<RwLock<BotContext>>,
    registry: SharedMarketRegistry,
) {
    loop {
        let symbols: Vec<String> = registry.read().await.keys().cloned().collect();
        if !symbols.is_empty() {
            fetch_open_interest_info(&http, &ctx, &symbols).await;
        }
        tokio::time::sleep(std::time::Duration::from_secs(12)).await;
    }
}

pub async fn sync_server_time(http: &reqwest::Client, ctx: &Arc<RwLock<BotContext>>) {
    let t0 = now_ms();
    if let Ok(resp) = http
        .get(FAPI_TIME_URL)
        .timeout(std::time::Duration::from_secs(5))
        .send()
        .await
    {
        if resp.status().is_success() {
            let t1 = now_ms();
            if let Ok(data) = resp.json::<Value>().await {
                if let Some(st) = data.get("serverTime").and_then(|v| v.as_i64()) {
                    let latency = ((t1 - t0) as f64) / 2.0;
                    let offset = (st as f64 + latency - (t1 as f64)) as i64;
                    ctx.write().await.server_offset_ms = offset;
                    return;
                }
            }
        }
    }
    ctx.write().await.server_offset_ms = 0;
}

pub async fn fetch_warmup_klines_limit(
    http: &reqwest::Client,
    ctx: &Arc<RwLock<BotContext>>,
    symbol: &str,
    interval: &str,
    limit: usize,
    silent: bool,
) -> Result<Vec<Value>, String> {
    let lim = limit.clamp(5, 1500);
    let sym_u = symbol.to_ascii_uppercase();
    if !silent {
        let mut c = ctx.write().await;
        c.add_log(
            format!("⏳ Fetching warmup {} ({}) [auto fetch {} klines]...", sym_u, interval, lim),
            "cyan",
            "info",
        );
    }
    let lim_s = lim.to_string();
    let resp = http
        .get(FAPI_REST_URL)
        .query(&[("symbol", sym_u.as_str()), ("interval", interval), ("limit", lim_s.as_str())])
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
        .map_err(|e| format!("Network warmup {}: {}", sym_u, e))?;

    if let Some(w) = resp
        .headers()
        .get("x-mbx-used-weight-1m")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u32>().ok())
    {
        ctx.write().await.used_weight_1m = w;
    }

    let status = resp.status();
    if !status.is_success() {
        let err_text = resp.text().await.unwrap_or_default();
        return Err(format!("Gagal fetch {}: HTTP {} - {}", sym_u, status, err_text));
    }

    let data: Vec<Value> = match resp.json::<Value>().await {
        Ok(Value::Array(arr)) => arr,
        _ => Vec::new(),
    };
    if !silent {
        let mut c = ctx.write().await;
        c.add_log(
            format!("✅ Selesai warmup {}: {} klines dimuat.", sym_u, data.len()),
            "bright_green",
            "info",
        );
    }
    Ok(data)
}

pub async fn fetch_warmup_klines(
    http: &reqwest::Client,
    ctx: &Arc<RwLock<BotContext>>,
    symbol: &str,
    interval: &str,
) -> Result<Vec<Value>, String> {
    fetch_warmup_klines_limit(http, ctx, symbol, interval, 1500, false).await
}

fn build_streams(slots: &HashMap<String, MarketSlot>, syms: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(syms.len() * 2 + 1);
    for s in syms {
        if let Some(slot) = slots.get(s) {
            let s_low = s.to_ascii_lowercase();
            out.push(format!("{}@aggTrade", s_low));
            out.push(format!("{}@kline_{}", s_low, slot.interval));
        }
    }
    out
}

pub async fn websocket_worker(ctx: Arc<RwLock<BotContext>>, registry: SharedMarketRegistry) {
    let mut endpoint_idx = 0usize;
    loop {
        let ws_url = WSS_ENDPOINTS[endpoint_idx % WSS_ENDPOINTS.len()];
        match connect_async(ws_url).await {
            Ok((ws_stream, _)) => {
                let (mut write, mut read) = ws_stream.split();
                let mut active_syms: HashSet<String> = {
                    let reg = registry.read().await;
                    let syms: Vec<String> = reg.keys().cloned().collect();
                    let mut streams = build_streams(&reg, &syms);
                    if !streams.is_empty() {
                        streams.push("!forceOrder@arr".to_string());
                        streams.push("!ticker@arr".to_string());
                        streams.push("!bookTicker".to_string());
                        let sub = json!({ "method": "SUBSCRIBE", "params": streams, "id": 1 });
                        if write.send(Message::Text(sub.to_string())).await.is_err() {
                            endpoint_idx += 1;
                            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                            continue;
                        }
                    }
                    syms.into_iter().collect()
                };

                let mut sub_id = 2_u64;
                let mut sync_tick = tokio::time::interval(std::time::Duration::from_secs(2));
                sync_tick.tick().await;
                let mut hb_tick = tokio::time::interval(std::time::Duration::from_secs(15));
                hb_tick.tick().await;

                loop {
                    tokio::select! {
                        _ = hb_tick.tick() => {
                            if write.send(Message::Ping(Vec::new())).await.is_err() {
                                break;
                            }
                        }
                        _ = sync_tick.tick() => {
                            let reg = registry.read().await;
                            let cur_syms: HashSet<String> = reg.keys().cloned().collect();
                            if cur_syms != active_syms {
                                let mut removed: Vec<String> = active_syms.difference(&cur_syms).cloned().collect();
                                removed.sort();
                                let mut added: Vec<String> = cur_syms.difference(&active_syms).cloned().collect();
                                added.sort();
                                if !removed.is_empty() {
                                    // Best effort unsubscribe; slot already removed so build directly
                                    let params: Vec<String> = removed.iter().map(|s| format!("{}@aggTrade", s.to_ascii_lowercase())).collect();
                                    let msg = json!({ "method": "UNSUBSCRIBE", "params": params, "id": sub_id });
                                    sub_id += 1;
                                    if write.send(Message::Text(msg.to_string())).await.is_err() {
                                        break;
                                    }
                                }
                                if !added.is_empty() {
                                    let params = build_streams(&reg, &added);
                                    if !params.is_empty() {
                                        let msg = json!({ "method": "SUBSCRIBE", "params": params, "id": sub_id });
                                        sub_id += 1;
                                        if write.send(Message::Text(msg.to_string())).await.is_err() {
                                            break;
                                        }
                                    }
                                }
                                active_syms = cur_syms;
                            }
                        }
                        frame = read.next() => {
                            match frame {
                                Some(Ok(Message::Text(txt))) => {
                                    let Ok(payload) = serde_json::from_str::<Value>(&txt) else {
                                        continue;
                                    };
                                    if payload.get("result").is_some() && payload.get("id").is_some() {
                                        continue;
                                    }
                                    let data = payload.get("data").unwrap_or(&payload);
                                    if let Some(arr) = data.as_array() {
                                        let ts_now = now_ms();
                                        let mut c = ctx.write().await;
                                        for item in arr {
                                            let Some(obj) = item.as_object() else { continue; };
                                            let t_sym = obj.get("s").and_then(|v| v.as_str()).unwrap_or("");
                                            if !t_sym.ends_with("USDT") {
                                                continue;
                                            }
                                            let px = val_f64(obj.get("c"));
                                            let qv = val_f64(obj.get("q"));
                                            let chg = val_f64(obj.get("P"));
                                            let tr = obj.get("n").and_then(|v| v.as_u64()).unwrap_or(0);
                                            if px > 0.0 && qv > 0.0 {
                                                c.all_coin_ticks
                                                    .entry(t_sym.to_string())
                                                    .or_default()
                                                    .record_ws_tick(t_sym, ts_now, px, qv, chg, tr);
                                            }
                                        }
                                        continue;
                                    }
                                    let event_type = data.get("e").and_then(|v| v.as_str()).unwrap_or("");
                                    if event_type == "bookTicker" {
                                        let b_sym = data.get("s").and_then(|v| v.as_str()).unwrap_or("");
                                        if !b_sym.is_empty() {
                                            if let Some(slot) = registry.read().await.get(b_sym).cloned() {
                                                let bid = val_f64(data.get("b"));
                                                let ask = val_f64(data.get("a"));
                                                slot.eng.write().await.set_book_spread_bp(bid, ask);
                                            }
                                        }
                                        continue;
                                    }
                                    if event_type == "forceOrder" {
                                        if let Some(o_obj) = data.get("o") {
                                            let l_sym = o_obj.get("s").and_then(|v| v.as_str()).unwrap_or("");
                                            if !l_sym.is_empty() {
                                                let side_s = o_obj.get("S").and_then(|v| v.as_str()).unwrap_or("");
                                                let px_l = val_f64(o_obj.get("ap")).max(val_f64(o_obj.get("p")));
                                                let q_l = val_f64(o_obj.get("q"));
                                                let usd = px_l * q_l;
                                                if usd > 0.0 {
                                                    let ts_now = now_ms();
                                                    ctx.write()
                                                        .await
                                                        .all_coin_ticks
                                                        .entry(l_sym.to_string())
                                                        .or_default()
                                                        .record_liq(l_sym, ts_now, usd);
                                                    if let Some(slot) = registry.read().await.get(l_sym).cloned() {
                                                        slot.eng.write().await.record_liquidation(side_s.eq_ignore_ascii_case("BUY"), usd);
                                                    }
                                                }
                                            }
                                        }
                                        continue;
                                    }
                                    let sym = data.get("s").and_then(|v| v.as_str()).unwrap_or("");
                                    if sym.is_empty() {
                                        continue;
                                    }
                                    let slot_opt = registry.read().await.get(sym).cloned();
                                    let Some(slot) = slot_opt else {
                                        continue;
                                    };

                                    {
                                        let mut c = ctx.write().await;
                                        c.last_ws_msg_ms = now_ms();
                                        c.mode = "WSS REAL-TIME".into();
                                        c.total_updates += 1;
                                        if let Some(ev_ts) = data.get("E").and_then(|v| v.as_i64()) {
                                            c.server_offset_ms = ev_ts - now_ms();
                                        }
                                    }

                                    let sym_iv_ms = interval_ms(&slot.interval);
                                    if event_type == "aggTrade" {
                                        let raw_p = data.get("p").and_then(|v| v.as_str()).unwrap_or("0");
                                        let px_f = raw_p.parse::<f64>().unwrap_or(0.0);
                                        let qty_f = val_f64(data.get("q"));
                                        let is_bm = data.get("m").and_then(|v| v.as_bool()).unwrap_or(false);
                                        let trade_ts = val_i64(data.get("T").or_else(|| data.get("E")));
                                        let (hi, lo) = {
                                            let mut eng = slot.eng.write().await;
                                            eng.record_agg_trade(trade_ts, qty_f, px_f, is_bm);
                                            eng.update_live_tick(px_f, None, None, None, None, None, Some(raw_p), Some(trade_ts), sym_iv_ms);
                                            (eng.live_high, eng.live_low)
                                        };
                                        let tr = Arc::clone(&slot.trader);
                                        tokio::spawn(async move {
                                            tr.on_tick(px_f, hi, lo).await;
                                        });
                                    } else if event_type == "kline" {
                                        let Some(k) = data.get("k") else { continue; };
                                        let k_iv = k.get("i").and_then(|v| v.as_str()).unwrap_or("");
                                        if !k_iv.eq_ignore_ascii_case(&slot.interval) {
                                            continue;
                                        }
                                        let open_time = val_i64(k.get("t"));
                                        let close_time = val_i64(k.get("T"));
                                        let open_p = val_f64(k.get("o"));
                                        let high_p = val_f64(k.get("h"));
                                        let low_p = val_f64(k.get("l"));
                                        let raw_c = k.get("c").and_then(|v| v.as_str()).unwrap_or("0");
                                        let close_p = raw_c.parse::<f64>().unwrap_or(0.0);
                                        let qvol = val_f64(k.get("q"));
                                        let base_v = val_f64(k.get("v"));
                                        let tb_base_v = val_f64(k.get("V"));
                                        let is_closed = k.get("x").and_then(|v| v.as_bool()).unwrap_or(false);

                                        if is_closed {
                                            let (changed, is_step, step_dir) = {
                                                let mut eng = slot.eng.write().await;
                                                let before_ot = eng.last_closed_open_time;
                                                eng.process_closed_candle(
                                                    open_p,
                                                    high_p,
                                                    low_p,
                                                    close_p,
                                                    Some(raw_c),
                                                    Some(open_time),
                                                    Some(close_time),
                                                    Some(sym_iv_ms),
                                                    qvol,
                                                );
                                                if eng.last_closed_open_time != before_ot && base_v > 0.0 {
                                                    eng.patch_last_closed_ml_flow(base_v, tb_base_v);
                                                }
                                                (eng.last_closed_open_time != before_ot, eng.step_triggered, eng.step_direction)
                                            };
                                            if changed {
                                                let tr = Arc::clone(&slot.trader);
                                                tokio::spawn(async move {
                                                    tr.on_candle_close(open_p, high_p, low_p, close_p, is_step, step_dir, open_time).await;
                                                });
                                            }
                                        } else {
                                            let (hi, lo) = {
                                                let mut eng = slot.eng.write().await;
                                                eng.update_live_tick(
                                                    close_p,
                                                    Some(high_p),
                                                    Some(low_p),
                                                    Some(open_p),
                                                    Some(open_time),
                                                    Some(close_time),
                                                    Some(raw_c),
                                                    None,
                                                    sym_iv_ms,
                                                );
                                                (eng.live_high, eng.live_low)
                                            };
                                            let tr = Arc::clone(&slot.trader);
                                            tokio::spawn(async move {
                                                tr.on_tick(close_p, hi, lo).await;
                                            });
                                        }
                                    }
                                }
                                Some(Ok(Message::Ping(p))) => {
                                    let _ = write.send(Message::Pong(p)).await;
                                }
                                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                                _ => {}
                            }
                        }
                    }
                }
            }
            Err(_) => {}
        }
        endpoint_idx += 1;
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
}

pub async fn fast_close_and_fallback_worker(
    http: reqwest::Client,
    ctx: Arc<RwLock<BotContext>>,
    registry: SharedMarketRegistry,
) {
    loop {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let (server_off, last_ws_ms, used_w) = {
            let c = ctx.read().await;
            (c.server_offset_ms, c.last_ws_msg_ms, c.used_weight_1m)
        };
        let b_now_ms = now_ms() + server_off;
        let ws_is_idle = (now_ms() - last_ws_ms) >= 1_500;
        if ws_is_idle {
            let mut c = ctx.write().await;
            if c.mode != "FAPI DIRECT" {
                c.mode = "FAPI DIRECT".into();
            }
        }
        if used_w >= 1800 {
            continue;
        }

        let slots: Vec<MarketSlot> = registry.read().await.values().cloned().collect();
        for slot in slots {
            let iv_ms = interval_ms(&slot.interval);
            let exp_cur_open = (b_now_ms / iv_ms) * iv_ms;
            let exp_prev_open = exp_cur_open - iv_ms;
            let ms_into_new_bar = b_now_ms - exp_cur_open;
            let now_sec = (now_ms() as f64) / 1000.0;

            let should_poll = {
                let mut eng = slot.eng.write().await;
                let need_fast = eng.last_closed_open_time < exp_prev_open
                    && ms_into_new_bar >= 180
                    && (now_sec - eng.last_reconcile_ts) >= 0.25;
                let need_idle = used_w < 1400 && ws_is_idle && (now_sec - eng.last_reconcile_ts) >= 1.50;
                if need_fast || need_idle {
                    eng.last_reconcile_ts = now_sec;
                    true
                } else {
                    false
                }
            };
            if !should_poll {
                continue;
            }

            let Ok(resp) = http
                .get(FAPI_REST_URL)
                .query(&[
                    ("symbol", slot.sym.as_str()),
                    ("interval", slot.interval.as_str()),
                    ("limit", "2"),
                ])
                .timeout(std::time::Duration::from_millis(2500))
                .send()
                .await
            else {
                continue;
            };
            if let Some(w) = resp
                .headers()
                .get("x-mbx-used-weight-1m")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<u32>().ok())
            {
                ctx.write().await.used_weight_1m = w;
            }
            if matches!(resp.status().as_u16(), 418 | 429) {
                tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                break;
            }
            if !resp.status().is_success() {
                continue;
            }
            let Ok(Value::Array(klines)) = resp.json::<Value>().await else {
                continue;
            };
            if klines.is_empty() {
                continue;
            }
            ctx.write().await.total_updates += 1;

            if klines.len() >= 2 {
                let last_arr = klines[klines.len() - 1].as_array();
                let prev_arr = klines[klines.len() - 2].as_array();
                if let (Some(lk), Some(pk)) = (last_arr, prev_arr) {
                    if lk.len() >= 7 && pk.len() >= 7 && val_i64(lk.first()) >= exp_cur_open {
                        let prev_open = val_i64(pk.first());
                        let prev_close = val_i64(pk.get(6));
                        let o = val_f64(pk.get(1));
                        let h = val_f64(pk.get(2));
                        let l = val_f64(pk.get(3));
                        let c_raw = pk.get(4).and_then(|v| v.as_str()).unwrap_or("0");
                        let c_px = val_f64(pk.get(4));
                        let qvol = if pk.len() > 7 { val_f64(pk.get(7)) } else { 0.0 };

                        let (changed, is_step, step_dir) = {
                            let mut eng = slot.eng.write().await;
                            let before_ot = eng.last_closed_open_time;
                            if prev_open > before_ot {
                                eng.process_closed_candle(
                                    o, h, l, c_px, Some(c_raw), Some(prev_open), Some(prev_close), Some(iv_ms), qvol,
                                );
                            }
                            (eng.last_closed_open_time != before_ot, eng.step_triggered, eng.step_direction)
                        };
                        if changed {
                            let tr = Arc::clone(&slot.trader);
                            tokio::spawn(async move {
                                tr.on_candle_close(o, h, l, c_px, is_step, step_dir, prev_open).await;
                            });
                        }
                    }
                }
            }

            if ws_is_idle {
                if let Some(ck) = klines[klines.len() - 1].as_array() {
                    if ck.len() >= 7 {
                        let c_px = val_f64(ck.get(4));
                        let h_px = val_f64(ck.get(2));
                        let l_px = val_f64(ck.get(3));
                        let o_px = val_f64(ck.get(1));
                        let ot = val_i64(ck.first());
                        let ct = val_i64(ck.get(6));
                        let raw_p = ck.get(4).and_then(|v| v.as_str()).unwrap_or("0");
                        let (hi, lo) = {
                            let mut eng = slot.eng.write().await;
                            eng.update_live_tick(
                                c_px,
                                Some(h_px),
                                Some(l_px),
                                Some(o_px),
                                Some(ot),
                                Some(ct),
                                Some(raw_p),
                                None,
                                iv_ms,
                            );
                            (eng.live_high, eng.live_low)
                        };
                        let tr = Arc::clone(&slot.trader);
                        tokio::spawn(async move {
                            tr.on_tick(c_px, hi, lo).await;
                        });
                    }
                }
            }
        }
    }
}

fn extract_max_lev_from_msg(msg: &str) -> Option<i64> {
    let lower = msg.to_ascii_lowercase();
    for marker in ["max leverage", "maximum", "between", "limit is", "leverage of", "leverage is"] {
        if let Some(pos) = lower.find(marker) {
            let tail = &lower[pos + marker.len()..];
            let mut nums: Vec<i64> = Vec::new();
            let mut cur = String::new();
            for ch in tail.chars() {
                if ch.is_ascii_digit() {
                    cur.push(ch);
                } else if !cur.is_empty() {
                    if let Ok(n) = cur.parse::<i64>() {
                        nums.push(n);
                    }
                    cur.clear();
                }
            }
            if !cur.is_empty() {
                if let Ok(n) = cur.parse::<i64>() {
                    nums.push(n);
                }
            }
            if let Some(&last_or_max) = nums.iter().max() {
                if last_or_max > 0 {
                    return Some(last_or_max);
                }
            }
        }
    }
    None
}

async fn fetch_max_lev(
    ctx: &Arc<RwLock<BotContext>>,
    client: &BinanceClient,
    sym: &str,
    last_err: Option<&BinanceError>,
) -> Option<i64> {
    let mut found: Option<i64> = None;
    match client
        .request(Method::GET, "/fapi/v1/leverageBracket", &[("symbol", sym.to_string())], true)
        .await
    {
        Ok(br_data) => {
            let brackets = if let Some(arr) = br_data.as_array() {
                arr.first()
                    .and_then(|v| v.get("brackets"))
                    .and_then(|v| v.as_array())
                    .cloned()
            } else {
                br_data.get("brackets").and_then(|v| v.as_array()).cloned()
            };
            if let Some(b) = brackets {
                if let Some(init_lev) = b.first().and_then(|x| x.get("initialLeverage")).and_then(|v| v.as_i64()) {
                    if init_lev > 0 {
                        found = Some(init_lev);
                    }
                }
            }
        }
        Err(e) => {
            ctx.write().await.add_log(
                format!("{}: gagal membaca leverageBracket ({})", sym, e.msg),
                "dim",
                "info",
            );
        }
    }
    if found.is_none() {
        if let Some(exc) = last_err {
            found = extract_max_lev_from_msg(&exc.msg);
        }
    }
    found
}

pub async fn setup_symbol(
    ctx: &Arc<RwLock<BotContext>>,
    client: &BinanceClient,
    sym: &str,
    lev: i64,
    leverage_mode: &str,
) -> i64 {
    if let Err(exc) = client
        .request(
            Method::POST,
            "/fapi/v1/marginType",
            &[("symbol", sym.to_string()), ("marginType", "CROSSED".to_string())],
            true,
        )
        .await
    {
        if exc.code != Some(-4046) {
            ctx.write()
                .await
                .add_log(format!("{}: set CROSSED ({})", sym, exc.msg), "yellow", "warning");
        }
    }

    let is_auto_max = leverage_mode.trim().eq_ignore_ascii_case("auto_max");
    if is_auto_max {
        let max_lev = fetch_max_lev(ctx, client, sym, None).await;
        if let Some(ml) = max_lev.filter(|&x| x > 0) {
            match client
                .request(
                    Method::POST,
                    "/fapi/v1/leverage",
                    &[("symbol", sym.to_string()), ("leverage", ml.to_string())],
                    true,
                )
                .await
            {
                Ok(r) => {
                    let actual = r.get("leverage").and_then(|v| v.as_i64()).unwrap_or(ml);
                    ctx.write().await.add_log(
                        format!("⚡ {}: Auto Max Leverage aktif -> x{}", sym, actual),
                        "bright_green",
                        "success",
                    );
                    return actual;
                }
                Err(e) => {
                    ctx.write().await.add_log(
                        format!("⚠️ {}: set auto max leverage x{} ditolak ({}), mencoba tier di bawahnya...", sym, ml, e.msg),
                        "yellow",
                        "warning",
                    );
                }
            }
        }
        for test_lev in [125_i64, 100, 75, 50, 40, 25, 20, 15, 10, 5, 2, 1] {
            if max_lev.is_some_and(|ml| test_lev > ml) {
                continue;
            }
            if let Ok(r) = client
                .request(
                    Method::POST,
                    "/fapi/v1/leverage",
                    &[("symbol", sym.to_string()), ("leverage", test_lev.to_string())],
                    true,
                )
                .await
            {
                let actual = r.get("leverage").and_then(|v| v.as_i64()).unwrap_or(test_lev);
                ctx.write().await.add_log(
                    format!("⚡ {}: Auto Max Leverage aktif -> x{}", sym, actual),
                    "bright_green",
                    "success",
                );
                return actual;
            }
        }
    }

    let manual_err = match client
        .request(
            Method::POST,
            "/fapi/v1/leverage",
            &[("symbol", sym.to_string()), ("leverage", lev.to_string())],
            true,
        )
        .await
    {
        Ok(r) => {
            let actual = r.get("leverage").and_then(|v| v.as_i64()).unwrap_or(lev);
            if actual != lev {
                ctx.write().await.add_log(
                    format!("⚡ {}: leverage dibatasi Binance menjadi x{}", sym, actual),
                    "yellow",
                    "warning",
                );
            }
            return actual;
        }
        Err(e) => e,
    };

    ctx.write().await.add_log(
        format!(
            "⚠️ {}: set leverage x{} ditolak Binance ({}). Mencari leverage maksimal...",
            sym, lev, manual_err.msg
        ),
        "yellow",
        "warning",
    );

    let max_lev = fetch_max_lev(ctx, client, sym, Some(&manual_err)).await;
    if let Some(ml) = max_lev.filter(|&x| x > 0) {
        let target_lev = lev.min(ml);
        match client
            .request(
                Method::POST,
                "/fapi/v1/leverage",
                &[("symbol", sym.to_string()), ("leverage", target_lev.to_string())],
                true,
            )
            .await
        {
            Ok(r) => {
                let actual = r.get("leverage").and_then(|v| v.as_i64()).unwrap_or(target_lev);
                ctx.write().await.add_log(
                    format!("✅ {}: Proteksi Aktif! Leverage diminta x{} otomatis di-clamp ke batas max koin x{}.", sym, lev, actual),
                    "bright_green",
                    "success",
                );
                return actual;
            }
            Err(e2) => {
                ctx.write().await.add_log(
                    format!("⚠️ {}: set leverage clamp x{} gagal: {}", sym, target_lev, e2.msg),
                    "yellow",
                    "warning",
                );
            }
        }
    }

    for test_lev in [75_i64, 50, 40, 25, 20, 15, 10, 5, 2, 1] {
        if test_lev < lev {
            if let Ok(r) = client
                .request(
                    Method::POST,
                    "/fapi/v1/leverage",
                    &[("symbol", sym.to_string()), ("leverage", test_lev.to_string())],
                    true,
                )
                .await
            {
                let actual = r.get("leverage").and_then(|v| v.as_i64()).unwrap_or(test_lev);
                ctx.write().await.add_log(
                    format!("✅ {}: Proteksi Aktif! Leverage diminta x{} otomatis di-clamp ke max koin x{}.", sym, lev, actual),
                    "bright_green",
                    "success",
                );
                return actual;
            }
        }
    }

    if let Ok(Value::Array(pos_data)) = client
        .request(Method::GET, "/fapi/v3/positionRisk", &[("symbol", sym.to_string())], true)
        .await
    {
        for p in pos_data {
            if p.get("symbol").and_then(|v| v.as_str()) == Some(sym) {
                let cur_lev = val_i64(p.get("leverage"));
                if cur_lev > 0 {
                    ctx.write().await.add_log(
                        format!("⚡ {}: Menggunakan leverage aktif akun di Binance: x{}.", sym, cur_lev),
                        "yellow",
                        "info",
                    );
                    return cur_lev;
                }
            }
        }
    }

    let fallback = max_lev.filter(|&x| x > 0).unwrap_or(20);
    ctx.write().await.add_log(
        format!("⚠️ {}: Gagal mengatur leverage, fallback aman menggunakan x{}.", sym, fallback),
        "bright_red",
        "warning",
    );
    fallback
}
