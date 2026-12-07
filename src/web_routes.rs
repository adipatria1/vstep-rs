use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tower_http::services::ServeDir;

use crate::arbitrage_engine::{discover_cross_pairs, discover_dual_usdc_pairs};
use crate::config::{
    fvg_er_presets, load_saved_config, merge_and_normalize_config, parse_arb_stat_pairs,
    save_config_file, BotConfig, CENSOR_MASK,
};
use crate::fvg_quant::{evaluate_fvg_er_coin, scan_fvg_er_candidates, scan_top_symbols};
use crate::state::{build_dashboard_state, AppState, FAPI_REST_URL};
use crate::volstep_engine::{initialize_engine_from_klines, VolStepEngine};

const MAX_INCLUDE_DEPTH: usize = 8;

/// Resolve the directory containing `templates/` and `static/`.
pub fn resolve_assets_root() -> PathBuf {
    if let Ok(override_dir) = std::env::var("VSTEP_ASSETS_DIR") {
        let p = PathBuf::from(override_dir.trim());
        if p.join("templates").join("index.html").exists() {
            return p;
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        let local = cwd.join("templates").join("index.html");
        if local.exists() {
            return cwd;
        }
        let sibling_rs = cwd.join("vstep_rs");
        if sibling_rs.join("templates").join("index.html").exists() {
            return sibling_rs;
        }
        let sibling = cwd.join("vstep_web");
        if sibling.join("templates").join("index.html").exists() {
            return sibling;
        }
        if let Some(parent) = cwd.parent() {
            let parent_sibling = parent.join("vstep_web");
            if parent_sibling.join("templates").join("index.html").exists() {
                return parent_sibling;
            }
        }
    }
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    if manifest_dir.join("templates").join("index.html").exists() {
        return manifest_dir.to_path_buf();
    }
    if let Some(root) = manifest_dir.parent() {
        let candidate = root.join("vstep_web");
        if candidate.join("templates").join("index.html").exists() {
            return candidate;
        }
    }
    PathBuf::from("../vstep_web")
}

/// Recursively expand `{% include 'partials/...' %}` tags inside HTML templates.
fn render_template_recursive(templates_dir: &Path, rel_path: &str, depth: usize) -> Result<String, String> {
    if depth > MAX_INCLUDE_DEPTH {
        return Err("Template include depth exceeded".into());
    }
    let clean_rel = rel_path.trim().trim_start_matches('/');
    let full_path = templates_dir.join(clean_rel);
    let raw = std::fs::read_to_string(&full_path)
        .map_err(|e| format!("Failed to read template {}: {}", full_path.display(), e))?;

    let mut out = String::with_capacity(raw.len());
    let mut rest = raw.as_str();
    while let Some(start) = rest.find("{%") {
        out.push_str(&rest[..start]);
        let after_open = &rest[start + 2..];
        let Some(end) = after_open.find("%}") else {
            out.push_str(&rest[start..]);
            rest = "";
            break;
        };
        let tag = after_open[..end].trim();
        if let Some(inc_target) = parse_include_tag(tag) {
            let expanded = render_template_recursive(templates_dir, inc_target, depth + 1)?;
            out.push_str(&expanded);
        } else {
            out.push_str(&rest[start..start + 2 + end + 2]);
        }
        rest = &after_open[end + 2..];
    }
    out.push_str(rest);
    Ok(out)
}

fn parse_include_tag(tag: &str) -> Option<&str> {
    let trimmed = tag.strip_prefix("include")?.trim();
    if trimmed.len() >= 2 {
        let first = trimmed.as_bytes()[0];
        let last = trimmed.as_bytes()[trimmed.len() - 1];
        if (first == b'\'' && last == b'\'') || (first == b'"' && last == b'"') {
            return Some(&trimmed[1..trimmed.len() - 1]);
        }
    }
    None
}

pub fn compose_index_html(assets_root: &Path) -> Result<String, String> {
    let templates_dir = assets_root.join("templates");
    render_template_recursive(&templates_dir, "index.html", 0)
}

pub fn mask_config_json(cfg: &BotConfig) -> Value {
    let mut val = serde_json::to_value(cfg).unwrap_or_else(|_| json!({}));
    if let Some(obj) = val.as_object_mut() {
        for key in [
            "demo_api_key",
            "demo_api_secret",
            "live_api_key",
            "live_api_secret",
            "api_key",
            "api_secret",
        ] {
            if let Some(Value::String(s)) = obj.get(key) {
                if !s.is_empty() {
                    obj.insert(key.to_string(), Value::String(CENSOR_MASK.to_string()));
                }
            }
        }
    }
    val
}

pub fn build_router(app: AppState) -> Router {
    let static_dir = app.assets_root.join("static");
    Router::new()
        .route("/", get(get_index))
        .route("/api/status", get(get_status))
        .route("/api/logs", get(get_logs))
        .route("/api/logs/download", get(download_logs))
        .route("/api/config", get(get_config).post(post_config))
        .route("/api/config/pos_mode", post(post_pos_mode))
        .route("/api/fvg_presets", get(get_fvg_presets))
        .route(
            "/api/fvg_screener/preview",
            get(fvg_screener_preview).post(fvg_screener_preview),
        )
        .route("/api/scanner/preview", get(scanner_preview))
        .route(
            "/api/arb/pairs_preview",
            get(arb_pairs_preview).post(arb_pairs_preview),
        )
        .route("/api/action/start", post(action_start))
        .route("/api/action/stop", post(action_stop))
        .route("/api/action/close_all", post(action_close_all))
        .nest_service("/static", ServeDir::new(static_dir))
        .with_state(app)
}

async fn get_index(State(app): State<AppState>) -> Response {
    match compose_index_html(&app.assets_root) {
        Ok(html) => (StatusCode::OK, Html(html)).into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Template render error: {}", err),
        )
            .into_response(),
    }
}

async fn get_status(State(app): State<AppState>) -> Json<Value> {
    Json(build_dashboard_state(&app).await)
}

#[derive(Deserialize)]
struct LogsQuery {
    #[serde(default)]
    after: u64,
}

async fn get_logs(State(app): State<AppState>, Query(q): Query<LogsQuery>) -> Json<Value> {
    let ctx = app.ctx.read().await;
    let logs: Vec<_> = ctx.logs.iter().filter(|l| l.id > q.after).cloned().collect();
    Json(json!({
        "logs": logs,
        "latest_id": ctx.log_counter,
    }))
}

async fn download_logs(State(app): State<AppState>) -> Response {
    let ctx = app.ctx.read().await;
    let mut text = String::new();
    for entry in &ctx.logs {
        text.push_str(&format!("[{}] [{}] {}\n", entry.time, entry.level, entry.msg));
    }
    let mut resp = (StatusCode::OK, text).into_response();
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    resp.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("attachment; filename=\"vstep_logs.txt\""),
    );
    resp
}

async fn get_config(State(app): State<AppState>) -> Json<Value> {
    let cfg = load_saved_config(&app.config_path);
    Json(mask_config_json(&cfg))
}

async fn post_config(
    State(app): State<AppState>,
    Json(patch): Json<Map<String, Value>>,
) -> (StatusCode, Json<Value>) {
    let current = load_saved_config(&app.config_path);

    {
        let ctx = app.ctx.read().await;
        let is_bot_active = matches!(
            ctx.status.as_str(),
            "RUNNING" | "STARTING" | "RECONNECTING" | "STOPPING"
        );
        if is_bot_active {
            if let Some(Value::String(next_bot_mode)) = patch.get("bot_mode") {
                if !next_bot_mode.eq_ignore_ascii_case(&current.bot_mode) {
                    return (
                        StatusCode::CONFLICT,
                        Json(json!({
                            "success": false,
                            "message": "Hentikan bot terlebih dahulu sebelum berganti mode."
                        })),
                    );
                }
            }
            if let Some(Value::String(next_app_mode)) = patch.get("app_mode") {
                if !next_app_mode.eq_ignore_ascii_case(&current.app_mode) {
                    return (
                        StatusCode::CONFLICT,
                        Json(json!({
                            "success": false,
                            "message": "Hentikan bot terlebih dahulu sebelum berganti mode."
                        })),
                    );
                }
            }
        }
    }

    let new_cfg = match merge_and_normalize_config(&current, &patch) {
        Ok(c) => c,
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "success": false, "message": err })),
            );
        }
    };

    if let Err(err) = save_config_file(&app.config_path, &new_cfg) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "success": false, "message": format!("Gagal menyimpan config: {}", err) })),
        );
    }

    {
        let mut ctx = app.ctx.write().await;
        if ctx.status == "ERROR" {
            ctx.status = "STOPPED".into();
            ctx.status_msg = "Konfigurasi diperbarui.".into();
        }
        ctx.init_view_from_config(&new_cfg);
        ctx.add_log(
            format!("Konfigurasi disimpan (mode={}, env={}).", new_cfg.bot_mode, new_cfg.trading_env),
            "cyan",
            "info",
        );
    }

    (
        StatusCode::OK,
        Json(json!({
            "success": true,
            "message": "Konfigurasi disimpan.",
            "config": mask_config_json(&new_cfg),
        })),
    )
}

async fn post_pos_mode(
    State(app): State<AppState>,
    Json(body): Json<Map<String, Value>>,
) -> (StatusCode, Json<Value>) {
    let raw_mode = body
        .get("pos_mode")
        .or_else(|| body.get("mode"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let pos_mode = if raw_mode.eq_ignore_ascii_case("hedge")
        || body.get("hedge").and_then(|v| v.as_bool()) == Some(true)
    {
        "Hedge"
    } else {
        "Single"
    };

    let current = load_saved_config(&app.config_path);
    let mut patch = Map::new();
    patch.insert("pos_mode".into(), Value::String(pos_mode.into()));

    let new_cfg = match merge_and_normalize_config(&current, &patch) {
        Ok(c) => c,
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "success": false, "message": err })),
            );
        }
    };
    if let Err(err) = save_config_file(&app.config_path, &new_cfg) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "success": false, "message": err })),
        );
    }
    {
        let mut ctx = app.ctx.write().await;
        ctx.init_view_from_config(&new_cfg);
    }

    (
        StatusCode::OK,
        Json(json!({
            "success": true,
            "pos_mode": new_cfg.pos_mode,
            "hedge": new_cfg.pos_mode == "Hedge",
        })),
    )
}

async fn get_fvg_presets() -> Json<Value> {
    Json(json!({
        "success": true,
        "presets": fvg_er_presets(),
    }))
}

fn parse_csv_symbols(raw: &str) -> Vec<String> {
    raw.split([',', ';', ' ', '\n', '\r'])
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty())
        .collect()
}

fn coerce_query_value(key: &str, raw: &str) -> Value {
    match key {
        "fvg_min_vol_m" | "fvg_min_chg_pct" | "er_base_mult" | "er_chop_buffer"
        | "fvg_gap_filter" | "fvg_min_step_pct" => raw
            .trim()
            .parse::<f64>()
            .map(Value::from)
            .unwrap_or_else(|_| Value::String(raw.to_string())),
        "fvg_scan_pool" | "er_tr_len" | "er_len" | "fvg_regime_bars" => raw
            .trim()
            .parse::<u64>()
            .map(Value::from)
            .unwrap_or_else(|_| Value::String(raw.to_string())),
        _ => Value::String(raw.to_string()),
    }
}

async fn fvg_screener_preview(
    State(app): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
    body: Bytes,
) -> Json<Value> {
    let current = load_saved_config(&app.config_path);
    let mut patch: Map<String, Value> = if body.is_empty() {
        Map::new()
    } else {
        serde_json::from_slice(&body).unwrap_or_default()
    };

    for qk in [
        "fvg_preset",
        "fvg_coin_source",
        "fvg_manual_symbols",
        "fvg_min_vol_m",
        "fvg_min_chg_pct",
        "fvg_scan_pool",
        "fvg_exclude_symbols",
        "interval",
        "er_tr_len",
        "er_base_mult",
        "er_len",
        "er_chop_buffer",
        "fvg_gap_filter",
        "fvg_mitigate_mode",
        "fvg_min_step_pct",
        "fvg_regime_bars",
    ] {
        if let Some(v) = query.get(qk) {
            patch.insert(qk.to_string(), coerce_query_value(qk, v));
        }
    }
    patch.insert("bot_mode".into(), Value::String("fvg_er_quant".into()));

    let fvg_cfg = match merge_and_normalize_config(&current, &patch) {
        Ok(c) => c,
        Err(err) => {
            return Json(json!({ "success": false, "error": err, "rows": [] }));
        }
    };

    let manual_syms = parse_csv_symbols(&fvg_cfg.fvg_manual_symbols);
    let excl_syms: HashSet<String> = parse_csv_symbols(&fvg_cfg.fvg_exclude_symbols)
        .into_iter()
        .collect();

    let cands = scan_fvg_er_candidates(
        &app.http,
        &fvg_cfg.fvg_coin_source,
        fvg_cfg.fvg_min_vol_m,
        fvg_cfg.fvg_min_chg_pct,
        fvg_cfg.fvg_scan_pool,
        &manual_syms,
        &excl_syms,
    )
    .await;

    if cands.is_empty() {
        return Json(json!({
            "success": true,
            "preset": fvg_cfg.fvg_preset,
            "interval": fvg_cfg.interval,
            "rows": [],
            "count": 0,
        }));
    }

    let server_offset_ms = app.ctx.read().await.server_offset_ms;
    let sem = Arc::new(Semaphore::new(6));
    let mut join_set = JoinSet::new();

    for row in cands {
        let http = app.http.clone();
        let sem = sem.clone();
        let cfg_clone = fvg_cfg.clone();
        join_set.spawn(async move {
            let _permit = sem.acquire().await.ok()?;
            let resp = http
                .get(FAPI_REST_URL)
                .query(&[
                    ("symbol", row.symbol.as_str()),
                    ("interval", cfg_clone.interval.as_str()),
                    ("limit", "300"),
                ])
                .timeout(std::time::Duration::from_secs(10))
                .send()
                .await
                .ok()?;
            if !resp.status().is_success() {
                return None;
            }
            let Value::Array(klines) = resp.json::<Value>().await.ok()? else {
                return None;
            };

            let mut eng = VolStepEngine::new(
                &row.symbol,
                "Anchor",
                "ER",
                200,
                4.0,
                &cfg_clone.interval,
                cfg_clone.er_tr_len,
                cfg_clone.er_base_mult,
                cfg_clone.er_len,
                cfg_clone.er_chop_buffer,
            );
            eng.fvg_gap_filter = cfg_clone.fvg_gap_filter;
            eng.fvg_mitigate_mode = cfg_clone.fvg_mitigate_mode.clone();
            initialize_engine_from_klines(&mut eng, &klines, &cfg_clone.interval, server_offset_ms);

            let price_opt = if row.last_price > 0.0 {
                Some(row.last_price)
            } else {
                None
            };
            let ev = evaluate_fvg_er_coin(
                &eng,
                price_opt,
                cfg_clone.fvg_min_step_pct,
                cfg_clone.fvg_regime_bars,
            );
            let eff_ratio = (eng.eff_ratio * 100.0).round() / 100.0;

            Some((
                ev.rank_score,
                json!({
                    "symbol": row.symbol,
                    "quote_vol_m": row.quote_vol_m,
                    "chg_pct": row.chg_pct,
                    "last_price": row.last_price,
                    "regime": ev.regime,
                    "regime_dir": ev.regime_dir,
                    "up_score": ev.up_score,
                    "down_score": ev.down_score,
                    "top_score": ev.top_score,
                    "step_pct": ev.step_pct,
                    "count_steps": ev.count_steps,
                    "net_move_pct": ev.net_move_pct,
                    "efficiency": ev.efficiency,
                    "bull_fvgs": ev.bull_fvgs,
                    "bear_fvgs": ev.bear_fvgs,
                    "skip_reason": ev.skip_reason,
                    "passed": ev.passed,
                    "rank_score": ev.rank_score,
                    "eff_ratio": eff_ratio,
                }),
            ))
        });
    }

    let mut ranked: Vec<(f64, Value)> = Vec::new();
    while let Some(res) = join_set.join_next().await {
        if let Ok(Some(item)) = res {
            ranked.push(item);
        }
    }
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    let rows: Vec<Value> = ranked.into_iter().map(|(_, v)| v).collect();
    let count = rows.len();

    Json(json!({
        "success": true,
        "preset": fvg_cfg.fvg_preset,
        "interval": fvg_cfg.interval,
        "rows": rows,
        "count": count,
    }))
}

#[derive(Deserialize)]
struct ScannerQuery {
    #[serde(default = "default_scanner_mode")]
    mode: String,
}

fn default_scanner_mode() -> String {
    "top_gainers".into()
}

async fn scanner_preview(
    State(app): State<AppState>,
    Query(q): Query<ScannerQuery>,
) -> Json<Value> {
    let coins = scan_top_symbols(&app.http, &q.mode, 10).await;
    let count = coins.len();
    Json(json!({
        "success": true,
        "coins": coins,
        "count": count,
    }))
}

async fn arb_pairs_preview(State(app): State<AppState>, body: Bytes) -> Json<Value> {
    let current = load_saved_config(&app.config_path);
    let mut patch: Map<String, Value> = if body.is_empty() {
        Map::new()
    } else {
        serde_json::from_slice(&body).unwrap_or_default()
    };
    patch.insert("app_mode".into(), Value::String("arbitrage".into()));
    let merged = match merge_and_normalize_config(&current, &patch) {
        Ok(c) => c,
        Err(err) => {
            return Json(json!({ "success": false, "error": err, "rows": [] }));
        }
    };

    let is_live = merged.trading_env.trim().eq_ignore_ascii_case("live");
    let strategy = if merged.arb_strategy.eq_ignore_ascii_case("dual_quote") {
        "dual_quote"
    } else {
        "cross_pair_ols"
    };

    if strategy == "cross_pair_ols" {
        let specs = parse_arb_stat_pairs(&merged.arb_stat_pairs);
        let rows = discover_cross_pairs(
            &app.http,
            &specs,
            is_live,
            &merged.arb_ols_tf,
            merged.arb_ols_bars,
        )
        .await;
        let count = rows.len();
        Json(json!({
            "success": true,
            "env": if is_live { "live" } else { "demo" },
            "strategy": strategy,
            "rows": rows,
            "count": count,
        }))
    } else {
        let coins_filter: Option<Vec<String>> = if merged.arb_coin_source.eq_ignore_ascii_case("manual") {
            Some(parse_csv_symbols(&merged.arb_coins))
        } else {
            None
        };
        let rows = discover_dual_usdc_pairs(
            &app.http,
            is_live,
            coins_filter.as_deref(),
            0.0,
            merged.arb_scan_limit,
        )
        .await;
        let count = rows.len();
        Json(json!({
            "success": true,
            "env": if is_live { "live" } else { "demo" },
            "strategy": strategy,
            "rows": rows,
            "count": count,
        }))
    }
}

async fn action_start(State(app): State<AppState>, body: Bytes) -> Json<Value> {
    let current = load_saved_config(&app.config_path);
    let patch: Map<String, Value> = if body.is_empty() {
        Map::new()
    } else {
        serde_json::from_slice(&body).unwrap_or_default()
    };

    let cfg = if patch.is_empty() {
        current
    } else {
        match merge_and_normalize_config(&current, &patch) {
            Ok(merged) => {
                let _ = save_config_file(&app.config_path, &merged);
                merged
            }
            Err(err) => {
                return Json(json!({ "success": false, "message": err }));
            }
        }
    };

    let (ok, msg) = app.runner.start_bot(cfg).await;
    Json(json!({ "success": ok, "message": msg }))
}

async fn action_stop(State(app): State<AppState>, body: Bytes) -> Json<Value> {
    let payload: Map<String, Value> = if body.is_empty() {
        Map::new()
    } else {
        serde_json::from_slice(&body).unwrap_or_default()
    };
    let close_legs = payload
        .get("close_legs")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let (ok, msg) = app.runner.stop_bot(close_legs).await;
    Json(json!({ "success": ok, "message": msg }))
}

async fn action_close_all(State(app): State<AppState>) -> Json<Value> {
    let (ok, msg) = app.runner.close_all_legs().await;
    Json(json!({ "success": ok, "message": msg }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    struct TempConfigGuard(PathBuf);
    impl TempConfigGuard {
        fn new(name: &str) -> Self {
            let ts = crate::state::now_ms();
            let path = std::env::temp_dir().join(format!("vstep_rs_test_{}_{}.json", name, ts));
            Self(path)
        }
    }
    impl Drop for TempConfigGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    async fn read_body_bytes(resp: Response) -> Vec<u8> {
        axum::body::to_bytes(resp.into_body(), 2 * 1024 * 1024)
            .await
            .expect("body bytes")
            .to_vec()
    }

    #[tokio::test]
    async fn test_index_and_static_ui() {
        let guard = TempConfigGuard::new("ui");
        let assets = resolve_assets_root();
        let app = AppState::new(guard.0.clone(), assets);
        let router = build_router(app);

        let resp = router
            .clone()
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let html = String::from_utf8(read_body_bytes(resp).await).unwrap();
        assert!(html.contains("<!DOCTYPE html>") || html.contains("<html"));
        assert!(!html.contains("{% include"));
        assert!(html.contains("settings-drawer") || html.contains("settingsBackdrop"));
        assert!(html.contains("modeCardAtrScalp"));
        assert!(html.contains("atrScalpModeSection"));
        assert!(html.contains("chkScalpAntiDestroyer"));
        assert!(html.contains("heatmapSection"));
        assert!(html.contains("heatmapPagination"));
        assert!(html.contains("equityCurveSection"));
        assert!(html.contains("equityCurveCanvas"));
        assert!(!html.contains("btnNavNotif"));

        let js_resp = router
            .oneshot(
                Request::builder()
                    .uri("/static/js/settings_global.js")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(js_resp.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn test_config_get_post_censor_and_normalization() {
        let guard = TempConfigGuard::new("cfg");
        let mut init_cfg = BotConfig::default();
        init_cfg.demo_api_key = "secret_demo_k".into();
        init_cfg.demo_api_secret = "secret_demo_s".into();
        save_config_file(&guard.0, &init_cfg).unwrap();

        let app = AppState::new(guard.0.clone(), resolve_assets_root());
        let router = build_router(app.clone());

        let get_resp = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/config")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(get_resp.status(), StatusCode::OK);
        let get_json: Value = serde_json::from_slice(&read_body_bytes(get_resp).await).unwrap();
        assert_eq!(get_json["demo_api_key"], CENSOR_MASK);
        assert_eq!(get_json["demo_api_secret"], CENSOR_MASK);

        let payload = json!({
            "demo_api_key": CENSOR_MASK,
            "demo_api_secret": "",
            "bot_mode": "fvg_er_quant",
            "fvg_preset": "scalp_5m"
        });
        let post_resp = router
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/config")
                    .header("content-type", "application/json")
                    .body(Body::from(payload.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(post_resp.status(), StatusCode::OK);
        let post_json: Value = serde_json::from_slice(&read_body_bytes(post_resp).await).unwrap();
        assert_eq!(post_json["success"], true);
        assert_eq!(post_json["config"]["interval"], "5m");
        assert_eq!(post_json["config"]["ind_type"], "adaptive_er");

        let disk_cfg = load_saved_config(&guard.0);
        assert_eq!(disk_cfg.demo_api_key, "secret_demo_k");
        assert_eq!(disk_cfg.demo_api_secret, "secret_demo_s");
        assert_eq!(disk_cfg.interval, "5m");
        assert!(!disk_cfg.scalp_anti_destroyer);
        assert!(!disk_cfg.q2_anti_destroyer);
        assert!(!disk_cfg.coin_guard_enabled);

        // Verify dedicated atr_wide_ml mode normalization via merge_and_normalize_config
        let atr_patch = json!({
            "bot_mode": "atr_wide_ml",
            "interval": "3m",
            "atr_sl_mult": 1.2,
            "atr_ml_enabled": true
        });
        let atr_cfg = merge_and_normalize_config(&disk_cfg, atr_patch.as_object().unwrap()).unwrap();
        assert_eq!(atr_cfg.bot_mode, "atr_wide_ml");
        assert_eq!(atr_cfg.ind_type, "anchor_atr");
        assert_eq!(atr_cfg.vol_type, "ATR");
        assert_eq!(atr_cfg.line_mode, "Anchor");
        assert_eq!(atr_cfg.trail_strategy, "atr_wide");
        assert!(!atr_cfg.atr_live_sr_cut_loss);

        let atr_cut_patch = json!({
            "bot_mode": "atr_wide_ml",
            "atr_live_sr_cut_loss": true
        });
        let atr_cut_cfg = merge_and_normalize_config(&atr_cfg, atr_cut_patch.as_object().unwrap()).unwrap();
        assert!(atr_cut_cfg.atr_live_sr_cut_loss);

        // Verify dedicated atr_scalp_ml mode normalization via merge_and_normalize_config
        let scalp_patch = json!({
            "bot_mode": "atr_scalp_ml",
            "interval": "1m",
            "vol_len": 100,
            "vol_mult": 2.0,
            "scalp_tp1_size_pct": 50.0,
            "scalp_tp1_mult": 0.80,
            "scalp_ml_min_prob": 0.55,
            "scalp_anti_destroyer": false,
            "scalp_max_step_bp": 140.0,
            "scalp_max_loss_roi_pct": 65.0
        });
        let scalp_cfg = merge_and_normalize_config(&disk_cfg, scalp_patch.as_object().unwrap()).unwrap();
        assert_eq!(scalp_cfg.bot_mode, "atr_scalp_ml");
        assert_eq!(scalp_cfg.ind_type, "anchor_atr");
        assert_eq!(scalp_cfg.vol_type, "ATR");
        assert_eq!(scalp_cfg.line_mode, "Anchor");
        assert_eq!(scalp_cfg.trail_strategy, "atr_scalp");
        assert!((scalp_cfg.scalp_tp1_size_pct - 50.0).abs() < 1e-6);
        assert!((scalp_cfg.scalp_ml_min_prob - 0.55).abs() < 1e-6);
        assert!(!scalp_cfg.scalp_anti_destroyer);
        assert!((scalp_cfg.scalp_max_step_bp - 140.0).abs() < 1e-6);
        assert!((scalp_cfg.scalp_max_loss_roi_pct - 65.0).abs() < 1e-6);

        // Verify dedicated quant_ml_v2 mode normalization (both 5m EW & 1m DL Hybrid presets) without touching scalp_* fields
        let q2_patch = json!({
            "bot_mode": "quant_ml_v2",
            "q2_preset": "q2_1m_dl",
            "q2_interval": "1m",
            "q2_vol_len": 100,
            "q2_vol_mult": 3.8,
            "q2_er_len": 150,
            "q2_chop_buf": 0.5,
            "q2_tp1_mult": 1.20,
            "q2_sl_mult": 0.95
        });
        let q2_cfg = merge_and_normalize_config(&scalp_cfg, q2_patch.as_object().unwrap()).unwrap();
        assert_eq!(q2_cfg.bot_mode, "quant_ml_v2");
        assert_eq!(q2_cfg.q2_preset, "q2_1m_dl");
        assert!(q2_cfg.q2_use_dl);
        assert_eq!(q2_cfg.ind_type, "hybrid_atr_er");
        assert_eq!(q2_cfg.vol_type, "HybridAtrEr");
        assert_eq!(q2_cfg.trail_strategy, "quant_v2");
        assert!((q2_cfg.scalp_tp1_mult - 0.80).abs() < 1e-6);
        assert!((q2_cfg.q2_tp1_mult - 1.20).abs() < 1e-6);

        // Verify dedicated quantum_1m_hft mode (Kartu 8 Champ#3 CapVP & Top-20 Gainer) without touching q2_* fields
        let q1m_patch = json!({
            "bot_mode": "quantum_1m_hft",
            "q1m_preset": "q1m_champ3",
            "q1m_coin_mode": "top_gainers",
            "q1m_max_active_coins": 8
        });
        let q1m_cfg = merge_and_normalize_config(&q2_cfg, q1m_patch.as_object().unwrap()).unwrap();
        assert_eq!(q1m_cfg.bot_mode, "quantum_1m_hft");
        assert_eq!(q1m_cfg.q1m_preset, "q1m_champ3");
        assert_eq!(q1m_cfg.q1m_coin_mode, "top_gainers");
        assert_eq!(q1m_cfg.q1m_max_active_coins, 8);
        assert_eq!(q1m_cfg.trail_strategy, "quantum_1m");
        assert!((q1m_cfg.q1m_min_atr_bp - 60.0).abs() < 1e-6);
        assert!((q1m_cfg.q1m_long_sl_mult - 2.8).abs() < 1e-6);
        assert_eq!(q1m_cfg.q1m_sl_cooldown_min, 30);
        assert!((q1m_cfg.q2_tp1_mult - 1.20).abs() < 1e-6);

        let q2_custom_patch = json!({
            "bot_mode": "quant_ml_v2",
            "q2_preset": "custom",
            "q2_interval": "1m",
            "q2_use_dl": true
        });
        let q2_custom_cfg = merge_and_normalize_config(&q1m_cfg, q2_custom_patch.as_object().unwrap()).unwrap();
        assert_eq!(q2_custom_cfg.q2_preset, "custom");
        assert!(q2_custom_cfg.q2_use_dl);
    }

    #[tokio::test]
    async fn test_logs_and_pos_mode_and_presets() {
        let guard = TempConfigGuard::new("logs");
        let app = AppState::new(guard.0.clone(), resolve_assets_root());
        {
            let mut ctx = app.ctx.write().await;
            ctx.add_log("Boot test 1", "green", "success");
            ctx.add_log("Boot test 2", "cyan", "info");
        }
        let router = build_router(app);

        let logs_resp = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/logs?after=1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(logs_resp.status(), StatusCode::OK);
        let logs_json: Value = serde_json::from_slice(&read_body_bytes(logs_resp).await).unwrap();
        assert_eq!(logs_json["latest_id"], 2);
        assert_eq!(logs_json["logs"].as_array().unwrap().len(), 1);
        assert_eq!(logs_json["logs"][0]["msg"], "Boot test 2");

        let dl_resp = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/logs/download")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(dl_resp.status(), StatusCode::OK);
        let dl_txt = String::from_utf8(read_body_bytes(dl_resp).await).unwrap();
        assert!(dl_txt.contains("Boot test 1"));
        assert!(dl_txt.contains("Boot test 2"));

        let pm_resp = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/config/pos_mode")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"pos_mode":"Hedge"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(pm_resp.status(), StatusCode::OK);
        let pm_json: Value = serde_json::from_slice(&read_body_bytes(pm_resp).await).unwrap();
        assert_eq!(pm_json["pos_mode"], "Hedge");
        assert_eq!(pm_json["hedge"], true);

        let pr_resp = router
            .oneshot(
                Request::builder()
                    .uri("/api/fvg_presets")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(pr_resp.status(), StatusCode::OK);
        let pr_json: Value = serde_json::from_slice(&read_body_bytes(pr_resp).await).unwrap();
        assert_eq!(pr_json["success"], true);
        assert_eq!(pr_json["presets"]["scalp_5m"]["interval"], "5m");
    }

    #[tokio::test]
    async fn test_status_json_shape() {
        let guard = TempConfigGuard::new("status");
        let app = AppState::new(guard.0.clone(), resolve_assets_root());
        let router = build_router(app);

        let resp = router
            .oneshot(
                Request::builder()
                    .uri("/api/status")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body: Value = serde_json::from_slice(&read_body_bytes(resp).await).unwrap();
        assert_eq!(body["status"], "STOPPED");
        assert!(body["account"].is_object());
        assert!(body["session_guard"].is_object());
        assert!(body["config_summary"].is_object());
        assert!(body["arb_summary"].is_object());
        assert!(body["market"].is_array());
        assert!(body["trades"].is_array());
        assert!(body["arb_pairs"].is_array());
    }

    #[test]
    fn test_preview_query_helpers() {
        assert_eq!(parse_csv_symbols("btc, eth ; solusdt"), vec!["BTC", "ETH", "SOLUSDT"]);
        assert_eq!(coerce_query_value("er_tr_len", "100"), json!(100));
        assert_eq!(coerce_query_value("fvg_min_step_pct", "2.5"), json!(2.5));
        assert_eq!(coerce_query_value("fvg_preset", "scalp_5m"), json!("scalp_5m"));
    }

    #[tokio::test]
    async fn test_action_routes_lifecycle() {
        let guard = TempConfigGuard::new("actions");
        let app = AppState::new(guard.0.clone(), resolve_assets_root());
        let router = build_router(app.clone());

        // Stop & close_all while STOPPED should return clean JSON errors without panic
        let stop_resp = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/action/stop")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"close_legs":false}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(stop_resp.status(), StatusCode::OK);
        let stop_json: Value = serde_json::from_slice(&read_body_bytes(stop_resp).await).unwrap();
        assert_eq!(stop_json["success"], false);

        let ca_resp = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/action/close_all")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ca_resp.status(), StatusCode::OK);
        let ca_json: Value = serde_json::from_slice(&read_body_bytes(ca_resp).await).unwrap();
        assert_eq!(ca_json["success"], false);

        // Start with empty credentials should transition gracefully to ERROR
        let st_resp = router
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/action/start")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"trading_env":"demo","demo_api_key":"","demo_api_secret":""}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(st_resp.status(), StatusCode::OK);
        let st_json: Value = serde_json::from_slice(&read_body_bytes(st_resp).await).unwrap();
        assert_eq!(st_json["success"], true);

        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        let ctx = app.ctx.read().await;
        assert_eq!(ctx.status, "ERROR");
        assert!(ctx.status_msg.contains("API Key"));
    }

    #[tokio::test]
    async fn test_arb_preview_route_and_start_validation() {
        let guard = TempConfigGuard::new("arb_route");
        let app = AppState::new(guard.0.clone(), resolve_assets_root());
        let router = build_router(app.clone());

        let prev_resp = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/arb/pairs_preview")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"arb_strategy":"cross_pair_ols","arb_stat_pairs":""}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(prev_resp.status(), StatusCode::OK);
        let prev_json: Value = serde_json::from_slice(&read_body_bytes(prev_resp).await).unwrap();
        assert_eq!(prev_json["success"], true);
        assert_eq!(prev_json["strategy"], "cross_pair_ols");
        assert_eq!(prev_json["count"], 0);
        assert!(prev_json["rows"].as_array().is_some());

        let st_resp = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/action/start")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"app_mode":"arbitrage","trading_env":"demo","demo_api_key":"","demo_api_secret":""}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(st_resp.status(), StatusCode::OK);
        let st_json: Value = serde_json::from_slice(&read_body_bytes(st_resp).await).unwrap();
        assert_eq!(st_json["success"], true);

        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        {
            let ctx = app.ctx.read().await;
            assert_eq!(ctx.view.app_mode, "arbitrage");
            assert_eq!(ctx.status, "ERROR");
            assert!(ctx.status_msg.contains("API Key"));
        }

        // Switching mode after a failed start (status == ERROR) must succeed cleanly
        let sw_resp = router
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/config")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"app_mode":"trade","bot_mode":"classic_volstep"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(sw_resp.status(), StatusCode::OK);
        let sw_json: Value = serde_json::from_slice(&read_body_bytes(sw_resp).await).unwrap();
        assert_eq!(sw_json["success"], true);
        let ctx = app.ctx.read().await;
        assert_eq!(ctx.status, "STOPPED");
        assert_eq!(ctx.view.app_mode, "trade");
    }
}
