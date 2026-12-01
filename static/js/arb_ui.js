/* arb_ui.js - UI Mode Switcher (Trade vs Arbitrage), Preview Pair Dual & Monitor Real-Time */

let currentAppMode = "trade";

function switchAppMode(mode) {
  const m = (mode === "arbitrage") ? "arbitrage" : "trade";
  currentAppMode = m;
  const isArb = (m === "arbitrage");

  const btnTrade = document.getElementById("btnAppModeTrade");
  const btnArb = document.getElementById("btnAppModeArb");
  if (btnTrade) {
    btnTrade.classList.toggle("active", !isArb);
    btnTrade.setAttribute("aria-pressed", String(!isArb));
  }
  if (btnArb) {
    btnArb.classList.toggle("active", isArb);
    btnArb.setAttribute("aria-pressed", String(isArb));
  }

  const desc = document.getElementById("appModeDesc");
  if (desc) {
    desc.textContent = isArb
      ? "Mode Arbitrage: default memakai Cross-Pair Rolling OLS Z-Score (Mixed USDC/USDT) serta mendukung Dual-Quote 1:1 sesuai Demo/Live, Leverage, dan Margin."
      : "Mode Trade: strategi directional VolStep S/R dan FVG + Adaptive ER Screener.";
  }

  const tradeTop = document.getElementById("tradeModeTopWrap");
  const tradeMain = document.getElementById("tradeModeMainWrap");
  const tradePosMode = document.getElementById("secTradePosModeWrap");
  const tradeRiskTail = document.getElementById("tradeModeRiskTailWrap");
  const arbSec = document.getElementById("arbSettingsSection");
  const arbNote = document.getElementById("arbRiskNote");

  if (tradeTop) tradeTop.style.display = isArb ? "none" : "";
  if (tradeMain) tradeMain.style.display = isArb ? "none" : "";
  if (tradePosMode) tradePosMode.style.display = isArb ? "none" : "";
  if (tradeRiskTail) tradeRiskTail.style.display = isArb ? "none" : "";
  if (arbSec) arbSec.style.display = isArb ? "" : "none";
  if (arbNote) arbNote.style.display = isArb ? "block" : "none";

  if (isArb) {
    switchArbStrategy(document.getElementById("cfgArbStrategy")?.value || "cross_pair_ols");
    switchArbCoinSource(document.getElementById("cfgArbCoinSource")?.value || "manual");
    switchArbExecMode(document.getElementById("cfgArbExecMode")?.value || "dual_maker");
    switchArbExitExecMode(document.getElementById("cfgArbExitExecMode")?.value || "maker_both_fallback");
  }
}

function switchArbStrategy(strat) {
  const s = (strat === "dual_quote") ? "dual_quote" : "cross_pair_ols";
  const isOls = (s === "cross_pair_ols");
  const sel = document.getElementById("cfgArbStrategy");
  if (sel) sel.value = s;

  const btnOls = document.getElementById("btnArbStratOls");
  const btnDual = document.getElementById("btnArbStratDual");
  if (btnOls) {
    btnOls.classList.toggle("active", isOls);
    btnOls.setAttribute("aria-pressed", String(isOls));
  }
  if (btnDual) {
    btnDual.classList.toggle("active", !isOls);
    btnDual.setAttribute("aria-pressed", String(!isOls));
  }

  const cpGrp = document.getElementById("secArbCrossPairGroup");
  const dqGrp = document.getElementById("secArbDualQuoteGroup");
  const scanWrap = document.getElementById("secArbScanLimitWrap");
  const olsSig = document.getElementById("secArbOlsSignals");
  const dqSig = document.getElementById("secArbDualSignals");
  const sDesc = document.getElementById("arbStrategyDesc");

  if (cpGrp) cpGrp.style.display = isOls ? "" : "none";
  if (dqGrp) dqGrp.style.display = isOls ? "none" : "";
  if (scanWrap) scanWrap.style.display = isOls ? "none" : "";
  if (olsSig) olsSig.style.display = isOls ? "" : "none";
  if (dqSig) dqSig.style.display = isOls ? "none" : "";
  if (sDesc) {
    sDesc.textContent = isOls
      ? "Memakai Rolling OLS Beta (β) & Z-Score kointegrasi antar dua koin berpasangan kuat dengan eksekusi Mixed USDC/USDT."
      : "Membandingkan spread kontrak XXXUSDC vs XXXUSDT pada koin yang sama secara 1:1 (cocok untuk altcoin likuid / spike).";
  }
}

function switchArbCoinSource(src) {
  const s = (src === "top_dual") ? "top_dual" : "manual";
  const sel = document.getElementById("cfgArbCoinSource");
  if (sel) sel.value = s;
  const secMan = document.getElementById("secArbManualCoins");
  if (secMan) secMan.style.display = (s === "manual") ? "" : "none";
}

function switchArbExecMode(mode) {
  let m = "dual_maker";
  if (mode === "market") m = "market";
  else if (mode === "maker_hedge") m = "maker_hedge";
  const sel = document.getElementById("cfgArbExecMode");
  if (sel) sel.value = m;
  const secTo = document.getElementById("secArbMakerTimeout");
  const desc = document.getElementById("arbExecModeDesc");
  if (secTo) secTo.style.display = (m !== "market") ? "" : "none";
  if (desc) {
    if (m === "dual_maker") {
      desc.textContent = "Pasang Limit Post-Only (GTX) di USDC (0 bps) & USDT (2 bps) serentak hingga timeout; cancel gratis jika tak terisi (~4 bps round-trip VIP 0).";
    } else if (m === "market") {
      desc.textContent = "Masuk serentak memakai Market Order pada USDC dan USDT. Cepat, tetapi menanggung biaya taker fee kedua leg.";
    } else {
      desc.textContent = "Pasang Limit Post-Only di USDC dulu; begitu terisi langsung hedge Market USDT agar tetap netral.";
    }
  }
}

function _getSelectedTradingEnv() {
  if (typeof activeEnv !== "undefined" && (activeEnv === "live" || activeEnv === "demo")) {
    return activeEnv;
  }
  return document.querySelector('input[name="cfgTradingEnv"]:checked')?.value || "demo";
}

const ARB_PRESETS_JS = {
  statarb_vip0_champ: {
    arb_strategy: "cross_pair_ols",
    arb_stat_pairs: "DOGEUSDC/1000SHIBUSDT, BTCUSDC/ETHUSDT, BNBUSDC/ETHUSDT",
    arb_ols_tf: "15m",
    arb_ols_bars: 48,
    arb_entry_z: 2.0,
    arb_exit_z: 0.25,
    arb_min_corr: 0.70,
    arb_coin_source: "manual",
    arb_coins: "NEAR, 1000SHIB",
    arb_scan_limit: 12,
    arb_max_active_pairs: 2,
    arb_window_sec: 90,
    arb_min_samples: 20,
    arb_entry_dev_bps: 5.0,
    demo_entry_dev_bps: 5.0,
    arb_exit_dev_bps: 0.5,
    arb_est_fee_bps: 4.5,
    demo_est_fee_bps: 8.0,
    arb_min_net_bps: 4.0,
    arb_exec_mode: "dual_maker",
    arb_maker_timeout_ms: 800,
    arb_exit_exec_mode: "maker_both_fallback",
    arb_exit_maker_timeout_ms: 1200,
    arb_trail_act_bps: 0.0,
    arb_trail_cb_bps: 2.0,
    arb_tp_bps: 0.0,
    arb_sl_bps: 150.0,
    arb_max_hold_sec: 28800,
    arb_cooldown_sec: 15.0,
    desc: "* Juara Riset 7d: Rolling OLS (15m x 48 = 12j, Z>=2.0, r>=0.70) Mixed USDC+USDT (DOGE/1000SHIB, BTC/ETH, BNB/ETH).",
  },
  statarb_l1_alt: {
    arb_strategy: "cross_pair_ols",
    arb_stat_pairs: "SUIUSDC/SOLUSDT, NEARUSDC/SOLUSDT, NEARUSDC/SUIUSDT",
    arb_ols_tf: "15m",
    arb_ols_bars: 48,
    arb_entry_z: 2.0,
    arb_exit_z: 0.25,
    arb_min_corr: 0.70,
    arb_coin_source: "manual",
    arb_coins: "NEAR, SUI",
    arb_scan_limit: 12,
    arb_max_active_pairs: 2,
    arb_window_sec: 90,
    arb_min_samples: 20,
    arb_entry_dev_bps: 5.0,
    demo_entry_dev_bps: 5.0,
    arb_exit_dev_bps: 0.5,
    arb_est_fee_bps: 4.5,
    demo_est_fee_bps: 8.0,
    arb_min_net_bps: 5.0,
    arb_exec_mode: "dual_maker",
    arb_maker_timeout_ms: 800,
    arb_exit_exec_mode: "maker_both_fallback",
    arb_exit_maker_timeout_ms: 1200,
    arb_trail_act_bps: 0.0,
    arb_trail_cb_bps: 2.0,
    arb_tp_bps: 0.0,
    arb_sl_bps: 150.0,
    arb_max_hold_sec: 28800,
    arb_cooldown_sec: 15.0,
    desc: "Cross-Pair Altcoin L1 (SUI/SOL, NEAR/SOL, NEAR/SUI): +408 s/d +431 bps/minggu, ayunan drawdown lebih aktif.",
  },
  dual_quote_near: {
    arb_strategy: "dual_quote",
    arb_stat_pairs: "DOGEUSDC/1000SHIBUSDT, BTCUSDC/ETHUSDT, BNBUSDC/ETHUSDT",
    arb_ols_tf: "15m",
    arb_ols_bars: 48,
    arb_entry_z: 2.0,
    arb_exit_z: 0.25,
    arb_min_corr: 0.70,
    arb_coin_source: "manual",
    arb_coins: "NEAR, 1000SHIB",
    arb_scan_limit: 10,
    arb_max_active_pairs: 2,
    arb_window_sec: 90,
    arb_min_samples: 20,
    arb_entry_dev_bps: 5.0,
    demo_entry_dev_bps: 8.5,
    arb_exit_dev_bps: 0.5,
    arb_est_fee_bps: 4.5,
    demo_est_fee_bps: 8.0,
    arb_min_net_bps: 2.0,
    arb_exec_mode: "dual_maker",
    arb_maker_timeout_ms: 450,
    arb_exit_exec_mode: "maker_both_fallback",
    arb_exit_maker_timeout_ms: 700,
    arb_trail_act_bps: 4.0,
    arb_trail_cb_bps: 2.0,
    arb_tp_bps: 0.0,
    arb_sl_bps: 25.0,
    arb_max_hold_sec: 180,
    arb_cooldown_sec: 2.0,
    desc: "Dual-Quote Same-Asset untuk altcoin likuid (NEAR & 1000SHIB) dengan deviasi rapat >= 5 bps.",
  },
  vip0_alt_safe: {
    arb_strategy: "dual_quote",
    arb_stat_pairs: "DOGEUSDC/1000SHIBUSDT, BTCUSDC/ETHUSDT, BNBUSDC/ETHUSDT",
    arb_ols_tf: "15m",
    arb_ols_bars: 48,
    arb_entry_z: 2.0,
    arb_exit_z: 0.25,
    arb_min_corr: 0.70,
    arb_coin_source: "top_dual",
    arb_coins: "NEAR, 1000SHIB, BTC",
    arb_scan_limit: 12,
    arb_max_active_pairs: 2,
    arb_window_sec: 90,
    arb_min_samples: 20,
    arb_entry_dev_bps: 10.0,
    demo_entry_dev_bps: 13.5,
    arb_exit_dev_bps: 0.5,
    arb_est_fee_bps: 10.0,
    demo_est_fee_bps: 12.0,
    arb_min_net_bps: 2.0,
    arb_exec_mode: "maker_hedge",
    arb_maker_timeout_ms: 400,
    arb_exit_exec_mode: "maker_fallback",
    arb_exit_maker_timeout_ms: 500,
    arb_trail_act_bps: 4.0,
    arb_trail_cb_bps: 2.0,
    arb_tp_bps: 0.0,
    arb_sl_bps: 25.0,
    arb_max_hold_sec: 120,
    arb_cooldown_sec: 2.0,
    desc: "Dual-Quote Altcoin Safe: Auto Scanner Top 12 Dual, Maker USDC + Market USDT, Trailing Lock +4 bps.",
  },
  vip0_dual_maker: {
    arb_strategy: "dual_quote",
    arb_stat_pairs: "DOGEUSDC/1000SHIBUSDT, BTCUSDC/ETHUSDT, BNBUSDC/ETHUSDT",
    arb_ols_tf: "15m",
    arb_ols_bars: 48,
    arb_entry_z: 2.0,
    arb_exit_z: 0.25,
    arb_min_corr: 0.70,
    arb_coin_source: "top_dual",
    arb_coins: "BTC, ETH, SOL",
    arb_scan_limit: 12,
    arb_max_active_pairs: 2,
    arb_window_sec: 90,
    arb_min_samples: 20,
    arb_entry_dev_bps: 8.0,
    demo_entry_dev_bps: 11.5,
    arb_exit_dev_bps: 0.5,
    arb_est_fee_bps: 4.5,
    demo_est_fee_bps: 8.0,
    arb_min_net_bps: 2.5,
    arb_exec_mode: "dual_maker",
    arb_maker_timeout_ms: 450,
    arb_exit_exec_mode: "maker_both_fallback",
    arb_exit_maker_timeout_ms: 700,
    arb_trail_act_bps: 4.0,
    arb_trail_cb_bps: 2.0,
    arb_tp_bps: 0.0,
    arb_sl_bps: 25.0,
    arb_max_hold_sec: 180,
    arb_cooldown_sec: 2.0,
    desc: "Dual-Quote Spike Scanner Top 12: Pure Dual Maker GTX Entry & Exit.",
  },
  vip0_spike_fast: {
    arb_strategy: "dual_quote",
    arb_stat_pairs: "DOGEUSDC/1000SHIBUSDT, BTCUSDC/ETHUSDT, BNBUSDC/ETHUSDT",
    arb_ols_tf: "15m",
    arb_ols_bars: 48,
    arb_entry_z: 2.0,
    arb_exit_z: 0.25,
    arb_min_corr: 0.70,
    arb_coin_source: "top_dual",
    arb_coins: "BTC, ETH, SOL",
    arb_scan_limit: 15,
    arb_max_active_pairs: 2,
    arb_window_sec: 60,
    arb_min_samples: 15,
    arb_entry_dev_bps: 14.0,
    demo_entry_dev_bps: 16.0,
    arb_exit_dev_bps: 0.5,
    arb_est_fee_bps: 14.5,
    demo_est_fee_bps: 14.5,
    arb_min_net_bps: 2.5,
    arb_exec_mode: "maker_hedge",
    arb_maker_timeout_ms: 300,
    arb_exit_exec_mode: "market",
    arb_exit_maker_timeout_ms: 400,
    arb_trail_act_bps: 5.0,
    arb_trail_cb_bps: 2.5,
    arb_tp_bps: 0.0,
    arb_sl_bps: 30.0,
    arb_max_hold_sec: 60,
    arb_cooldown_sec: 2.0,
    desc: "Dual-Quote Spike Ekstrem: Tangkap lonjakan lebar & tutup Dual Market serentak.",
  },
};

function resolveArbPresetForEnv(presetKey, env) {
  const key = String(presetKey || "custom").toLowerCase();
  const base = ARB_PRESETS_JS[key];
  if (!base) return null;
  const isDemo = (String(env || "demo").toLowerCase() !== "live");
  const isOls = (base.arb_strategy === "cross_pair_ols");
  const sigLbl = isOls
    ? `Z>=${base.arb_entry_z} | r>=${base.arb_min_corr}`
    : `Dev>=${isDemo ? base.demo_entry_dev_bps : base.arb_entry_dev_bps} bps`;
  return {
    ...base,
    arb_entry_dev_bps: isDemo ? base.demo_entry_dev_bps : base.arb_entry_dev_bps,
    arb_est_fee_bps: isDemo ? base.demo_est_fee_bps : base.arb_est_fee_bps,
    desc: `[${isDemo ? "DEMO (~7.6 bps Maker)" : "LIVE (~4 bps Maker)"}] ${base.desc} (Fee=${isDemo ? base.demo_est_fee_bps : base.arb_est_fee_bps} bps | ${sigLbl})`,
  };
}

function applyArbPreset(presetKey) {
  const key = String(presetKey || "custom").toLowerCase();
  const sel = document.getElementById("cfgArbPreset");
  if (sel) sel.value = ARB_PRESETS_JS[key] ? key : "custom";
  const descEl = document.getElementById("arbPresetDesc");
  const p = resolveArbPresetForEnv(key, _getSelectedTradingEnv());
  if (!p) {
    if (descEl) {
      descEl.textContent = "Atur semua angka manual di bawah, atau pilih salah satu Preset VIP 0 agar sinyal & exit otomatis selaras dengan biaya fee Binance.";
    }
    return;
  }
  const mapIds = {
    cfgArbStrategy: p.arb_strategy,
    cfgArbStatPairs: p.arb_stat_pairs,
    cfgArbOlsTf: p.arb_ols_tf,
    cfgArbOlsBars: p.arb_ols_bars,
    cfgArbEntryZ: p.arb_entry_z,
    cfgArbExitZ: p.arb_exit_z,
    cfgArbMinCorr: p.arb_min_corr,
    cfgArbCoinSource: p.arb_coin_source,
    cfgArbCoins: p.arb_coins,
    cfgArbScanLimit: p.arb_scan_limit,
    cfgArbMaxActivePairs: p.arb_max_active_pairs,
    cfgArbWindowSec: p.arb_window_sec,
    cfgArbMinSamples: p.arb_min_samples,
    cfgArbEntryDevBps: p.arb_entry_dev_bps,
    cfgArbExitDevBps: p.arb_exit_dev_bps,
    cfgArbEstFeeBps: p.arb_est_fee_bps,
    cfgArbMinNetBps: p.arb_min_net_bps,
    cfgArbExecMode: p.arb_exec_mode,
    cfgArbMakerTimeoutMs: p.arb_maker_timeout_ms,
    cfgArbExitExecMode: p.arb_exit_exec_mode,
    cfgArbExitMakerTimeoutMs: p.arb_exit_maker_timeout_ms,
    cfgArbTrailActBps: p.arb_trail_act_bps,
    cfgArbTrailCbBps: p.arb_trail_cb_bps,
    cfgArbTpBps: p.arb_tp_bps,
    cfgArbSlBps: p.arb_sl_bps,
    cfgArbMaxHoldSec: p.arb_max_hold_sec,
    cfgArbCooldownSec: p.arb_cooldown_sec,
  };
  for (const [elId, val] of Object.entries(mapIds)) {
    const el = document.getElementById(elId);
    if (el && val !== undefined) el.value = val;
  }
  switchArbStrategy(p.arb_strategy);
  switchArbCoinSource(p.arb_coin_source);
  switchArbExecMode(p.arb_exec_mode);
  switchArbExitExecMode(p.arb_exit_exec_mode);
  if (descEl) descEl.textContent = p.desc;
}

function markArbCustom() {
  const sel = document.getElementById("cfgArbPreset");
  if (sel && sel.value !== "custom") {
    sel.value = "custom";
    const descEl = document.getElementById("arbPresetDesc");
    if (descEl) {
      descEl.textContent = "Custom: Anda memodifikasi parameter secara manual.";
    }
  }
}

function switchArbExitExecMode(mode) {
  let m = "market";
  if (mode === "maker_fallback") m = "maker_fallback";
  else if (mode === "maker_both_fallback") m = "maker_both_fallback";
  const sel = document.getElementById("cfgArbExitExecMode");
  if (sel) sel.value = m;
  const secTo = document.getElementById("secArbExitMakerTimeout");
  const desc = document.getElementById("arbExitExecModeDesc");
  if (secTo) secTo.style.display = (m !== "market") ? "" : "none";
  if (desc) {
    if (m === "maker_both_fallback") {
      desc.textContent = "Saat TP / Trailing Lock, coba tutup USDC (0 bps) dan USDT (2 bps) pakai Limit Post-Only serentak hingga timeout lalu Market-kan sisa yg belum penuh (~7 bps total). SL & Max Hold tetap Dual Market instan.";
    } else if (m === "maker_fallback") {
      desc.textContent = "Saat TP / Trailing Lock, coba tutup USDC pakai Limit Post-Only (0 bps fee) hingga timeout lalu Market-kan sisanya. SL & Max Hold tetap Dual Market instan.";
    } else {
      desc.textContent = "Semua exit menutup USDC dan USDT serentak dengan Market Order agar profit langsung terkunci cepat tanpa menunggu antrian orderbook.";
    }
  }
}

async function previewArbPairs() {
  const btn = document.getElementById("btnArbPreview");
  const statusEl = document.getElementById("arbPreviewStatus");
  const box = document.getElementById("arbPreviewBox");
  if (!box) return;

  const tradingEnv = document.querySelector('input[name="cfgTradingEnv"]:checked')?.value || activeEnv || "demo";
  const payload = {
    trading_env: tradingEnv,
    arb_strategy: document.getElementById("cfgArbStrategy")?.value || "cross_pair_ols",
    arb_stat_pairs: document.getElementById("cfgArbStatPairs")?.value || "DOGEUSDC/1000SHIBUSDT, BTCUSDC/ETHUSDT, BNBUSDC/ETHUSDT",
    arb_ols_tf: document.getElementById("cfgArbOlsTf")?.value || "15m",
    arb_ols_bars: parseInt(document.getElementById("cfgArbOlsBars")?.value, 10) || 48,
    arb_coin_source: document.getElementById("cfgArbCoinSource")?.value || "manual",
    arb_coins: document.getElementById("cfgArbCoins")?.value || "NEAR, 1000SHIB",
    arb_scan_limit: parseInt(document.getElementById("cfgArbScanLimit")?.value, 10) || 12,
  };

  if (btn) btn.disabled = true;
  if (statusEl) statusEl.textContent = `Memindai (${tradingEnv.toUpperCase()})...`;
  box.style.display = "block";
  box.innerHTML = `<div class="arb-preview-state">Memuat daftar pair &amp; sinyal dari Binance ${escapeHtml(tradingEnv.toUpperCase())}...</div>`;

  try {
    const res = await fetchWithTimeout("/api/arb/pairs_preview", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    }, 15000);
    const data = await res.json();
    if (!data.success) {
      if (statusEl) statusEl.textContent = "Gagal";
      box.innerHTML = `<div class="arb-preview-state error">Gagal memuat data: ${escapeHtml(data.error || "Unknown error")}. Periksa koneksi lalu coba lagi.</div>`;
      return;
    }
    const rows = data.rows || [];
    const isOls = (data.strategy === "cross_pair_ols");
    if (statusEl) statusEl.textContent = `${rows.length} pair siap (${String(data.env || tradingEnv).toUpperCase()})`;
    if (rows.length === 0) {
      box.innerHTML = `<div class="arb-preview-state">Tidak ditemukan kontrak perpetual yang valid untuk daftar input.</div>`;
      return;
    }
    let html = "";
    if (isOls) {
      html = `<table class="arb-mini-table">
        <thead><tr>
          <th>Cross-Pair</th>
          <th>Mid A / B</th>
          <th>&beta; / Korelasi</th>
          <th>Z-Score</th>
          <th>Dev OLS (bps)</th>
        </tr></thead><tbody>`;
      for (const r of rows) {
        const z = Number(r.z_score || 0);
        const corr = Number(r.corr || 0);
        const zCls = Math.abs(z) >= 2.0 ? "txt-warn" : (z >= 0 ? "txt-pos" : "txt-neg");
        const corrCls = corr >= 0.7 ? "txt-pos" : "txt-neg";
        html += `<tr>
          <td><strong>${escapeHtml(r.coin)}</strong></td>
          <td>${Number(r.usdc_mid || 0).toLocaleString("en-US", { maximumFractionDigits: 5 })} / ${Number(r.usdt_mid || 0).toLocaleString("en-US", { maximumFractionDigits: 5 })}</td>
          <td>&beta;=${Number(r.beta || 1).toFixed(2)} | <span class="${corrCls}">r=${corr.toFixed(2)}</span></td>
          <td class="${zCls}"><strong>${z >= 0 ? "+" : ""}${z.toFixed(2)}</strong></td>
          <td>${Number(r.gap_bps || 0) >= 0 ? "+" : ""}${Number(r.gap_bps || 0).toFixed(1)}</td>
        </tr>`;
      }
      html += `</tbody></table>`;
    } else {
      html = `<table class="arb-mini-table">
        <thead><tr>
          <th>Aset</th>
          <th>USDC Mid</th>
          <th>USDT Mid</th>
          <th>Gap (bps)</th>
          <th>Book Sp (bps)</th>
        </tr></thead><tbody>`;
      for (const r of rows) {
        const gap = Number(r.gap_bps || 0);
        const gapCls = gap >= 0 ? "txt-pos" : "txt-neg";
        html += `<tr>
          <td><strong>${escapeHtml(r.coin)}</strong></td>
          <td>${Number(r.usdc_mid || 0).toLocaleString("en-US", { maximumFractionDigits: 4 })}</td>
          <td>${Number(r.usdt_mid || 0).toLocaleString("en-US", { maximumFractionDigits: 4 })}</td>
          <td class="${gapCls}">${gap >= 0 ? "+" : ""}${gap.toFixed(2)}</td>
          <td>${Number(r.usdc_spread_bps || 0).toFixed(2)} / ${Number(r.usdt_spread_bps || 0).toFixed(2)}</td>
        </tr>`;
      }
      html += `</tbody></table>`;
    }
    box.innerHTML = html;
  } catch (err) {
    if (statusEl) statusEl.textContent = "Error jaringan";
    box.innerHTML = `<div class="arb-preview-state error">Timeout menghubungi server: ${escapeHtml(err.message || String(err))}.</div>`;
  } finally {
    if (btn) btn.disabled = false;
  }
}

function _getArbEntryTs(p) {
  if (p && Number(p.latest_entry_ts || 0) > 0) return Number(p.latest_entry_ts);
  if (p?.pos && Number(p.pos.entry_time || 0) > 0) return Number(p.pos.entry_time);
  return 0;
}

function renderArbitrageMonitor(pairs, arbTrades, arbSummary, isRunning, fromPaginator = false) {
  lastArbPairs = pairs || [];
  lastArbTrades = arbTrades || [];
  lastArbSummary = arbSummary || null;
  lastArbRunning = !!isRunning;

  const tbody = document.getElementById("arbTableBody");
  const cardsEl = document.getElementById("arbCardsList");
  const metaBadge = document.getElementById("arbEquityBadge");
  const tradesBody = document.getElementById("arbTradesBody");
  const tradesCount = document.getElementById("arbTradesCountBadge");

  if (metaBadge && arbSummary) {
    const eq = Number(arbSummary.equity_bps || 0);
    const eqStr = `${eq >= 0 ? "+" : ""}${eq.toFixed(2)} bps`;
    metaBadge.textContent = `Equity ${eqStr} | ${arbSummary.total_trades || 0} trade | Win ${Number(arbSummary.win_rate || 0).toFixed(1)}%`;
    if (eq > 0) {
      metaBadge.style.backgroundColor = "var(--pill-green-bg)";
      metaBadge.style.color = "var(--color-green)";
    } else if (eq < 0) {
      metaBadge.style.backgroundColor = "var(--pill-red-bg)";
      metaBadge.style.color = "var(--color-red)";
    } else {
      metaBadge.style.backgroundColor = "var(--color-yellow)";
      metaBadge.style.color = "var(--text-ink-dark)";
    }
  }

  const list = (typeof sortByNewestEntry === "function")
    ? sortByNewestEntry(lastArbPairs, p => !!p?.pos, _getArbEntryTs)
    : [...lastArbPairs].sort((a, b) => (b?.pos ? 1 : 0) - (a?.pos ? 1 : 0));
  let topActiveTs = 0;
  for (const p of list) {
    if (p?.pos) topActiveTs = Math.max(topActiveTs, _getArbEntryTs(p));
  }
  if (!fromPaginator) {
    if (topActiveTs > 0 && topActiveTs > lastNewestArbEntryTs) {
      currentArbPage = 1;
    }
    lastNewestArbEntryTs = topActiveTs;
  }

  const pageSize = (typeof ARB_PAGE_SIZE !== "undefined" && ARB_PAGE_SIZE > 0) ? ARB_PAGE_SIZE : 3;
  if (tbody && cardsEl) {
    if (list.length === 0) {
      currentArbPage = 1;
      lastNewestArbEntryTs = 0;
      const emptyMsg = isRunning
        ? "Menunggu tick harga perdana dari stream USDC/USDT..."
        : "Belum ada pair arbitrage aktif. Buka Pengaturan -> Mode Arbitrage, pilih koin dual USDT/USDC, lalu tekan Mulai.";
      tbody.innerHTML = `<tr class="empty-row"><td colspan="7">${emptyMsg}</td></tr>`;
      cardsEl.innerHTML = `<div class="card-empty-state">${emptyMsg}</div>`;
      const arbPagEl = document.getElementById("arbPagination");
      if (arbPagEl) arbPagEl.style.display = "none";
    } else {
      const totalItems = list.length;
      const totalPages = Math.max(1, Math.ceil(totalItems / pageSize));
      if (currentArbPage > totalPages) currentArbPage = totalPages;
      if (currentArbPage < 1) currentArbPage = 1;
      const startIndex = (currentArbPage - 1) * pageSize;
      const endIndex = Math.min(startIndex + pageSize, totalItems);
      const pageList = list.slice(startIndex, endIndex);

      let th = "";
      let ch = "";
      for (const p of pageList) {
        const isOls = (p.strategy === "cross_pair_ols");
        const gapTxt = p.gap_bps !== null && p.gap_bps !== undefined ? `${p.gap_bps >= 0 ? "+" : ""}${p.gap_bps.toFixed(2)} bps` : "--";
        const meanTxt = p.mean_bps !== null && p.mean_bps !== undefined ? `${p.mean_bps >= 0 ? "+" : ""}${p.mean_bps.toFixed(2)} bps` : "--";
        const devVal = p.dev_bps;
        const devTxt = devVal !== null && devVal !== undefined ? `${devVal >= 0 ? "+" : ""}${devVal.toFixed(2)} bps` : "--";

        let midCell = "";
        let sigCell = "";
        let cardMidLbl = isOls ? "Z-Score / OLS" : "Deviasi Mean";
        let sigCls = "";
        let cardSigTxt = "";
        if (isOls) {
          const z = p.z_score !== null && p.z_score !== undefined ? Number(p.z_score) : null;
          const zTxt = z !== null ? `${z >= 0 ? "+" : ""}${z.toFixed(2)}` : "--";
          const corr = Number(p.corr || 0);
          const beta = Number(p.beta || 1);
          const zThr = Number(p.entry_z || 2.0);
          sigCls = z !== null ? (Math.abs(z) >= zThr && corr >= Number(p.min_corr || 0.7) ? "txt-warn" : (z >= 0 ? "txt-pos" : "txt-neg")) : "";
          midCell = `<strong>${gapTxt}</strong><div class="aq-sub-line">&beta;=${beta.toFixed(2)} | r=${corr.toFixed(2)}</div>`;
          sigCell = `<span class="${sigCls}"><strong>Z=${zTxt}</strong></span><div class="aq-sub-line">Trig &plusmn;${zThr.toFixed(1)} | ${p.samples} bar</div>`;
          cardSigTxt = `Z=${zTxt} (&beta;=${beta.toFixed(2)}, r=${corr.toFixed(2)})`;
        } else {
          sigCls = devVal !== null && devVal !== undefined ? (Math.abs(devVal) >= p.entry_dev_bps ? "txt-warn" : (devVal >= 0 ? "txt-pos" : "txt-neg")) : "";
          midCell = `<strong>${gapTxt}</strong><div class="aq-sub-line">Mean ${meanTxt}</div>`;
          sigCell = `<span class="${sigCls}">${devTxt}</span><div class="aq-sub-line">Trig &plusmn;${p.entry_dev_bps.toFixed(1)}</div>`;
          cardSigTxt = `${devTxt} (Mean ${meanTxt})`;
        }

        let posHtml = `<span style="color: var(--text-muted); font-size: 11px;">MENUNGGU (${p.samples} ${isOls ? "bar" : "tick"})</span>`;
        let holdTxt = "-";
        let upnlHtml = `<span style="color: var(--text-muted);">-</span>`;
        if (p.cooldown_sec > 0 && !p.pos) {
          posHtml = `<span style="color: var(--color-amber); font-size: 11px;">COOLDOWN ${p.cooldown_sec.toFixed(1)}s</span>`;
        } else if (p.pos) {
          const ps = p.pos;
          const dirCls = ps.side === 1 ? "tag-long" : "tag-short";
          const subLine = isOls
            ? `Qty ${escapeHtml(ps.qty_str)} | &beta;=${Number(ps.beta_entry || 1).toFixed(2)} | Z=${Number(ps.z_entry || 0).toFixed(2)}`
            : `Qty ${escapeHtml(ps.qty_str)} | Entry Gap ${ps.entry_gap_bps >= 0 ? "+" : ""}${ps.entry_gap_bps.toFixed(2)} bps`;
          posHtml = `<div class="leg-row"><span class="tag-side ${dirCls}">${escapeHtml(ps.side_label)}</span></div>
                     <div class="aq-sub-line">${subLine}</div>`;
          holdTxt = ps.hold_sec >= 120 ? `${(ps.hold_sec / 60.0).toFixed(1)}m` : `${ps.hold_sec.toFixed(1)}s`;
          const netCls = ps.net_bps >= 0 ? "var(--color-green)" : "var(--color-red)";
          const estUsdStr = ps.net_usd_str || ps.gross_usd_str || "$0.00";
          const peakVal = Number(ps.peak_net_bps !== undefined ? ps.peak_net_bps : ps.net_bps);
          const peakStr = `${peakVal >= 0 ? "+" : ""}${peakVal.toFixed(2)}`;
          const lockPart = (ps.trail_active && ps.trail_lock_bps !== null && ps.trail_lock_bps !== undefined)
            ? ` | Lock ${ps.trail_lock_bps >= 0 ? "+" : ""}${Number(ps.trail_lock_bps).toFixed(2)}`
            : "";
          let apiLine = `<div class="aq-sub-line">API: sinkronisasi...</div>`;
          if (ps.api_upnl_usd !== null && ps.api_upnl_usd !== undefined) {
            const apiVal = Number(ps.api_upnl_usd);
            const apiCls = apiVal >= 0 ? "var(--color-green)" : "var(--color-red)";
            const cVal = Number(ps.api_usdc_upnl || 0);
            const tVal = Number(ps.api_usdt_upnl || 0);
            const cStr = `${cVal >= 0 ? "+" : "-"}$${Math.abs(cVal).toFixed(2)}`;
            const tStr = `${tVal >= 0 ? "+" : "-"}$${Math.abs(tVal).toFixed(2)}`;
            apiLine = `<div class="aq-sub-line" style="color: ${apiCls};">API: ${escapeHtml(ps.api_upnl_str || "$0.00")} (A ${cStr} | B ${tStr})</div>`;
          }
          upnlHtml = `<span style="color: ${netCls}; font-weight: 700;">Est: ${ps.net_bps >= 0 ? "+" : ""}${ps.net_bps.toFixed(2)} bps (${escapeHtml(estUsdStr)})</span>
                      ${apiLine}
                      <div class="aq-sub-line">Peak ${peakStr}${lockPart}</div>`;
        }

        const pairDisplay = isOls ? escapeHtml(p.coin) : `${escapeHtml(p.coin)} USDC/USDT`;
        th += `<tr>
          <td class="cell-coin">${escapeHtml(p.coin)} <span class="tag-lev">x${p.leverage}</span></td>
          <td style="text-align: right;">${escapeHtml(p.usdc_str)} / ${escapeHtml(p.usdt_str)}</td>
          <td style="text-align: right;">${midCell}</td>
          <td style="text-align: right;" class="${sigCls}">${sigCell}</td>
          <td>${posHtml}</td>
          <td style="text-align: center;">${holdTxt}</td>
          <td style="text-align: right;">${upnlHtml}</td>
        </tr>`;

        ch += `<div class="market-card">
          <div class="market-card-top">
            <div class="market-card-coin-wrap">
              <span class="market-card-sym">${pairDisplay}</span>
              <span class="market-card-timer">Hold: ${holdTxt}</span>
            </div>
            <div class="market-card-price">${gapTxt}</div>
          </div>
          <div class="market-card-grid">
            <div class="market-card-cell"><span class="cell-heading">Leg A / Leg B</span><div class="cell-content">${escapeHtml(p.usdc_str)} / ${escapeHtml(p.usdt_str)}</div></div>
            <div class="market-card-cell"><span class="cell-heading">${cardMidLbl}</span><div class="cell-content ${sigCls}">${cardSigTxt}</div></div>
            <div class="market-card-cell" style="grid-column: 1 / -1;"><span class="cell-heading">Posisi Pair</span><div class="cell-content">${posHtml}</div></div>
          </div>
          <div class="market-card-footer"><span class="cell-heading">Est Net / API PnL</span><span>${upnlHtml}</span></div>
        </div>`;
      }
      tbody.innerHTML = th;
      cardsEl.innerHTML = ch;
      if (typeof renderPaginationBar === "function") {
        renderPaginationBar({
          pagId: "arbPagination",
          infoId: "arbPaginationInfo",
          prevId: "btnPrevArbPage",
          nextId: "btnNextArbPage",
          numsId: "arbPageNumbers",
          total: totalItems,
          pageSize,
          currentPage: currentArbPage,
          totalPages,
          start: startIndex,
          end: endIndex,
          unitLabel: "Pair",
          goToFnName: "goToArbPage",
        });
      }
    }
  }

  if (tradesBody && tradesCount) {
    const tlist = arbTrades || [];
    tradesCount.textContent = `${tlist.length} trade`;
    if (tlist.length === 0) {
      tradesBody.innerHTML = `<tr class="empty-row"><td colspan="7">Belum ada eksekusi arbitrage yang ditutup pada sesi ini.</td></tr>`;
    } else {
      tradesBody.innerHTML = tlist.map((t) => {
        const netCls = Number(t.net_usd !== undefined ? t.net_usd : t.net_bps) >= 0 ? "var(--color-green)" : "var(--color-red)";
        const netUsdVal = Number(t.net_usd || 0);
        const netUsdFmt = `${netUsdVal >= 0 ? "+$" : "-$"}${Math.abs(netUsdVal).toFixed(2)}`;
        const srcTag = t.is_api_realized === false ? " ~" : "";
        return `<tr>
          <td>${escapeHtml(t.time)}</td>
          <td><strong>#${t.trade_no}</strong> ${escapeHtml(t.coin)}</td>
          <td>${escapeHtml(t.side_label)}</td>
          <td style="text-align: right;">${Number(t.hold_sec || 0).toFixed(1)}s</td>
          <td style="text-align: right;">${t.gross_bps >= 0 ? "+" : ""}${Number(t.gross_bps || 0).toFixed(2)}</td>
          <td style="text-align: right;">-${Number(t.fee_bps || 0).toFixed(2)}${srcTag}</td>
          <td style="text-align: right; color: ${netCls}; font-weight: 700;">${t.net_bps >= 0 ? "+" : ""}${Number(t.net_bps || 0).toFixed(2)} bps (${netUsdFmt}${srcTag})</td>
        </tr>`;
      }).join("");
    }
  }
}

function changeArbPage(delta) {
  const pageSize = (typeof ARB_PAGE_SIZE !== "undefined" && ARB_PAGE_SIZE > 0) ? ARB_PAGE_SIZE : 3;
  const totalPages = Math.max(1, Math.ceil((lastArbPairs?.length || 0) / pageSize));
  const next = currentArbPage + delta;
  if (next >= 1 && next <= totalPages) {
    currentArbPage = next;
    renderArbitrageMonitor(lastArbPairs, lastArbTrades, lastArbSummary, lastArbRunning, true);
  }
}

function goToArbPage(p) {
  currentArbPage = p;
  renderArbitrageMonitor(lastArbPairs, lastArbTrades, lastArbSummary, lastArbRunning, true);
}
