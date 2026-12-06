/* settings_coins.js - Manajemen kustomisasi aturan strategi per-koin */

function renderCoinCards() {
  const container = document.getElementById("coinCardsContainer");
  if (!container) return;

  const isSavedCustom = (typeof getSavedTradingMode === "function")
    ? (getSavedTradingMode(currentConfig || {}) === "volstep_custom")
    : ((document.getElementById("cfgExecutionProfile")?.value || "global") === "custom");

  let bannerHtml = "";
  if (isSavedCustom) {
    bannerHtml = `
      <div class="coin-profile-banner profile-custom">
        <div class="label-tip-row" style="width: 100%; justify-content: space-between;">
          <span style="color: var(--color-green); font-weight: 700;">Mode Kustom: AKTIF</span>
          <button type="button" class="help-tip-btn" data-tip="Bot memantau dan mengeksekusi daftar koin di bawah sesuai parameter masing-masing." aria-label="Tips Mode Kustom Aktif" aria-expanded="false" aria-controls="helpTipPopover">?</button>
        </div>
      </div>
    `;
  } else {
    bannerHtml = `
      <div class="coin-profile-banner profile-global">
        <div class="label-tip-row" style="width: 100%; justify-content: space-between;">
          <span style="color: var(--color-amber); font-weight: 700;">Mode Kustom: Nonaktif</span>
          <button type="button" class="help-tip-btn" data-tip="Edit daftar di bawah kapan saja, lalu klik Aktifkan Mode untuk menjalankan profil kustom per-koin." aria-label="Tips Mode Kustom Nonaktif" aria-expanded="false" aria-controls="helpTipPopover">?</button>
        </div>
      </div>
    `;
  }

  const symbols = getActiveSymbolsList();
  if (symbols.length === 0) {
    container.innerHTML = bannerHtml + `
      <div style="padding: 20px; text-align: center; color: var(--text-muted); font-size: 13px; border: 1px dashed var(--border-subtle);">
        Belum ada koin yang dimasukkan. Tambahkan simbol koin di atas (contoh: BTCUSDT, ETHUSDT).
      </div>
    `;
    return;
  }

  const defTf = document.getElementById("cfgInterval")?.value || "1m";
  const defLineMode = document.getElementById("cfgLineMode")?.value || "Anchor";
  const defVolType = document.getElementById("cfgVolType")?.value || "Stdev";
  const defMarginType = document.getElementById("cfgMarginType")?.value || "pct";
  const defMarginPct = document.getElementById("cfgMarginPct")?.value || "25";
  const defMarginFixed = document.getElementById("cfgMarginFixed")?.value || "5";
  const defStrat = document.getElementById("cfgTrailStrategy")?.value || "single";

  let html = "";
  for (const sym of symbols) {
    const ov = coinOverrides[sym] || {};
    const isCustom = ov.custom === true;
    const itemClass = isCustom ? "coin-card-item custom-active" : "coin-card-item";
    const statusBadge = isCustom
      ? '<span class="coin-status-badge custom">Kustom</span>'
      : '<span class="coin-status-badge default">Global Default</span>';

    const tf = isCustom && ov.interval ? ov.interval : `${defTf} (Global)`;

    let indLabel = `${defLineMode} + ${defVolType}`;
    if (isCustom && ov.ind_type) {
      const itMap = {
        anchor_stdev: "Anchor + StDev",
        anchor_atr: "Anchor + ATR",
        stdev: "StDev Murni",
        atr: "ATR Murni",
        adaptive_er: "Adaptive ER",
        er: "Adaptive ER"
      };
      indLabel = itMap[ov.ind_type] || ov.ind_type;
    }

    let marginLabel = "";
    if (isCustom && ov.margin_type) {
      marginLabel = ov.margin_type === "fixed" ? `$${ov.margin_fixed || 5} Fixed` : `${ov.margin_pct || 25}% Balance`;
    } else {
      marginLabel = defMarginType === "fixed" ? `$${defMarginFixed} Fixed (Global)` : `${defMarginPct}% Balance (Global)`;
    }

    let stratLabel = "Classic % (Global)";
    const defStrat = (document.getElementById("cfgTrailStrategy")?.value || "classic").toLowerCase();
    const curStrat = isCustom && ov.trail_strategy ? ov.trail_strategy.toLowerCase() : defStrat;
    if (curStrat === "classic" || (curStrat === "single" && ov.trail_mode_type !== "roi")) {
      const act = isCustom && ov.trail_act_pct !== undefined ? ov.trail_act_pct : (document.getElementById("cfgTrailAct")?.value || 0.6);
      const cb = isCustom && ov.trail_cb_pct !== undefined ? ov.trail_cb_pct : (document.getElementById("cfgTrailCb")?.value || 0.3);
      stratLabel = `Classic % (${act}% / ${cb}%)` + (isCustom ? "" : " (Global)");
    } else if (curStrat === "stepped") {
      stratLabel = `Stepped Multi-Tier` + (isCustom ? "" : " (Global)");
    } else if (curStrat === "hybrid") {
      stratLabel = `Hybrid 50/50` + (isCustom ? "" : " (Global)");
    } else if (curStrat === "tp_runner") {
      stratLabel = `TP1+TP2+Runner` + (isCustom ? "" : " (Global)");
    } else if (curStrat === "auto_quant") {
      stratLabel = `Auto Quant (Fibo+Flow)` + (isCustom ? "" : " (Global)");
    } else if (curStrat === "auto_quant_v2") {
      stratLabel = `Auto Quant v2 (Non-EMA)` + (isCustom ? "" : " (Global)");
    } else if (curStrat === "follow_sr") {
      stratLabel = `Follow Step SR (1-Step)` + (isCustom ? "" : " (Global)");
    } else if (curStrat === "sr_flip") {
      stratLabel = `Pure S/R Hold+Flip` + (isCustom ? "" : " (Global)");
    } else {
      stratLabel = `Single Net ROI` + (isCustom ? "" : " (Global)");
    }

    const defLevMode = (document.getElementById("cfgLeverageMode")?.value || "manual").toLowerCase();
    const defLevVal = document.getElementById("cfgLeverage")?.value || 15;
    const coinLevMode = (isCustom && ov.leverage_mode && ov.leverage_mode !== "global") ? ov.leverage_mode.toLowerCase() : defLevMode;
    const coinLevLabel = coinLevMode === "auto_max"
      ? `Auto Max${isCustom && ov.leverage_mode && ov.leverage_mode !== "global" ? "" : " (Global)"}`
      : `${(isCustom && ov.leverage_mode === "manual" && ov.leverage) ? ov.leverage : defLevVal}x${isCustom && ov.leverage_mode === "manual" ? "" : " (Global)"}`;

    const defPosMode = document.getElementById("cfgPosMode")?.value || "Single";
    let posModeLabel = `${defPosMode} (Global)`;
    if (isCustom && ov.pos_mode && ov.pos_mode !== "global") {
      posModeLabel = `${ov.pos_mode} Mode`;
    }

    const liveCutOn = isCustom && (ov.live_sr_cut_loss !== undefined)
      ? !!ov.live_sr_cut_loss
      : (document.getElementById("chkLiveSrCutLoss")?.checked ?? true);
    const liveCutBadge = liveCutOn
      ? `<span class="coin-param-pill">Live Cut: <strong style="color: var(--color-green);">Aktif</strong></span>`
      : `<span class="coin-param-pill">Live Cut: <strong style="color: var(--text-muted);">Nonaktif</strong></span>`;

    const defExecMode = (document.getElementById("cfgTrailExecMode")?.value || "market").toLowerCase();
    const defLimToRaw = parseFloat(document.getElementById("cfgTrailLimitTimeout")?.value);
    const defLimTo = Number.isNaN(defLimToRaw) ? 1.5 : defLimToRaw;
    const coinExecMode = (isCustom && ov.trail_exec_mode) ? ov.trail_exec_mode.toLowerCase() : defExecMode;
    const coinLimTo = (isCustom && ov.trail_limit_timeout_sec !== undefined) ? ov.trail_limit_timeout_sec : defLimTo;
    const execModeLabel = coinExecMode === "smart_limit"
      ? (Number(coinLimTo) <= 0 ? "Smart Limit (Pure 0s)" : `Smart Limit (${coinLimTo}s)`)
      : "Market";
    const execBadge = `<span class="coin-param-pill">Exit: <strong>${escapeHtml(execModeLabel)}${isCustom ? "" : " (Global)"}</strong></span>`;

    html += `
      <div class="${itemClass}">
        <div class="coin-card-header">
          <div class="coin-card-title">
            <span class="coin-badge">${escapeHtml(sym)}</span>
            ${statusBadge}
          </div>
          <div class="coin-card-actions">
            <button type="button" class="btn-coin-action" onclick="openCoinEditor('${escapeHtml(sym)}')">Edit</button>
            <button type="button" class="btn-coin-action btn-danger" onclick="removeCoinConfig('${escapeHtml(sym)}')">Hapus</button>
          </div>
        </div>
        <div class="coin-card-body">
          <span class="coin-param-pill">TF: <strong>${escapeHtml(tf)}</strong></span>
          <span class="coin-param-pill">Mode: <strong>${escapeHtml(posModeLabel)}</strong></span>
          <span class="coin-param-pill">Indikator: <strong>${escapeHtml(indLabel)}</strong></span>
          ${isCustom && (ov.ind_type === "adaptive_er" || ov.ind_type === "er")
            ? `<span class="coin-param-pill">ER: <strong>${ov.er_len || 20}|${ov.er_tr_len || 100} x${ov.er_base_mult || 1.0}</strong></span>`
            : ""}
          <span class="coin-param-pill">Margin: <strong>${escapeHtml(marginLabel)}</strong></span>
          <span class="coin-param-pill">Lev: <strong>${escapeHtml(coinLevLabel)}</strong></span>
          <span class="coin-param-pill">Trailing: <strong>${escapeHtml(stratLabel)}</strong></span>
          ${execBadge}
          ${liveCutBadge}
        </div>
      </div>
    `;
  }

  container.innerHTML = bannerHtml + html;
}

function addNewCoinCard() {
  const input = document.getElementById("inputNewCoinSymbol");
  if (!input) return;
  const sym = input.value.trim().toUpperCase().replace(/[^A-Z0-9]/g, "");
  if (!sym) {
    showToast("Masukkan simbol koin valid (misal: SOLUSDT)", "warning");
    return;
  }

  const symInput = document.getElementById("cfgSymbols");
  if (symInput) {
    const list = symInput.value.split(",").map(s => s.trim().toUpperCase()).filter(s => s.length > 0);
    if (!list.includes(sym)) {
      list.push(sym);
      symInput.value = list.join(", ");
    }
  }

  if (!coinOverrides[sym]) {
    coinOverrides[sym] = { custom: false };
  }

  input.value = "";
  renderCoinCards();
  showToast(`Koin ${sym} berhasil ditambahkan`, "success");
}

function removeCoinConfig(sym) {
  if (!sym) return;
  sym = sym.toUpperCase();
  const symInput = document.getElementById("cfgSymbols");
  if (symInput) {
    const list = symInput.value.split(",").map(s => s.trim().toUpperCase()).filter(s => s.length > 0 && s !== sym);
    symInput.value = list.join(", ");
  }
  delete coinOverrides[sym];
  renderCoinCards();
  showToast(`Koin ${sym} dihapus dari daftar`, "info");
}

function openCoinEditor(sym) {
  if (!sym) return;
  editingCoinSymbol = sym.toUpperCase();

  const modal = document.getElementById("coinEditorModalBackdrop");
  if (!modal) return;

  const ov = coinOverrides[editingCoinSymbol] || {};
  const isCustom = ov.custom === true;

  document.getElementById("coinEditorTitle").textContent = `Kustomisasi Koin: ${editingCoinSymbol}`;
  document.getElementById("coinCustomToggle").checked = isCustom;
  toggleCoinCustomFields(isCustom);

  // Timeframe & Indicator
  document.getElementById("coinInterval").value = ov.interval || document.getElementById("cfgInterval")?.value || "1m";

  let defInd = "anchor_stdev";
  const defLine = (document.getElementById("cfgLineMode")?.value || "Anchor").toLowerCase();
  const defVol = (document.getElementById("cfgVolType")?.value || "Stdev").toLowerCase();
  if (defVol === "er") {
    defInd = "adaptive_er";
  } else if (defLine.includes("without")) {
    defInd = defVol === "atr" ? "atr" : "stdev";
  } else {
    defInd = defVol === "atr" ? "anchor_atr" : "anchor_stdev";
  }
  document.getElementById("coinIndType").value = ov.ind_type || defInd;

  document.getElementById("coinLookback").value = ov.vol_len || document.getElementById("cfgVolLen")?.value || 200;
  document.getElementById("coinMultiplier").value = ov.vol_mult || document.getElementById("cfgVolMult")?.value || 4.0;
  if (document.getElementById("coinErTrLen")) document.getElementById("coinErTrLen").value = ov.er_tr_len !== undefined ? ov.er_tr_len : (document.getElementById("cfgErTrLen")?.value || 100);
  if (document.getElementById("coinErBaseMult")) document.getElementById("coinErBaseMult").value = ov.er_base_mult !== undefined ? ov.er_base_mult : (document.getElementById("cfgErBaseMult")?.value || 1.0);
  if (document.getElementById("coinErLen")) document.getElementById("coinErLen").value = ov.er_len !== undefined ? ov.er_len : (document.getElementById("cfgErLen")?.value || 20);
  if (document.getElementById("coinErChopBuffer")) document.getElementById("coinErChopBuffer").value = ov.er_chop_buffer !== undefined ? ov.er_chop_buffer : (document.getElementById("cfgErChopBuffer")?.value || 0.6);
  switchCoinEditorInd(ov.ind_type || defInd);

  // Margin & Leverage
  if (document.getElementById("coinPosMode")) {
    document.getElementById("coinPosMode").value = ov.pos_mode || "global";
  }
  const mType = ov.margin_type || document.getElementById("cfgMarginType")?.value || "pct";
  document.getElementById("coinMarginType").value = mType;
  switchCoinEditorMargin(mType);
  document.getElementById("coinMarginPct").value = ov.margin_pct !== undefined ? ov.margin_pct : (document.getElementById("cfgMarginPct")?.value || 25.0);
  document.getElementById("coinMarginFixed").value = ov.margin_fixed !== undefined ? ov.margin_fixed : (document.getElementById("cfgMarginFixed")?.value || 5.0);
  const cLevModeEl = document.getElementById("coinLeverageMode");
  const cLevMode = ov.leverage_mode || "global";
  if (cLevModeEl) cLevModeEl.value = cLevMode;
  document.getElementById("coinLeverage").value = ov.leverage !== undefined ? ov.leverage : (document.getElementById("cfgLeverage")?.value || 15);
  switchCoinLeverageMode(cLevMode);

  // Trailing Strategy
  let strat = ov.trail_strategy || document.getElementById("cfgTrailStrategy")?.value || "classic";
  if (strat === "single" && ov.trail_mode_type !== "roi") {
    strat = "classic";
  }
  if (strat === "single_roi") {
    strat = "single";
  }
  document.getElementById("coinTrailingStrat").value = strat;
  switchCoinEditorStrategy(strat);

  if (document.getElementById("coinTrailAct")) {
    document.getElementById("coinTrailAct").value = ov.trail_act_pct !== undefined ? ov.trail_act_pct : (document.getElementById("cfgTrailAct")?.value || 0.6);
  }
  if (document.getElementById("coinTrailCb")) {
    document.getElementById("coinTrailCb").value = ov.trail_cb_pct !== undefined ? ov.trail_cb_pct : (document.getElementById("cfgTrailCb")?.value || 0.3);
  }

  document.getElementById("coinTpRoi").value = ov.trail_act_roi !== undefined ? ov.trail_act_roi : (document.getElementById("cfgTrailActRoi")?.value || 10.0);
  document.getElementById("coinCbPct").value = ov.trail_cb_roi !== undefined ? ov.trail_cb_roi : (document.getElementById("cfgTrailCbRoi")?.value || 5.0);
  document.getElementById("coinSteppedConfig").value = ov.stepped_config || "12:7:0, 25:5:15, 50:3.5:30";
  document.getElementById("coinHybTp1Ratio").value = ov.hyb_tp1_ratio !== undefined ? ov.hyb_tp1_ratio : (document.getElementById("cfgHybTp1Ratio")?.value || 50);
  document.getElementById("coinHybTp1Roi").value = ov.hyb_tp_roi !== undefined ? ov.hyb_tp_roi : (document.getElementById("cfgHybTpRoi")?.value || 12.0);
  document.getElementById("coinHybRunnerLockRoi").value = ov.hyb_runner_be_roi !== undefined ? ov.hyb_runner_be_roi : (document.getElementById("cfgHybRunnerBeRoi")?.value || 2.0);
  document.getElementById("coinHybRunnerCbPct").value = ov.hyb_runner_cb_roi !== undefined ? ov.hyb_runner_cb_roi : (document.getElementById("cfgHybRunnerCbRoi")?.value || 8.0);

  const cTpBasis = ov.tp_runner_basis || document.getElementById("cfgTpRunnerBasis")?.value || "roi";
  if (document.getElementById("coinTpRunnerBasis")) document.getElementById("coinTpRunnerBasis").value = cTpBasis;
  switchCoinTpRunnerBasis(cTpBasis);
  if (document.getElementById("coinTp1SizePct")) document.getElementById("coinTp1SizePct").value = ov.tp1_size_pct !== undefined ? ov.tp1_size_pct : (document.getElementById("cfgTp1SizePct")?.value || 50);
  if (document.getElementById("coinTp2SizePct")) document.getElementById("coinTp2SizePct").value = ov.tp2_size_pct !== undefined ? ov.tp2_size_pct : (document.getElementById("cfgTp2SizePct")?.value || 25);
  if (document.getElementById("coinTp1Roi")) document.getElementById("coinTp1Roi").value = ov.tp1_roi !== undefined ? ov.tp1_roi : (document.getElementById("cfgTp1Roi")?.value || 12.0);
  if (document.getElementById("coinTp2Roi")) document.getElementById("coinTp2Roi").value = ov.tp2_roi !== undefined ? ov.tp2_roi : (document.getElementById("cfgTp2Roi")?.value || 25.0);
  if (document.getElementById("coinTpBeRoi")) document.getElementById("coinTpBeRoi").value = ov.tp_be_roi !== undefined ? ov.tp_be_roi : (document.getElementById("cfgTpBeRoi")?.value || 0.0);
  if (document.getElementById("coinTp1PxPct")) document.getElementById("coinTp1PxPct").value = ov.tp1_px_pct !== undefined ? ov.tp1_px_pct : (document.getElementById("cfgTp1PxPct")?.value || 1.0);
  if (document.getElementById("coinTp2PxPct")) document.getElementById("coinTp2PxPct").value = ov.tp2_px_pct !== undefined ? ov.tp2_px_pct : (document.getElementById("cfgTp2PxPct")?.value || 2.0);
  if (document.getElementById("coinTpBePxPct")) document.getElementById("coinTpBePxPct").value = ov.tp_be_px_pct !== undefined ? ov.tp_be_px_pct : (document.getElementById("cfgTpBePxPct")?.value || 0.0);
  if (document.getElementById("coinBeSlippagePct")) document.getElementById("coinBeSlippagePct").value = ov.be_slippage_pct !== undefined ? ov.be_slippage_pct : (document.getElementById("cfgBeSlippagePct")?.value || 0.05);
  if (document.getElementById("coinBeCoverFee")) {
    const defCover = document.getElementById("chkBeCoverFee") ? document.getElementById("chkBeCoverFee").checked : true;
    document.getElementById("coinBeCoverFee").checked = ov.be_cover_fee !== undefined ? !!ov.be_cover_fee : defCover;
  }
  if (document.getElementById("coinSrShiftMode")) {
    document.getElementById("coinSrShiftMode").value = ov.sr_shift_mode || document.getElementById("cfgSrShiftMode")?.value || "prior";
  }
  if (document.getElementById("coinSrSlBufferPct")) {
    document.getElementById("coinSrSlBufferPct").value = ov.sr_sl_buffer_pct !== undefined ? ov.sr_sl_buffer_pct : (document.getElementById("cfgSrSlBufferPct")?.value || 0.0);
  }
  if (document.getElementById("coinSrFlipCooldownMin")) {
    document.getElementById("coinSrFlipCooldownMin").value = ov.sr_flip_cooldown_min !== undefined ? ov.sr_flip_cooldown_min : (document.getElementById("cfgSrFlipCooldownMin")?.value || 3.0);
  }
  if (document.getElementById("coinAtrSlMult")) {
    document.getElementById("coinAtrSlMult").value = ov.atr_sl_mult !== undefined ? ov.atr_sl_mult : (document.getElementById("cfgAtrSlMult")?.value || 1.2);
  }
  if (document.getElementById("coinAtrActMult")) {
    document.getElementById("coinAtrActMult").value = ov.atr_act_mult !== undefined ? ov.atr_act_mult : (document.getElementById("cfgAtrActMult")?.value || 1.5);
  }
  if (document.getElementById("coinAtrCbMult")) {
    document.getElementById("coinAtrCbMult").value = ov.atr_cb_mult !== undefined ? ov.atr_cb_mult : (document.getElementById("cfgAtrCbMult")?.value || 0.6);
  }
  if (document.getElementById("coinAtrMaxHoldBars")) {
    document.getElementById("coinAtrMaxHoldBars").value = ov.atr_max_hold_bars !== undefined ? ov.atr_max_hold_bars : (document.getElementById("cfgAtrMaxHoldBars")?.value || 120);
  }
  if (document.getElementById("coinAtrMlEnabled")) {
    const defMl = document.getElementById("chkAtrMlEnabled") ? document.getElementById("chkAtrMlEnabled").checked : true;
    document.getElementById("coinAtrMlEnabled").checked = ov.atr_ml_enabled !== undefined ? !!ov.atr_ml_enabled : defMl;
  }
  if (document.getElementById("coinAtrMlTopPct")) {
    document.getElementById("coinAtrMlTopPct").value = ov.atr_ml_top_pct !== undefined ? ov.atr_ml_top_pct : (document.getElementById("cfgAtrMlTopPct")?.value || 30.0);
  }
  if (document.getElementById("coinScalpTp1SizePct")) {
    document.getElementById("coinScalpTp1SizePct").value = ov.scalp_tp1_size_pct !== undefined ? ov.scalp_tp1_size_pct : 50;
  }
  if (document.getElementById("coinScalpTp1Mult")) {
    document.getElementById("coinScalpTp1Mult").value = ov.scalp_tp1_mult !== undefined ? ov.scalp_tp1_mult : 0.80;
  }
  if (document.getElementById("coinScalpSlMult")) {
    document.getElementById("coinScalpSlMult").value = ov.scalp_sl_mult !== undefined ? ov.scalp_sl_mult : 1.25;
  }
  if (document.getElementById("coinScalpActMult")) {
    document.getElementById("coinScalpActMult").value = ov.scalp_act_mult !== undefined ? ov.scalp_act_mult : 1.30;
  }
  if (document.getElementById("coinScalpCbMult")) {
    document.getElementById("coinScalpCbMult").value = ov.scalp_cb_mult !== undefined ? ov.scalp_cb_mult : 0.50;
  }
  if (document.getElementById("coinScalpMinStepBp")) {
    document.getElementById("coinScalpMinStepBp").value = ov.scalp_min_step_bp !== undefined ? ov.scalp_min_step_bp : 35;
  }
  if (document.getElementById("coinScalpMlEnabled")) {
    document.getElementById("coinScalpMlEnabled").checked = ov.scalp_ml_enabled !== undefined ? !!ov.scalp_ml_enabled : true;
  }
  if (document.getElementById("coinScalpMlMinProb")) {
    document.getElementById("coinScalpMlMinProb").value = ov.scalp_ml_min_prob !== undefined ? ov.scalp_ml_min_prob : 0.55;
  }

  const defLiveCut = document.getElementById("chkLiveSrCutLoss") ? document.getElementById("chkLiveSrCutLoss").checked : true;
  const coinLiveCutEl = document.getElementById("coinLiveSrCutLoss");
  if (coinLiveCutEl) {
    coinLiveCutEl.checked = (ov.live_sr_cut_loss !== undefined) ? !!ov.live_sr_cut_loss : defLiveCut;
  }

  const defExecMode = document.getElementById("cfgTrailExecMode")?.value || "market";
  const cExecEl = document.getElementById("coinTrailExecMode");
  const cExecMode = ov.trail_exec_mode || defExecMode;
  if (cExecEl) cExecEl.value = cExecMode;
  switchCoinTrailExecMode(cExecMode);

  const defLimRaw = parseFloat(document.getElementById("cfgTrailLimitTimeout")?.value);
  const defLimTo = Number.isNaN(defLimRaw) ? 1.5 : defLimRaw;
  const cLimEl = document.getElementById("coinTrailLimitTimeout");
  if (cLimEl) {
    cLimEl.value = (ov.trail_limit_timeout_sec !== undefined) ? ov.trail_limit_timeout_sec : defLimTo;
  }

  modal.style.display = "flex";
  modal.classList.add("open");
}

function closeCoinEditor(e) {
  const modal = document.getElementById("coinEditorModalBackdrop");
  if (!modal) return;
  if (e && e.target !== modal) return;
  if (typeof closeHelpTip === "function") closeHelpTip(false);
  modal.classList.remove("open");
  modal.style.display = "none";
  editingCoinSymbol = null;
}

function toggleCoinCustomFields(enabled) {
  const wrap = document.getElementById("coinCustomFieldsWrap");
  const badge = document.getElementById("coinEditorBadge");
  if (wrap) {
    wrap.style.opacity = enabled ? "1" : "0.4";
    wrap.style.pointerEvents = enabled ? "auto" : "none";
  }
  if (badge) {
    badge.textContent = enabled ? "Kustom Aktif" : "Ikuti Global";
    badge.className = enabled ? "dialog-badge-info" : "coin-status-badge default";
  }
}

function switchCoinEditorMargin(type) {
  const pctGroup = document.getElementById("coinMarginPctGroup");
  const fixedGroup = document.getElementById("coinMarginFixedGroup");
  if (pctGroup) pctGroup.style.display = (type === "pct") ? "block" : "none";
  if (fixedGroup) fixedGroup.style.display = (type === "fixed") ? "block" : "none";
}

function switchCoinEditorInd(ind) {
  const isEr = (ind || "").toLowerCase().includes("er");
  const stdGrp = document.getElementById("coinIndStandardGroup");
  const erGrp = document.getElementById("coinIndErGroup");
  if (stdGrp) stdGrp.style.display = isEr ? "none" : "grid";
  if (erGrp) erGrp.style.display = isEr ? "block" : "none";
}

function switchGlobalTrailExecMode(mode) {
  const secTimeout = document.getElementById("secTrailLimitTimeout");
  const isLimit = (mode === "smart_limit");
  if (secTimeout) secTimeout.style.display = isLimit ? "block" : "none";
  if (typeof setHelpTip === "function") {
    setHelpTip(
      "tipTrailExecMode",
      isLimit
        ? "Menutup posisi via LIMIT order (Maker Best Bid/Ask) untuk cegah slippage; fallback Market jika timeout > 0."
        : "Menutup posisi seketika via Market / Trailing Stop Market saat terpicu."
    );
  }
}

function switchCoinTrailExecMode(mode) {
  const grp = document.getElementById("coinTrailLimitTimeoutGroup");
  if (grp) grp.style.display = (mode === "smart_limit") ? "block" : "none";
}

function switchCoinEditorStrategy(strat) {
  const classicSec = document.getElementById("coinStratClassicSec");
  const singleSec = document.getElementById("coinStratSingleSec");
  const steppedSec = document.getElementById("coinStratSteppedSec");
  const hybridSec = document.getElementById("coinStratHybridSec");
  const tpRunnerSec = document.getElementById("coinStratTpRunnerSec");
  const autoQuantSec = document.getElementById("coinStratAutoQuantSec");
  const followSrSec = document.getElementById("coinStratFollowSrSec");
  const srFlipSec = document.getElementById("coinStratSrFlipSec");
  const atrWideSec = document.getElementById("coinStratAtrWideSec");
  const atrScalpSec = document.getElementById("coinStratAtrScalpSec");
  const isClassic = (strat === "classic");
  const isSingle = (strat === "single");
  if (classicSec) classicSec.style.display = isClassic ? "block" : "none";
  if (singleSec) singleSec.style.display = isSingle ? "block" : "none";
  if (steppedSec) steppedSec.style.display = (strat === "stepped") ? "block" : "none";
  if (hybridSec) hybridSec.style.display = (strat === "hybrid") ? "block" : "none";
  if (tpRunnerSec) tpRunnerSec.style.display = (strat === "tp_runner") ? "block" : "none";
  if (followSrSec) followSrSec.style.display = (strat === "follow_sr") ? "block" : "none";
  if (srFlipSec) srFlipSec.style.display = (strat === "sr_flip") ? "block" : "none";
  if (atrWideSec) atrWideSec.style.display = (strat === "atr_wide") ? "block" : "none";
  if (atrScalpSec) atrScalpSec.style.display = (strat === "atr_scalp") ? "block" : "none";
  const isAq = (strat === "auto_quant" || strat === "auto_quant_v2");
  if (autoQuantSec) autoQuantSec.style.display = isAq ? "block" : "none";
  const cTitle = document.getElementById("coinAqTitle");
  if (cTitle) cTitle.textContent = (strat === "auto_quant_v2") ? "Auto Quant v2 (Otomatis)" : "Auto Quant (Otomatis)";
  if (typeof setHelpTip === "function") {
    setHelpTip(
      "tipCoinAq",
      strat === "auto_quant_v2"
        ? "Bias dominan non-EMA (harga + volume kline + S/R + @aggTrade + OI). Skip entry melawan tren tanpa konfirmasi flow kuat. Filter live SL anti-kedip (>= 4s + fail-closed)."
        : "Entry per S/R VolStep. Auto SL dari Winner MAE P85 (1500 kline). HOLD/EXIT dinamis oleh Auto-Fibo, @aggTrade, dan OI."
    );
  }
}

function saveCoinEditor() {
  if (!editingCoinSymbol) return;
  const isCustom = document.getElementById("coinCustomToggle").checked;

  if (!isCustom) {
    coinOverrides[editingCoinSymbol] = { custom: false };
  } else {
    const steppedStr = (document.getElementById("coinSteppedConfig")?.value || "").trim();
    const stepObj = {};
    if (steppedStr) {
      const parts = steppedStr.split(",").map(p => p.trim().split(":"));
      if (parts[0] && parts[0].length >= 2) {
        stepObj.step1_act_roi = parseFloat(parts[0][0]) || 12.0;
        stepObj.step1_cb_roi = parseFloat(parts[0][1]) || 7.0;
      }
      if (parts[1] && parts[1].length >= 2) {
        stepObj.step2_act_roi = parseFloat(parts[1][0]) || 25.0;
        stepObj.step2_cb_roi = parseFloat(parts[1][1]) || 5.0;
      }
      if (parts[2] && parts[2].length >= 2) {
        stepObj.step3_act_roi = parseFloat(parts[2][0]) || 50.0;
        stepObj.step3_cb_roi = parseFloat(parts[2][1]) || 3.5;
      }
    }

    coinOverrides[editingCoinSymbol] = {
      custom: true,
      interval: document.getElementById("coinInterval").value,
      ind_type: document.getElementById("coinIndType").value,
      vol_len: parseInt(document.getElementById("coinLookback").value, 10) || 200,
      vol_mult: parseFloat(document.getElementById("coinMultiplier").value) || 4.0,
      er_tr_len: parseInt(document.getElementById("coinErTrLen")?.value, 10) || 100,
      er_base_mult: parseFloat(document.getElementById("coinErBaseMult")?.value) || 1.0,
      er_len: parseInt(document.getElementById("coinErLen")?.value, 10) || 20,
      er_chop_buffer: parseFloat(document.getElementById("coinErChopBuffer")?.value) || 0.6,
      pos_mode: document.getElementById("coinPosMode") ? document.getElementById("coinPosMode").value : "global",
      margin_type: document.getElementById("coinMarginType").value,
      margin_pct: parseFloat(document.getElementById("coinMarginPct").value) || 25.0,
      margin_fixed: parseFloat(document.getElementById("coinMarginFixed").value) || 5.0,
      leverage_mode: document.getElementById("coinLeverageMode")?.value || "global",
      leverage: parseInt(document.getElementById("coinLeverage").value, 10) || 15,
      trail_strategy: document.getElementById("coinTrailingStrat").value,
      trail_mode_type: (() => {
        const s = document.getElementById("coinTrailingStrat").value;
        if (s === "classic") return "price";
        if (s === "tp_runner") return document.getElementById("coinTpRunnerBasis")?.value || "roi";
        return "roi";
      })(),
      trail_act_pct: parseFloat(document.getElementById("coinTrailAct")?.value) || 0.6,
      trail_cb_pct: parseFloat(document.getElementById("coinTrailCb")?.value) || 0.3,
      trail_act_roi: parseFloat(document.getElementById("coinTpRoi").value) || 10.0,
      trail_cb_roi: parseFloat(document.getElementById("coinCbPct").value) || 5.0,
      stepped_config: steppedStr || "12:7:0, 25:5:15, 50:3.5:30",
      ...stepObj,
      hyb_tp1_ratio: parseInt(document.getElementById("coinHybTp1Ratio").value, 10) || 50,
      hyb_tp_roi: parseFloat(document.getElementById("coinHybTp1Roi").value) || 12.0,
      hyb_runner_be_roi: parseFloat(document.getElementById("coinHybRunnerLockRoi").value) || 2.0,
      hyb_runner_cb_roi: parseFloat(document.getElementById("coinHybRunnerCbPct").value) || 8.0,
      tp_runner_basis: document.getElementById("coinTpRunnerBasis")?.value || "roi",
      tp1_size_pct: parseFloat(document.getElementById("coinTp1SizePct")?.value) || 50.0,
      tp2_size_pct: (() => {
        const v = parseFloat(document.getElementById("coinTp2SizePct")?.value);
        return Number.isNaN(v) ? 25.0 : Math.max(0, v);
      })(),
      tp1_roi: parseFloat(document.getElementById("coinTp1Roi")?.value) || 12.0,
      tp2_roi: parseFloat(document.getElementById("coinTp2Roi")?.value) || 25.0,
      tp_be_roi: (() => {
        const v = parseFloat(document.getElementById("coinTpBeRoi")?.value);
        return Number.isNaN(v) ? 0.0 : v;
      })(),
      tp1_px_pct: parseFloat(document.getElementById("coinTp1PxPct")?.value) || 1.0,
      tp2_px_pct: parseFloat(document.getElementById("coinTp2PxPct")?.value) || 2.0,
      tp_be_px_pct: (() => {
        const v = parseFloat(document.getElementById("coinTpBePxPct")?.value);
        return Number.isNaN(v) ? 0.0 : v;
      })(),
      be_cover_fee: document.getElementById("coinBeCoverFee") ? document.getElementById("coinBeCoverFee").checked : true,
      be_slippage_pct: (() => {
        const v = parseFloat(document.getElementById("coinBeSlippagePct")?.value);
        return Number.isNaN(v) ? 0.05 : Math.max(0, v);
      })(),
      sr_shift_mode: document.getElementById("coinSrShiftMode")?.value || "prior",
      sr_sl_buffer_pct: (() => {
        const v = parseFloat(document.getElementById("coinSrSlBufferPct")?.value);
        return Number.isNaN(v) ? 0.0 : Math.max(0, v);
      })(),
      sr_flip_cooldown_min: (() => {
        const v = parseFloat(document.getElementById("coinSrFlipCooldownMin")?.value);
        return Number.isNaN(v) ? 3.0 : Math.max(0, v);
      })(),
      atr_sl_mult: (() => {
        const v = parseFloat(document.getElementById("coinAtrSlMult")?.value);
        return Number.isNaN(v) ? 1.2 : Math.max(0, v);
      })(),
      atr_act_mult: (() => {
        const v = parseFloat(document.getElementById("coinAtrActMult")?.value);
        return Number.isNaN(v) ? 1.5 : Math.max(0, v);
      })(),
      atr_cb_mult: (() => {
        const v = parseFloat(document.getElementById("coinAtrCbMult")?.value);
        return Number.isNaN(v) ? 0.6 : Math.max(0, v);
      })(),
      atr_max_hold_bars: (() => {
        const v = parseInt(document.getElementById("coinAtrMaxHoldBars")?.value, 10);
        return Number.isNaN(v) ? 120 : Math.max(0, v);
      })(),
      atr_ml_enabled: document.getElementById("coinAtrMlEnabled") ? document.getElementById("coinAtrMlEnabled").checked : true,
      atr_ml_top_pct: (() => {
        const v = parseFloat(document.getElementById("coinAtrMlTopPct")?.value);
        return Number.isNaN(v) ? 30.0 : Math.min(95, Math.max(5, v));
      })(),
      scalp_tp1_size_pct: parseFloat(document.getElementById("coinScalpTp1SizePct")?.value) || 50.0,
      scalp_tp1_mult: parseFloat(document.getElementById("coinScalpTp1Mult")?.value) || 0.80,
      scalp_sl_mult: parseFloat(document.getElementById("coinScalpSlMult")?.value) || 1.25,
      scalp_act_mult: parseFloat(document.getElementById("coinScalpActMult")?.value) || 1.30,
      scalp_cb_mult: parseFloat(document.getElementById("coinScalpCbMult")?.value) || 0.50,
      scalp_min_step_bp: (() => {
        const v = parseFloat(document.getElementById("coinScalpMinStepBp")?.value);
        return Number.isNaN(v) ? 35.0 : Math.max(0, v);
      })(),
      scalp_ml_enabled: document.getElementById("coinScalpMlEnabled") ? document.getElementById("coinScalpMlEnabled").checked : true,
      scalp_ml_min_prob: (() => {
        const v = parseFloat(document.getElementById("coinScalpMlMinProb")?.value);
        return Number.isNaN(v) ? 0.55 : Math.min(0.95, Math.max(0.30, v));
      })(),
      live_sr_cut_loss: document.getElementById("coinLiveSrCutLoss") ? document.getElementById("coinLiveSrCutLoss").checked : true,
      trail_exec_mode: document.getElementById("coinTrailExecMode")?.value || "market",
      trail_limit_timeout_sec: (() => {
        const v = parseFloat(document.getElementById("coinTrailLimitTimeout")?.value);
        return Number.isNaN(v) ? 1.5 : Math.max(0, v);
      })(),
    };
  }

  closeCoinEditor();
  renderCoinCards();
  showToast(`Kustomisasi untuk ${editingCoinSymbol} berhasil disimpan`, "success");
}
