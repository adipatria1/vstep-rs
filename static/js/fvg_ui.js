/* fvg_ui.js - UI Presets, Screener Tahap 1-4 Preview & Toggle Mode FVG+ER Quant */

const FVG_PRESETS_JS = {
  scalp_5m: {
    interval: "5m", er_tr_len: 100, er_base_mult: 2.5, er_len: 20, er_chop_buffer: 0.6,
    fvg_gap_filter: 0.5, fvg_min_step_pct: 2.0, fvg_regime_bars: 36, fvg_allow_retest: true, fvg_retest_max_age: 10, fvg_allow_sr_inside_opp: false, fvg_max_hold_bars: 48,
    desc: "Rekomendasi harian: Scalp 5m ER 100/2.5x + Filter Step >= 2.0% + Retest (Max 20x)."
  },
  scalp_3m: {
    interval: "3m", er_tr_len: 100, er_base_mult: 2.5, er_len: 20, er_chop_buffer: 0.6,
    fvg_gap_filter: 0.5, fvg_min_step_pct: 2.0, fvg_regime_bars: 60, fvg_allow_retest: true, fvg_retest_max_age: 10, fvg_allow_sr_inside_opp: false, fvg_max_hold_bars: 80,
    desc: "Scalp 3m agresif: sinyal lebih rapat & cepat, cocok 10x-20x."
  },
  all_15m_200: {
    interval: "15m", er_tr_len: 200, er_base_mult: 2.5, er_len: 20, er_chop_buffer: 0.6,
    fvg_gap_filter: 0.5, fvg_min_step_pct: 1.0, fvg_regime_bars: 96, fvg_allow_retest: true, fvg_retest_max_age: 10, fvg_allow_sr_inside_opp: true, fvg_max_hold_bars: 96,
    desc: "All-Rounder 15m ER 200/2.5x paling stabil di top & major coins (Max 15x)."
  },
  all_15m_100: {
    interval: "15m", er_tr_len: 100, er_base_mult: 2.5, er_len: 20, er_chop_buffer: 0.6,
    fvg_gap_filter: 0.5, fvg_min_step_pct: 1.0, fvg_regime_bars: 96, fvg_allow_retest: true, fvg_retest_max_age: 10, fvg_allow_sr_inside_opp: true, fvg_max_hold_bars: 96,
    desc: "All-Rounder 15m ER 100 lebih responsif terhadap perubahan tren."
  },
  swing_30m: {
    interval: "30m", er_tr_len: 300, er_base_mult: 2.0, er_len: 20, er_chop_buffer: 0.6,
    fvg_gap_filter: 0.5, fvg_min_step_pct: 1.0, fvg_regime_bars: 48, fvg_allow_retest: false, fvg_retest_max_age: 10, fvg_allow_sr_inside_opp: false, fvg_max_hold_bars: 0,
    desc: "Swing 30m paling aman: FVG_FOLLOWED_SR saja (tanpa retest), cocok 5x-10x."
  }
};

const ATR_MODE_PRESETS_JS = {
  ml_3m_hourly: {
    interval: "3m", vol_len: 200, vol_mult: 4.0, coin_mode: "top_gainers",
    max_active_coins: 3, scanner_rescan_min: 60,
    atr_sl_mult: 1.2, atr_act_mult: 1.5, atr_cb_mult: 0.6, atr_max_hold_bars: 120,
    atr_ml_enabled: true, atr_ml_top_pct: 30,
    desc: "Juara #1 riset: 3m Anchor ATR (200/4.0) + ML Ridge Top-30% + Hourly Top-3 Gainer (Ret/DD 4.02x @ 5 bp)."
  },
  noml_5m_daily: {
    interval: "5m", vol_len: 200, vol_mult: 4.0, coin_mode: "top_gainers",
    max_active_coins: 5, scanner_rescan_min: 1440,
    atr_sl_mult: 1.2, atr_act_mult: 1.5, atr_cb_mult: 0.6, atr_max_hold_bars: 72,
    atr_ml_enabled: false, atr_ml_top_pct: 30,
    desc: "Juara #2 tanpa ML: 5m Anchor ATR (200/4.0) + Daily Top-5 Gainer rotasi 24j (Ret/DD 2.62x @ 5 bp)."
  },
  ml_3m_tight: {
    interval: "3m", vol_len: 200, vol_mult: 4.0, coin_mode: "top_gainers",
    max_active_coins: 3, scanner_rescan_min: 60,
    atr_sl_mult: 1.2, atr_act_mult: 1.5, atr_cb_mult: 0.6, atr_max_hold_bars: 120,
    atr_ml_enabled: true, atr_ml_top_pct: 15,
    desc: "Seleksi ketat Top-15% ML pada 3m Hourly Top-3 Gainer untuk menahan biaya taker penuh."
  }
};

function switchAtrModeCoinSource(src) {
  const s = (src || "top_gainers").toLowerCase();
  const sel = document.getElementById("cfgAtrModeCoinMode");
  if (sel) sel.value = s;
  const isMan = (s === "manual");
  const secMan = document.getElementById("secAtrModeManualCoins");
  const secScan = document.getElementById("secAtrModeScannerInputs");
  if (secMan) secMan.style.display = isMan ? "" : "none";
  if (secScan) secScan.style.display = isMan ? "none" : "";
}

function applyAtrModePreset(key) {
  const k = (key || "ml_3m_hourly").toLowerCase();
  const sel = document.getElementById("cfgAtrModePreset");
  if (sel) sel.value = k;
  const p = ATR_MODE_PRESETS_JS[k];
  if (!p) {
    if (typeof setHelpTip === "function") {
      setHelpTip("tipAtrModePreset", "Mode Custom: atur manual timeframe, ATR, scanner, exit & ML Ridge.");
    }
    return;
  }
  if (document.getElementById("cfgAtrModeInterval")) document.getElementById("cfgAtrModeInterval").value = p.interval;
  if (document.getElementById("cfgAtrModeVolLen")) document.getElementById("cfgAtrModeVolLen").value = p.vol_len;
  if (document.getElementById("cfgAtrModeVolMult")) document.getElementById("cfgAtrModeVolMult").value = p.vol_mult;
  switchAtrModeCoinSource(p.coin_mode);
  if (document.getElementById("cfgAtrModeMaxCoins")) document.getElementById("cfgAtrModeMaxCoins").value = p.max_active_coins;
  if (document.getElementById("cfgAtrModeRescanMin")) document.getElementById("cfgAtrModeRescanMin").value = p.scanner_rescan_min;
  if (document.getElementById("cfgAtrModeSlMult")) document.getElementById("cfgAtrModeSlMult").value = p.atr_sl_mult;
  if (document.getElementById("cfgAtrModeActMult")) document.getElementById("cfgAtrModeActMult").value = p.atr_act_mult;
  if (document.getElementById("cfgAtrModeCbMult")) document.getElementById("cfgAtrModeCbMult").value = p.atr_cb_mult;
  if (document.getElementById("cfgAtrModeMaxHold")) document.getElementById("cfgAtrModeMaxHold").value = p.atr_max_hold_bars;
  if (document.getElementById("chkAtrModeMlEnabled")) document.getElementById("chkAtrModeMlEnabled").checked = !!p.atr_ml_enabled;
  if (document.getElementById("cfgAtrModeMlTopPct")) document.getElementById("cfgAtrModeMlTopPct").value = p.atr_ml_top_pct;
  if (typeof setHelpTip === "function") {
    setHelpTip("tipAtrModePreset", p.desc);
  }
}

function markAtrModeCustom() {
  const sel = document.getElementById("cfgAtrModePreset");
  if (sel && sel.value !== "custom") {
    sel.value = "custom";
    if (typeof setHelpTip === "function") {
      setHelpTip("tipAtrModePreset", "Mode Custom: atur manual timeframe, ATR, scanner, exit & ML Ridge.");
    }
  }
}

const ATR_SCALP_PRESETS_JS = {
  scalp_100_2: {
    interval: "1m", vol_len: 100, vol_mult: 2.0, coin_mode: "all_coins",
    max_active_coins: 3, scanner_rescan_min: 10,
    scalp_tp1_size_pct: 50, scalp_tp1_mult: 0.80, scalp_sl_mult: 1.25,
    scalp_act_mult: 1.30, scalp_cb_mult: 0.50, scalp_max_hold_bars: 120,
    scalp_min_step_bp: 35, scalp_max_atr_bp: 95, scalp_max_spread_bp: 9, scalp_hm_min_rank: 0.35,
    scalp_ml_enabled: true, scalp_ml_min_prob: 0.55, scalp_ml_min_ret_bp: 2.0,
    scalp_anti_destroyer: true, scalp_max_step_bp: 130, scalp_max_loss_roi_pct: 70, scalp_min_coin_pf: 0.95, scalp_coin_max_dd_mult: 2.0,
    desc: "Preset utama: Scan All Coin tiap 10m + 1m Anchor ATR (100/2.0x) + TP1 50%@0.80x + BE(+12bp) + Dual-ML + Anti-Perusak."
  },
  scalp_200_1: {
    interval: "1m", vol_len: 200, vol_mult: 1.0, coin_mode: "all_coins",
    max_active_coins: 3, scanner_rescan_min: 10,
    scalp_tp1_size_pct: 50, scalp_tp1_mult: 0.80, scalp_sl_mult: 1.25,
    scalp_act_mult: 1.30, scalp_cb_mult: 0.50, scalp_max_hold_bars: 120,
    scalp_min_step_bp: 35, scalp_max_atr_bp: 95, scalp_max_spread_bp: 9, scalp_hm_min_rank: 0.40,
    scalp_ml_enabled: true, scalp_ml_min_prob: 0.58, scalp_ml_min_ret_bp: 3.0,
    scalp_anti_destroyer: true, scalp_max_step_bp: 120, scalp_max_loss_roi_pct: 65, scalp_min_coin_pf: 1.05, scalp_coin_max_dd_mult: 1.8,
    desc: "Selektif ATR 200/1.0x: All Coin 10m + step ketat, PF>=1.05, gate ML P>=0.58 & Max Rugi 65% margin."
  },
  scalp_3m_safe: {
    interval: "3m", vol_len: 100, vol_mult: 2.0, coin_mode: "all_coins",
    max_active_coins: 3, scanner_rescan_min: 10,
    scalp_tp1_size_pct: 50, scalp_tp1_mult: 0.80, scalp_sl_mult: 1.25,
    scalp_act_mult: 1.30, scalp_cb_mult: 0.50, scalp_max_hold_bars: 100,
    scalp_min_step_bp: 40, scalp_max_atr_bp: 120, scalp_max_spread_bp: 9, scalp_hm_min_rank: 0.35,
    scalp_ml_enabled: true, scalp_ml_min_prob: 0.54, scalp_ml_min_ret_bp: 2.0,
    scalp_anti_destroyer: true, scalp_max_step_bp: 150, scalp_max_loss_roi_pct: 75, scalp_min_coin_pf: 0.95, scalp_coin_max_dd_mult: 2.0,
    desc: "Timeframe 3m ATR 100/2.0x All Coin 10m untuk beban fee ringan dengan Heatmap + Dual-ML + Anti-Perusak."
  }
};

function toggleScalpAntiDestroyer(on) {
  const wrap = document.getElementById("secScalpAntiDestroyerInputs");
  if (wrap) wrap.style.display = on ? "" : "none";
}

function switchScalpCoinSource(src) {
  const s = (src || "all_coins").toLowerCase();
  const sel = document.getElementById("cfgScalpCoinMode");
  if (sel) sel.value = s;
  const isMan = (s === "manual");
  const secMan = document.getElementById("secScalpManualCoins");
  const secScan = document.getElementById("secScalpScannerInputs");
  if (secMan) secMan.style.display = isMan ? "" : "none";
  if (secScan) secScan.style.display = isMan ? "none" : "";
}

function applyAtrScalpPreset(key) {
  const k = (key || "scalp_100_2").toLowerCase();
  const sel = document.getElementById("cfgAtrScalpPreset");
  if (sel) sel.value = k;
  const p = ATR_SCALP_PRESETS_JS[k];
  if (!p) {
    if (typeof setHelpTip === "function") {
      setHelpTip("tipAtrScalpPreset", "Mode Custom: atur manual ATR, TP1/BE/Runner, Anti-Gap, Heatmap & Dual-ML.");
    }
    return;
  }
  const setVal = (id, v) => { const el = document.getElementById(id); if (el) el.value = v; };
  setVal("cfgScalpInterval", p.interval);
  setVal("cfgScalpVolLen", p.vol_len);
  setVal("cfgScalpVolMult", p.vol_mult);
  switchScalpCoinSource(p.coin_mode);
  setVal("cfgScalpMaxCoins", p.max_active_coins);
  setVal("cfgScalpRescanMin", p.scanner_rescan_min);
  setVal("cfgScalpTp1SizePct", p.scalp_tp1_size_pct);
  setVal("cfgScalpTp1Mult", p.scalp_tp1_mult);
  setVal("cfgScalpSlMult", p.scalp_sl_mult);
  setVal("cfgScalpActMult", p.scalp_act_mult);
  setVal("cfgScalpCbMult", p.scalp_cb_mult);
  setVal("cfgScalpMaxHold", p.scalp_max_hold_bars);
  setVal("cfgScalpMinStepBp", p.scalp_min_step_bp);
  setVal("cfgScalpMaxAtrBp", p.scalp_max_atr_bp);
  setVal("cfgScalpMaxSpreadBp", p.scalp_max_spread_bp);
  setVal("cfgScalpHmMinRank", p.scalp_hm_min_rank);
  const chk = document.getElementById("chkScalpMlEnabled");
  if (chk) chk.checked = !!p.scalp_ml_enabled;
  setVal("cfgScalpMlMinProb", p.scalp_ml_min_prob);
  setVal("cfgScalpMlMinRetBp", p.scalp_ml_min_ret_bp);
  const chkAnti = document.getElementById("chkScalpAntiDestroyer");
  if (chkAnti) chkAnti.checked = !!p.scalp_anti_destroyer;
  toggleScalpAntiDestroyer(!!p.scalp_anti_destroyer);
  setVal("cfgScalpMaxStepBp", p.scalp_max_step_bp);
  setVal("cfgScalpMaxLossRoiPct", p.scalp_max_loss_roi_pct);
  setVal("cfgScalpMinCoinPf", p.scalp_min_coin_pf);
  setVal("cfgScalpCoinMaxDdMult", p.scalp_coin_max_dd_mult);
  if (typeof setHelpTip === "function") {
    setHelpTip("tipAtrScalpPreset", p.desc);
  }
}

function markAtrScalpCustom() {
  const sel = document.getElementById("cfgAtrScalpPreset");
  if (sel && sel.value !== "custom") {
    sel.value = "custom";
    if (typeof setHelpTip === "function") {
      setHelpTip("tipAtrScalpPreset", "Mode Custom: atur manual ATR, TP1/BE/Runner, Anti-Gap, Heatmap & Dual-ML.");
    }
  }
}

function switchBotMode(mode) {
  const raw = (mode || "classic_volstep").toLowerCase();
  const m = (raw === "fvg_er_quant" || raw === "atr_wide_ml" || raw === "atr_scalp_ml") ? raw : "classic_volstep";
  const sel = document.getElementById("cfgBotMode");
  if (sel) sel.value = m;
  const isFvg = (m === "fvg_er_quant");
  const isAtr = (m === "atr_wide_ml");
  const isScalp = (m === "atr_scalp_ml");
  const isClassic = (m === "classic_volstep");

  const legacyProfileWrap = document.getElementById("legacyProfileTabsWrap");
  const legacyVolSec = document.getElementById("legacyVolStepSection");
  const legacyTrailWrap = document.getElementById("secLegacyTrailingWrap");
  const legacyLiveCut = document.getElementById("secLiveSrCutLoss");
  const fvgSec = document.getElementById("fvgErQuantSection");
  const atrSec = document.getElementById("atrWideModeSection");
  const scalpSec = document.getElementById("atrScalpModeSection");
  const secScanner = document.getElementById("secScannerSettings");
  const desc = document.getElementById("botModeDesc");

  if (legacyProfileWrap) legacyProfileWrap.style.display = isClassic ? "" : "none";
  if (legacyVolSec) legacyVolSec.style.display = isClassic ? "" : "none";
  if (legacyTrailWrap) legacyTrailWrap.style.display = isClassic ? "" : "none";
  if (legacyLiveCut) legacyLiveCut.style.display = isClassic ? "" : "none";
  if (fvgSec) fvgSec.style.display = isFvg ? "" : "none";
  if (atrSec) atrSec.style.display = isAtr ? "" : "none";
  if (scalpSec) scalpSec.style.display = isScalp ? "" : "none";
  if (secScanner && (isAtr || isScalp)) secScanner.style.display = "none";

  if (desc) {
    desc.textContent = isFvg
      ? "Mode FVG+ER Quant: menyaring 4-tahap (Vol/Chg, Step%, Chop, Rezim 3-Poin) + Tier A+/A & Exit Panduan."
      : (isAtr
          ? "Mode ATR-Wide + ML: VolStep Anchor ATR (200/4.0), SL/Trail kelipatan ATR, & filter Ridge ML 18 fitur."
          : (isScalp
              ? "Mode ATR-Scalp Dual-ML: 1m Anchor ATR + Partial TP1 + BE(+12bp) + Runner Trailing + Heatmap 20 Koin & Dual-ML (Ridge + GBDT 34 Fitur)."
              : "Mode Classic mempertahankan seluruh strategi & kustomisasi per-koin. Pilih FVG + Adaptive ER, ATR-Wide + ML, atau ATR-Scalp ML untuk mode khusus."));
  }

  if (isFvg) {
    switchFvgCoinSource(document.getElementById("cfgFvgCoinSource")?.value || "top_gainers_losers");
  } else if (isAtr) {
    switchAtrModeCoinSource(document.getElementById("cfgAtrModeCoinMode")?.value || "top_gainers");
  } else if (isScalp) {
    switchScalpCoinSource(document.getElementById("cfgScalpCoinMode")?.value || "top_gainers_losers");
  } else {
    switchCoinMode(document.getElementById("cfgCoinMode")?.value || "manual");
  }
}

function applyFvgPreset(key) {
  const k = (key || "scalp_5m").toLowerCase();
  const sel = document.getElementById("cfgFvgPreset");
  if (sel) sel.value = k;
  const p = FVG_PRESETS_JS[k];
  if (!p) {
    if (typeof setHelpTip === "function") {
      setHelpTip("tipFvgPreset", "Mode Custom: semua parameter timeframe, ER & filter FVG diatur manual.");
    }
    return;
  }
  if (document.getElementById("cfgFvgInterval")) document.getElementById("cfgFvgInterval").value = p.interval;
  if (document.getElementById("cfgFvgErTrLen")) document.getElementById("cfgFvgErTrLen").value = p.er_tr_len;
  if (document.getElementById("cfgFvgErBaseMult")) document.getElementById("cfgFvgErBaseMult").value = p.er_base_mult;
  if (document.getElementById("cfgFvgErLen")) document.getElementById("cfgFvgErLen").value = p.er_len;
  if (document.getElementById("cfgFvgErChopBuffer")) document.getElementById("cfgFvgErChopBuffer").value = p.er_chop_buffer;
  if (document.getElementById("cfgFvgGapFilter")) document.getElementById("cfgFvgGapFilter").value = p.fvg_gap_filter;
  if (document.getElementById("cfgFvgMinStepPct")) document.getElementById("cfgFvgMinStepPct").value = p.fvg_min_step_pct;
  if (document.getElementById("cfgFvgRegimeBars")) document.getElementById("cfgFvgRegimeBars").value = p.fvg_regime_bars;
  if (document.getElementById("chkFvgAllowRetest")) document.getElementById("chkFvgAllowRetest").checked = !!p.fvg_allow_retest;
  if (document.getElementById("cfgFvgRetestMaxAge")) document.getElementById("cfgFvgRetestMaxAge").value = p.fvg_retest_max_age;
  if (document.getElementById("chkFvgAllowSrInsideOpp")) document.getElementById("chkFvgAllowSrInsideOpp").checked = !!p.fvg_allow_sr_inside_opp;
  if (document.getElementById("cfgFvgMaxHoldBars")) document.getElementById("cfgFvgMaxHoldBars").value = p.fvg_max_hold_bars;
  if (typeof setHelpTip === "function") {
    setHelpTip("tipFvgPreset", p.desc);
  }
}

function markFvgCustom() {
  const sel = document.getElementById("cfgFvgPreset");
  if (sel && sel.value !== "custom") {
    sel.value = "custom";
    if (typeof setHelpTip === "function") {
      setHelpTip("tipFvgPreset", "Mode Custom: semua parameter timeframe, ER & filter FVG diatur manual.");
    }
  }
}

function switchFvgCoinSource(src) {
  const s = (src || "top_gainers_losers").toLowerCase();
  const sel = document.getElementById("cfgFvgCoinSource");
  if (sel) sel.value = s;
  const isManual = (s === "manual");
  const secMan = document.getElementById("secFvgManualSymbols");
  const secFilt = document.getElementById("secFvgFilterInputs");
  const secScanner = document.getElementById("secScannerSettings");
  const isFvg = (document.getElementById("cfgBotMode")?.value || "classic_volstep") === "fvg_er_quant";

  if (secMan) secMan.style.display = isManual ? "" : "none";
  if (secFilt) secFilt.style.display = isManual ? "none" : "";
  if (secScanner && isFvg) secScanner.style.display = isManual ? "none" : "block";
}

async function previewFvgScreener() {
  const btn = document.getElementById("btnFvgPreview");
  const statusEl = document.getElementById("fvgPreviewStatus");
  const box = document.getElementById("fvgPreviewBox");
  if (!box) return;

  const payload = {
    fvg_preset: document.getElementById("cfgFvgPreset")?.value || "scalp_5m",
    fvg_coin_source: document.getElementById("cfgFvgCoinSource")?.value || "top_gainers_losers",
    fvg_manual_symbols: document.getElementById("cfgFvgManualSymbols")?.value || "BTCUSDT,SOLUSDT",
    fvg_min_vol_m: parseFloat(document.getElementById("cfgFvgMinVolM")?.value) || 30,
    fvg_min_chg_pct: parseFloat(document.getElementById("cfgFvgMinChgPct")?.value) || 8,
    fvg_scan_pool: parseInt(document.getElementById("cfgFvgScanPool")?.value, 10) || 15,
    fvg_exclude_symbols: document.getElementById("cfgFvgExcludeSymbols")?.value || "",
    interval: document.getElementById("cfgFvgInterval")?.value || "5m",
    er_tr_len: parseInt(document.getElementById("cfgFvgErTrLen")?.value, 10) || 100,
    er_base_mult: parseFloat(document.getElementById("cfgFvgErBaseMult")?.value) || 2.5,
    er_len: parseInt(document.getElementById("cfgFvgErLen")?.value, 10) || 20,
    er_chop_buffer: parseFloat(document.getElementById("cfgFvgErChopBuffer")?.value) || 0.6,
    fvg_gap_filter: parseFloat(document.getElementById("cfgFvgGapFilter")?.value) || 0.5,
    fvg_mitigate_mode: document.getElementById("cfgFvgMitigateMode")?.value || "candle_close",
    fvg_min_step_pct: parseFloat(document.getElementById("cfgFvgMinStepPct")?.value) || 2.0,
    fvg_regime_bars: parseInt(document.getElementById("cfgFvgRegimeBars")?.value, 10) || 36,
  };

  if (btn) btn.disabled = true;
  if (statusEl) statusEl.textContent = "Memindai Tahap 1-4 Binance Futures...";
  box.style.display = "block";
  box.innerHTML = `<div style="color: var(--text-muted);">Mengambil ticker &amp; klines 300 bar untuk ranking...</div>`;

  try {
    const res = await fetchWithTimeout("/api/fvg_screener/preview", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    }, 25000);
    const data = await res.json();
    if (!data.success) {
      box.innerHTML = `<div style="color: var(--color-red);">Gagal preview: ${escapeHtml(data.error || "Unknown error")}</div>`;
      if (statusEl) statusEl.textContent = "Gagal";
      return;
    }
    const rows = data.rows || [];
    const cleanCnt = rows.filter(x => x.passed).length;
    if (statusEl) statusEl.textContent = `${cleanCnt}/${rows.length} koin Clean (${data.interval})`;
    if (rows.length === 0) {
      box.innerHTML = `<div style="color: var(--color-amber);">Tidak ada kandidat lolos Tahap 1 (coba turunkan Min Vol atau Min Gerak 24j).</div>`;
      return;
    }
    let html = `<table style="width:100%; border-collapse:collapse; text-align:left;">
      <thead><tr style="border-bottom:2px solid var(--border-pixel-black); color:var(--text-secondary);">
        <th style="padding:3px 4px;">Coin</th>
        <th style="padding:3px 4px;">Chg 24h</th>
        <th style="padding:3px 4px;">Rezim</th>
        <th style="padding:3px 4px;">Step%</th>
        <th style="padding:3px 4px;">FVG</th>
        <th style="padding:3px 4px;">Status</th>
        <th style="padding:3px 4px; text-align:right;">Rank</th>
      </tr></thead><tbody>`;
    for (const r of rows) {
      const chgCol = r.chg_pct >= 0 ? "var(--color-green)" : "var(--color-red)";
      const regCol = r.regime === "UP" ? "var(--color-green)" : (r.regime === "DOWN" ? "var(--color-red)" : "var(--color-amber)");
      const stTxt = r.passed ? "CLEAN" : escapeHtml(r.skip_reason || "SKIP");
      const stCol = r.passed ? "var(--color-green)" : "var(--text-muted)";
      html += `<tr style="border-bottom:1px solid var(--border-subtle);">
        <td style="padding:3px 4px; font-weight:700;">${escapeHtml(r.symbol)} <span style="color:var(--text-muted); font-weight:400;">$${r.quote_vol_m}M</span></td>
        <td style="padding:3px 4px; color:${chgCol};">${r.chg_pct >= 0 ? "+" : ""}${Number(r.chg_pct || 0).toFixed(1)}%</td>
        <td style="padding:3px 4px; color:${regCol}; font-weight:700;">${escapeHtml(r.regime)} ${r.top_score}/3</td>
        <td style="padding:3px 4px;">${Number(r.step_pct || 0).toFixed(2)}%</td>
        <td style="padding:3px 4px;">${r.bull_fvgs}B/${r.bear_fvgs}S</td>
        <td style="padding:3px 4px; color:${stCol};">${stTxt}</td>
        <td style="padding:3px 4px; text-align:right; font-weight:700;">${r.rank_score}</td>
      </tr>`;
    }
    html += `</tbody></table>`;
    box.innerHTML = html;
  } catch (err) {
    box.innerHTML = `<div style="color: var(--color-red);">Error preview: ${escapeHtml(err.message || String(err))}</div>`;
    if (statusEl) statusEl.textContent = "Timeout / Error";
  } finally {
    if (btn) btn.disabled = false;
  }
}

