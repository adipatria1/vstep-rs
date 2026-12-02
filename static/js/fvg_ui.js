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

function switchBotMode(mode) {
  const m = (mode === "fvg_er_quant") ? "fvg_er_quant" : "classic_volstep";
  const sel = document.getElementById("cfgBotMode");
  if (sel) sel.value = m;
  const isFvg = (m === "fvg_er_quant");

  const legacyProfileWrap = document.getElementById("legacyProfileTabsWrap");
  const legacyVolSec = document.getElementById("legacyVolStepSection");
  const legacyTrailWrap = document.getElementById("secLegacyTrailingWrap");
  const legacyLiveCut = document.getElementById("secLiveSrCutLoss");
  const fvgSec = document.getElementById("fvgErQuantSection");
  const desc = document.getElementById("botModeDesc");

  if (legacyProfileWrap) legacyProfileWrap.style.display = isFvg ? "none" : "";
  if (legacyVolSec) legacyVolSec.style.display = isFvg ? "none" : "";
  if (legacyTrailWrap) legacyTrailWrap.style.display = isFvg ? "none" : "";
  if (legacyLiveCut) legacyLiveCut.style.display = isFvg ? "none" : "";
  if (fvgSec) fvgSec.style.display = isFvg ? "" : "none";

  if (desc) {
    desc.textContent = isFvg
      ? "Mode FVG+ER Quant: menyaring 4-tahap (Vol/Chg, Step%, Chop, Rezim 3-Poin) + Tier A+/A & Exit Panduan."
      : "Mode Classic mempertahankan seluruh strategi & kustomisasi per-koin. Pilih FVG + Adaptive ER untuk Screener 4-Tahap & Strategi Exit Panduan.";
  }

  if (isFvg) {
    switchFvgCoinSource(document.getElementById("cfgFvgCoinSource")?.value || "top_gainers_losers");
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

