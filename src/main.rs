mod arbitrage_engine;
mod binance_rest;
mod bot_runner;
mod config;
mod fvg_quant;
mod market_workers;
mod ml_quant;
mod state;
mod trader_engine;
mod trader_strategies;
mod volstep_engine;
mod web_routes;

use std::net::SocketAddr;

use config::{load_saved_config, resolve_config_path};
use state::AppState;
use web_routes::{build_router, resolve_assets_root};

fn parse_port() -> u16 {
    let args: Vec<String> = std::env::args().collect();
    let mut i = 1;
    while i < args.len() {
        let arg = &args[i];
        if (arg == "--port" || arg == "-p") && i + 1 < args.len() {
            if let Ok(p) = args[i + 1].parse::<u16>() {
                return p;
            }
            i += 2;
            continue;
        }
        if let Some(rest) = arg.strip_prefix("--port=") {
            if let Ok(p) = rest.parse::<u16>() {
                return p;
            }
        }
        i += 1;
    }

    for key in ["SERVER_PORT", "PORT"] {
        if let Ok(raw) = std::env::var(key) {
            if let Ok(p) = raw.trim().parse::<u16>() {
                return p;
            }
        }
    }
    5000
}

#[tokio::main]
async fn main() {
    let port = parse_port();
    let config_path = resolve_config_path();
    let assets_root = resolve_assets_root();

    let cfg = load_saved_config(&config_path);
    let app = AppState::new(config_path.clone(), assets_root.clone());
    {
        let mut ctx = app.ctx.write().await;
        ctx.add_log(
            format!(
                "vstep_rs (Fase 1) aktif pada port {} | env={} | mode={}",
                port, cfg.trading_env, cfg.bot_mode
            ),
            "cyan",
            "info",
        );
    }

    let router = build_router(app);
    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    println!(
        "vstep_rs Fase 1 listening on http://{} (assets: {}, config: {})",
        addr,
        assets_root.display(),
        config_path.display()
    );

    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .expect("Failed to bind TCP listener");

    axum::serve(listener, router)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
            println!("Shutting down vstep_rs gracefully...");
        })
        .await
        .expect("Server error");
}
