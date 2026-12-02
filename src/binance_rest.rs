#![allow(dead_code)] // Phase 1 REST foundation consumed by Phase 2-4 execution loops

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::atomic::{AtomicI64, AtomicU32, Ordering};

use hmac::{Hmac, Mac};
use reqwest::Method;
use serde_json::Value;
use sha2::Sha256;

use crate::state::{now_ms, AppState};

type HmacSha256 = Hmac<Sha256>;

#[derive(Clone, Debug)]
pub struct BinanceError {
    pub code: Option<i64>,
    pub msg: String,
    pub status: Option<u16>,
}

impl fmt::Display for BinanceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.code {
            Some(c) => write!(f, "{}: {}", c, self.msg),
            None => write!(f, "{}", self.msg),
        }
    }
}

impl std::error::Error for BinanceError {}

#[derive(Clone, Debug)]
pub struct SymbolInfo {
    pub tick: String,
    pub step: String,
    pub min_qty: f64,
    pub max_qty: f64,
    pub max_market_qty: f64,
    pub min_notional: f64,
}

pub fn parse_symbol_info_filters(filters: &[Value]) -> Option<SymbolInfo> {
    let mut tick = None;
    let mut step = None;
    let mut min_qty = None;
    let mut lot_max_qty: Option<f64> = None;
    let mut mkt_max_qty: Option<f64> = None;
    let mut min_notional = 5.0_f64;

    for f in filters {
        let ftype = f.get("filterType").and_then(|v| v.as_str()).unwrap_or("");
        match ftype {
            "PRICE_FILTER" => {
                tick = f.get("tickSize").and_then(|v| v.as_str()).map(String::from);
            }
            "LOT_SIZE" => {
                step = f.get("stepSize").and_then(|v| v.as_str()).map(String::from);
                min_qty = f
                    .get("minQty")
                    .and_then(|v| v.as_str())
                    .and_then(|x| x.parse::<f64>().ok());
                if let Some(mx) = f
                    .get("maxQty")
                    .and_then(|v| v.as_str())
                    .and_then(|x| x.parse::<f64>().ok())
                    .filter(|&x| x > 0.0)
                {
                    lot_max_qty = Some(mx);
                }
            }
            "MARKET_LOT_SIZE" => {
                if step.is_none() {
                    step = f.get("stepSize").and_then(|v| v.as_str()).map(String::from);
                }
                if let Some(mx) = f
                    .get("maxQty")
                    .and_then(|v| v.as_str())
                    .and_then(|x| x.parse::<f64>().ok())
                    .filter(|&x| x > 0.0)
                {
                    mkt_max_qty = Some(mx);
                }
            }
            "MIN_NOTIONAL" => {
                if let Some(n) = f
                    .get("notional")
                    .and_then(|v| v.as_str())
                    .and_then(|x| x.parse::<f64>().ok())
                {
                    min_notional = n;
                }
            }
            _ => {}
        }
    }

    let (Some(tick), Some(step), Some(min_qty)) = (tick, step, min_qty) else {
        return None;
    };
    let max_qty = lot_max_qty.unwrap_or(f64::INFINITY);
    let max_market_qty = match (lot_max_qty, mkt_max_qty) {
        (Some(a), Some(b)) => a.min(b),
        (None, Some(b)) => b,
        (Some(a), None) => a,
        (None, None) => f64::INFINITY,
    };

    Some(SymbolInfo {
        tick,
        step,
        min_qty,
        max_qty,
        max_market_qty,
        min_notional,
    })
}

#[derive(Clone, Debug)]
pub struct ExchangePos {
    pub amt: f64,
    pub entry: f64,
    pub mark: f64,
    pub upnl: f64,
}

pub struct BinanceClient {
    http: reqwest::Client,
    base_url: String,
    api_key: String,
    api_secret: String,
    offset_ms: AtomicI64,
    used_weight_1m: AtomicU32,
}

impl BinanceClient {
    pub fn new(http: reqwest::Client, base_url: &str, api_key: &str, api_secret: &str) -> Self {
        Self {
            http,
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key: api_key.to_string(),
            api_secret: api_secret.to_string(),
            offset_ms: AtomicI64::new(0),
            used_weight_1m: AtomicU32::new(0),
        }
    }

    pub fn offset_ms(&self) -> i64 {
        self.offset_ms.load(Ordering::Relaxed)
    }

    pub fn used_weight(&self) -> u32 {
        self.used_weight_1m.load(Ordering::Relaxed)
    }

    pub fn sign_query(&self, query: &str) -> String {
        let mut mac =
            HmacSha256::new_from_slice(self.api_secret.as_bytes()).expect("HMAC accepts any key size");
        mac.update(query.as_bytes());
        hex::encode(mac.finalize().into_bytes())
    }

    fn build_query(params: &[(&str, String)], signed: bool, timestamp_ms: i64) -> String {
        let mut pairs: Vec<(&str, String)> = params.to_vec();
        if signed {
            pairs.push(("recvWindow", "5000".to_string()));
            pairs.push(("timestamp", timestamp_ms.to_string()));
        }
        // Basic percent-encoding compatible with Binance query strings
        pairs
            .into_iter()
            .map(|(k, v)| format!("{}={}", url_encode(k), url_encode(&v)))
            .collect::<Vec<_>>()
            .join("&")
    }

    pub async fn sync_time(&self) -> Result<i64, BinanceError> {
        let t0 = now_ms();
        let data = self.request(Method::GET, "/fapi/v1/time", &[], false).await?;
        let t1 = now_ms();
        let server_time = data
            .get("serverTime")
            .and_then(|v| v.as_i64())
            .ok_or_else(|| BinanceError {
                code: None,
                msg: "Missing serverTime in /fapi/v1/time".into(),
                status: None,
            })?;
        let offset = (server_time as f64 + ((t1 - t0) as f64) / 2.0 - (t1 as f64)) as i64;
        self.offset_ms.store(offset, Ordering::Relaxed);
        Ok(offset)
    }

    pub async fn request(
        &self,
        method: Method,
        path: &str,
        params: &[(&str, String)],
        signed: bool,
    ) -> Result<Value, BinanceError> {
        self.request_inner(method, path, params, signed, true).await
    }

    fn request_inner<'a>(
        &'a self,
        method: Method,
        path: &'a str,
        params: &'a [(&'a str, String)],
        signed: bool,
        allow_retry: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, BinanceError>> + Send + 'a>> {
        Box::pin(async move {
            let ts = now_ms() + self.offset_ms();
            let mut query = Self::build_query(params, signed, ts);
            if signed {
                let sig = self.sign_query(&query);
                if !query.is_empty() {
                    query.push('&');
                }
                query.push_str("signature=");
                query.push_str(&sig);
            }
            let url = if query.is_empty() {
                format!("{}{}", self.base_url, path)
            } else {
                format!("{}{}?{}", self.base_url, path, query)
            };

            let resp = self
                .http
                .request(method.clone(), &url)
                .header("X-MBX-APIKEY", &self.api_key)
                .send()
                .await
                .map_err(|e| BinanceError {
                    code: None,
                    msg: format!("network {}", e),
                    status: None,
                })?;

            let status = resp.status().as_u16();
            if let Some(w) = resp
                .headers()
                .get("x-mbx-used-weight-1m")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<u32>().ok())
            {
                self.used_weight_1m.store(w, Ordering::Relaxed);
            }
            let text = resp.text().await.unwrap_or_default();
            let data: Value = if text.is_empty() {
                Value::Object(Default::default())
            } else {
                serde_json::from_str(&text).unwrap_or_else(|_| {
                    serde_json::json!({ "msg": text.chars().take(120).collect::<String>() })
                })
            };

            if status != 200 {
                let code = data.get("code").and_then(|v| v.as_i64());
                let msg = data
                    .get("msg")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| text.chars().take(120).collect());
                if signed && code == Some(-1021) && allow_retry {
                    let _ = self.sync_time().await;
                    return self.request_inner(method, path, params, signed, false).await;
                }
                return Err(BinanceError {
                    code,
                    msg,
                    status: Some(status),
                });
            }
            Ok(data)
        })
    }

    pub async fn load_symbol_info(&self, symbols: &[String]) -> Result<HashMap<String, SymbolInfo>, BinanceError> {
        let data = self.request(Method::GET, "/fapi/v1/exchangeInfo", &[], false).await?;
        let wanted: HashSet<&str> = symbols.iter().map(|s| s.as_str()).collect();
        let mut out = HashMap::new();
        if let Some(arr) = data.get("symbols").and_then(|v| v.as_array()) {
            for s in arr {
                let sym = s.get("symbol").and_then(|v| v.as_str()).unwrap_or("");
                let status = s.get("status").and_then(|v| v.as_str()).unwrap_or("");
                if !wanted.contains(sym) || status != "TRADING" {
                    continue;
                }
                if let Some(filters) = s.get("filters").and_then(|v| v.as_array()) {
                    if let Some(info) = parse_symbol_info_filters(filters) {
                        out.insert(sym.to_string(), info);
                    }
                }
            }
        }
        Ok(out)
    }

    pub async fn fetch_account_balance(
        &self,
    ) -> Result<(Option<f64>, Option<f64>, Option<f64>, Option<f64>), BinanceError> {
        let data = match self.request(Method::GET, "/fapi/v3/balance", &[], true).await {
            Ok(v) => v,
            Err(e) if e.code.is_some() => {
                self.request(Method::GET, "/fapi/v2/balance", &[], true).await?
            }
            Err(e) => return Err(e),
        };
        let mut wallet = None;
        let mut avail = None;
        let mut equity_sum = 0.0;
        let mut upnl_sum = 0.0;
        let mut found_stable = false;
        if let Some(arr) = data.as_array() {
            for a in arr {
                let asset = a
                    .get("asset")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_ascii_uppercase();
                let bal = parse_num_field(a.get("balance"));
                let av = parse_num_field(a.get("availableBalance"));
                let unp = parse_num_field(a.get("crossUnPnl"));
                if asset == "USDT" {
                    wallet = Some(bal);
                    avail = Some(av);
                }
                if asset == "USDT" || asset == "USDC" {
                    found_stable = true;
                    upnl_sum += unp;
                    equity_sum += bal + unp;
                }
            }
        }
        Ok((
            wallet,
            avail,
            if found_stable { Some(upnl_sum) } else { None },
            if found_stable { Some(equity_sum) } else { None },
        ))
    }

    pub async fn refresh_account(&self, app: &AppState) -> Result<(), BinanceError> {
        let (wallet, avail, upnl, equity) = self.fetch_account_balance().await?;
        let mut ctx = app.ctx.write().await;
        if let Some(w) = wallet {
            ctx.account.wallet = Some(w);
        }
        if let Some(a) = avail {
            ctx.account.available = Some(a);
        }
        if let Some(u) = upnl {
            ctx.account.upnl = Some(u);
        }
        if let Some(eq) = equity {
            ctx.account.equity_usd = Some(eq);
        }
        ctx.used_weight_1m = self.used_weight();
        Ok(())
    }

    pub async fn fetch_positions(&self) -> Result<HashMap<(String, String), ExchangePos>, BinanceError> {
        let data = match self.request(Method::GET, "/fapi/v3/positionRisk", &[], true).await {
            Ok(v) => v,
            Err(e) if e.code.is_some() => {
                self.request(Method::GET, "/fapi/v2/positionRisk", &[], true)
                    .await?
            }
            Err(e) => return Err(e),
        };
        let mut out = HashMap::new();
        if let Some(arr) = data.as_array() {
            for p in arr {
                let sym = p.get("symbol").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let ps = p
                    .get("positionSide")
                    .and_then(|v| v.as_str())
                    .unwrap_or("BOTH")
                    .to_string();
                let amt = parse_num_field(p.get("positionAmt"));
                if amt == 0.0 {
                    continue;
                }
                out.insert(
                    (sym, ps),
                    ExchangePos {
                        amt,
                        entry: parse_num_field(p.get("entryPrice")),
                        mark: parse_num_field(p.get("markPrice")),
                        upnl: parse_num_field(p.get("unRealizedProfit")),
                    },
                );
            }
        }
        Ok(out)
    }

    pub async fn get_dual_mode(&self) -> Result<bool, BinanceError> {
        let data = self
            .request(Method::GET, "/fapi/v1/positionSide/dual", &[], true)
            .await?;
        Ok(data
            .get("dualSidePosition")
            .and_then(|v| v.as_bool())
            .unwrap_or(false))
    }
}

fn parse_num_field(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) => s.parse::<f64>().unwrap_or(0.0),
        _ => 0.0,
    }
}

fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_hmac_sha256_binance_vector() {
        let http = reqwest::Client::new();
        let client = BinanceClient::new(
            http,
            "https://fapi.binance.com",
            "dbefbc809e3e83c283a984c3a1459732ea7db1360ca80c5c2c8867408d28cc83",
            "2b5eb11e18796d12d88f13dc27dbbd02c2cc51ff7059765ed9821957d82bb4d9",
        );
        let q = "symbol=BTCUSDT&side=BUY&type=LIMIT&quantity=1&price=9000&timeInForce=GTC&recvWindow=5000&timestamp=1591702613943";
        let sig = client.sign_query(q);
        assert_eq!(
            sig,
            "3c661234138461fcc7a7d8746c6558c9842d4e10870d2ecbedf7777cad694af9"
        );
    }

    #[test]
    fn test_parse_symbol_info_parses_market_lot_size_max_qty() {
        let filters = serde_json::json!([
            {"filterType": "PRICE_FILTER", "tickSize": "0.000001"},
            {"filterType": "LOT_SIZE", "minQty": "1", "maxQty": "10000000", "stepSize": "1"},
            {"filterType": "MARKET_LOT_SIZE", "minQty": "1", "maxQty": "100000", "stepSize": "1"},
            {"filterType": "MIN_NOTIONAL", "notional": "5"}
        ]);
        let info = parse_symbol_info_filters(filters.as_array().unwrap()).unwrap();
        assert_eq!(info.tick, "0.000001");
        assert_eq!(info.step, "1");
        assert_eq!(info.min_qty, 1.0);
        assert_eq!(info.max_qty, 10_000_000.0);
        assert_eq!(info.max_market_qty, 100_000.0);
        assert_eq!(info.min_notional, 5.0);
    }
}
