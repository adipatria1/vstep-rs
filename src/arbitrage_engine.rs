#![allow(dead_code)]

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use futures_util::StreamExt;
use reqwest::Method;
use rust_decimal::RoundingStrategy;
use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::{Mutex, Notify, RwLock};
use tokio_tungstenite::{connect_async, tungstenite::Message};

use crate::binance_rest::{BinanceClient, SymbolInfo};
use crate::config::ArbStatPair;
use crate::market_workers::WSS_ENDPOINTS;
use crate::state::{
    dstr, format_utc_hms_and_full, interval_ms, now_ms, quantize, BotContext, DEMO_REST_URL,
    FAPI_REST_URL, LIVE_REST_URL,
};
use crate::trader_strategies::{fmt_price, quantize_f64, HEDGE_MAX_MARGIN_PCT, MIN_LEG_MARGIN_USDT, MIN_LEG_NOTIONAL_USDT};

#[derive(Clone, Debug)]
pub struct PairArbCfg {
    pub is_live: bool,
    pub rest_url: String,
    pub leverage: i64,
    pub strategy: String, // "cross_pair_ols" | "dual_quote"
    pub ols_tf: String,
    pub ols_bars: usize,
    pub entry_z: f64,
    pub exit_z: f64,
    pub min_corr: f64,
    pub leverage_mode: String,
    pub margin_type: String,
    pub margin_pct: f64,
    pub margin_fixed: f64,
    pub max_active_pairs: usize,
    pub window_sec: f64,
    pub min_samples: usize,
    pub entry_dev_bps: f64,
    pub exit_dev_bps: f64,
    pub min_net_bps: f64,
    pub est_fee_bps: f64,
    pub sl_bps: f64,
    pub max_hold_sec: f64,
    pub cooldown_sec: f64,
    pub exec_mode: String, // "dual_maker" | "maker_hedge" | "market"
    pub maker_timeout_ms: u64,
    pub allow_short_usdc: bool,
    pub tp_bps: f64,
    pub trail_act_bps: f64,
    pub trail_cb_bps: f64,
    pub exit_exec_mode: String, // "market" | "maker_fallback" | "maker_both_fallback"
    pub exit_maker_timeout_ms: u64,
}

#[derive(Clone, Debug)]
pub struct OlsStats {
    pub alpha: f64,
    pub beta: f64,
    pub corr: f64,
    pub res_mean: f64,
    pub res_std: f64,
}

pub fn calc_ols_stats(xs: &[f64], ys: &[f64]) -> OlsStats {
    let n = xs.len();
    if n < 5 || ys.len() != n {
        return OlsStats {
            alpha: 0.0,
            beta: 1.0,
            corr: 0.0,
            res_mean: 0.0,
            res_std: 0.0,
        };
    }
    let nf = n as f64;
    let mx = xs.iter().sum::<f64>() / nf;
    let my = ys.iter().sum::<f64>() / nf;
    let sxx: f64 = xs.iter().map(|&x| (x - mx).powi(2)).sum();
    let syy: f64 = ys.iter().map(|&y| (y - my).powi(2)).sum();
    let sxy: f64 = xs.iter().zip(ys.iter()).map(|(&x, &y)| (x - mx) * (y - my)).sum();
    if sxx <= 1e-12 || syy <= 1e-12 {
        return OlsStats {
            alpha: my - mx,
            beta: 1.0,
            corr: 0.0,
            res_mean: 0.0,
            res_std: 0.0,
        };
    }
    let beta = (sxy / sxx).clamp(0.2, 3.0);
    let alpha = my - beta * mx;
    let corr = sxy / (sxx * syy).sqrt();
    let res: Vec<f64> = xs.iter().zip(ys.iter()).map(|(&x, &y)| y - (alpha + beta * x)).collect();
    let rm = res.iter().sum::<f64>() / nf;
    let rv: f64 = res.iter().map(|&v| (v - rm).powi(2)).sum::<f64>() / nf;
    OlsStats {
        alpha,
        beta,
        corr,
        res_mean: rm,
        res_std: rv.max(1e-12).sqrt(),
    }
}

#[derive(Debug)]
pub struct ArbOrderWatch {
    pub notify: Notify,
    pub status: RwLock<String>,
    pub qty: Mutex<f64>,
    pub avg: Mutex<f64>,
}

#[derive(Clone)]
pub struct ArbOrderWatchers {
    pub map: Arc<Mutex<HashMap<i64, Arc<ArbOrderWatch>>>>,
    pub user_ws_ready: Arc<AtomicBool>,
}

impl ArbOrderWatchers {
    pub fn new() -> Self {
        Self {
            map: Arc::new(Mutex::new(HashMap::new())),
            user_ws_ready: Arc::new(AtomicBool::new(false)),
        }
    }

    pub async fn register(&self, oid: i64) -> Arc<ArbOrderWatch> {
        let mut guard = self.map.lock().await;
        Arc::clone(guard.entry(oid).or_insert_with(|| {
            Arc::new(ArbOrderWatch {
                notify: Notify::new(),
                status: RwLock::new(String::new()),
                qty: Mutex::new(0.0),
                avg: Mutex::new(0.0),
            })
        }))
    }

    pub async fn cleanup(&self, oid: i64) {
        self.map.lock().await.remove(&oid);
    }

    pub async fn dispatch_order_update(&self, order_obj: &Value) {
        let oid = val_i64(order_obj.get("i"));
        if oid <= 0 {
            return;
        }
        let rec = {
            let guard = self.map.lock().await;
            guard.get(&oid).cloned()
        };
        let Some(watch) = rec else {
            return;
        };
        let st = order_obj.get("X").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let qty = val_f64(order_obj.get("z"));
        let avg = {
            let ap = val_f64(order_obj.get("ap"));
            if ap > 0.0 { ap } else { val_f64(order_obj.get("L")) }
        };
        *watch.status.write().await = st.clone();
        *watch.qty.lock().await = qty;
        if avg > 0.0 {
            *watch.avg.lock().await = avg;
        }
        if is_terminal_order_state(&st) {
            watch.notify.notify_waiters();
        }
    }
}

fn is_terminal_order_state(st: &str) -> bool {
    matches!(st, "FILLED" | "CANCELED" | "EXPIRED" | "REJECTED")
}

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

#[derive(Clone, Debug)]
pub struct PairArbPosition {
    pub coin: String,
    pub usdc_sym: String,
    pub usdt_sym: String,
    pub side: i32, // +1 = Long A / Short B, -1 = Short A / Long B
    pub qty: f64,
    pub usdc_entry: f64,
    pub usdt_entry: f64,
    pub entry_gap_bps: f64,
    pub entry_dev_bps: f64,
    pub entry_time_ms: i64,
    pub margin_total: f64,
    pub qty_b: f64,
    pub beta_entry: f64,
    pub z_entry: f64,
    pub corr_entry: f64,
    pub peak_net_bps: f64,
    pub trail_active: bool,
    pub closing: bool,
    pub entry_usdc_oid: Option<i64>,
    pub entry_usdt_oid: Option<i64>,
    pub api_usdc_upnl: Option<f64>,
    pub api_usdt_upnl: Option<f64>,
    pub api_upnl_ts_ms: i64,
}

#[derive(Clone, Debug)]
pub struct PairArbSnapshot {
    pub coin: String,
    pub strategy: String,
    pub usdc_mid: f64,
    pub usdt_mid: f64,
    pub usdc_str: String,
    pub usdt_str: String,
    pub gap_bps: Option<f64>,
    pub mean_bps: Option<f64>,
    pub std_bps: f64,
    pub dev_bps: Option<f64>,
    pub beta: f64,
    pub corr: f64,
    pub z_score: Option<f64>,
    pub usdc_spread_bps: f64,
    pub usdt_spread_bps: f64,
    pub book_skew_ms: f64,
    pub quote_age_ms: f64,
    pub samples: usize,
}

#[derive(Clone, Debug)]
pub struct PairArbEngine {
    pub coin: String,
    pub strategy: String,
    pub usdc_sym: String,
    pub usdt_sym: String,
    pub window_sec: f64,
    pub ols_tf: String,
    pub ols_bars: usize,
    pub bar_sec: i64,
    pub usdc_bid: f64,
    pub usdc_ask: f64,
    pub usdc_ts_sec: f64,
    pub usdt_bid: f64,
    pub usdt_ask: f64,
    pub usdt_ts_sec: f64,
    pub gap_samples: VecDeque<(f64, f64)>,
    pub last_gap_bps: Option<f64>,
    pub mean_bps: Option<f64>,
    pub std_bps: f64,
    pub dev_bps: Option<f64>,
    pub ols_log_y: VecDeque<f64>,
    pub ols_log_x: VecDeque<f64>,
    pub ols_alpha: f64,
    pub ols_beta: f64,
    pub ols_corr: f64,
    pub ols_res_mean: f64,
    pub ols_res_std: f64,
    pub last_z: Option<f64>,
    cur_bar_bucket: i64,
    last_mid_a: f64,
    last_mid_b: f64,
}

impl PairArbEngine {
    pub fn new(
        coin: &str,
        window_sec: f64,
        usdc_sym: Option<&str>,
        usdt_sym: Option<&str>,
        strategy: &str,
        ols_tf: &str,
        ols_bars: usize,
    ) -> Self {
        let coin_u = coin.trim().to_ascii_uppercase();
        let strat = if strategy == "cross_pair_ols" || strategy == "dual_quote" {
            strategy.to_string()
        } else {
            "dual_quote".to_string()
        };
        let a_sym = usdc_sym
            .map(|s| s.trim().to_ascii_uppercase())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("{}USDC", coin_u));
        let b_sym = usdt_sym
            .map(|s| s.trim().to_ascii_uppercase())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("{}USDT", coin_u));
        let tf_low = if ols_tf.trim().is_empty() {
            "15m".to_string()
        } else {
            ols_tf.trim().to_ascii_lowercase()
        };
        let bars = ols_bars.max(12);
        let bar_sec = (interval_ms(&tf_low) / 1000).max(60);

        Self {
            coin: coin_u,
            strategy: strat,
            usdc_sym: a_sym,
            usdt_sym: b_sym,
            window_sec: window_sec.max(5.0),
            ols_tf: tf_low,
            ols_bars: bars,
            bar_sec,
            usdc_bid: 0.0,
            usdc_ask: 0.0,
            usdc_ts_sec: 0.0,
            usdt_bid: 0.0,
            usdt_ask: 0.0,
            usdt_ts_sec: 0.0,
            gap_samples: VecDeque::with_capacity(256),
            last_gap_bps: None,
            mean_bps: None,
            std_bps: 0.0,
            dev_bps: None,
            ols_log_y: VecDeque::with_capacity(bars),
            ols_log_x: VecDeque::with_capacity(bars),
            ols_alpha: 0.0,
            ols_beta: 1.0,
            ols_corr: 0.0,
            ols_res_mean: 0.0,
            ols_res_std: 0.0,
            last_z: None,
            cur_bar_bucket: 0,
            last_mid_a: 0.0,
            last_mid_b: 0.0,
        }
    }

    pub fn fmt_px(val: f64) -> String {
        if val <= 0.0 || !val.is_finite() {
            return "-".into();
        }
        let dec = if val >= 1000.0 {
            2
        } else if val >= 10.0 {
            3
        } else if val >= 1.0 {
            4
        } else if val >= 0.05 {
            5
        } else {
            6
        };
        fmt_price(dec, Some(val))
    }

    pub fn seed_ols_klines(&mut self, klines_a: &[(i64, f64)], klines_b: &[(i64, f64)]) {
        let mut ma: HashMap<i64, f64> = HashMap::new();
        for &(t, c) in klines_a {
            if c > 0.0 {
                ma.insert(t, c);
            }
        }
        let mut mb: HashMap<i64, f64> = HashMap::new();
        for &(t, c) in klines_b {
            if c > 0.0 {
                mb.insert(t, c);
            }
        }
        let mut ts: Vec<i64> = ma.keys().filter(|t| mb.contains_key(t)).copied().collect();
        ts.sort_unstable();
        if ts.len() < 6 {
            return;
        }
        let closed_all = &ts[..ts.len() - 1];
        let start = closed_all.len().saturating_sub(self.ols_bars);
        let closed_ts = &closed_all[start..];
        self.ols_log_y.clear();
        self.ols_log_x.clear();
        for &t in closed_ts {
            self.ols_log_y.push_back(ma[&t].ln());
            self.ols_log_x.push_back(mb[&t].ln());
        }
        let xs: Vec<f64> = self.ols_log_x.iter().copied().collect();
        let ys: Vec<f64> = self.ols_log_y.iter().copied().collect();
        let st = calc_ols_stats(&xs, &ys);
        self.ols_alpha = st.alpha;
        self.ols_beta = st.beta;
        self.ols_corr = st.corr;
        self.ols_res_mean = st.res_mean;
        self.ols_res_std = st.res_std;
        let last_t = *closed_ts.last().unwrap();
        self.cur_bar_bucket = ((last_t / 1000) / self.bar_sec) + 1;
        let latest_t = *ts.last().unwrap();
        self.last_mid_a = ma[&latest_t];
        self.last_mid_b = mb[&latest_t];
        if self.ols_res_std > 0.0 && self.last_mid_a > 0.0 && self.last_mid_b > 0.0 {
            let res_now = self.last_mid_a.ln() - (self.ols_alpha + self.ols_beta * self.last_mid_b.ln());
            let dev_res = res_now - self.ols_res_mean;
            self.last_z = Some(dev_res / self.ols_res_std);
            self.last_gap_bps = Some(dev_res * 10_000.0);
            self.mean_bps = Some(0.0);
            self.dev_bps = self.last_gap_bps;
        }
    }

    pub fn update_book(&mut self, is_usdc: bool, bid: f64, ask: f64, ts_sec: f64) {
        if bid <= 0.0 || ask <= 0.0 {
            return;
        }
        let now_s = if ts_sec > 0.0 {
            ts_sec
        } else {
            (now_ms() as f64) / 1000.0
        };
        if is_usdc {
            self.usdc_bid = bid;
            self.usdc_ask = ask;
            self.usdc_ts_sec = now_s;
        } else {
            self.usdt_bid = bid;
            self.usdt_ask = ask;
            self.usdt_ts_sec = now_s;
        }

        if self.usdc_bid <= 0.0 || self.usdt_bid <= 0.0 {
            return;
        }
        let usdc_mid = (self.usdc_bid + self.usdc_ask) * 0.5;
        let usdt_mid = (self.usdt_bid + self.usdt_ask) * 0.5;
        if usdc_mid <= 0.0 || usdt_mid <= 0.0 {
            return;
        }

        if self.strategy == "cross_pair_ols" {
            let bucket = (now_s / (self.bar_sec as f64)) as i64;
            if self.cur_bar_bucket == 0 {
                self.cur_bar_bucket = bucket;
            } else if bucket > self.cur_bar_bucket && self.last_mid_a > 0.0 && self.last_mid_b > 0.0 {
                if self.ols_log_y.len() >= self.ols_bars {
                    self.ols_log_y.pop_front();
                }
                if self.ols_log_x.len() >= self.ols_bars {
                    self.ols_log_x.pop_front();
                }
                self.ols_log_y.push_back(self.last_mid_a.ln());
                self.ols_log_x.push_back(self.last_mid_b.ln());
                let xs: Vec<f64> = self.ols_log_x.iter().copied().collect();
                let ys: Vec<f64> = self.ols_log_y.iter().copied().collect();
                let st = calc_ols_stats(&xs, &ys);
                self.ols_alpha = st.alpha;
                self.ols_beta = st.beta;
                self.ols_corr = st.corr;
                self.ols_res_mean = st.res_mean;
                self.ols_res_std = st.res_std;
                self.cur_bar_bucket = bucket;
            }
            self.last_mid_a = usdc_mid;
            self.last_mid_b = usdt_mid;
            if self.ols_res_std > 0.0 {
                let res_now = usdc_mid.ln() - (self.ols_alpha + self.ols_beta * usdt_mid.ln());
                let dev_res = res_now - self.ols_res_mean;
                self.last_z = Some(dev_res / self.ols_res_std);
                self.last_gap_bps = Some(dev_res * 10_000.0);
                self.mean_bps = Some(0.0);
                self.dev_bps = self.last_gap_bps;
            }
        } else {
            let gap_bps = ((usdc_mid - usdt_mid) / usdt_mid) * 10_000.0;
            self.last_gap_bps = Some(gap_bps);
            self.gap_samples.push_back((now_s, gap_bps));
            let cutoff = now_s - self.window_sec;
            while self.gap_samples.front().is_some_and(|x| x.0 < cutoff) {
                self.gap_samples.pop_front();
            }
            let n = self.gap_samples.len();
            if n > 0 {
                let nf = n as f64;
                let mean_v = self.gap_samples.iter().map(|x| x.1).sum::<f64>() / nf;
                let var_v = self
                    .gap_samples
                    .iter()
                    .map(|x| (x.1 - mean_v).powi(2))
                    .sum::<f64>()
                    / nf;
                self.mean_bps = Some(mean_v);
                self.std_bps = if var_v > 0.0 { var_v.sqrt() } else { 0.0 };
                self.dev_bps = Some(gap_bps - mean_v);
            }
        }
    }

    pub fn snapshot(&self) -> PairArbSnapshot {
        let usdc_mid = if self.usdc_bid > 0.0 {
            (self.usdc_bid + self.usdc_ask) * 0.5
        } else {
            0.0
        };
        let usdt_mid = if self.usdt_bid > 0.0 {
            (self.usdt_bid + self.usdt_ask) * 0.5
        } else {
            0.0
        };
        let usdc_sp = if usdc_mid > 0.0 {
            (self.usdc_ask - self.usdc_bid) / usdc_mid * 10_000.0
        } else {
            0.0
        };
        let usdt_sp = if usdt_mid > 0.0 {
            (self.usdt_ask - self.usdt_bid) / usdt_mid * 10_000.0
        } else {
            0.0
        };
        let has_ts = self.usdc_ts_sec > 0.0 && self.usdt_ts_sec > 0.0;
        let skew_ms = if has_ts {
            (self.usdc_ts_sec - self.usdt_ts_sec).abs() * 1000.0
        } else {
            0.0
        };
        let now_s = (now_ms() as f64) / 1000.0;
        let age_ms = if has_ts {
            ((now_s - self.usdc_ts_sec.min(self.usdt_ts_sec)) * 1000.0).max(0.0)
        } else {
            0.0
        };
        PairArbSnapshot {
            coin: self.coin.clone(),
            strategy: self.strategy.clone(),
            usdc_mid,
            usdt_mid,
            usdc_str: Self::fmt_px(usdc_mid),
            usdt_str: Self::fmt_px(usdt_mid),
            gap_bps: self.last_gap_bps,
            mean_bps: self.mean_bps,
            std_bps: self.std_bps,
            dev_bps: self.dev_bps,
            beta: self.ols_beta,
            corr: self.ols_corr,
            z_score: self.last_z,
            usdc_spread_bps: usdc_sp,
            usdt_spread_bps: usdt_sp,
            book_skew_ms: skew_ms,
            quote_age_ms: age_ms,
            samples: if self.strategy == "cross_pair_ols" {
                self.ols_log_y.len()
            } else {
                self.gap_samples.len()
            },
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct ArbDualPairRow {
    pub coin: String,
    pub usdc_sym: String,
    pub usdt_sym: String,
    pub usdc_mid: f64,
    pub usdt_mid: f64,
    pub gap_bps: f64,
    pub usdc_spread_bps: f64,
    pub usdt_spread_bps: f64,
    pub vol_usdc_m: f64,
    pub vol_usdt_m: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct ArbCrossPairRow {
    pub coin: String,
    pub usdc_sym: String,
    pub usdt_sym: String,
    pub usdc_mid: f64,
    pub usdt_mid: f64,
    pub beta: f64,
    pub corr: f64,
    pub z_score: f64,
    pub gap_bps: f64,
    pub usdc_spread_bps: f64,
    pub usdt_spread_bps: f64,
    pub bars: usize,
    #[serde(skip_serializing)]
    pub klines_a: Vec<(i64, f64)>,
    #[serde(skip_serializing)]
    pub klines_b: Vec<(i64, f64)>,
}

pub async fn discover_dual_usdc_pairs(
    http: &reqwest::Client,
    is_live: bool,
    coins_filter: Option<&[String]>,
    min_vol_m: f64,
    limit: usize,
) -> Vec<ArbDualPairRow> {
    let base = if is_live { LIVE_REST_URL } else { DEMO_REST_URL };
    let Ok(r1) = http
        .get(format!("{}/fapi/v1/exchangeInfo", base))
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
    else {
        return Vec::new();
    };
    if !r1.status().is_success() {
        return Vec::new();
    }
    let Ok(ex_data) = r1.json::<Value>().await else {
        return Vec::new();
    };

    let mut perps: HashSet<String> = HashSet::new();
    if let Some(arr) = ex_data.get("symbols").and_then(|v| v.as_array()) {
        for s in arr {
            let st = s.get("status").and_then(|v| v.as_str()) == Some("TRADING");
            let ct = s.get("contractType").and_then(|v| v.as_str()) == Some("PERPETUAL");
            if st && ct {
                if let Some(sym) = s.get("symbol").and_then(|v| v.as_str()) {
                    perps.insert(sym.to_string());
                }
            }
        }
    }

    let mut dual_coins: Vec<String> = perps
        .iter()
        .filter_map(|k| {
            let base_c = k.strip_suffix("USDC")?;
            if perps.contains(&format!("{}USDT", base_c)) {
                Some(base_c.to_string())
            } else {
                None
            }
        })
        .collect();
    dual_coins.sort();
    if dual_coins.is_empty() {
        return Vec::new();
    }

    let has_filter = coins_filter.is_some_and(|c| !c.is_empty());
    if let Some(filter_list) = coins_filter.filter(|c| !c.is_empty()) {
        let avail: HashSet<String> = dual_coins.iter().cloned().collect();
        let mut want = Vec::new();
        let mut seen = HashSet::new();
        for c in filter_list {
            let cu = c
                .trim()
                .to_ascii_uppercase()
                .replace("USDT", "")
                .replace("USDC", "");
            if !cu.is_empty() && avail.contains(&cu) && seen.insert(cu.clone()) {
                want.push(cu);
            }
        }
        dual_coins = want;
    }
    if dual_coins.is_empty() {
        return Vec::new();
    }

    let mut book_map: HashMap<String, (f64, f64)> = HashMap::new();
    if let Ok(r2) = http
        .get(format!("{}/fapi/v1/ticker/bookTicker", base))
        .timeout(std::time::Duration::from_secs(8))
        .send()
        .await
    {
        if r2.status().is_success() {
            if let Ok(Value::Array(items)) = r2.json::<Value>().await {
                for it in items {
                    if let Some(sym) = it.get("symbol").and_then(|v| v.as_str()) {
                        book_map.insert(
                            sym.to_string(),
                            (val_f64(it.get("bidPrice")), val_f64(it.get("askPrice"))),
                        );
                    }
                }
            }
        }
    }

    let mut vol_map: HashMap<String, f64> = HashMap::new();
    if let Ok(r3) = http
        .get(format!("{}/fapi/v1/ticker/24hr", base))
        .timeout(std::time::Duration::from_secs(8))
        .send()
        .await
    {
        if r3.status().is_success() {
            if let Ok(Value::Array(items)) = r3.json::<Value>().await {
                for it in items {
                    if let Some(sym) = it.get("symbol").and_then(|v| v.as_str()) {
                        vol_map.insert(sym.to_string(), val_f64(it.get("quoteVolume")));
                    }
                }
            }
        }
    }

    let min_vol_usd = min_vol_m.max(0.0) * 1_000_000.0;
    let mut rows = Vec::new();
    for coin in dual_coins {
        let usdt_s = format!("{}USDT", coin);
        let usdc_s = format!("{}USDC", coin);
        let qvol_usdt = vol_map.get(&usdt_s).copied().unwrap_or(0.0);
        let qvol_usdc = vol_map.get(&usdc_s).copied().unwrap_or(0.0);
        if !has_filter && min_vol_usd > 0.0 && qvol_usdt.max(qvol_usdc) < min_vol_usd {
            continue;
        }
        let (b1_bid, b1_ask) = book_map.get(&usdt_s).copied().unwrap_or((0.0, 0.0));
        let (b2_bid, b2_ask) = book_map.get(&usdc_s).copied().unwrap_or((0.0, 0.0));
        let mid_usdt = if b1_bid > 0.0 && b1_ask > 0.0 {
            (b1_bid + b1_ask) * 0.5
        } else {
            0.0
        };
        let mid_usdc = if b2_bid > 0.0 && b2_ask > 0.0 {
            (b2_bid + b2_ask) * 0.5
        } else {
            0.0
        };
        let gap_bps = if mid_usdt > 0.0 && mid_usdc > 0.0 {
            (mid_usdc - mid_usdt) / mid_usdt * 10_000.0
        } else {
            0.0
        };
        let sp_usdt = if mid_usdt > 0.0 {
            (b1_ask - b1_bid) / mid_usdt * 10_000.0
        } else {
            0.0
        };
        let sp_usdc = if mid_usdc > 0.0 {
            (b2_ask - b2_bid) / mid_usdc * 10_000.0
        } else {
            0.0
        };
        let r2 = |v: f64| (v * 100.0).round() / 100.0;
        let r1 = |v: f64| (v * 10.0).round() / 10.0;
        rows.push(ArbDualPairRow {
            coin,
            usdc_sym: usdc_s,
            usdt_sym: usdt_s,
            usdc_mid: mid_usdc,
            usdt_mid: mid_usdt,
            gap_bps: r2(gap_bps),
            usdc_spread_bps: r2(sp_usdc),
            usdt_spread_bps: r2(sp_usdt),
            vol_usdc_m: r1(qvol_usdc / 1_000_000.0),
            vol_usdt_m: r1(qvol_usdt / 1_000_000.0),
        });
    }

    if !has_filter {
        rows.sort_by(|a, b| (b.vol_usdc_m + b.vol_usdt_m).total_cmp(&(a.vol_usdc_m + a.vol_usdt_m)));
        rows.truncate(limit.max(1));
    }
    rows
}

pub async fn discover_cross_pairs(
    http: &reqwest::Client,
    pair_specs: &[ArbStatPair],
    is_live: bool,
    ols_tf: &str,
    ols_bars: usize,
) -> Vec<ArbCrossPairRow> {
    if pair_specs.is_empty() {
        return Vec::new();
    }
    let base = if is_live { LIVE_REST_URL } else { DEMO_REST_URL };
    let Ok(r1) = http
        .get(format!("{}/fapi/v1/exchangeInfo", base))
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
    else {
        return Vec::new();
    };
    if !r1.status().is_success() {
        return Vec::new();
    }
    let Ok(ex_data) = r1.json::<Value>().await else {
        return Vec::new();
    };

    let mut perps: HashSet<String> = HashSet::new();
    if let Some(arr) = ex_data.get("symbols").and_then(|v| v.as_array()) {
        for s in arr {
            let st = s.get("status").and_then(|v| v.as_str()) == Some("TRADING");
            let ct = s.get("contractType").and_then(|v| v.as_str()) == Some("PERPETUAL");
            if st && ct {
                if let Some(sym) = s.get("symbol").and_then(|v| v.as_str()) {
                    perps.insert(sym.to_string());
                }
            }
        }
    }

    let mut book_map: HashMap<String, (f64, f64)> = HashMap::new();
    if let Ok(r2) = http
        .get(format!("{}/fapi/v1/ticker/bookTicker", base))
        .timeout(std::time::Duration::from_secs(8))
        .send()
        .await
    {
        if r2.status().is_success() {
            if let Ok(Value::Array(items)) = r2.json::<Value>().await {
                for it in items {
                    if let Some(sym) = it.get("symbol").and_then(|v| v.as_str()) {
                        book_map.insert(
                            sym.to_string(),
                            (val_f64(it.get("bidPrice")), val_f64(it.get("askPrice"))),
                        );
                    }
                }
            }
        }
    }

    let mut needed_set = HashSet::new();
    for sp in pair_specs {
        if perps.contains(&sp.leg_a) && perps.contains(&sp.leg_b) {
            needed_set.insert(sp.leg_a.clone());
            needed_set.insert(sp.leg_b.clone());
        }
    }
    if needed_set.is_empty() {
        return Vec::new();
    }
    let mut needed_syms: Vec<String> = needed_set.into_iter().collect();
    needed_syms.sort();

    let kline_limit = ols_bars.max(12).saturating_add(8).clamp(60, 240);
    let kline_lim_str = kline_limit.to_string();
    let mut join_set = tokio::task::JoinSet::new();
    for sym in needed_syms {
        let http_c = http.clone();
        let tf_c = ols_tf.to_string();
        let lim_c = kline_lim_str.clone();
        join_set.spawn(async move {
            let mut out: Vec<(i64, f64)> = Vec::new();
            if let Ok(resp) = http_c
                .get(FAPI_REST_URL)
                .query(&[
                    ("symbol", sym.as_str()),
                    ("interval", tf_c.as_str()),
                    ("limit", lim_c.as_str()),
                ])
                .timeout(std::time::Duration::from_secs(10))
                .send()
                .await
            {
                if resp.status().is_success() {
                    if let Ok(Value::Array(raw)) = resp.json::<Value>().await {
                        for item in raw {
                            if let Some(arr) = item.as_array() {
                                if arr.len() >= 5 {
                                    let t = val_i64(arr.first());
                                    let c = val_f64(arr.get(4));
                                    if c > 0.0 {
                                        out.push((t, c));
                                    }
                                }
                            }
                        }
                    }
                }
            }
            (sym, out)
        });
    }

    let mut klines_map: HashMap<String, Vec<(i64, f64)>> = HashMap::new();
    while let Some(res) = join_set.join_next().await {
        if let Ok((sym, k)) = res {
            klines_map.insert(sym, k);
        }
    }

    let mut rows = Vec::new();
    for sp in pair_specs {
        let (sa, sb) = (&sp.leg_a, &sp.leg_b);
        if !perps.contains(sa) || !perps.contains(sb) {
            continue;
        }
        let (a_bid, a_ask) = book_map.get(sa).copied().unwrap_or((0.0, 0.0));
        let (b_bid, b_ask) = book_map.get(sb).copied().unwrap_or((0.0, 0.0));
        let mid_a = if a_bid > 0.0 && a_ask > 0.0 {
            (a_bid + a_ask) * 0.5
        } else {
            0.0
        };
        let mid_b = if b_bid > 0.0 && b_ask > 0.0 {
            (b_bid + b_ask) * 0.5
        } else {
            0.0
        };
        let sp_a = if mid_a > 0.0 {
            (a_ask - a_bid) / mid_a * 10_000.0
        } else {
            0.0
        };
        let sp_b = if mid_b > 0.0 {
            (b_ask - b_bid) / mid_b * 10_000.0
        } else {
            0.0
        };

        let ka = klines_map.get(sa).cloned().unwrap_or_default();
        let kb = klines_map.get(sb).cloned().unwrap_or_default();
        let mut tmp = PairArbEngine::new(
            &sp.label,
            90.0,
            Some(sa),
            Some(sb),
            "cross_pair_ols",
            ols_tf,
            ols_bars,
        );
        tmp.seed_ols_klines(&ka, &kb);
        let (z_now, dev_bps) = if mid_a > 0.0 && mid_b > 0.0 && tmp.ols_res_std > 0.0 {
            let res_now = mid_a.ln() - (tmp.ols_alpha + tmp.ols_beta * mid_b.ln());
            let dev_res = res_now - tmp.ols_res_mean;
            (dev_res / tmp.ols_res_std, dev_res * 10_000.0)
        } else {
            (tmp.last_z.unwrap_or(0.0), tmp.dev_bps.unwrap_or(0.0))
        };

        let r3 = |v: f64| (v * 1000.0).round() / 1000.0;
        let r2 = |v: f64| (v * 100.0).round() / 100.0;
        rows.push(ArbCrossPairRow {
            coin: sp.label.clone(),
            usdc_sym: sa.clone(),
            usdt_sym: sb.clone(),
            usdc_mid: mid_a,
            usdt_mid: mid_b,
            beta: r3(tmp.ols_beta),
            corr: r3(tmp.ols_corr),
            z_score: r2(z_now),
            gap_bps: r2(dev_bps),
            usdc_spread_bps: r2(sp_a),
            usdt_spread_bps: r2(sp_b),
            bars: tmp.ols_log_y.len(),
            klines_a: ka,
            klines_b: kb,
        });
    }
    rows
}

pub async fn ensure_multi_assets_margin(
    ctx: &Arc<RwLock<BotContext>>,
    client: &BinanceClient,
) -> bool {
    match client
        .request(Method::GET, "/fapi/v1/multiAssetsMargin", &[], true)
        .await
    {
        Ok(res) => {
            let is_multi = res
                .get("multiAssetsMargin")
                .map(|v| v.as_bool() == Some(true) || v.as_str() == Some("true"))
                .unwrap_or(false);
            if is_multi {
                return true;
            }
            match client
                .request(
                    Method::POST,
                    "/fapi/v1/multiAssetsMargin",
                    &[("multiAssetsMargin", "true".into())],
                    true,
                )
                .await
            {
                Ok(_) => {
                    ctx.write().await.add_log(
                        "Multi-Assets Margin Mode diaktifkan (kolateral gabungan USDT + USDC).",
                        "bright_green",
                        "success",
                    );
                    true
                }
                Err(exc) => {
                    ctx.write().await.add_log(
                        format!(
                            "Multi-Assets Mode belum aktif ({}). Pastikan tidak ada posisi/order Isolated terbuka.",
                            exc.msg
                        ),
                        "yellow",
                        "warning",
                    );
                    false
                }
            }
        }
        Err(exc) => {
            ctx.write().await.add_log(
                format!("Multi-Assets check gagal: {}", exc.msg),
                "yellow",
                "warning",
            );
            false
        }
    }
}

#[derive(Clone, Debug)]
pub struct VenueFeeInfo {
    pub actual_rt_bps: f64,
    pub usdc_m: f64,
    pub usdc_t: f64,
    pub usdt_m: f64,
    pub usdt_t: f64,
    pub bnb_active: bool,
    pub bnb_bal: f64,
}

pub async fn detect_arb_venue_fee_bps(
    client: &BinanceClient,
    usdc_sym: &str,
    usdt_sym: &str,
    cfg: &PairArbCfg,
) -> Option<VenueFeeInfo> {
    let p_usdc = [("symbol", usdc_sym.to_string())];
    let p_usdt = [("symbol", usdt_sym.to_string())];
    let (cr_c, cr_t, fb_res, bal_res) = tokio::join!(
        client.request(Method::GET, "/fapi/v1/commissionRate", &p_usdc, true),
        client.request(Method::GET, "/fapi/v1/commissionRate", &p_usdt, true),
        client.request(Method::GET, "/fapi/v1/feeBurn", &[], true),
        client.request(Method::GET, "/fapi/v3/balance", &[], true),
    );

    let (Ok(c_val), Ok(t_val)) = (cr_c, cr_t) else {
        return None;
    };
    let usdc_m = val_f64(c_val.get("makerCommissionRate")) * 10_000.0;
    let usdc_t = val_f64(c_val.get("takerCommissionRate")) * 10_000.0;
    let usdt_m = val_f64(t_val.get("makerCommissionRate")) * 10_000.0;
    let usdt_t = val_f64(t_val.get("takerCommissionRate")) * 10_000.0;

    let fee_burn = fb_res
        .ok()
        .and_then(|v| v.get("feeBurn").and_then(|b| b.as_bool()))
        .unwrap_or(false);
    let mut bnb_bal = 0.0;
    if let Ok(Value::Array(rows)) = bal_res {
        for r in rows {
            if r.get("asset")
                .and_then(|v| v.as_str())
                .is_some_and(|a| a.eq_ignore_ascii_case("BNB"))
            {
                bnb_bal = val_f64(r.get("balance"));
                break;
            }
        }
    }

    let bnb_active = fee_burn && bnb_bal > 0.001;
    let disc = if bnb_active { 0.9 } else { 1.0 };
    let em = cfg.exec_mode.trim().to_ascii_lowercase();
    let xm = cfg.exit_exec_mode.trim().to_ascii_lowercase();
    let entry_bps = if em == "dual_maker" {
        usdc_m + usdt_m
    } else if em == "maker_hedge" {
        usdc_m + usdt_t
    } else {
        usdc_t + usdt_t
    };
    let exit_bps = if xm == "maker_both_fallback" {
        usdc_m + usdt_m
    } else if xm == "maker_fallback" {
        usdc_m + usdt_t
    } else {
        usdc_t + usdt_t
    };
    let r2 = |v: f64| (v * 100.0).round() / 100.0;
    Some(VenueFeeInfo {
        actual_rt_bps: r2((entry_bps + exit_bps) * disc),
        usdc_m: r2(usdc_m * disc),
        usdc_t: r2(usdc_t * disc),
        usdt_m: r2(usdt_m * disc),
        usdt_t: r2(usdt_t * disc),
        bnb_active,
        bnb_bal,
    })
}

#[derive(Debug)]
pub struct ArbTraderInner {
    pub pos: Option<PairArbPosition>,
    pub cooldown_until_ms: i64,
    pub blocked: Option<String>,
}

pub struct PairArbTrader {
    pub coin: String,
    pub eng: Arc<RwLock<PairArbEngine>>,
    pub client: Arc<BinanceClient>,
    pub usdc_info: SymbolInfo,
    pub usdt_info: SymbolInfo,
    pub cfg: PairArbCfg,
    pub lev: i64,
    pub ctx: Arc<RwLock<BotContext>>,
    pub watchers: ArbOrderWatchers,
    pub common_step: String,
    pub common_min_qty: f64,
    pub common_min_notional: f64,
    pub eval_busy: AtomicBool,
    pub exec_lock: Mutex<()>,
    pub inner: RwLock<ArbTraderInner>,
}

#[derive(Clone, Debug)]
struct GtxLegSpec {
    sym: String,
    side: String,
    passive_px: f64,
    mkt_px: f64,
    info: SymbolInfo,
    qty: f64,
    use_maker: bool,
}

#[derive(Clone, Debug, Default)]
struct MakerLegResult {
    oid: Option<i64>,
    st: String,
    qty: f64,
    avg: f64,
}

impl PairArbTrader {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        coin: String,
        eng: Arc<RwLock<PairArbEngine>>,
        client: Arc<BinanceClient>,
        usdc_info: SymbolInfo,
        usdt_info: SymbolInfo,
        cfg: PairArbCfg,
        lev: i64,
        ctx: Arc<RwLock<BotContext>>,
        watchers: ArbOrderWatchers,
    ) -> Arc<Self> {
        let dec_a: rust_decimal::Decimal = usdc_info.step.parse().unwrap_or_default();
        let dec_b: rust_decimal::Decimal = usdt_info.step.parse().unwrap_or_default();
        let common_step = if dec_a >= dec_b {
            usdc_info.step.clone()
        } else {
            usdt_info.step.clone()
        };
        let common_min_qty = usdc_info.min_qty.max(usdt_info.min_qty);
        let common_min_notional = usdc_info
            .min_notional
            .max(usdt_info.min_notional)
            .max(MIN_LEG_NOTIONAL_USDT);

        Arc::new(Self {
            coin,
            eng,
            client,
            usdc_info,
            usdt_info,
            cfg,
            lev,
            ctx,
            watchers,
            common_step,
            common_min_qty,
            common_min_notional,
            eval_busy: AtomicBool::new(false),
            exec_lock: Mutex::new(()),
            inner: RwLock::new(ArbTraderInner {
                pos: None,
                cooldown_until_ms: 0,
                blocked: None,
            }),
        })
    }

    pub fn calc_pair_pnl_sync(
        &self,
        p: &PairArbPosition,
        eng: &PairArbEngine,
    ) -> (f64, f64, f64) {
        if eng.usdc_bid <= 0.0 || eng.usdt_bid <= 0.0 {
            return (0.0, 0.0, 0.0);
        }
        let qb = if p.qty_b > 0.0 { p.qty_b } else { p.qty };
        let (pnl_usdc, pnl_usdt) = if p.side == 1 {
            (
                (eng.usdc_bid - p.usdc_entry) * p.qty,
                (p.usdt_entry - eng.usdt_ask) * qb,
            )
        } else {
            (
                (p.usdc_entry - eng.usdc_ask) * p.qty,
                (eng.usdt_bid - p.usdt_entry) * qb,
            )
        };
        let gross_usd = pnl_usdc + pnl_usdt;
        let entry_notional = (p.usdc_entry * p.qty + p.usdt_entry * qb) * 0.5;
        let gross_bps = if entry_notional > 0.0 {
            gross_usd / entry_notional * 10_000.0
        } else {
            0.0
        };
        let net_bps = gross_bps - self.cfg.est_fee_bps;
        (gross_usd, gross_bps, net_bps)
    }

    pub fn est_net_usd_sync(p: &PairArbPosition, net_bps: f64) -> f64 {
        let qb = if p.qty_b > 0.0 { p.qty_b } else { p.qty };
        let notional = (p.usdc_entry * p.qty + p.usdt_entry * qb) * 0.5;
        notional * (net_bps / 10_000.0)
    }

    pub async fn est_net_usd_live(&self) -> f64 {
        let p_opt = self.inner.read().await.pos.clone();
        let Some(p) = p_opt else {
            return 0.0;
        };
        let eng = self.eng.read().await;
        let (_, _, net_bps) = self.calc_pair_pnl_sync(&p, &eng);
        Self::est_net_usd_sync(&p, net_bps)
    }

    pub fn side_label(&self, side: i32, usdc_sym: &str, usdt_sym: &str, strat: &str) -> String {
        if strat == "cross_pair_ols" {
            if side == 1 {
                format!("LONG {} / SHORT {}", usdc_sym, usdt_sym)
            } else {
                format!("SHORT {} / LONG {}", usdc_sym, usdt_sym)
            }
        } else if side == 1 {
            "LONG USDC / SHORT USDT".into()
        } else {
            "SHORT USDC / LONG USDT".into()
        }
    }

    pub async fn step_evaluate(self: &Arc<Self>) {
        if self.eval_busy.swap(true, Ordering::AcqRel) {
            return;
        }
        let _guard = self.exec_lock.lock().await;
        self.step_evaluate_inner().await;
        self.eval_busy.store(false, Ordering::Release);
    }

    async fn step_evaluate_inner(self: &Arc<Self>) {
        if self.inner.read().await.blocked.is_some() {
            return;
        }
        let (snap, ols_res_std) = {
            let eng = self.eng.read().await;
            (eng.snapshot(), eng.ols_res_std)
        };
        let (Some(gap_bps), Some(dev_bps)) = (snap.gap_bps, snap.dev_bps) else {
            return;
        };
        let is_ols = snap.strategy == "cross_pair_ols";

        // 1. Evaluate exit if position is active
        let pos_opt = self.inner.read().await.pos.clone();
        if let Some(p_cur) = pos_opt {
            if p_cur.closing {
                return;
            }
            let hold_sec = ((now_ms() - p_cur.entry_time_ms).max(0) as f64) / 1000.0;
            let (gross_usd, gross_bps, net_bps) = {
                let eng = self.eng.read().await;
                self.calc_pair_pnl_sync(&p_cur, &eng)
            };

            let mut log_trail_activate = None;
            let mut updated_peak = p_cur.peak_net_bps;
            let mut updated_trail_active = p_cur.trail_active;
            if updated_peak < -9000.0 || net_bps > updated_peak {
                updated_peak = net_bps;
            }
            let tr_act = self.cfg.trail_act_bps;
            let tr_cb = self.cfg.trail_cb_bps.max(0.0);
            if tr_act > 0.0 && updated_peak >= tr_act && !updated_trail_active {
                updated_trail_active = true;
                log_trail_activate = Some(format!(
                    "[ARB TRAIL] {} Profit Lock aktif @ Peak {:+.2} bps (CB -{} bps)",
                    self.coin, updated_peak, tr_cb
                ));
            }
            if let Some(ref mut p_mut) = self.inner.write().await.pos {
                p_mut.peak_net_bps = updated_peak;
                p_mut.trail_active = updated_trail_active;
            }
            if let Some(m) = log_trail_activate {
                self.ctx.write().await.add_log(m, "cyan", "info");
            }

            let mut reason: Option<&'static str> = None;
            if self.cfg.sl_bps > 0.0 && net_bps <= -self.cfg.sl_bps {
                reason = Some("sl_bps");
            } else if self.cfg.tp_bps > 0.0 && net_bps >= self.cfg.tp_bps {
                reason = Some("take_profit");
            } else if updated_trail_active && net_bps <= (updated_peak - tr_cb) {
                reason = Some("trail_profit");
            } else if self.cfg.max_hold_sec > 0.0 && hold_sec >= self.cfg.max_hold_sec {
                reason = Some("max_hold");
            } else {
                let reverted = if is_ols {
                    if let Some(zv) = snap.z_score {
                        let ez = self.cfg.exit_z.abs();
                        (p_cur.side == 1 && zv >= -ez) || (p_cur.side == -1 && zv <= ez)
                    } else {
                        false
                    }
                } else {
                    (p_cur.side == 1 && dev_bps >= self.cfg.exit_dev_bps)
                        || (p_cur.side == -1 && dev_bps <= -self.cfg.exit_dev_bps)
                };
                if reverted && (is_ols || net_bps >= self.cfg.min_net_bps) && !updated_trail_active {
                    reason = Some("mean_revert");
                }
            }

            if let Some(rsn) = reason {
                self.close_pair(rsn, gap_bps, gross_usd, gross_bps, net_bps)
                    .await;
            }
            return;
        }

        // 2. Evaluate entry
        if now_ms() < self.inner.read().await.cooldown_until_ms {
            return;
        }
        let min_warm = if is_ols {
            12.min(self.cfg.ols_bars.max(12))
        } else {
            self.cfg.min_samples
        };
        if snap.samples < min_warm {
            return;
        }

        if self.cfg.max_active_pairs > 0 {
            let traders_snap = self.ctx.read().await.arb_traders.clone();
            let mut active_cnt = 0usize;
            for t in traders_snap {
                if t.inner.read().await.pos.is_some() {
                    active_cnt += 1;
                }
            }
            if active_cnt >= self.cfg.max_active_pairs {
                return;
            }
        }

        let mut side = 0_i32;
        if is_ols {
            let Some(z_now) = snap.z_score else {
                return;
            };
            if ols_res_std <= 0.0 || snap.corr < self.cfg.min_corr {
                return;
            }
            let ez_in = self.cfg.entry_z.abs();
            if z_now <= -ez_in {
                side = 1;
            } else if self.cfg.allow_short_usdc && z_now >= ez_in {
                side = -1;
            }
        } else if dev_bps <= -self.cfg.entry_dev_bps.abs() {
            side = 1;
        } else if self.cfg.allow_short_usdc && dev_bps >= self.cfg.entry_dev_bps.abs() {
            side = -1;
        }

        if side == 0 {
            return;
        }
        if snap.book_skew_ms > 250.0 || snap.quote_age_ms > 3000.0 {
            return;
        }

        let em = self.cfg.exec_mode.trim().to_ascii_lowercase();
        let xm = self.cfg.exit_exec_mode.trim().to_ascii_lowercase();
        let entry_sp_cost = if em == "dual_maker" {
            0.0
        } else if em == "maker_hedge" {
            snap.usdt_spread_bps * 0.5
        } else {
            (snap.usdc_spread_bps + snap.usdt_spread_bps) * 0.5
        };
        let exit_sp_cost = if xm == "maker_both_fallback" {
            (snap.usdc_spread_bps + snap.usdt_spread_bps) * 0.15
        } else if xm == "maker_fallback" {
            snap.usdt_spread_bps * 0.5
        } else {
            (snap.usdc_spread_bps + snap.usdt_spread_bps) * 0.5
        };
        let book_cost = entry_sp_cost + exit_sp_cost;
        let exp_reversion = dev_bps.abs() + if is_ols { 0.0 } else { self.cfg.exit_dev_bps };
        let exp_net = exp_reversion - book_cost - self.cfg.est_fee_bps;
        if exp_net < self.cfg.min_net_bps {
            return;
        }

        self.open_pair(side, dev_bps, gap_bps, &snap).await;
    }

    async fn calc_pair_qtys(&self, ref_px_a: f64, ref_px_b: f64, beta: f64) -> Option<(f64, f64, f64)> {
        let mut wallet = self.ctx.read().await.account.wallet;
        let mut avail = self.ctx.read().await.account.available;
        if wallet.is_none() {
            if let Ok((w, av, up, eq)) = self.client.fetch_account_balance().await {
                let mut c = self.ctx.write().await;
                if w.is_some() {
                    c.account.wallet = w;
                    wallet = w;
                }
                if av.is_some() {
                    c.account.available = av;
                    avail = av;
                }
                if up.is_some() {
                    c.account.upnl = up;
                }
                if eq.is_some() {
                    c.account.equity_usd = eq;
                }
                c.record_equity_snapshot(false);
            }
        }
        let wallet_val = wallet.unwrap_or(0.0);
        let pair_margin = if self.cfg.margin_type == "fixed" {
            self.cfg.margin_fixed
        } else {
            let pct = self.cfg.margin_pct.min(HEDGE_MAX_MARGIN_PCT * 2.0);
            wallet_val * pct
        };

        if let Some(av) = avail {
            if av < pair_margin {
                return None;
            }
        }

        let lev_f = self.lev.max(1) as f64;
        let strat = self.eng.read().await.strategy.clone();
        if strat != "cross_pair_ols" {
            let leg_margin = pair_margin * 0.5;
            let notional_per_leg = leg_margin * lev_f;
            if !(leg_margin >= MIN_LEG_MARGIN_USDT && notional_per_leg >= self.common_min_notional) {
                return None;
            }
            let max_common = self.usdc_info.max_market_qty.min(self.usdt_info.max_market_qty);
            let mut qf = quantize_f64(
                notional_per_leg / ref_px_a,
                &self.common_step,
                RoundingStrategy::ToZero,
            );
            if max_common.is_finite() && max_common > 0.0 && qf > max_common {
                qf = quantize_f64(max_common, &self.common_step, RoundingStrategy::ToZero);
            }
            if qf < self.common_min_qty || (qf * ref_px_a) < self.common_min_notional {
                return None;
            }
            return Some((qf, qf, pair_margin));
        }

        let b_abs = beta.abs().clamp(0.2, 3.0);
        let w_a = 1.0 / (1.0 + b_abs);
        let w_b = b_abs / (1.0 + b_abs);
        let m_a = pair_margin * w_a;
        let m_b = pair_margin * w_b;
        let not_a = m_a * lev_f;
        let not_b = m_b * lev_f;
        let min_not_a = self.usdc_info.min_notional.max(MIN_LEG_NOTIONAL_USDT);
        let min_not_b = self.usdt_info.min_notional.max(MIN_LEG_NOTIONAL_USDT);
        if !(m_a >= MIN_LEG_MARGIN_USDT
            && m_b >= MIN_LEG_MARGIN_USDT
            && not_a >= min_not_a
            && not_b >= min_not_b)
        {
            return None;
        }
        let mut qa_f = quantize_f64(not_a / ref_px_a, &self.usdc_info.step, RoundingStrategy::ToZero);
        let mut qb_f = quantize_f64(not_b / ref_px_b, &self.usdt_info.step, RoundingStrategy::ToZero);
        if self.usdc_info.max_market_qty.is_finite() && self.usdc_info.max_market_qty > 0.0 && qa_f > self.usdc_info.max_market_qty {
            qa_f = quantize_f64(self.usdc_info.max_market_qty, &self.usdc_info.step, RoundingStrategy::ToZero);
        }
        if self.usdt_info.max_market_qty.is_finite() && self.usdt_info.max_market_qty > 0.0 && qb_f > self.usdt_info.max_market_qty {
            qb_f = quantize_f64(self.usdt_info.max_market_qty, &self.usdt_info.step, RoundingStrategy::ToZero);
        }
        if qa_f < self.usdc_info.min_qty
            || qb_f < self.usdt_info.min_qty
            || (qa_f * ref_px_a) < min_not_a
            || (qb_f * ref_px_b) < min_not_b
        {
            return None;
        }
        Some((qa_f, qb_f, pair_margin))
    }

    async fn fill_order_avg(&self, sym: &str, resp: &Value, fallback_px: f64) -> (Option<i64>, f64, f64) {
        let mut exq = val_f64(resp.get("executedQty"));
        let mut avg = val_f64(resp.get("avgPrice"));
        let oid = resp.get("orderId").and_then(|v| v.as_i64());
        if (exq == 0.0 || avg == 0.0) && oid.is_some() {
            if let Ok(q) = self
                .client
                .request(
                    Method::GET,
                    "/fapi/v1/order",
                    &[("symbol", sym.to_string()), ("orderId", oid.unwrap().to_string())],
                    true,
                )
                .await
            {
                exq = val_f64(q.get("executedQty"));
                avg = val_f64(q.get("avgPrice"));
            }
        }
        if avg <= 0.0 {
            avg = fallback_px;
        }
        (oid, avg, exq)
    }

    async fn run_gtx_legs(
        &self,
        leg_specs: &HashMap<&'static str, GtxLegSpec>,
        reduce_only: bool,
        timeout_ms: u64,
    ) -> HashMap<&'static str, MakerLegResult> {
        let strat_is_ols = self.eng.read().await.strategy == "cross_pair_ols";
        let mut results: HashMap<&'static str, MakerLegResult> = HashMap::new();
        for &k in leg_specs.keys() {
            results.insert(k, MakerLegResult::default());
        }

        let mut place_set = tokio::task::JoinSet::new();
        for (&k, sp) in leg_specs {
            let step_str = if strat_is_ols {
                sp.info.step.as_str()
            } else {
                self.common_step.as_str()
            };
            let qty_str = quantize(sp.qty, step_str, RoundingStrategy::ToZero)
                .map(dstr)
                .unwrap_or_else(|_| "0".into());
            let q_num = qty_str.parse::<f64>().unwrap_or(0.0);
            if sp.use_maker && sp.passive_px > 0.0 && q_num > 0.0 {
                let lmt_px = quantize_f64(sp.passive_px, &sp.info.tick, RoundingStrategy::MidpointNearestEven);
                if let Some(res_mut) = results.get_mut(k) {
                    res_mut.avg = lmt_px;
                }
                let lmt_str = quantize(lmt_px, &sp.info.tick, RoundingStrategy::MidpointNearestEven)
                    .map(dstr)
                    .unwrap_or_else(|_| format!("{}", lmt_px));
                let mut params = vec![
                    ("symbol", sp.sym.clone()),
                    ("side", sp.side.clone()),
                    ("type", "LIMIT".to_string()),
                    ("timeInForce", "GTX".to_string()),
                    ("price", lmt_str),
                    ("quantity", qty_str),
                    ("newOrderRespType", "RESULT".to_string()),
                ];
                if reduce_only {
                    params.push(("reduceOnly", "true".to_string()));
                }
                let cl = Arc::clone(&self.client);
                place_set.spawn(async move {
                    let r = cl.request(Method::POST, "/fapi/v1/order", &params, true).await;
                    (k, r)
                });
            }
        }

        let mut watcher_map: HashMap<&'static str, Arc<ArbOrderWatch>> = HashMap::new();
        while let Some(joined) = place_set.join_next().await {
            if let Ok((k, Ok(r_mk))) = joined {
                let oid = r_mk.get("orderId").and_then(|v| v.as_i64());
                let st = r_mk.get("status").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let exq = val_f64(r_mk.get("executedQty"));
                let avg = val_f64(r_mk.get("avgPrice"));
                if let Some(entry) = results.get_mut(k) {
                    entry.oid = oid;
                    entry.st = st.clone();
                    entry.qty = exq;
                    if avg > 0.0 {
                        entry.avg = avg;
                    }
                }
                if let Some(oid_v) = oid {
                    if !is_terminal_order_state(&st) {
                        watcher_map.insert(k, self.watchers.register(oid_v).await);
                    }
                }
            }
        }

        let deadline_ms = now_ms() + (timeout_ms.max(50) as i64);
        while now_ms() < deadline_ms {
            for (&k, w) in &watcher_map {
                let wst = w.status.read().await.clone();
                if !wst.is_empty() {
                    let wq = *w.qty.lock().await;
                    let wa = *w.avg.lock().await;
                    if let Some(entry) = results.get_mut(k) {
                        entry.st = wst;
                        entry.qty = entry.qty.max(wq);
                        if wa > 0.0 {
                            entry.avg = wa;
                        }
                    }
                }
            }
            let open_keys: Vec<&'static str> = results
                .iter()
                .filter_map(|(&k, ms)| {
                    if ms.oid.is_some() && !is_terminal_order_state(&ms.st) {
                        Some(k)
                    } else {
                        None
                    }
                })
                .collect();
            if open_keys.is_empty() {
                break;
            }
            let rem_ms = (deadline_ms - now_ms()).max(5) as u64;
            if self.watchers.user_ws_ready.load(Ordering::Relaxed) {
                let wait_dur = std::time::Duration::from_millis(rem_ms.min(200));
                let first_k = open_keys[0];
                if let Some(w0) = watcher_map.get(first_k) {
                    if let Some(second_k) = open_keys.get(1).copied() {
                        if let Some(w1) = watcher_map.get(second_k) {
                            let _ = tokio::time::timeout(wait_dur, async {
                                tokio::select! {
                                    _ = w0.notify.notified() => {}
                                    _ = w1.notify.notified() => {}
                                }
                            })
                            .await;
                            continue;
                        }
                    }
                    let _ = tokio::time::timeout(wait_dur, w0.notify.notified()).await;
                    continue;
                }
            }

            tokio::time::sleep(std::time::Duration::from_millis(rem_ms.min(50))).await;
            let mut q_set = tokio::task::JoinSet::new();
            for &k in &open_keys {
                if let (Some(sp), Some(oid)) = (leg_specs.get(k), results.get(k).and_then(|r| r.oid)) {
                    let cl = Arc::clone(&self.client);
                    let sym = sp.sym.clone();
                    q_set.spawn(async move {
                        let r = cl
                            .request(
                                Method::GET,
                                "/fapi/v1/order",
                                &[("symbol", sym), ("orderId", oid.to_string())],
                                true,
                            )
                            .await;
                        (k, r)
                    });
                }
            }
            while let Some(joined) = q_set.join_next().await {
                if let Ok((k, Ok(q))) = joined {
                    if let Some(entry) = results.get_mut(k) {
                        if let Some(st) = q.get("status").and_then(|v| v.as_str()) {
                            entry.st = st.to_string();
                        }
                        entry.qty = entry.qty.max(val_f64(q.get("executedQty")));
                        let qa = val_f64(q.get("avgPrice"));
                        if qa > 0.0 {
                            entry.avg = qa;
                        }
                    }
                }
            }
        }

        let cancel_keys: Vec<&'static str> = results
            .iter()
            .filter_map(|(&k, ms)| {
                if ms.oid.is_some() && !is_terminal_order_state(&ms.st) {
                    Some(k)
                } else {
                    None
                }
            })
            .collect();
        if !cancel_keys.is_empty() {
            let mut c_set = tokio::task::JoinSet::new();
            for &k in &cancel_keys {
                if let (Some(sp), Some(oid)) = (leg_specs.get(k), results.get(k).and_then(|r| r.oid)) {
                    let cl = Arc::clone(&self.client);
                    let sym = sp.sym.clone();
                    c_set.spawn(async move {
                        let r = cl
                            .request(
                                Method::DELETE,
                                "/fapi/v1/order",
                                &[("symbol", sym), ("orderId", oid.to_string())],
                                true,
                            )
                            .await;
                        (k, r)
                    });
                }
            }
            while let Some(joined) = c_set.join_next().await {
                if let Ok((k, Ok(c_res))) = joined {
                    if let Some(entry) = results.get_mut(k) {
                        entry.qty = entry.qty.max(val_f64(c_res.get("executedQty")));
                        let ca = val_f64(c_res.get("avgPrice"));
                        if ca > 0.0 {
                            entry.avg = ca;
                        }
                    }
                }
            }
        }

        for ms in results.values() {
            if let Some(oid) = ms.oid {
                self.watchers.cleanup(oid).await;
            }
        }
        results
    }

    async fn bnb_usd_price(&self) -> f64 {
        {
            let c = self.ctx.read().await;
            for sym in ["BNBUSDT", "BNBUSDC"] {
                if let Some(&px) = c.prices.get(sym) {
                    if px > 0.0 {
                        return px;
                    }
                }
            }
        }
        if let Ok(res) = self
            .client
            .request(Method::GET, "/fapi/v1/ticker/price", &[("symbol", "BNBUSDT".into())], false)
            .await
        {
            let px = val_f64(res.get("price"));
            if px > 0.0 {
                self.ctx.write().await.prices.insert("BNBUSDT".into(), px);
                return px;
            }
        }
        0.0
    }

    #[allow(clippy::too_many_arguments)]
    async fn hedge_or_abort_leg(
        &self,
        filled_sym: &str,
        close_filled_side: &str,
        hedge_sym: &str,
        hedge_side: &str,
        qty_f: f64,
        still_profitable: bool,
        fallback_px: f64,
        hedge_qty_f: Option<f64>,
        filled_step: Option<&str>,
        hedge_step: Option<&str>,
    ) -> (bool, Option<i64>, f64, f64) {
        let f_step = filled_step.unwrap_or(&self.common_step);
        let h_step = hedge_step.unwrap_or(&self.common_step);
        let q_close_str = quantize(qty_f, f_step, RoundingStrategy::ToZero)
            .map(dstr)
            .unwrap_or_else(|_| "0".into());
        let h_raw = hedge_qty_f.unwrap_or(qty_f);
        let q_hedge_str = quantize(h_raw, h_step, RoundingStrategy::ToZero)
            .map(dstr)
            .unwrap_or_else(|_| "0".into());
        if still_profitable && q_hedge_str.parse::<f64>().unwrap_or(0.0) > 0.0 {
            match self
                .client
                .request(
                    Method::POST,
                    "/fapi/v1/order",
                    &[
                        ("symbol", hedge_sym.to_string()),
                        ("side", hedge_side.to_string()),
                        ("type", "MARKET".to_string()),
                        ("quantity", q_hedge_str),
                        ("newOrderRespType", "RESULT".to_string()),
                    ],
                    true,
                )
                .await
            {
                Ok(rh) => {
                    let (oid_h, px_h, q_h) = self.fill_order_avg(hedge_sym, &rh, fallback_px).await;
                    if q_h > 0.0 {
                        return (true, oid_h, px_h, q_h);
                    }
                }
                Err(exc) => {
                    self.ctx.write().await.add_log(
                        format!("{} Arb hedge {} gagal ({}) -> rollback {}", self.coin, hedge_sym, exc.msg, filled_sym),
                        "bright_red",
                        "error",
                    );
                }
            }
        }
        let _ = self
            .client
            .request(
                Method::POST,
                "/fapi/v1/order",
                &[
                    ("symbol", filled_sym.to_string()),
                    ("side", close_filled_side.to_string()),
                    ("type", "MARKET".to_string()),
                    ("quantity", q_close_str),
                    ("reduceOnly", "true".to_string()),
                ],
                true,
            )
            .await;
        (false, None, 0.0, 0.0)
    }

    async fn open_pair(&self, side: i32, dev_bps: f64, gap_bps: f64, snap: &PairArbSnapshot) {
        let (usdc_s, usdt_s, usdc_bid, usdc_ask, usdt_bid, usdt_ask, mean_bps, strat) = {
            let eng = self.eng.read().await;
            (
                eng.usdc_sym.clone(),
                eng.usdt_sym.clone(),
                eng.usdc_bid,
                eng.usdc_ask,
                eng.usdt_bid,
                eng.usdt_ask,
                eng.mean_bps,
                eng.strategy.clone(),
            )
        };
        let usdc_side_str = if side == 1 { "BUY" } else { "SELL" };
        let usdt_side_str = if side == 1 { "SELL" } else { "BUY" };
        let px_a = if snap.usdc_mid > 0.0 { snap.usdc_mid } else { snap.usdt_mid };
        let px_b = if snap.usdt_mid > 0.0 { snap.usdt_mid } else { snap.usdc_mid };
        if px_a <= 0.0 || px_b <= 0.0 {
            return;
        }
        let is_ols = strat == "cross_pair_ols";
        let Some((qa_target, qb_target, pair_margin)) = self.calc_pair_qtys(px_a, px_b, snap.beta).await else {
            return;
        };

        let step_a = if is_ols { self.usdc_info.step.as_str() } else { self.common_step.as_str() };
        let step_b = if is_ols { self.usdt_info.step.as_str() } else { self.common_step.as_str() };
        let min_qa = if is_ols { self.usdc_info.min_qty } else { self.common_min_qty };
        let min_qb = if is_ols { self.usdt_info.min_qty } else { self.common_min_qty };

        let still_ok = if is_ols {
            snap.z_score.is_some_and(|z| z.abs() >= self.cfg.entry_z.abs() * 0.75)
        } else if usdt_bid > 0.0 && mean_bps.is_some() {
            let cur_gap = ((usdc_bid + usdc_ask) - (usdt_bid + usdt_ask)) * 0.5;
            let cur_dev = (cur_gap / usdt_bid * 10_000.0) - mean_bps.unwrap_or(0.0);
            cur_dev.abs() >= (self.cfg.est_fee_bps + self.cfg.min_net_bps + 2.0)
        } else {
            dev_bps.abs() >= (self.cfg.est_fee_bps + self.cfg.min_net_bps + 2.0)
        };

        let usdc_entry;
        let usdt_entry;
        let filled_qa;
        let filled_qb;
        let entry_usdc_oid: Option<i64>;
        let entry_usdt_oid: Option<i64>;
        let exec_m = self.cfg.exec_mode.trim().to_ascii_lowercase();

        if exec_m == "dual_maker" {
            let mut specs = HashMap::new();
            specs.insert(
                "usdc",
                GtxLegSpec {
                    sym: usdc_s.clone(),
                    side: usdc_side_str.into(),
                    passive_px: if side == 1 { usdc_bid } else { usdc_ask },
                    mkt_px: snap.usdc_mid,
                    info: self.usdc_info.clone(),
                    qty: qa_target,
                    use_maker: true,
                },
            );
            specs.insert(
                "usdt",
                GtxLegSpec {
                    sym: usdt_s.clone(),
                    side: usdt_side_str.into(),
                    passive_px: if side == 1 { usdt_ask } else { usdt_bid },
                    mkt_px: snap.usdt_mid,
                    info: self.usdt_info.clone(),
                    qty: qb_target,
                    use_maker: true,
                },
            );
            let ms = self.run_gtx_legs(&specs, false, self.cfg.maker_timeout_ms).await;
            let qc = ms["usdc"].qty;
            let qt = ms["usdt"].qty;
            if qc <= 0.0 && qt <= 0.0 {
                self.inner.write().await.cooldown_until_ms = now_ms() + 300;
                return;
            }
            if qc >= min_qa && qt >= min_qb {
                if is_ols {
                    let ra = if qa_target > 0.0 { qc / qa_target } else { 1.0 };
                    let rb = if qb_target > 0.0 { qt / qb_target } else { 1.0 };
                    let keep_r = ra.min(rb);
                    let qfa = quantize_f64(qa_target * keep_r, step_a, RoundingStrategy::ToZero);
                    let qfb = quantize_f64(qb_target * keep_r, step_b, RoundingStrategy::ToZero);
                    filled_qa = if qfa > 0.0 { qfa } else { qc.min(qa_target) };
                    filled_qb = if qfb > 0.0 { qfb } else { qt.min(qb_target) };
                } else {
                    let qm = quantize_f64(qc.min(qt), step_a, RoundingStrategy::ToZero);
                    filled_qa = if qm > 0.0 { qm } else { qc.min(qt) };
                    filled_qb = filled_qa;
                }
                usdc_entry = if ms["usdc"].avg > 0.0 {
                    ms["usdc"].avg
                } else if side == 1 {
                    usdc_bid
                } else {
                    usdc_ask
                };
                usdt_entry = if ms["usdt"].avg > 0.0 {
                    ms["usdt"].avg
                } else if side == 1 {
                    usdt_ask
                } else {
                    usdt_bid
                };
                entry_usdc_oid = ms["usdc"].oid;
                entry_usdt_oid = ms["usdt"].oid;

                for (ov_sym, ov_side, ov_ex, ov_step, ov_min) in [
                    (&usdc_s, if side == 1 { "SELL" } else { "BUY" }, qc - filled_qa, step_a, min_qa),
                    (&usdt_s, if side == 1 { "BUY" } else { "SELL" }, qt - filled_qb, step_b, min_qb),
                ] {
                    if ov_ex >= ov_min {
                        if let Ok(tq) = quantize(ov_ex, ov_step, RoundingStrategy::ToZero) {
                            let tqs = dstr(tq);
                            if tqs.parse::<f64>().unwrap_or(0.0) >= ov_min {
                                let _ = self
                                    .client
                                    .request(
                                        Method::POST,
                                        "/fapi/v1/order",
                                        &[
                                            ("symbol", ov_sym.clone()),
                                            ("side", ov_side.to_string()),
                                            ("type", "MARKET".to_string()),
                                            ("quantity", tqs),
                                            ("reduceOnly", "true".to_string()),
                                        ],
                                        true,
                                    )
                                    .await;
                            }
                        }
                    }
                }
            } else if qc > 0.0 && qt <= 0.0 {
                let qfa = quantize_f64(qc, step_a, RoundingStrategy::ToZero);
                filled_qa = if qfa > 0.0 { qfa } else { qc };
                let need_qb = quantize_f64(
                    if is_ols && qa_target > 0.0 {
                        (filled_qa / qa_target) * qb_target
                    } else {
                        filled_qa
                    },
                    step_b,
                    RoundingStrategy::ToZero,
                );
                usdc_entry = if ms["usdc"].avg > 0.0 {
                    ms["usdc"].avg
                } else if side == 1 {
                    usdc_bid
                } else {
                    usdc_ask
                };
                entry_usdc_oid = ms["usdc"].oid;
                let (ok_h, oid_h, px_h, q_h) = self
                    .hedge_or_abort_leg(
                        &usdc_s,
                        if side == 1 { "SELL" } else { "BUY" },
                        &usdt_s,
                        usdt_side_str,
                        filled_qa,
                        still_ok,
                        snap.usdt_mid,
                        Some(need_qb),
                        Some(step_a),
                        Some(step_b),
                    )
                    .await;
                if !ok_h {
                    self.inner.write().await.cooldown_until_ms =
                        now_ms() + ((self.cfg.cooldown_sec.max(2.0) * 1000.0) as i64);
                    return;
                }
                entry_usdt_oid = oid_h;
                usdt_entry = px_h;
                filled_qb = q_h;
            } else if qt > 0.0 && qc <= 0.0 {
                let qfb = quantize_f64(qt, step_b, RoundingStrategy::ToZero);
                filled_qb = if qfb > 0.0 { qfb } else { qt };
                let need_qa = quantize_f64(
                    if is_ols && qb_target > 0.0 {
                        (filled_qb / qb_target) * qa_target
                    } else {
                        filled_qb
                    },
                    step_a,
                    RoundingStrategy::ToZero,
                );
                usdt_entry = if ms["usdt"].avg > 0.0 {
                    ms["usdt"].avg
                } else if side == 1 {
                    usdt_ask
                } else {
                    usdt_bid
                };
                entry_usdt_oid = ms["usdt"].oid;
                let (ok_h, oid_h, px_h, q_h) = self
                    .hedge_or_abort_leg(
                        &usdt_s,
                        if side == 1 { "BUY" } else { "SELL" },
                        &usdc_s,
                        usdc_side_str,
                        filled_qb,
                        still_ok,
                        snap.usdc_mid,
                        Some(need_qa),
                        Some(step_b),
                        Some(step_a),
                    )
                    .await;
                if !ok_h {
                    self.inner.write().await.cooldown_until_ms =
                        now_ms() + ((self.cfg.cooldown_sec.max(2.0) * 1000.0) as i64);
                    return;
                }
                entry_usdc_oid = oid_h;
                usdc_entry = px_h;
                filled_qa = q_h;
            } else {
                self.inner.write().await.cooldown_until_ms = now_ms() + 300;
                return;
            }
        } else if exec_m == "maker_hedge" {
            let mut specs = HashMap::new();
            specs.insert(
                "usdc",
                GtxLegSpec {
                    sym: usdc_s.clone(),
                    side: usdc_side_str.into(),
                    passive_px: if side == 1 { usdc_bid } else { usdc_ask },
                    mkt_px: snap.usdc_mid,
                    info: self.usdc_info.clone(),
                    qty: qa_target,
                    use_maker: true,
                },
            );
            let ms = self.run_gtx_legs(&specs, false, self.cfg.maker_timeout_ms).await;
            let exq1 = ms["usdc"].qty;
            if exq1 <= 0.0 {
                self.inner.write().await.cooldown_until_ms = now_ms() + 300;
                return;
            }
            let qfa = quantize_f64(exq1, step_a, RoundingStrategy::ToZero);
            filled_qa = if qfa > 0.0 { qfa } else { exq1 };
            let need_qb = quantize_f64(
                if is_ols && qa_target > 0.0 {
                    (filled_qa / qa_target) * qb_target
                } else {
                    filled_qa
                },
                step_b,
                RoundingStrategy::ToZero,
            );
            usdc_entry = if ms["usdc"].avg > 0.0 {
                ms["usdc"].avg
            } else if side == 1 {
                usdc_bid
            } else {
                usdc_ask
            };
            entry_usdc_oid = ms["usdc"].oid;
            let (ok_h, oid_h, px_h, q_h) = self
                .hedge_or_abort_leg(
                    &usdc_s,
                    if side == 1 { "SELL" } else { "BUY" },
                    &usdt_s,
                    usdt_side_str,
                    filled_qa,
                    true,
                    snap.usdt_mid,
                    Some(need_qb),
                    Some(step_a),
                    Some(step_b),
                )
                .await;
            if !ok_h {
                self.inner.write().await.cooldown_until_ms =
                    now_ms() + ((self.cfg.cooldown_sec.max(2.0) * 1000.0) as i64);
                return;
            }
            entry_usdt_oid = oid_h;
            usdt_entry = px_h;
            filled_qb = q_h;
        } else {
            let qa_s = quantize(qa_target, step_a, RoundingStrategy::ToZero)
                .map(dstr)
                .unwrap_or_else(|_| format!("{}", qa_target));
            let qb_s = quantize(qb_target, step_b, RoundingStrategy::ToZero)
                .map(dstr)
                .unwrap_or_else(|_| format!("{}", qb_target));
            let p1 = [
                ("symbol", usdc_s.clone()),
                ("side", usdc_side_str.to_string()),
                ("type", "MARKET".to_string()),
                ("quantity", qa_s),
                ("newOrderRespType", "RESULT".to_string()),
            ];
            let p2 = [
                ("symbol", usdt_s.clone()),
                ("side", usdt_side_str.to_string()),
                ("type", "MARKET".to_string()),
                ("quantity", qb_s),
                ("newOrderRespType", "RESULT".to_string()),
            ];
            let (res1, res2) = tokio::join!(
                self.client.request(Method::POST, "/fapi/v1/order", &p1, true),
                self.client.request(Method::POST, "/fapi/v1/order", &p2, true),
            );
            let ok1 = res1.as_ref().is_ok_and(|v| val_f64(v.get("executedQty")) > 0.0);
            let ok2 = res2.as_ref().is_ok_and(|v| val_f64(v.get("executedQty")) > 0.0);
            if !(ok1 && ok2) {
                self.ctx.write().await.add_log(
                    format!("{} Arb dual market gagal (LegA={}, LegB={}) -> rollback", self.coin, ok1, ok2),
                    "bright_red",
                    "error",
                );
                if let Ok(ref v1) = res1 {
                    let q1 = val_f64(v1.get("executedQty"));
                    if q1 > 0.0 {
                        let qs = quantize(q1, step_a, RoundingStrategy::ToZero).map(dstr).unwrap_or_else(|_| format!("{}", q1));
                        let _ = self
                            .client
                            .request(
                                Method::POST,
                                "/fapi/v1/order",
                                &[
                                    ("symbol", usdc_s.clone()),
                                    ("side", if side == 1 { "SELL" } else { "BUY" }.to_string()),
                                    ("type", "MARKET".to_string()),
                                    ("quantity", qs),
                                    ("reduceOnly", "true".to_string()),
                                ],
                                true,
                            )
                            .await;
                    }
                }
                if let Ok(ref v2) = res2 {
                    let q2 = val_f64(v2.get("executedQty"));
                    if q2 > 0.0 {
                        let qs = quantize(q2, step_b, RoundingStrategy::ToZero).map(dstr).unwrap_or_else(|_| format!("{}", q2));
                        let _ = self
                            .client
                            .request(
                                Method::POST,
                                "/fapi/v1/order",
                                &[
                                    ("symbol", usdt_s.clone()),
                                    ("side", if side == -1 { "SELL" } else { "BUY" }.to_string()),
                                    ("type", "MARKET".to_string()),
                                    ("quantity", qs),
                                    ("reduceOnly", "true".to_string()),
                                ],
                                true,
                            )
                            .await;
                    }
                }
                self.inner.write().await.cooldown_until_ms =
                    now_ms() + ((self.cfg.cooldown_sec.max(2.0) * 1000.0) as i64);
                return;
            }
            let r1 = res1.unwrap();
            let r2 = res2.unwrap();
            let (oid1, px1, q1) = self.fill_order_avg(&usdc_s, &r1, snap.usdc_mid).await;
            let (oid2, px2, q2) = self.fill_order_avg(&usdt_s, &r2, snap.usdt_mid).await;
            entry_usdc_oid = oid1;
            entry_usdt_oid = oid2;
            usdc_entry = px1;
            usdt_entry = px2;
            filled_qa = if is_ols { q1 } else { q1.min(q2) };
            filled_qb = if is_ols { q2 } else { q1.min(q2) };
        }

        let actual_gap_bps = if is_ols {
            dev_bps
        } else if usdt_entry > 0.0 {
            (usdc_entry - usdt_entry) / usdt_entry * 10_000.0
        } else {
            gap_bps
        };
        let z_entry = snap.z_score.unwrap_or(0.0);
        let corr_entry = snap.corr;

        let new_pos = PairArbPosition {
            coin: self.coin.clone(),
            usdc_sym: usdc_s.clone(),
            usdt_sym: usdt_s.clone(),
            side,
            qty: filled_qa,
            usdc_entry,
            usdt_entry,
            entry_gap_bps: actual_gap_bps,
            entry_dev_bps: dev_bps,
            entry_time_ms: now_ms(),
            margin_total: pair_margin,
            qty_b: filled_qb,
            beta_entry: snap.beta,
            z_entry,
            corr_entry,
            peak_net_bps: -9999.0,
            trail_active: false,
            closing: false,
            entry_usdc_oid,
            entry_usdt_oid,
            api_usdc_upnl: None,
            api_usdt_upnl: None,
            api_upnl_ts_ms: 0,
        };
        self.inner.write().await.pos = Some(new_pos);

        let lbl = self.side_label(side, &usdc_s, &usdt_s, &strat);
        let qa_disp = quantize(filled_qa, step_a, RoundingStrategy::ToZero).map(dstr).unwrap_or_else(|_| format!("{}", filled_qa));
        let qb_disp = quantize(filled_qb, step_b, RoundingStrategy::ToZero).map(dstr).unwrap_or_else(|_| format!("{}", filled_qb));
        let (qty_info, sig_info) = if is_ols {
            (
                format!("Qty {} / {} (β={:.2})", qa_disp, qb_disp, snap.beta),
                format!("Z={:+.2} | r={:.2} | Dev {:+.2} bps", z_entry, corr_entry, dev_bps),
            )
        } else {
            (
                format!("Qty {}", qa_disp),
                format!("Gap {:+.2} bps (Dev {:+.2} bps)", actual_gap_bps, dev_bps),
            )
        };
        self.ctx.write().await.add_log(
            format!(
                "[ARB ENTRY] {} {} | {} | {} | {}@{} / {}@{}",
                self.coin,
                lbl,
                qty_info,
                sig_info,
                usdc_s,
                PairArbEngine::fmt_px(usdc_entry),
                usdt_s,
                PairArbEngine::fmt_px(usdt_entry)
            ),
            if side == 1 { "bright_green" } else { "cyan" },
            "info",
        );
    }

    async fn fetch_orders_trades(&self, sym: &str, oids: &[i64]) -> Vec<Value> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for &oid in oids {
            if oid <= 0 {
                continue;
            }
            if let Ok(Value::Array(rows)) = self
                .client
                .request(
                    Method::GET,
                    "/fapi/v1/userTrades",
                    &[("symbol", sym.to_string()), ("orderId", oid.to_string())],
                    true,
                )
                .await
            {
                for r in rows {
                    let tid = val_i64(r.get("id"));
                    if tid > 0 && !seen.insert(tid) {
                        continue;
                    }
                    out.push(r);
                }
            }
        }
        out
    }

    pub async fn close_pair(
        &self,
        reason: &str,
        gap_bps: f64,
        est_gross_usd: f64,
        est_gross_bps: f64,
        _est_net_bps: f64,
    ) {
        let p = {
            let mut inn = self.inner.write().await;
            let Some(ref mut pos) = inn.pos else {
                return;
            };
            pos.closing = true;
            pos.clone()
        };

        let qb = if p.qty_b > 0.0 { p.qty_b } else { p.qty };
        let close_usdc_side = if p.side == 1 { "SELL" } else { "BUY" };
        let close_usdt_side = if p.side == 1 { "BUY" } else { "SELL" };

        let exit_m = self.cfg.exit_exec_mode.trim().to_ascii_lowercase();
        let use_maker_exit = (exit_m == "maker_fallback" || exit_m == "maker_both_fallback")
            && matches!(reason, "take_profit" | "trail_profit" | "mean_revert");

        let (usdc_bid, usdc_ask, usdt_bid, usdt_ask, strat) = {
            let eng = self.eng.read().await;
            (eng.usdc_bid, eng.usdc_ask, eng.usdt_bid, eng.usdt_ask, eng.strategy.clone())
        };
        let is_ols = strat == "cross_pair_ols";

        let mut exit_usdc_oids: Vec<i64> = Vec::new();
        let mut exit_usdt_oids: Vec<i64> = Vec::new();
        let mut usdc_exit: f64;
        let mut usdt_exit: f64;

        if use_maker_exit {
            let mkt_a = if p.side == 1 { usdc_bid } else { usdc_ask };
            let mkt_b = if p.side == 1 { usdt_ask } else { usdt_bid };
            let mut specs = HashMap::new();
            specs.insert(
                "usdc",
                GtxLegSpec {
                    sym: p.usdc_sym.clone(),
                    side: close_usdc_side.into(),
                    passive_px: if close_usdc_side == "SELL" { usdc_ask } else { usdc_bid },
                    mkt_px: mkt_a,
                    info: self.usdc_info.clone(),
                    qty: p.qty,
                    use_maker: true,
                },
            );
            specs.insert(
                "usdt",
                GtxLegSpec {
                    sym: p.usdt_sym.clone(),
                    side: close_usdt_side.into(),
                    passive_px: if close_usdt_side == "SELL" { usdt_ask } else { usdt_bid },
                    mkt_px: mkt_b,
                    info: self.usdt_info.clone(),
                    qty: qb,
                    use_maker: exit_m == "maker_both_fallback",
                },
            );
            let ms = self
                .run_gtx_legs(&specs, true, self.cfg.exit_maker_timeout_ms)
                .await;

            if let Some(o) = ms["usdc"].oid.filter(|_| ms["usdc"].qty > 0.0) {
                exit_usdc_oids.push(o);
            }
            if let Some(o) = ms["usdt"].oid.filter(|_| ms["usdt"].qty > 0.0) {
                exit_usdt_oids.push(o);
            }

            let mut fb_res_map: HashMap<&'static str, (f64, Option<i64>, f64)> = HashMap::new();
            let mut fb_set = tokio::task::JoinSet::new();
            for &k in &["usdc", "usdt"] {
                let sp = &specs[k];
                let rem_f = quantize_f64((sp.qty - ms[k].qty).max(0.0), &sp.info.step, RoundingStrategy::ToZero);
                if rem_f >= sp.info.min_qty {
                    let cl = Arc::clone(&self.client);
                    let sym = sp.sym.clone();
                    let side_s = sp.side.clone();
                    let rem_s = quantize(rem_f, &sp.info.step, RoundingStrategy::ToZero)
                        .map(dstr)
                        .unwrap_or_else(|_| format!("{}", rem_f));
                    let mkt = sp.mkt_px;
                    fb_set.spawn(async move {
                        let r = cl
                            .request(
                                Method::POST,
                                "/fapi/v1/order",
                                &[
                                    ("symbol", sym),
                                    ("side", side_s),
                                    ("type", "MARKET".to_string()),
                                    ("quantity", rem_s),
                                    ("reduceOnly", "true".to_string()),
                                    ("newOrderRespType", "RESULT".to_string()),
                                ],
                                true,
                            )
                            .await;
                        (k, rem_f, mkt, r)
                    });
                }
            }
            while let Some(joined) = fb_set.join_next().await {
                if let Ok((k, rem_f, mkt, r)) = joined {
                    let (oid_fb, px_fb) = match r {
                        Ok(v) => (
                            v.get("orderId").and_then(|x| x.as_i64()),
                            {
                                let a = val_f64(v.get("avgPrice"));
                                if a > 0.0 { a } else { mkt }
                            },
                        ),
                        Err(_) => (None, mkt),
                    };
                    fb_res_map.insert(k, (rem_f, oid_fb, px_fb));
                }
            }

            let combine = |k: &'static str, oids: &mut Vec<i64>| -> f64 {
                let m_qty = ms[k].qty;
                let m_avg = ms[k].avg;
                if let Some(&(rem_f, oid_fb, fb_px)) = fb_res_map.get(k) {
                    if let Some(o) = oid_fb {
                        oids.push(o);
                    }
                    let tot = m_qty + rem_f;
                    if tot > 0.0 {
                        (m_qty * m_avg + rem_f * fb_px) / tot
                    } else {
                        fb_px
                    }
                } else {
                    m_avg
                }
            };
            usdc_exit = combine("usdc", &mut exit_usdc_oids);
            usdt_exit = combine("usdt", &mut exit_usdt_oids);
        } else {
            let qa_s = quantize(p.qty, &self.usdc_info.step, RoundingStrategy::ToZero)
                .map(dstr)
                .unwrap_or_else(|_| format!("{}", p.qty));
            let qb_s = quantize(qb, &self.usdt_info.step, RoundingStrategy::ToZero)
                .map(dstr)
                .unwrap_or_else(|_| format!("{}", qb));
            let p1 = [
                ("symbol", p.usdc_sym.clone()),
                ("side", close_usdc_side.to_string()),
                ("type", "MARKET".to_string()),
                ("quantity", qa_s),
                ("reduceOnly", "true".to_string()),
                ("newOrderRespType", "RESULT".to_string()),
            ];
            let p2 = [
                ("symbol", p.usdt_sym.clone()),
                ("side", close_usdt_side.to_string()),
                ("type", "MARKET".to_string()),
                ("quantity", qb_s),
                ("reduceOnly", "true".to_string()),
                ("newOrderRespType", "RESULT".to_string()),
            ];
            let (res1, res2) = tokio::join!(
                self.client.request(Method::POST, "/fapi/v1/order", &p1, true),
                self.client.request(Method::POST, "/fapi/v1/order", &p2, true),
            );
            usdc_exit = match res1 {
                Ok(ref v) => {
                    if let Some(o) = v.get("orderId").and_then(|x| x.as_i64()) {
                        exit_usdc_oids.push(o);
                    }
                    val_f64(v.get("avgPrice"))
                }
                Err(_) => 0.0,
            };
            usdt_exit = match res2 {
                Ok(ref v) => {
                    if let Some(o) = v.get("orderId").and_then(|x| x.as_i64()) {
                        exit_usdt_oids.push(o);
                    }
                    val_f64(v.get("avgPrice"))
                }
                Err(_) => 0.0,
            };
        }

        let hold_sec = ((now_ms() - p.entry_time_ms).max(100) as f64) / 1000.0;
        if usdc_exit <= 0.0 {
            usdc_exit = if p.side == 1 { usdc_bid } else { usdc_ask };
        }
        if usdt_exit <= 0.0 {
            usdt_exit = if p.side == 1 { usdt_ask } else { usdt_bid };
        }

        let notional_ref = ((p.usdc_entry * p.qty + p.usdt_entry * qb) * 0.5).max(1.0);
        let (mut gross_usd, mut gross_bps) = if usdc_exit > 0.0 && usdt_exit > 0.0 {
            let g = if p.side == 1 {
                (usdc_exit - p.usdc_entry) * p.qty + (p.usdt_entry - usdt_exit) * qb
            } else {
                (p.usdc_entry - usdc_exit) * p.qty + (usdt_exit - p.usdt_entry) * qb
            };
            (g, g / notional_ref * 10_000.0)
        } else {
            (est_gross_usd, est_gross_bps)
        };

        let mut fee_bps = self.cfg.est_fee_bps;
        let mut fee_usd = notional_ref * (fee_bps / 10_000.0);
        let mut net_bps = gross_bps - fee_bps;
        let mut net_usd = gross_usd - fee_usd;
        let mut is_api_realized = false;

        if !exit_usdc_oids.is_empty() || !exit_usdt_oids.is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            let en_a: Vec<i64> = p.entry_usdc_oid.into_iter().collect();
            let en_b: Vec<i64> = p.entry_usdt_oid.into_iter().collect();
            let (ex_usdc_tr, ex_usdt_tr, en_usdc_tr, en_usdt_tr) = tokio::join!(
                self.fetch_orders_trades(&p.usdc_sym, &exit_usdc_oids),
                self.fetch_orders_trades(&p.usdt_sym, &exit_usdt_oids),
                self.fetch_orders_trades(&p.usdc_sym, &en_a),
                self.fetch_orders_trades(&p.usdt_sym, &en_b),
            );
            if !ex_usdc_tr.is_empty() && !ex_usdt_tr.is_empty() {
                let mut realized_gross = 0.0;
                for t in ex_usdc_tr.iter().chain(ex_usdt_tr.iter()) {
                    realized_gross += val_f64(t.get("realizedPnl"));
                }
                let all_tr: Vec<&Value> = ex_usdc_tr
                    .iter()
                    .chain(ex_usdt_tr.iter())
                    .chain(en_usdc_tr.iter())
                    .chain(en_usdt_tr.iter())
                    .collect();
                let has_bnb = all_tr.iter().any(|t| {
                    t.get("commissionAsset")
                        .and_then(|v| v.as_str())
                        .is_some_and(|a| a.eq_ignore_ascii_case("BNB"))
                });
                let bnb_px = if has_bnb { self.bnb_usd_price().await } else { 0.0 };
                let mut realized_fee = 0.0;
                for t in all_tr {
                    let asset = t.get("commissionAsset").and_then(|v| v.as_str()).unwrap_or("");
                    let c_val = val_f64(t.get("commission"));
                    if asset.eq_ignore_ascii_case("USDT") || asset.eq_ignore_ascii_case("USDC") {
                        realized_fee += c_val;
                    } else if asset.eq_ignore_ascii_case("BNB") && bnb_px > 0.0 {
                        realized_fee += c_val * bnb_px;
                    }
                }
                gross_usd = realized_gross;
                fee_usd = realized_fee;
                net_usd = gross_usd - fee_usd;
                gross_bps = gross_usd / notional_ref * 10_000.0;
                fee_bps = fee_usd / notional_ref * 10_000.0;
                net_bps = gross_bps - fee_bps;
                is_api_realized = true;
            }
        }

        let exit_gap_bps = if is_ols {
            gap_bps
        } else if usdc_exit > 0.0 && usdt_exit > 0.0 {
            (usdc_exit - usdt_exit) / usdt_exit * 10_000.0
        } else {
            gap_bps
        };

        {
            let mut inn = self.inner.write().await;
            inn.pos = None;
            inn.cooldown_until_ms = now_ms() + ((self.cfg.cooldown_sec.max(2.0) * 1000.0) as i64);
        }

        let reason_lbl = match reason {
            "take_profit" => "Take Profit",
            "trail_profit" => "Trailing Lock",
            "mean_revert" => "Mean Revert",
            "sl_bps" => "Divergence SL",
            "max_hold" => "Max Hold",
            "stop" => "Stop Bot",
            "manual_close" => "Tutup Manual",
            other => other,
        };
        let qty_disp = if is_ols && (qb - p.qty).abs() > 1e-12 {
            format!(
                "{}/{}",
                quantize(p.qty, &self.usdc_info.step, RoundingStrategy::ToZero).map(dstr).unwrap_or_else(|_| format!("{}", p.qty)),
                quantize(qb, &self.usdt_info.step, RoundingStrategy::ToZero).map(dstr).unwrap_or_else(|_| format!("{}", qb))
            )
        } else {
            quantize(p.qty, &self.common_step, RoundingStrategy::ToZero).map(dstr).unwrap_or_else(|_| format!("{}", p.qty))
        };
        let r2 = |v: f64| (v * 100.0).round() / 100.0;
        let r4 = |v: f64| (v * 10_000.0).round() / 10_000.0;
        let (time_hms, _) = format_utc_hms_and_full(now_ms() / 1000);
        let side_label = self.side_label(p.side, &p.usdc_sym, &p.usdt_sym, &strat);

        let mut c = self.ctx.write().await;
        c.arb_summary.total_trades += 1;
        c.arb_summary.equity_bps += net_bps;
        c.arb_summary.net_usd += net_usd;
        if net_bps > 0.0 {
            c.arb_summary.wins += 1;
        } else {
            c.arb_summary.losses += 1;
        }
        let trade_no = c.arb_summary.total_trades;
        let eq_bps = r2(c.arb_summary.equity_bps);

        if c.arb_trades.len() >= 200 {
            c.arb_trades.pop_back();
        }
        c.arb_trades.push_front(json!({
            "trade_no": trade_no,
            "coin": self.coin,
            "side_label": side_label,
            "qty_str": qty_disp,
            "entry_gap_bps": r2(p.entry_gap_bps),
            "exit_gap_bps": r2(exit_gap_bps),
            "hold_sec": (hold_sec * 10.0).round() / 10.0,
            "gross_bps": r2(gross_bps),
            "gross_usd": r4(gross_usd),
            "fee_bps": r2(fee_bps),
            "fee_usd": r4(fee_usd),
            "net_bps": r2(net_bps),
            "net_usd": r4(net_usd),
            "is_api_realized": is_api_realized,
            "equity_bps": eq_bps,
            "reason": reason_lbl,
            "time": time_hms,
        }));

        let src_tag = if is_api_realized { "API" } else { "EST" };
        c.add_log(
            format!(
                "[ARB EXIT #{}] {} ({}) [{}] | Hold {:.1}s | Gross {:+.2} bps (${:+.2}) | Fee -{:.2} bps (-${:.2}) | Net {:+.2} bps (${:+.2})",
                trade_no, self.coin, reason_lbl, src_tag, hold_sec, gross_bps, gross_usd, fee_bps, fee_usd, net_bps, net_usd
            ),
            if net_usd > 0.0 { "bright_green" } else { "bright_red" },
            if net_usd > 0.0 { "success" } else { "error" },
        );
    }
}

pub async fn arb_feed_worker(
    http: reqwest::Client,
    ctx: Arc<RwLock<BotContext>>,
    traders: Vec<Arc<PairArbTrader>>,
    is_live: bool,
) {
    let mut sym_routes: HashMap<
        String,
        Vec<(Arc<RwLock<PairArbEngine>>, bool, Arc<PairArbTrader>)>,
    > = HashMap::new();
    for tr in &traders {
        let (sa, sb) = {
            let e = tr.eng.read().await;
            (e.usdc_sym.clone(), e.usdt_sym.clone())
        };
        sym_routes
            .entry(sa)
            .or_default()
            .push((Arc::clone(&tr.eng), true, Arc::clone(tr)));
        sym_routes
            .entry(sb)
            .or_default()
            .push((Arc::clone(&tr.eng), false, Arc::clone(tr)));
    }

    if is_live {
        let mut syms: Vec<String> = sym_routes
            .keys()
            .map(|s| format!("{}@bookTicker", s.to_ascii_lowercase()))
            .collect();
        syms.sort();
        let stream_q = syms.join("/");
        let mut idx = 0usize;
        loop {
            let base_ws = WSS_ENDPOINTS[idx % WSS_ENDPOINTS.len()];
            let ws_base = base_ws.rsplit_once("/ws").map(|x| x.0).unwrap_or(base_ws);
            let ws_url = format!("{}/stream?streams={}", ws_base, stream_q);
            if let Ok((ws_stream, _)) = connect_async(&ws_url).await {
                {
                    let mut c = ctx.write().await;
                    c.ws_connected = true;
                    c.status = "RUNNING".into();
                }
                let (_, mut read) = ws_stream.split();
                while let Some(frame) = read.next().await {
                    match frame {
                        Ok(Message::Text(txt)) => {
                            let Ok(payload) = serde_json::from_str::<Value>(&txt) else {
                                continue;
                            };
                            let d = payload.get("data").unwrap_or(&payload);
                            let sym = d.get("s").and_then(|v| v.as_str()).unwrap_or("").to_ascii_uppercase();
                            let Some(routes) = sym_routes.get(&sym) else {
                                continue;
                            };
                            let bid = val_f64(d.get("b"));
                            let ask = val_f64(d.get("a"));
                            let now_s = (now_ms() as f64) / 1000.0;
                            for (eng, is_leg_a, tr) in routes {
                                eng.write().await.update_book(*is_leg_a, bid, ask, now_s);
                                let tr_c = Arc::clone(tr);
                                tokio::spawn(async move {
                                    tr_c.step_evaluate().await;
                                });
                            }
                            let mut c = ctx.write().await;
                            c.total_updates += 1;
                            c.last_ws_msg_ms = now_ms();
                        }
                        Ok(Message::Close(_)) | Err(_) => break,
                        _ => {}
                    }
                }
            }
            ctx.write().await.ws_connected = false;
            idx += 1;
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        }
    } else {
        let url = format!("{}/fapi/v1/ticker/bookTicker", DEMO_REST_URL);
        {
            let mut c = ctx.write().await;
            c.ws_connected = true;
            c.status = "RUNNING".into();
        }
        loop {
            if let Ok(resp) = http
                .get(&url)
                .timeout(std::time::Duration::from_secs(5))
                .send()
                .await
            {
                if resp.status().is_success() {
                    if let Ok(Value::Array(items)) = resp.json::<Value>().await {
                        let now_s = (now_ms() as f64) / 1000.0;
                        let mut triggered: HashSet<String> = HashSet::new();
                        for it in items {
                            let sym = it
                                .get("symbol")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_ascii_uppercase();
                            let Some(routes) = sym_routes.get(&sym) else {
                                continue;
                            };
                            let bid = val_f64(it.get("bidPrice"));
                            let ask = val_f64(it.get("askPrice"));
                            for (eng, is_leg_a, tr) in routes {
                                eng.write().await.update_book(*is_leg_a, bid, ask, now_s);
                                if triggered.insert(tr.coin.clone()) {
                                    let tr_c = Arc::clone(tr);
                                    tokio::spawn(async move {
                                        tr_c.step_evaluate().await;
                                    });
                                }
                            }
                        }
                        let mut c = ctx.write().await;
                        c.total_updates += 1;
                        c.last_ws_msg_ms = now_ms();
                    }
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
    }
}

pub async fn arb_trade_loop(traders: Vec<Arc<PairArbTrader>>, client: Arc<BinanceClient>) {
    let mut last_pos_poll_ms = 0_i64;
    loop {
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        for tr in &traders {
            tr.step_evaluate().await;
        }
        let mut has_open = false;
        for tr in &traders {
            if tr.inner.read().await.pos.is_some() {
                has_open = true;
                break;
            }
        }
        let poll_gap_ms = if has_open { 1500 } else { 5000 };
        let cur = now_ms();
        if cur - last_pos_poll_ms >= poll_gap_ms {
            last_pos_poll_ms = cur;
            if let Ok(pos_map) = client.fetch_positions().await {
                let ts_now = now_ms();
                for tr in &traders {
                    let mut inn = tr.inner.write().await;
                    if let Some(ref mut p) = inn.pos {
                        p.api_usdc_upnl = Some(
                            pos_map
                                .get(&(p.usdc_sym.clone(), "BOTH".into()))
                                .map_or(0.0, |x| x.upnl),
                        );
                        p.api_usdt_upnl = Some(
                            pos_map
                                .get(&(p.usdt_sym.clone(), "BOTH".into()))
                                .map_or(0.0, |x| x.upnl),
                        );
                        p.api_upnl_ts_ms = ts_now;
                    }
                }
            }
        }
    }
}

pub async fn arb_user_stream_worker(
    client: Arc<BinanceClient>,
    watchers: ArbOrderWatchers,
    is_live: bool,
) {
    let ws_host = if is_live {
        "wss://fstream.binance.com/ws"
    } else {
        "wss://testnet.binancefuture.com/ws"
    };
    loop {
        let listen_key = match client
            .request(Method::POST, "/fapi/v1/listenKey", &[], false)
            .await
        {
            Ok(v) => v.get("listenKey").and_then(|k| k.as_str()).map(|s| s.to_string()),
            Err(_) => None,
        };
        let Some(lk) = listen_key else {
            tokio::time::sleep(std::time::Duration::from_secs(15)).await;
            continue;
        };

        let ws_url = format!("{}/{}", ws_host, lk);
        if let Ok((ws_stream, _)) = connect_async(&ws_url).await {
            watchers.user_ws_ready.store(true, Ordering::Relaxed);
            let (_, mut read) = ws_stream.split();
            let mut keepalive_tick = tokio::time::interval(std::time::Duration::from_secs(1500));
            keepalive_tick.tick().await;
            loop {
                tokio::select! {
                    _ = keepalive_tick.tick() => {
                        let _ = client.request(Method::PUT, "/fapi/v1/listenKey", &[], false).await;
                    }
                    frame = read.next() => {
                        match frame {
                            Some(Ok(Message::Text(txt))) => {
                                if let Ok(d) = serde_json::from_str::<Value>(&txt) {
                                    match d.get("e").and_then(|v| v.as_str()) {
                                        Some("ORDER_TRADE_UPDATE") => {
                                            if let Some(obj) = d.get("o") {
                                                watchers.dispatch_order_update(obj).await;
                                            }
                                        }
                                        Some("listenKeyExpired") => break,
                                        _ => {}
                                    }
                                }
                            }
                            Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                            _ => {}
                        }
                    }
                }
            }
        }
        watchers.user_ws_ready.store(false, Ordering::Relaxed);
        let _ = client
            .request(Method::DELETE, "/fapi/v1/listenKey", &[], false)
            .await;
        tokio::time::sleep(std::time::Duration::from_secs(10)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ols_python_parity() {
        let xs = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
        let ys = [2.1, 3.9, 6.2, 7.8, 10.1, 12.0];
        let st = calc_ols_stats(&xs, &ys);
        // Exact Python arbitrage_engine.calc_ols_stats parity:
        // alpha=0.046666666666667744, beta=1.991428571428571, corr=0.9992296688695032, res_std=0.1335712163651654
        assert!((st.beta - 1.991428571428571).abs() < 1e-9);
        assert!((st.alpha - 0.046666666666667744).abs() < 1e-9);
        assert!((st.corr - 0.9992296688695032).abs() < 1e-9);
        assert!((st.res_std - 0.1335712163651654).abs() < 1e-9);
    }

    #[test]
    fn test_arb_engine_dual_and_ols_seed() {
        let mut dq = PairArbEngine::new("NEAR", 60.0, None, None, "dual_quote", "15m", 48);
        dq.update_book(true, 5.001, 5.002, 100.0);
        dq.update_book(false, 5.000, 5.001, 100.05);
        let snap = dq.snapshot();
        assert_eq!(snap.samples, 1);
        assert!(snap.gap_bps.unwrap() > 1.5);

        let mut ols = PairArbEngine::new("DOGE/SHIB", 90.0, Some("DOGEUSDC"), Some("1000SHIBUSDT"), "cross_pair_ols", "15m", 24);
        let mut ka = Vec::new();
        let mut kb = Vec::new();
        for i in 0..30 {
            let b = 0.020 + (i as f64) * 0.0002;
            let a = 0.10 + (i as f64) * 0.0015 + if i == 29 { 0.008 } else { 0.0 };
            ka.push((1_700_000_000_000 + i * 900_000, a));
            kb.push((1_700_000_000_000 + i * 900_000, b));
        }
        ols.seed_ols_klines(&ka, &kb);
        let osnap = ols.snapshot();
        assert_eq!(osnap.samples, 24);
        // Exact Python PairArbEngine.seed_ols_klines parity:
        assert!((osnap.beta - 1.4040839917535477).abs() < 1e-9);
        assert!((osnap.corr - 0.9999420975073493).abs() < 1e-9);
        assert!((osnap.z_score.unwrap() - 57.96025640187185).abs() < 1e-9);
        assert!((osnap.gap_bps.unwrap() - 521.6721663034688).abs() < 1e-9);
    }
}
