/* settings_global.js - Drawer pengaturan global, kredensial env, & form strategi */

// =====================================================================
// SETTINGS DRAWER, CREDENTIAL MANAGEMENT & DYNAMIC STRATEGY FORMS
// =====================================================================
function switchEnvCredentials(newEnv) {
  // Sync currently typed input value into currentConfig before switching
  const curKeyInput = document.getElementById("cfgApiKey");
  const curSecretInput = document.getElementById("cfgApiSecret");
  if (curKeyInput && curSecretInput) {
    const k = curKeyInput.value.trim();
    const s = curSecretInput.value.trim();
    if (k) currentConfig[activeEnv + "_api_key"] = k;
    if (s) currentConfig[activeEnv + "_api_secret"] = s;
  }

  activeEnv = (newEnv === "live") ? "live" : "demo";

  // Update radio checked state
  const radio = document.getElementById(activeEnv === "live" ? "envLive" : "envDemo");
  if (radio) radio.checked = true;

  // Update Labels
  const lblKey = document.getElementById("lblApiKey");
  const lblSecret = document.getElementById("lblApiSecret");
  if (lblKey) lblKey.textContent = (activeEnv === "live") ? "API Key (Live)" : "API Key (Demo)";
  if (lblSecret) lblSecret.textContent = (activeEnv === "live") ? "Secret Key (Live)" : "Secret Key (Demo)";

  // Populate with target env values
  if (curKeyInput) {
    curKeyInput.value = currentConfig[activeEnv + "_api_key"] || "";
    curKeyInput.type = "password";
  }
  if (curSecretInput) {
    curSecretInput.value = currentConfig[activeEnv + "_api_secret"] || "";
    curSecretInput.type = "password";
  }

  // Reset toggle visibility buttons to "Lihat"
  const toggles = document.querySelectorAll(".btn-toggle-pwd");
  toggles.forEach(b => b.textContent = "Lihat");

  // Auto-sync preset Arbitrage sesuai tarif venue (Demo vs Live) bila bukan Custom
  const arbPresetSel = document.getElementById("cfgArbPreset");
  if (arbPresetSel && arbPresetSel.value && arbPresetSel.value !== "custom" && typeof applyArbPreset === "function") {
    applyArbPreset(arbPresetSel.value);
  }
}

function switchGlobalLeverageMode(mode) {
  const isAuto = (mode === "auto_max");
  const sec = document.getElementById("secGlobalLeverage");
  const inp = document.getElementById("cfgLeverage");
  if (inp) inp.disabled = isAuto;
  if (sec) sec.style.opacity = isAuto ? "0.55" : "1";
  if (typeof setHelpTip === "function") {
    setHelpTip(
      "tipGlobalLev",
      isAuto
        ? "Bot otomatis mengambil leverage maksimal Binance per koin (/fapi/v1/leverageBracket)."
        : "Gunakan angka leverage tetap (otomatis di-clamp jika melebihi batas koin)."
    );
  }
}

function switchCoinLeverageMode(mode) {
  const grp = document.getElementById("coinLeverageGroup");
  const inp = document.getElementById("coinLeverage");
  const disableManual = (mode === "global" || mode === "auto_max");
  if (inp) inp.disabled = disableManual;
  if (grp) grp.style.opacity = disableManual ? "0.55" : "1";
}

function switchGlobalTpRunnerBasis(basis) {
  const isPx = (basis === "price");
  const roiSec = document.getElementById("secTpRunnerRoiInputs");
  const pxSec = document.getElementById("secTpRunnerPxInputs");
  if (roiSec) roiSec.style.display = isPx ? "none" : "block";
  if (pxSec) pxSec.style.display = isPx ? "block" : "none";
}

function switchCoinTpRunnerBasis(basis) {
  const isPx = (basis === "price");
  const roiGrp = document.getElementById("coinTpRunnerRoiGroup");
  const pxGrp = document.getElementById("coinTpRunnerPxGroup");
  if (roiGrp) roiGrp.style.display = isPx ? "none" : "block";
  if (pxGrp) pxGrp.style.display = isPx ? "block" : "none";
}

function switchTrailingStrategy(strat) {
  const sel = document.getElementById("cfgTrailStrategy");
  if (sel) sel.value = strat;

  const secClassic = document.getElementById("secClassicSettings");
  const secRoi = document.getElementById("secRoiSettings");
  const secStepped = document.getElementById("secSteppedSettings");
  const secHybrid = document.getElementById("secHybridSettings");
  const secTpRunner = document.getElementById("secTpRunnerSettings");
  const secAutoQuant = document.getElementById("secAutoQuantSettings");
  const secFollowSr = document.getElementById("secFollowSrSettings");
  const secSrFlip = document.getElementById("secSrFlipSettings");
  const secAtrWide = document.getElementById("secAtrWideSettings");

  const isClassic = (strat === "classic" || (strat === "single" && currentConfig?.trail_mode_type !== "roi"));
  const isRoi = (strat === "single_roi" || (strat === "single" && currentConfig?.trail_mode_type === "roi"));

  if (secClassic) secClassic.style.display = isClassic ? "block" : "none";
  if (secRoi) secRoi.style.display = isRoi ? "block" : "none";
  if (secStepped) secStepped.style.display = (strat === "stepped") ? "block" : "none";
  if (secHybrid) secHybrid.style.display = (strat === "hybrid") ? "block" : "none";
  if (secTpRunner) secTpRunner.style.display = (strat === "tp_runner") ? "block" : "none";
  if (secFollowSr) secFollowSr.style.display = (strat === "follow_sr") ? "block" : "none";
  if (secSrFlip) secSrFlip.style.display = (strat === "sr_flip") ? "block" : "none";
  if (secAtrWide) secAtrWide.style.display = (strat === "atr_wide") ? "block" : "none";
  const isAq = (strat === "auto_quant" || strat === "auto_quant_v2");
  if (secAutoQuant) secAutoQuant.style.display = isAq ? "block" : "none";

  const aqSummaryTitle = document.getElementById("aqSummaryTitle");
  if (aqSummaryTitle) {
    aqSummaryTitle.textContent = (strat === "auto_quant_v2")
      ? "Auto Quant v2 (Otomatis)"
      : "Auto Quant (Otomatis)";
  }
  if (typeof setHelpTip === "function") {
    setHelpTip(
      "tipAqDetail",
      strat === "auto_quant_v2"
        ? "Dominasi @aggTrade + ER Chop Filter + Anti-Chase. AutoSL jaga ruang napas WinMAE P85, Floor ER hingga P75, filter live SL anti-kedip (>= 4s + fail-closed), dan proteksi climax."
        : "Entry mengikuti sinyal S/R VolStep. SL otomatis dari Winner MAE P85 (1500 kline) dan anti-ruin. Auto-Fibonacci + @aggTrade + OI menentukan HOLD vs EXIT."
    );
  }

  let stratTip = "Trailing berbasis pergerakan harga % dari harga entry & callback dari puncak harga.";
  if (strat === "stepped") {
    stratTip = "3 tingkatan pengetatan callback adaptif berbasis Net ROI (Tier 1, Tier 2, Tier 3).";
  } else if (strat === "hybrid") {
    stratTip = "Amankan separuh profit via Limit Order Maker di Binance, sisa 50% runner bebas risiko.";
  } else if (strat === "tp_runner") {
    stratTip = "Ambil TP1 & TP2 via Limit Maker, lalu kunci BE mulai candle berikutnya sampai Next S/R (vstra).";
  } else if (strat === "auto_quant") {
    stratTip = "Analisa otomatis 1500 kline, Auto-Fibonacci ter-clamp, @aggTrade, dan OI untuk menentukan HOLD vs EXIT tanpa parameter manual.";
  } else if (strat === "auto_quant_v2") {
    stratTip = "Auto Quant v2 non-EMA: gabungkan harga & volume 1500 kline, struktur S/R, @aggTrade, OI, filter counter-trend, dan live SL anti-kedip.";
  } else if (strat === "follow_sr") {
    stratTip = "Follow Step SR: SL awal di SR sebelumnya lalu geser bertahap tiap muncul step SR searah baru.";
  } else if (strat === "sr_flip") {
    stratTip = "Hold ikut sinyal S/R dan exit hanya saat S/R berlawanan: jika profit cooldown dulu, jika loss langsung switch sinyal.";
  } else if (strat === "atr_wide") {
    stratTip = "VolStep ATR-Wide: SL 1.2x, Aktivasi 1.5x, Callback 0.6x VolStep + optional filter ML Ridge 18 fitur (Top-30%).";
  } else if (strat === "atr_scalp") {
    stratTip = "ATR-Scalp Dual-ML: Partial TP1 50% @ 0.80x Step + BE(+12bp) + Runner Trailing + Anti-Gap + Heatmap + Dual-ML 34 Fitur.";
  } else if (isRoi) {
    stratTip = "Trailing satu tahap konstan berbasis Net ROI modal margin setelah dipotong estimasi fee.";
  }
  if (typeof setHelpTip === "function") {
    setHelpTip("tipTrailStrategy", stratTip);
  }
}

function applyAtrWidePreset(preset) {
  const isMl = (preset === "ml_3m_hourly");
  switchCoinMode("top_gainers");
  if (document.getElementById("cfgMaxActiveCoins")) document.getElementById("cfgMaxActiveCoins").value = isMl ? 3 : 5;
  if (document.getElementById("cfgScannerRescanMin")) document.getElementById("cfgScannerRescanMin").value = isMl ? 60 : 1440;
  if (document.getElementById("cfgInterval")) document.getElementById("cfgInterval").value = isMl ? "3m" : "5m";
  if (document.getElementById("cfgIndType")) document.getElementById("cfgIndType").value = "anchor_atr";
  switchGlobalIndType("anchor_atr");
  if (document.getElementById("cfgVolLen")) document.getElementById("cfgVolLen").value = 200;
  if (document.getElementById("cfgVolMult")) document.getElementById("cfgVolMult").value = 4.0;
  if (document.getElementById("cfgAtrSlMult")) document.getElementById("cfgAtrSlMult").value = 1.2;
  if (document.getElementById("cfgAtrActMult")) document.getElementById("cfgAtrActMult").value = 1.5;
  if (document.getElementById("cfgAtrCbMult")) document.getElementById("cfgAtrCbMult").value = 0.6;
  if (document.getElementById("cfgAtrMaxHoldBars")) document.getElementById("cfgAtrMaxHoldBars").value = isMl ? 120 : 72;
  if (document.getElementById("chkAtrMlEnabled")) document.getElementById("chkAtrMlEnabled").checked = isMl;
  if (document.getElementById("cfgAtrMlTopPct")) document.getElementById("cfgAtrMlTopPct").value = 30;
  showToast(isMl ? "Preset 3m ATR-Wide + ML (Hourly Top-3) diterapkan" : "Preset 5m ATR-Wide No-ML (Daily Top-5) diterapkan", "success");
}

function switchCoinMode(mode) {
  const sel = document.getElementById("cfgCoinMode");
  if (sel) sel.value = mode;

  const secManual = document.getElementById("secManualCoins");
  const secScanner = document.getElementById("secScannerSettings");
  const isClassic = (document.getElementById("cfgBotMode")?.value || "classic_volstep") !== "fvg_er_quant";

  if (secManual) secManual.style.display = (mode === "manual") ? "block" : "none";
  if (secScanner && isClassic) secScanner.style.display = (mode === "manual") ? "none" : "block";

  let cmTip = "Input koin manual sesuai daftar simbol yang Anda tentukan.";
  if (mode === "top_gainers") {
    cmTip = "Otomatis memantau 10 koin dengan kenaikan tertinggi 24h di Binance Futures.";
  } else if (mode === "top_losers") {
    cmTip = "Otomatis memantau 10 koin dengan penurunan terdalam 24h di Binance Futures.";
  } else if (mode === "top_gainers_losers") {
    cmTip = "Otomatis memantau gabungan 10 Top Gainers + 10 Top Losers (Total 20 koin).";
  }
  if (typeof setHelpTip === "function") {
    setHelpTip("tipCoinMode", cmTip);
  }
}

function toggleGlobalCoinGuard(on) {
  const wrap = document.getElementById("secCoinGuardInputs");
  if (wrap) wrap.style.display = on ? "" : "none";
}


function switchGlobalIndType(ind) {
  const isEr = (ind || "").toLowerCase().includes("er");
  const secStd = document.getElementById("secVolStandard");
  const secEr = document.getElementById("secVolEr");
  if (secStd) secStd.style.display = isEr ? "none" : "";
  if (secEr) secEr.style.display = isEr ? "" : "none";

  let lm = "Anchor";
  let vt = "Stdev";
  if (ind === "anchor_stdev") {
    lm = "Anchor"; vt = "Stdev";
  } else if (ind === "anchor_atr") {
    lm = "Anchor"; vt = "ATR";
  } else if (ind === "stdev") {
    lm = "Without Anchor"; vt = "Stdev";
  } else if (ind === "atr") {
    lm = "Without Anchor"; vt = "ATR";
  } else if (isEr) {
    lm = "Anchor"; vt = "ER";
  }
  if (document.getElementById("cfgLineMode")) document.getElementById("cfgLineMode").value = lm;
  if (document.getElementById("cfgVolType")) document.getElementById("cfgVolType").value = vt;
}

function switchVolType(vt) {
  switchGlobalIndType(vt);
}

function switchMarginType(type) {
  const sel = document.getElementById("cfgMarginType");
  if (sel) sel.value = type;

  const secPct = document.getElementById("secMarginPct");
  const secFixed = document.getElementById("secMarginFixed");

  if (secPct) secPct.style.display = (type === "fixed") ? "none" : "block";
  if (secFixed) secFixed.style.display = (type === "fixed") ? "block" : "none";
}

function toggleSingleSubsections(mode) {
  const isRoi = (mode === "roi");
  const radio = document.getElementById(isRoi ? "stratRoi" : "stratPrice");
  if (radio) radio.checked = true;

  const subPrice = document.getElementById("subSecPrice");
  const subRoi = document.getElementById("subSecRoi");

  if (subPrice) subPrice.style.display = isRoi ? "none" : "block";
  if (subRoi) subRoi.style.display = isRoi ? "block" : "none";
}

function toggleStrategySections(mode) {
  toggleSingleSubsections(mode);
}


let currentSettingsView = "hub";
let activeSavedMode = "volstep_global";

const MODE_VIEW_META = {
  hub: {
    title: "Pengaturan Bot",
    subtitle: "Pilih mode operasi atau kelola kredensial Binance Futures",
  },
  api: {
    title: "Kredensial API & Env",
    subtitle: "Atur lingkungan Demo/Live dan kunci API Binance",
  },
  volstep_global: {
    title: "VolStep Global",
    subtitle: "1 aturan global untuk semua koin atau scanner",
  },
  volstep_custom: {
    title: "Kustom Per-Koin",
    subtitle: "Aturan TF, sinyal, margin & exit tersendiri per koin",
  },
  fvg_er: {
    title: "FVG + ER Quant",
    subtitle: "Screener 4-tahap, zona Fair Value Gap & adaptive exit",
  },
  atr_wide_ml: {
    title: "ATR-Wide + ML",
    subtitle: "VolStep Anchor ATR (200/4.0), Exit 1.2/1.5/0.6x ATR & Filter ML Ridge",
  },
  atr_scalp_ml: {
    title: "ATR-Scalp ML",
    subtitle: "1m Anchor ATR + Partial TP1 + BE(+12bp) + Heatmap 20 Koin & Dual-ML (Ridge + GBDT)",
  },
  quant_ml_v2: {
    title: "Quant ML + DL",
    subtitle: "20.38M-Tick Champions: 5m Adaptive EW-ML (PF 2.53) & 1m Hybrid ATR+ER + ResMLP Deep Learning (PF 1.84)",
  },
  quantum_1m_hft: {
    title: "Quantum 1m HFT",
    subtitle: "Champ#3 CapVP Top-20 Gainer (Tanpa Heatmap): 1m EMA/VWAP + 15s Delta + StrictShort + SL Cooldown 30m",
  },
  arbitrage: {
    title: "Arbitrage & Stat-Arb",
    subtitle: "Cross-Pair OLS Z-Score & Dual-Quote VIP 0",
  },
};

function getSavedTradingMode(cfg) {
  const c = cfg || {};
  const appM = String(c.app_mode || "trade").toLowerCase();
  if (appM === "arbitrage") return "arbitrage";
  const botM = String(c.bot_mode || "classic_volstep").toLowerCase();
  if (botM === "fvg_er_quant") return "fvg_er";
  if (botM === "atr_wide_ml") return "atr_wide_ml";
  if (botM === "atr_scalp_ml") return "atr_scalp_ml";
  if (botM === "quant_ml_v2") return "quant_ml_v2";
  if (botM === "quantum_1m_hft") return "quantum_1m_hft";
  let execP = String(c.execution_profile || "").toLowerCase();
  if (execP !== "global" && execP !== "custom") {
    const ovs = c.coin_overrides || {};
    execP = Object.values(ovs).some(ov => ov && ov.custom) ? "custom" : "global";
  }
  return execP === "custom" ? "volstep_custom" : "volstep_global";
}

function isBotActivelyRunning() {
  return lastBotStatus === "RUNNING" || lastBotStatus === "STARTING" || lastBotStatus === "RECONNECTING" || lastBotStatus === "STOPPING";
}

function refreshHubSummary() {
  const c = currentConfig || {};
  activeSavedMode = getSavedTradingMode(c);

  const envNow = String(c.trading_env || activeEnv || "demo").toLowerCase() === "live" ? "live" : "demo";
  const envTag = document.getElementById("hubEnvTag");
  const keyState = document.getElementById("hubKeyState");
  if (envTag) {
    envTag.textContent = envNow === "live" ? "LIVE FUTURES" : "DEMO TESTNET";
    envTag.classList.toggle("is-live", envNow === "live");
  }
  if (keyState) {
    const k = String(c[envNow + "_api_key"] || "").trim();
    const s = String(c[envNow + "_api_secret"] || "").trim();
    const ok = k.length > 0 && s.length > 0;
    keyState.textContent = ok
      ? `API ${envNow === "live" ? "Live" : "Demo"} tersimpan`
      : `API ${envNow === "live" ? "Live" : "Demo"} belum diisi`;
  }

  const cardMap = [
    ["volstep_global", "modeCardVolstepGlobal", "hubBadgeVolstepGlobal"],
    ["volstep_custom", "modeCardVolstepCustom", "hubBadgeVolstepCustom"],
    ["fvg_er", "modeCardFvgEr", "hubBadgeFvgEr"],
    ["arbitrage", "modeCardArbitrage", "hubBadgeArbitrage"],
    ["atr_wide_ml", "modeCardAtrWide", "hubBadgeAtrWide"],
    ["atr_scalp_ml", "modeCardAtrScalp", "hubBadgeAtrScalp"],
    ["quant_ml_v2", "modeCardQuantV2", "hubBadgeQuantV2"],
    ["quantum_1m_hft", "modeCardQuantum1m", "hubBadgeQuantum1m"],
  ];
  for (const [m, cardId, badgeId] of cardMap) {
    const card = document.getElementById(cardId);
    const badge = document.getElementById(badgeId);
    const isAct = activeSavedMode === m;
    if (card) card.classList.toggle("is-active", isAct);
    if (badge) badge.style.display = isAct ? "inline-block" : "none";
  }

  const mGlobal = document.getElementById("hubMetaVolstepGlobal");
  if (mGlobal) {
    const isClassicAct = (activeSavedMode === "volstep_global" || activeSavedMode === "volstep_custom");
    const tf = isClassicAct ? (c.interval || "1m") : "1m";
    const src = isClassicAct ? ((c.coin_mode || "manual") === "manual" ? "Manual" : "Scanner") : "Manual";
    mGlobal.textContent = `${tf} · ${src}`;
  }
  const mCustom = document.getElementById("hubMetaVolstepCustom");
  if (mCustom) {
    const ovs = c.coin_overrides || {};
    const customCnt = Object.values(ovs).filter(ov => ov && ov.custom).length;
    const totCnt = Object.keys(ovs).length;
    mCustom.textContent = customCnt > 0 ? `${customCnt} koin kustom` : `${totCnt} simbol tersimpan`;
  }
  const mFvg = document.getElementById("hubMetaFvgEr");
  if (mFvg) {
    const fp = c.fvg_preset || "scalp_5m";
    const fi = c.interval || "5m";
    mFvg.textContent = `${fp} · ${fi}`;
  }
  const mArb = document.getElementById("hubMetaArbitrage");
  if (mArb) {
    const ast = (c.arb_strategy || "cross_pair_ols") === "dual_quote" ? "Dual-Quote" : "Cross-Pair OLS";
    mArb.textContent = ast;
  }
  const mAtr = document.getElementById("hubMetaAtrWide");
  if (mAtr) {
    const isAtrAct = (activeSavedMode === "atr_wide_ml");
    const tf = isAtrAct ? (c.interval || "3m") : "3m";
    const mlLbl = (c.atr_ml_enabled !== false) ? `ML Top-${c.atr_ml_top_pct || 30}%` : "No-ML";
    const src = isAtrAct
      ? ((c.coin_mode || "top_gainers") === "manual" ? "Manual" : `Top-${c.max_active_coins || 3}`)
      : "Top-3";
    mAtr.textContent = `${tf} · ${mlLbl} · ${src}`;
  }
  const mScalp = document.getElementById("hubMetaAtrScalp");
  if (mScalp) {
    const tf = (c.bot_mode === "atr_scalp_ml" ? c.interval : "1m") || "1m";
    const vl = (c.bot_mode === "atr_scalp_ml" ? c.vol_len : 100) || 100;
    const vm = (c.bot_mode === "atr_scalp_ml" ? c.vol_mult : 2.0) || 2.0;
    const mlLbl = (c.scalp_ml_enabled !== false) ? `P>=${c.scalp_ml_min_prob ?? 0.55}` : "HM-Only";
    mScalp.textContent = `${tf} · ATR ${vl}/${vm} · ${mlLbl}`;
  }
  const mQ2 = document.getElementById("hubMetaQuantV2");
  if (mQ2) {
    const q2Pre = (c.q2_preset || "q2_5m_ew").toLowerCase();
    const q2Tf = c.q2_interval || (q2Pre === "q2_1m_dl" ? "1m" : "5m");
    const q2Vm = c.q2_vol_mult !== undefined ? c.q2_vol_mult : (q2Pre === "q2_1m_dl" ? 3.8 : 2.0);
    const arch = (q2Pre === "q2_1m_dl" || c.q2_use_dl) ? "ResMLP DL + Hybrid ER" : "EW-ML HL 12h";
    const probLbl = (c.q2_ml_enabled !== false) ? `P>=${c.q2_ml_min_prob ?? 0.55}` : "HM-Only";
    mQ2.textContent = `${q2Tf} · ${arch} · Step ${q2Vm}x · ${probLbl}`;
  }
  const mQ1m = document.getElementById("hubMetaQuantum1m");
  if (mQ1m) {
    const q1mPre = (c.q1m_preset || "q1m_champ3").toLowerCase();
    const preLbl = q1mPre === "q1m_balanced55" ? "Balanced55" : (q1mPre === "custom" ? "Custom" : "Champ#3");
    const capLbl = (c.q1m_capvp_enabled !== false) ? "CapVP" : "Equal";
    const maxC = c.q1m_max_active_coins || 8;
    const cm = (c.q1m_coin_mode || "top_gainers").toLowerCase();
    const srcLbl = cm === "manual" ? "Manual" : (cm === "top_gainers_losers" ? "Top20 G+L" : "Top20 Gainer");
    mQ1m.textContent = `1m · ${preLbl} ${capLbl} · ${srcLbl} · Max ${maxC}`;
  }
}

function updateSettingsLockState() {
  const banner = document.getElementById("settingsModeLockBanner");
  const btnSave = document.getElementById("btnSettingsSave");
  const isModeView = currentSettingsView !== "hub" && currentSettingsView !== "api";
  const blocked = isModeView && isBotActivelyRunning() && currentSettingsView !== activeSavedMode;

  if (banner) {
    if (blocked) {
      const actTitle = MODE_VIEW_META[activeSavedMode]?.title || activeSavedMode;
      banner.textContent = `Bot sedang aktif (${lastBotStatus}) pada mode ${actTitle}. Anda dapat melihat pengaturan ini, tetapi hentikan bot dulu sebelum mengaktifkan mode ini.`;
      banner.style.display = "block";
    } else {
      banner.style.display = "none";
    }
  }

  if (btnSave) {
    if (currentSettingsView === "hub") {
      btnSave.style.display = "none";
    } else if (currentSettingsView === "api") {
      btnSave.style.display = "inline-flex";
      btnSave.disabled = false;
      btnSave.textContent = "Simpan API";
    } else {
      btnSave.style.display = "inline-flex";
      btnSave.disabled = blocked;
      if (blocked) {
        btnSave.textContent = "Mode Terkunci";
      } else if (currentSettingsView === activeSavedMode) {
        btnSave.textContent = "Simpan";
      } else {
        btnSave.textContent = "Aktifkan Mode";
      }
    }
  }
}

function openSettingsView(view) {
  if (typeof closeHelpTip === "function") closeHelpTip(false);
  const valid = MODE_VIEW_META[view] ? view : "hub";
  currentSettingsView = valid;

  const hubEl = document.getElementById("settingsHubView");
  const apiEl = document.getElementById("settingsApiView");
  const formEl = document.getElementById("settingsFormWrap");
  const backBtn = document.getElementById("btnSettingsBack");
  const cancelBtn = document.getElementById("btnSettingsCancel");
  const titleEl = document.getElementById("settingsDrawerTitle");

  const meta = MODE_VIEW_META[valid];
  if (titleEl) titleEl.textContent = meta.title;
  if (typeof setHelpTip === "function") {
    setHelpTip("btnSettingsHeaderTip", meta.subtitle);
  }

  if (hubEl) hubEl.style.display = (valid === "hub") ? "block" : "none";
  if (apiEl) apiEl.style.display = (valid === "api") ? "block" : "none";
  if (formEl) formEl.style.display = (valid !== "hub" && valid !== "api") ? "block" : "none";
  if (backBtn) backBtn.style.display = (valid === "hub") ? "none" : "inline-flex";
  if (cancelBtn) cancelBtn.textContent = (valid === "hub") ? "Tutup" : "Kembali";

  if (valid === "hub") {
    refreshHubSummary();
  } else if (valid === "volstep_global") {
    if (typeof switchAppMode === "function") switchAppMode("trade");
    if (typeof switchBotMode === "function") switchBotMode("classic_volstep");
    switchSettingsTab("global");
  } else if (valid === "volstep_custom") {
    if (typeof switchAppMode === "function") switchAppMode("trade");
    if (typeof switchBotMode === "function") switchBotMode("classic_volstep");
    switchSettingsTab("coins");
  } else if (valid === "fvg_er") {
    if (typeof switchAppMode === "function") switchAppMode("trade");
    if (typeof switchBotMode === "function") switchBotMode("fvg_er_quant");
    switchSettingsTab("global");
  } else if (valid === "atr_wide_ml") {
    if (typeof switchAppMode === "function") switchAppMode("trade");
    if (typeof switchBotMode === "function") switchBotMode("atr_wide_ml");
    switchSettingsTab("global");
  } else if (valid === "atr_scalp_ml") {
    if (typeof switchAppMode === "function") switchAppMode("trade");
    if (typeof switchBotMode === "function") switchBotMode("atr_scalp_ml");
    switchSettingsTab("global");
  } else if (valid === "quant_ml_v2") {
    if (typeof switchAppMode === "function") switchAppMode("trade");
    if (typeof switchBotMode === "function") switchBotMode("quant_ml_v2");
    switchSettingsTab("global");
  } else if (valid === "quantum_1m_hft") {
    if (typeof switchAppMode === "function") switchAppMode("trade");
    if (typeof switchBotMode === "function") switchBotMode("quantum_1m_hft");
    switchSettingsTab("global");
  } else if (valid === "arbitrage") {
    if (typeof switchAppMode === "function") switchAppMode("arbitrage");
    switchSettingsTab("global");
  }

  updateSettingsLockState();
  const bodyEl = document.querySelector("#settingsDrawer .drawer-body");
  if (bodyEl) bodyEl.scrollTop = 0;
}

function inspectSettingsMode(modeId) {
  openSettingsView(modeId);
}

function cancelOrBackSettings() {
  if (currentSettingsView && currentSettingsView !== "hub") {
    openSettingsView("hub");
  } else {
    closeSettings();
  }
}

function switchSettingsTab(tab) {
  const tabGlobal = document.getElementById("settingsTabGlobal");
  const tabCoins = document.getElementById("settingsTabCoins");
  if (!tabGlobal || !tabCoins) return;

  if (tab === "coins") {
    tabCoins.style.display = "block";
    tabGlobal.style.display = "none";
    renderCoinCards();
  } else {
    tabGlobal.style.display = "block";
    tabCoins.style.display = "none";
  }
}

function getActiveSymbolsList() {
  const symsStr = (document.getElementById("cfgSymbols")?.value || "").toUpperCase().trim();
  const list = symsStr ? symsStr.split(",").map(s => s.trim().toUpperCase()).filter(s => s.length > 0) : [];

  // Bersihkan coinOverrides yang tidak aktif/tidak custom dan sudah dihapus dari input manual
  for (const sym in coinOverrides) {
    if (sym && !coinOverrides[sym]?.custom && !list.includes(sym)) {
      delete coinOverrides[sym];
    }
  }

  // Hanya pertahankan koin override jika koin tersebut memiliki kustomisasi aktif (custom: true)
  for (const sym in coinOverrides) {
    const ov = coinOverrides[sym];
    if (sym && ov && ov.custom === true && !list.includes(sym)) {
      list.push(sym);
    }
  }
  return list;
}

function switchExecutionProfile(profile) {
  const isCustomProf = (profile === "custom");
  const desc = document.getElementById("executionProfileDesc");
  if (desc) {
    desc.textContent = isCustomProf
      ? "Bot berjalan khusus memakai daftar dan aturan per-koin di tab Kustom Per-Koin. Scanner Global dinonaktifkan sementara."
      : "Bot berjalan memakai pengaturan Global Default (Scanner atau daftar simbol global). Daftar Kustom Koin tetap tersimpan tanpa dieksekusi.";
  }
  renderCoinCards();
}

function setExecutionProfile(profile) {
  const sel = document.getElementById("cfgExecutionProfile");
  if (sel) sel.value = profile;
  switchExecutionProfile(profile);
}


async function openSettings() {
  try {
    const res = await fetch("/api/config");
    if (!res.ok) throw new Error("Gagal memuat konfigurasi");
    currentConfig = await res.json();

    const botMode = (currentConfig.bot_mode || "classic_volstep").toLowerCase();
    const isClassicSaved = (botMode === "classic_volstep");

    // Strategy Trailing mode (Dropdown - isolated to classic_volstep)
    let strat = isClassicSaved ? (currentConfig.trail_strategy || "classic").toLowerCase() : "classic";
    if (strat === "single") {
      strat = (currentConfig.trail_mode_type === "roi") ? "single_roi" : "classic";
    }
    const selTrail = document.getElementById("cfgTrailStrategy");
    if (selTrail) selTrail.value = strat;
    switchTrailingStrategy(strat);

    // Single mode sub-toggle (Price vs ROI)
    const stratMode = isClassicSaved ? (currentConfig.trail_mode_type || "price").toLowerCase() : "price";
    toggleSingleSubsections(stratMode);

    // Environment & credentials
    const env = (currentConfig.trading_env || "demo").toLowerCase();
    activeEnv = env;
    switchEnvCredentials(env);

    // Coin Selection Mode & Scanner (isolated to classic_volstep so other cards never leak ER/ATR/1m here)
    const coinMode = isClassicSaved ? (currentConfig.coin_mode || "manual") : "manual";
    switchCoinMode(coinMode);
    if (document.getElementById("cfgMaxActiveCoins")) {
      document.getElementById("cfgMaxActiveCoins").value = isClassicSaved ? (currentConfig.max_active_coins || 2) : 2;
    }
    if (document.getElementById("cfgScannerRescanMin")) {
      document.getElementById("cfgScannerRescanMin").value = (isClassicSaved && currentConfig.scanner_rescan_min !== undefined) ? currentConfig.scanner_rescan_min : 10;
    }

    // Common inputs (Classic VolStep defaults when another mode is currently active)
    document.getElementById("cfgSymbols").value = currentConfig.symbols || "BTCUSDT";
    document.getElementById("cfgInterval").value = isClassicSaved ? (currentConfig.interval || "1m") : "1m";

    let indType = isClassicSaved ? currentConfig.ind_type : "anchor_stdev";
    if (!indType) {
      const defLine = (currentConfig.line_mode || "Anchor").toLowerCase();
      const defVol = (currentConfig.vol_type || "Stdev").toLowerCase();
      if (defVol === "er") {
        indType = "adaptive_er";
      } else if (defLine.includes("without")) {
        indType = defVol === "atr" ? "atr" : "stdev";
      } else {
        indType = defVol === "atr" ? "anchor_atr" : "anchor_stdev";
      }
    }
    if (document.getElementById("cfgIndType")) {
      document.getElementById("cfgIndType").value = indType;
    }
    switchGlobalIndType(indType);

    document.getElementById("cfgVolLen").value = isClassicSaved ? (currentConfig.vol_len || 200) : 200;
    document.getElementById("cfgVolMult").value = isClassicSaved ? (currentConfig.vol_mult || 4.0) : 4.0;
    if (document.getElementById("cfgErTrLen")) document.getElementById("cfgErTrLen").value = (isClassicSaved && currentConfig.er_tr_len !== undefined) ? currentConfig.er_tr_len : 100;
    if (document.getElementById("cfgErBaseMult")) document.getElementById("cfgErBaseMult").value = (isClassicSaved && currentConfig.er_base_mult !== undefined) ? currentConfig.er_base_mult : 1.0;
    if (document.getElementById("cfgErLen")) document.getElementById("cfgErLen").value = (isClassicSaved && currentConfig.er_len !== undefined) ? currentConfig.er_len : 20;
    if (document.getElementById("cfgErChopBuffer")) document.getElementById("cfgErChopBuffer").value = (isClassicSaved && currentConfig.er_chop_buffer !== undefined) ? currentConfig.er_chop_buffer : 0.6;
    document.getElementById("cfgPosMode").value = currentConfig.pos_mode || "Single";
    const gLevMode = (currentConfig.leverage_mode || "manual").toLowerCase();
    if (document.getElementById("cfgLeverageMode")) document.getElementById("cfgLeverageMode").value = gLevMode;
    document.getElementById("cfgLeverage").value = currentConfig.leverage || 15;
    switchGlobalLeverageMode(gLevMode);

    // Margin Mode & Values
    const marginType = currentConfig.margin_type || "pct";
    switchMarginType(marginType);
    document.getElementById("cfgMarginPct").value = currentConfig.margin_pct || 25.0;
    if (document.getElementById("cfgMarginFixed")) {
      document.getElementById("cfgMarginFixed").value = currentConfig.margin_fixed !== undefined ? currentConfig.margin_fixed : 5.0;
    }

    // Single mode inputs
    document.getElementById("cfgTrailAct").value = currentConfig.trail_act_pct || 0.6;
    document.getElementById("cfgTrailCb").value = currentConfig.trail_cb_pct || 0.3;
    document.getElementById("cfgTrailActRoi").value = currentConfig.trail_act_roi !== undefined ? currentConfig.trail_act_roi : 10.0;
    document.getElementById("cfgTrailCbRoi").value = currentConfig.trail_cb_roi !== undefined ? currentConfig.trail_cb_roi : 5.0;
    document.getElementById("cfgTakerFee").value = currentConfig.taker_fee_pct !== undefined ? currentConfig.taker_fee_pct : 0.05;

    // Stepped ROI inputs
    if (document.getElementById("cfgStep1Act")) document.getElementById("cfgStep1Act").value = currentConfig.step1_act_roi !== undefined ? currentConfig.step1_act_roi : 12.0;
    if (document.getElementById("cfgStep1Cb")) document.getElementById("cfgStep1Cb").value = currentConfig.step1_cb_roi !== undefined ? currentConfig.step1_cb_roi : 7.0;
    if (document.getElementById("cfgStep2Act")) document.getElementById("cfgStep2Act").value = currentConfig.step2_act_roi !== undefined ? currentConfig.step2_act_roi : 25.0;
    if (document.getElementById("cfgStep2Cb")) document.getElementById("cfgStep2Cb").value = currentConfig.step2_cb_roi !== undefined ? currentConfig.step2_cb_roi : 5.0;
    if (document.getElementById("cfgStep3Act")) document.getElementById("cfgStep3Act").value = currentConfig.step3_act_roi !== undefined ? currentConfig.step3_act_roi : 50.0;
    if (document.getElementById("cfgStep3Cb")) document.getElementById("cfgStep3Cb").value = currentConfig.step3_cb_roi !== undefined ? currentConfig.step3_cb_roi : 3.5;

    // Hybrid inputs
    if (document.getElementById("cfgHybTpRoi")) document.getElementById("cfgHybTpRoi").value = currentConfig.hyb_tp_roi !== undefined ? currentConfig.hyb_tp_roi : 12.0;
    if (document.getElementById("cfgHybRunnerBeRoi")) document.getElementById("cfgHybRunnerBeRoi").value = currentConfig.hyb_runner_be_roi !== undefined ? currentConfig.hyb_runner_be_roi : 2.0;
    if (document.getElementById("cfgHybRunnerCbRoi")) document.getElementById("cfgHybRunnerCbRoi").value = currentConfig.hyb_runner_cb_roi !== undefined ? currentConfig.hyb_runner_cb_roi : 8.0;

    // TP1 + TP2 + Runner (vstra.txt)
    const gTpBasis = (currentConfig.tp_runner_basis || "roi").toLowerCase();
    if (document.getElementById("cfgTpRunnerBasis")) document.getElementById("cfgTpRunnerBasis").value = gTpBasis;
    switchGlobalTpRunnerBasis(gTpBasis);
    if (document.getElementById("cfgTp1SizePct")) document.getElementById("cfgTp1SizePct").value = currentConfig.tp1_size_pct !== undefined ? currentConfig.tp1_size_pct : 50.0;
    if (document.getElementById("cfgTp2SizePct")) document.getElementById("cfgTp2SizePct").value = currentConfig.tp2_size_pct !== undefined ? currentConfig.tp2_size_pct : 25.0;
    if (document.getElementById("cfgTp1Roi")) document.getElementById("cfgTp1Roi").value = currentConfig.tp1_roi !== undefined ? currentConfig.tp1_roi : 12.0;
    if (document.getElementById("cfgTp2Roi")) document.getElementById("cfgTp2Roi").value = currentConfig.tp2_roi !== undefined ? currentConfig.tp2_roi : 25.0;
    if (document.getElementById("cfgTpBeRoi")) document.getElementById("cfgTpBeRoi").value = currentConfig.tp_be_roi !== undefined ? currentConfig.tp_be_roi : 0.0;
    if (document.getElementById("cfgTp1PxPct")) document.getElementById("cfgTp1PxPct").value = currentConfig.tp1_px_pct !== undefined ? currentConfig.tp1_px_pct : 1.0;
    if (document.getElementById("cfgTp2PxPct")) document.getElementById("cfgTp2PxPct").value = currentConfig.tp2_px_pct !== undefined ? currentConfig.tp2_px_pct : 2.0;
    if (document.getElementById("cfgTpBePxPct")) document.getElementById("cfgTpBePxPct").value = currentConfig.tp_be_px_pct !== undefined ? currentConfig.tp_be_px_pct : 0.0;
    if (document.getElementById("cfgBeSlippagePct")) document.getElementById("cfgBeSlippagePct").value = currentConfig.be_slippage_pct !== undefined ? currentConfig.be_slippage_pct : 0.05;
    if (document.getElementById("chkBeCoverFee")) document.getElementById("chkBeCoverFee").checked = currentConfig.be_cover_fee !== undefined ? !!currentConfig.be_cover_fee : true;
    if (document.getElementById("cfgSrShiftMode")) document.getElementById("cfgSrShiftMode").value = currentConfig.sr_shift_mode || "prior";
    if (document.getElementById("cfgSrSlBufferPct")) document.getElementById("cfgSrSlBufferPct").value = currentConfig.sr_sl_buffer_pct !== undefined ? currentConfig.sr_sl_buffer_pct : 0.0;
    if (document.getElementById("cfgSrFlipCooldownMin")) document.getElementById("cfgSrFlipCooldownMin").value = currentConfig.sr_flip_cooldown_min !== undefined ? currentConfig.sr_flip_cooldown_min : 3.0;
    if (document.getElementById("cfgAtrSlMult")) document.getElementById("cfgAtrSlMult").value = currentConfig.atr_sl_mult !== undefined ? currentConfig.atr_sl_mult : 1.2;
    if (document.getElementById("cfgAtrActMult")) document.getElementById("cfgAtrActMult").value = currentConfig.atr_act_mult !== undefined ? currentConfig.atr_act_mult : 1.5;
    if (document.getElementById("cfgAtrCbMult")) document.getElementById("cfgAtrCbMult").value = currentConfig.atr_cb_mult !== undefined ? currentConfig.atr_cb_mult : 0.6;
    if (document.getElementById("cfgAtrMaxHoldBars")) document.getElementById("cfgAtrMaxHoldBars").value = currentConfig.atr_max_hold_bars !== undefined ? currentConfig.atr_max_hold_bars : 120;
    if (document.getElementById("chkAtrMlEnabled")) document.getElementById("chkAtrMlEnabled").checked = currentConfig.atr_ml_enabled !== undefined ? !!currentConfig.atr_ml_enabled : true;
    if (document.getElementById("cfgAtrMlTopPct")) document.getElementById("cfgAtrMlTopPct").value = currentConfig.atr_ml_top_pct !== undefined ? currentConfig.atr_ml_top_pct : 30.0;

    // Common SL & Global Session Max Loss Guard
    document.getElementById("cfgEmergencySl").value = currentConfig.emergency_sl_pct || 0.0;
    if (document.getElementById("cfgMaxSessionLossUsd")) {
      document.getElementById("cfgMaxSessionLossUsd").value = currentConfig.max_session_loss_usd !== undefined ? currentConfig.max_session_loss_usd : 0.0;
    }

    // Funding Fee Protection
    const chkFunding = document.getElementById("chkFundingProtect");
    if (chkFunding) {
      chkFunding.checked = currentConfig.funding_protect_enabled !== undefined ? !!currentConfig.funding_protect_enabled : true;
    }
    const cfgFundingThresh = document.getElementById("cfgFundingThreshold");
    if (cfgFundingThresh) {
      cfgFundingThresh.value = currentConfig.funding_rate_threshold !== undefined ? currentConfig.funding_rate_threshold : 0.01;
    }
    const cfgFundingAvoid = document.getElementById("cfgFundingAvoidMin");
    if (cfgFundingAvoid) {
      cfgFundingAvoid.value = currentConfig.funding_avoid_entry_min !== undefined ? currentConfig.funding_avoid_entry_min : 5;
    }
    const cfgFundingClose = document.getElementById("cfgFundingCloseSec");
    if (cfgFundingClose) {
      cfgFundingClose.value = currentConfig.funding_close_sec !== undefined ? currentConfig.funding_close_sec : 25;
    }
    const cfgFundingSettle = document.getElementById("cfgFundingSettleWaitSec");
    if (cfgFundingSettle) {
      cfgFundingSettle.value = currentConfig.funding_settle_wait_sec !== undefined ? currentConfig.funding_settle_wait_sec : 15;
    }
    const chkLiveCut = document.getElementById("chkLiveSrCutLoss");
    if (chkLiveCut) {
      chkLiveCut.checked = currentConfig.live_sr_cut_loss !== undefined ? !!currentConfig.live_sr_cut_loss : true;
    }
    const coinGuardOn = !!currentConfig.coin_guard_enabled;
    const chkCoinGuard = document.getElementById("chkCoinGuardEnabled");
    if (chkCoinGuard) chkCoinGuard.checked = coinGuardOn;
    toggleGlobalCoinGuard(coinGuardOn);
    const cfgCgDd = document.getElementById("cfgCoinGuardMaxDdMult");
    if (cfgCgDd) cfgCgDd.value = currentConfig.coin_guard_max_dd_mult !== undefined ? currentConfig.coin_guard_max_dd_mult : 2.0;
    const cfgCgStreak = document.getElementById("cfgCoinGuardLossStreak");
    if (cfgCgStreak) cfgCgStreak.value = currentConfig.coin_guard_loss_streak !== undefined ? currentConfig.coin_guard_loss_streak : 3;

    const execModeVal = (currentConfig.trail_exec_mode || "market").toLowerCase();
    const selExecMode = document.getElementById("cfgTrailExecMode");
    if (selExecMode) selExecMode.value = execModeVal;
    switchGlobalTrailExecMode(execModeVal);

    const cfgLimTo = document.getElementById("cfgTrailLimitTimeout");
    if (cfgLimTo) {
      cfgLimTo.value = currentConfig.trail_limit_timeout_sec !== undefined ? currentConfig.trail_limit_timeout_sec : 1.5;
    }

    // Per-Coin Overrides & Execution Profile initialization
    coinOverrides = currentConfig.coin_overrides || {};
    let execProfile = (currentConfig.execution_profile || "").toLowerCase();
    if (execProfile !== "global" && execProfile !== "custom") {
      const hasCust = Object.values(coinOverrides).some(ov => ov && ov.custom);
      execProfile = hasCust ? "custom" : "global";
    }
    const selExec = document.getElementById("cfgExecutionProfile");
    if (selExec) selExec.value = execProfile;
    switchExecutionProfile(execProfile);

    // FVG + Adaptive ER Quant fields
    const fvgPreset = (currentConfig.fvg_preset || "scalp_5m").toLowerCase();
    if (document.getElementById("cfgFvgPreset")) document.getElementById("cfgFvgPreset").value = fvgPreset;
    if (fvgPreset !== "custom" && FVG_PRESETS_JS[fvgPreset]) {
      applyFvgPreset(fvgPreset);
    } else {
      if (document.getElementById("cfgFvgInterval")) document.getElementById("cfgFvgInterval").value = currentConfig.interval || "5m";
      if (document.getElementById("cfgFvgErTrLen")) document.getElementById("cfgFvgErTrLen").value = currentConfig.er_tr_len !== undefined ? currentConfig.er_tr_len : 100;
      if (document.getElementById("cfgFvgErBaseMult")) document.getElementById("cfgFvgErBaseMult").value = currentConfig.er_base_mult !== undefined ? currentConfig.er_base_mult : 2.5;
      if (document.getElementById("cfgFvgErLen")) document.getElementById("cfgFvgErLen").value = currentConfig.er_len !== undefined ? currentConfig.er_len : 20;
      if (document.getElementById("cfgFvgErChopBuffer")) document.getElementById("cfgFvgErChopBuffer").value = currentConfig.er_chop_buffer !== undefined ? currentConfig.er_chop_buffer : 0.6;
      if (document.getElementById("cfgFvgGapFilter")) document.getElementById("cfgFvgGapFilter").value = currentConfig.fvg_gap_filter !== undefined ? currentConfig.fvg_gap_filter : 0.5;
      if (document.getElementById("cfgFvgMinStepPct")) document.getElementById("cfgFvgMinStepPct").value = currentConfig.fvg_min_step_pct !== undefined ? currentConfig.fvg_min_step_pct : 2.0;
      if (document.getElementById("cfgFvgRegimeBars")) document.getElementById("cfgFvgRegimeBars").value = currentConfig.fvg_regime_bars !== undefined ? currentConfig.fvg_regime_bars : 36;
      if (document.getElementById("chkFvgAllowRetest")) document.getElementById("chkFvgAllowRetest").checked = currentConfig.fvg_allow_retest !== undefined ? !!currentConfig.fvg_allow_retest : true;
      if (document.getElementById("cfgFvgRetestMaxAge")) document.getElementById("cfgFvgRetestMaxAge").value = currentConfig.fvg_retest_max_age !== undefined ? currentConfig.fvg_retest_max_age : 10;
      applyFvgPreset("custom");
    }
    const fvgSrc = currentConfig.fvg_coin_source || "top_gainers_losers";
    if (document.getElementById("cfgFvgCoinSource")) document.getElementById("cfgFvgCoinSource").value = fvgSrc;
    if (document.getElementById("cfgFvgManualSymbols")) document.getElementById("cfgFvgManualSymbols").value = currentConfig.fvg_manual_symbols || "BTCUSDT,SOLUSDT,ETHUSDT";
    if (document.getElementById("cfgFvgMinVolM")) document.getElementById("cfgFvgMinVolM").value = currentConfig.fvg_min_vol_m !== undefined ? currentConfig.fvg_min_vol_m : 30.0;
    if (document.getElementById("cfgFvgMinChgPct")) document.getElementById("cfgFvgMinChgPct").value = currentConfig.fvg_min_chg_pct !== undefined ? currentConfig.fvg_min_chg_pct : 8.0;
    if (document.getElementById("cfgFvgScanPool")) document.getElementById("cfgFvgScanPool").value = currentConfig.fvg_scan_pool !== undefined ? currentConfig.fvg_scan_pool : 15;
    if (document.getElementById("cfgFvgExcludeSymbols")) document.getElementById("cfgFvgExcludeSymbols").value = currentConfig.fvg_exclude_symbols || "";
    if (document.getElementById("cfgFvgSignalTier")) document.getElementById("cfgFvgSignalTier").value = currentConfig.fvg_signal_tier || "tier_a_combo";
    if (document.getElementById("cfgFvgExitMode")) document.getElementById("cfgFvgExitMode").value = currentConfig.fvg_exit_mode || "sr_reverse";
    if (document.getElementById("cfgFvgMitigateMode")) document.getElementById("cfgFvgMitigateMode").value = currentConfig.fvg_mitigate_mode || "candle_close";
    if (document.getElementById("cfgFvgMaxHoldBars")) document.getElementById("cfgFvgMaxHoldBars").value = currentConfig.fvg_max_hold_bars !== undefined ? currentConfig.fvg_max_hold_bars : 48;
    if (document.getElementById("chkFvgAllowSrInsideOpp")) document.getElementById("chkFvgAllowSrInsideOpp").checked = !!currentConfig.fvg_allow_sr_inside_opp;
    switchFvgCoinSource(fvgSrc);

    // Sync dedicated ATR-Wide + ML form fields (Kartu 5: never pull all_coins/1m/5m from other modes)
    const isAtrSaved = (botMode === "atr_wide_ml");
    const atrCmRaw = isAtrSaved ? (currentConfig.coin_mode || "top_gainers") : "top_gainers";
    const atrCm = atrCmRaw === "all_coins" ? "top_gainers" : atrCmRaw;
    if (document.getElementById("cfgAtrModeInterval")) document.getElementById("cfgAtrModeInterval").value = isAtrSaved ? (currentConfig.interval || "3m") : "3m";
    if (document.getElementById("cfgAtrModeVolLen")) document.getElementById("cfgAtrModeVolLen").value = isAtrSaved ? (currentConfig.vol_len || 200) : 200;
    if (document.getElementById("cfgAtrModeVolMult")) document.getElementById("cfgAtrModeVolMult").value = isAtrSaved ? (currentConfig.vol_mult || 4.0) : 4.0;
    if (document.getElementById("cfgAtrModeManualSymbols")) document.getElementById("cfgAtrModeManualSymbols").value = isAtrSaved ? (currentConfig.symbols || "ETHUSDT, SOLUSDT, ADAUSDT") : "ETHUSDT, SOLUSDT, ADAUSDT";
    if (document.getElementById("cfgAtrModeMaxCoins")) document.getElementById("cfgAtrModeMaxCoins").value = isAtrSaved ? (currentConfig.max_active_coins || 3) : 3;
    if (document.getElementById("cfgAtrModeRescanMin")) document.getElementById("cfgAtrModeRescanMin").value = (isAtrSaved && currentConfig.scanner_rescan_min !== undefined) ? currentConfig.scanner_rescan_min : 60;
    if (document.getElementById("cfgAtrModeSlMult")) document.getElementById("cfgAtrModeSlMult").value = currentConfig.atr_sl_mult !== undefined ? currentConfig.atr_sl_mult : 1.2;
    if (document.getElementById("cfgAtrModeActMult")) document.getElementById("cfgAtrModeActMult").value = currentConfig.atr_act_mult !== undefined ? currentConfig.atr_act_mult : 1.5;
    if (document.getElementById("cfgAtrModeCbMult")) document.getElementById("cfgAtrModeCbMult").value = currentConfig.atr_cb_mult !== undefined ? currentConfig.atr_cb_mult : 0.6;
    if (document.getElementById("cfgAtrModeMaxHold")) document.getElementById("cfgAtrModeMaxHold").value = currentConfig.atr_max_hold_bars !== undefined ? currentConfig.atr_max_hold_bars : 120;
    if (document.getElementById("chkAtrModeMlEnabled")) document.getElementById("chkAtrModeMlEnabled").checked = currentConfig.atr_ml_enabled !== undefined ? !!currentConfig.atr_ml_enabled : true;
    if (document.getElementById("cfgAtrModeMlTopPct")) document.getElementById("cfgAtrModeMlTopPct").value = currentConfig.atr_ml_top_pct !== undefined ? currentConfig.atr_ml_top_pct : 30.0;
    if (document.getElementById("chkAtrModeLiveSrCutLoss")) document.getElementById("chkAtrModeLiveSrCutLoss").checked = !!currentConfig.atr_live_sr_cut_loss;
    if (typeof switchAtrModeCoinSource === "function") switchAtrModeCoinSource(atrCm);

    // Sync dedicated ATR-Scalp Dual-ML + Heatmap form fields (Kartu 6: preserve scalp_* saved config, gate only shared fields)
    const isScalpSaved = (botMode === "atr_scalp_ml");
    const scalpCm = isScalpSaved ? (currentConfig.coin_mode || "all_coins") : "all_coins";
    const setSv = (id, v) => { const el = document.getElementById(id); if (el) el.value = v; };
    setSv("cfgScalpInterval", isScalpSaved ? (currentConfig.interval || "1m") : "1m");
    setSv("cfgScalpVolLen", isScalpSaved ? (currentConfig.vol_len || 100) : 100);
    setSv("cfgScalpVolMult", isScalpSaved ? (currentConfig.vol_mult || 2.0) : 2.0);
    setSv("cfgScalpManualSymbols", isScalpSaved ? (currentConfig.symbols || "ETHUSDT, SOLUSDT, DOGEUSDT, SUIUSDT") : "ETHUSDT, SOLUSDT, DOGEUSDT, SUIUSDT");
    setSv("cfgScalpMaxCoins", isScalpSaved ? (currentConfig.max_active_coins || 3) : 3);
    setSv("cfgScalpRescanMin", (isScalpSaved && currentConfig.scanner_rescan_min !== undefined) ? currentConfig.scanner_rescan_min : 10);
    setSv("cfgScalpTp1SizePct", currentConfig.scalp_tp1_size_pct !== undefined ? currentConfig.scalp_tp1_size_pct : 50);
    setSv("cfgScalpTp1Mult", currentConfig.scalp_tp1_mult !== undefined ? currentConfig.scalp_tp1_mult : 0.80);
    setSv("cfgScalpSlMult", currentConfig.scalp_sl_mult !== undefined ? currentConfig.scalp_sl_mult : 1.25);
    setSv("cfgScalpActMult", currentConfig.scalp_act_mult !== undefined ? currentConfig.scalp_act_mult : 1.30);
    setSv("cfgScalpCbMult", currentConfig.scalp_cb_mult !== undefined ? currentConfig.scalp_cb_mult : 0.50);
    setSv("cfgScalpMaxHold", currentConfig.scalp_max_hold_bars !== undefined ? currentConfig.scalp_max_hold_bars : 120);
    setSv("cfgScalpMinStepBp", currentConfig.scalp_min_step_bp !== undefined ? currentConfig.scalp_min_step_bp : 35);
    setSv("cfgScalpMaxAtrBp", currentConfig.scalp_max_atr_bp !== undefined ? currentConfig.scalp_max_atr_bp : 95);
    setSv("cfgScalpMaxSpreadBp", currentConfig.scalp_max_spread_bp !== undefined ? currentConfig.scalp_max_spread_bp : 9);
    setSv("cfgScalpHmMinRank", currentConfig.scalp_hm_min_rank !== undefined ? currentConfig.scalp_hm_min_rank : 0.35);
    const chkSc = document.getElementById("chkScalpMlEnabled");
    if (chkSc) chkSc.checked = currentConfig.scalp_ml_enabled !== undefined ? !!currentConfig.scalp_ml_enabled : true;
    setSv("cfgScalpMlMinProb", currentConfig.scalp_ml_min_prob !== undefined ? currentConfig.scalp_ml_min_prob : 0.55);
    setSv("cfgScalpMlMinRetBp", currentConfig.scalp_ml_min_ret_bp !== undefined ? currentConfig.scalp_ml_min_ret_bp : 2.0);
    const antiOn = currentConfig.scalp_anti_destroyer !== undefined ? !!currentConfig.scalp_anti_destroyer : false;
    const chkAnti = document.getElementById("chkScalpAntiDestroyer");
    if (chkAnti) chkAnti.checked = antiOn;
    if (typeof toggleScalpAntiDestroyer === "function") toggleScalpAntiDestroyer(antiOn);
    setSv("cfgScalpMaxStepBp", currentConfig.scalp_max_step_bp !== undefined ? currentConfig.scalp_max_step_bp : 130);
    setSv("cfgScalpMaxLossRoiPct", currentConfig.scalp_max_loss_roi_pct !== undefined ? currentConfig.scalp_max_loss_roi_pct : 70);
    setSv("cfgScalpMinCoinPf", currentConfig.scalp_min_coin_pf !== undefined ? currentConfig.scalp_min_coin_pf : 0.95);
    setSv("cfgScalpCoinMaxDdMult", currentConfig.scalp_coin_max_dd_mult !== undefined ? currentConfig.scalp_coin_max_dd_mult : 2.0);
    if (typeof switchScalpCoinSource === "function") switchScalpCoinSource(scalpCm);

    // Sync dedicated Quant ML + DL (Kartu 7: q2_* isolated fields)
    const q2Pre = (currentConfig.q2_preset || "q2_5m_ew").toLowerCase();
    setSv("cfgQ2Preset", q2Pre);
    setSv("cfgQ2Interval", currentConfig.q2_interval || (q2Pre === "q2_1m_dl" ? "1m" : "5m"));
    setSv("cfgQ2VolLen", currentConfig.q2_vol_len !== undefined ? currentConfig.q2_vol_len : 100);
    setSv("cfgQ2VolMult", currentConfig.q2_vol_mult !== undefined ? currentConfig.q2_vol_mult : (q2Pre === "q2_1m_dl" ? 3.8 : 2.0));
    setSv("cfgQ2ErLen", currentConfig.q2_er_len !== undefined ? currentConfig.q2_er_len : 150);
    setSv("cfgQ2ChopBuf", currentConfig.q2_chop_buf !== undefined ? currentConfig.q2_chop_buf : (q2Pre === "q2_1m_dl" ? 0.5 : 0.0));
    if (typeof updateQ2MlArchLabel === "function") updateQ2MlArchLabel(q2Pre === "q2_1m_dl" || !!currentConfig.q2_use_dl);
    const q2Cm = currentConfig.q2_coin_mode || "all_coins";
    setSv("cfgQ2ManualSymbols", currentConfig.q2_manual_symbols || "BTCUSDT,ETHUSDT,SOLUSDT,DOGEUSDT,SUIUSDT,BNBUSDT");
    setSv("cfgQ2MaxCoins", currentConfig.q2_max_active_coins !== undefined ? currentConfig.q2_max_active_coins : 3);
    setSv("cfgQ2RescanMin", currentConfig.q2_scanner_rescan_min !== undefined ? currentConfig.q2_scanner_rescan_min : 10);
    setSv("cfgQ2Tp1SizePct", currentConfig.q2_tp1_size_pct !== undefined ? currentConfig.q2_tp1_size_pct : 50);
    setSv("cfgQ2Tp1Mult", currentConfig.q2_tp1_mult !== undefined ? currentConfig.q2_tp1_mult : 1.30);
    setSv("cfgQ2SlMult", currentConfig.q2_sl_mult !== undefined ? currentConfig.q2_sl_mult : 1.00);
    setSv("cfgQ2ActMult", currentConfig.q2_act_mult !== undefined ? currentConfig.q2_act_mult : 1.50);
    setSv("cfgQ2CbMult", currentConfig.q2_cb_mult !== undefined ? currentConfig.q2_cb_mult : 0.45);
    setSv("cfgQ2MaxHold", currentConfig.q2_max_hold_bars !== undefined ? currentConfig.q2_max_hold_bars : 36);
    setSv("cfgQ2MinStepBp", currentConfig.q2_min_step_bp !== undefined ? currentConfig.q2_min_step_bp : 50);
    setSv("cfgQ2MaxAtrBp", currentConfig.q2_max_atr_bp !== undefined ? currentConfig.q2_max_atr_bp : 150);
    setSv("cfgQ2MaxSpreadBp", currentConfig.q2_max_spread_bp !== undefined ? currentConfig.q2_max_spread_bp : 9);
    setSv("cfgQ2HmMinRank", currentConfig.q2_hm_min_rank !== undefined ? currentConfig.q2_hm_min_rank : 0.35);
    const chkQ2Ml = document.getElementById("chkQ2MlEnabled");
    if (chkQ2Ml) chkQ2Ml.checked = currentConfig.q2_ml_enabled !== undefined ? !!currentConfig.q2_ml_enabled : true;
    setSv("cfgQ2MlMinProb", currentConfig.q2_ml_min_prob !== undefined ? currentConfig.q2_ml_min_prob : 0.55);
    setSv("cfgQ2MlMinRetBp", currentConfig.q2_ml_min_ret_bp !== undefined ? currentConfig.q2_ml_min_ret_bp : 2.0);
    const q2AntiOn = currentConfig.q2_anti_destroyer !== undefined ? !!currentConfig.q2_anti_destroyer : false;
    const chkQ2Anti = document.getElementById("chkQ2AntiDestroyer");
    if (chkQ2Anti) chkQ2Anti.checked = q2AntiOn;
    if (typeof toggleQ2AntiDestroyer === "function") toggleQ2AntiDestroyer(q2AntiOn);
    setSv("cfgQ2MaxStepBp", currentConfig.q2_max_step_bp !== undefined ? currentConfig.q2_max_step_bp : 220);
    setSv("cfgQ2MaxLossRoiPct", currentConfig.q2_max_loss_roi_pct !== undefined ? currentConfig.q2_max_loss_roi_pct : 150);
    setSv("cfgQ2MinCoinPf", currentConfig.q2_min_coin_pf !== undefined ? currentConfig.q2_min_coin_pf : 0.0);
    setSv("cfgQ2CoinMaxDdMult", currentConfig.q2_coin_max_dd_mult !== undefined ? currentConfig.q2_coin_max_dd_mult : 2.0);
    if (typeof switchQ2CoinSource === "function") switchQ2CoinSource(q2Cm);

    // Sync dedicated Quantum 1m HFT (Kartu 8: q1m_* isolated fields)
    const q1mPre = (currentConfig.q1m_preset || "q1m_champ3").toLowerCase();
    setSv("cfgQ1mPreset", q1mPre);
    const q1mCm = currentConfig.q1m_coin_mode || "top_gainers";
    setSv("cfgQ1mManualSymbols", currentConfig.q1m_manual_symbols || "BTCUSDT,ETHUSDT,SOLUSDT,DOGEUSDT,SUIUSDT,BNBUSDT");
    setSv("cfgQ1mMaxCoins", currentConfig.q1m_max_active_coins !== undefined ? currentConfig.q1m_max_active_coins : 8);
    setSv("cfgQ1mRescanMin", currentConfig.q1m_scanner_rescan_min !== undefined ? currentConfig.q1m_scanner_rescan_min : 10);
    const chkQ1mCap = document.getElementById("chkQ1mCapvpEnabled");
    if (chkQ1mCap) chkQ1mCap.checked = currentConfig.q1m_capvp_enabled !== undefined ? !!currentConfig.q1m_capvp_enabled : true;
    setSv("cfgQ1mSlCooldownMin", currentConfig.q1m_sl_cooldown_min !== undefined ? currentConfig.q1m_sl_cooldown_min : 30);
    setSv("cfgQ1mMinAtrBp", currentConfig.q1m_min_atr_bp !== undefined ? currentConfig.q1m_min_atr_bp : 60);
    setSv("cfgQ1mLongMinSlope", currentConfig.q1m_long_min_slope !== undefined ? currentConfig.q1m_long_min_slope : 2.0);
    setSv("cfgQ1mLongMinD15", currentConfig.q1m_long_min_d15 !== undefined ? currentConfig.q1m_long_min_d15 : 0.15);
    setSv("cfgQ1mLongMaxVw240Atr", currentConfig.q1m_long_max_vw240_atr !== undefined ? currentConfig.q1m_long_max_vw240_atr : 5.0);
    setSv("cfgQ1mLongSlMult", currentConfig.q1m_long_sl_mult !== undefined ? currentConfig.q1m_long_sl_mult : 2.8);
    setSv("cfgQ1mLongActMult", currentConfig.q1m_long_act_mult !== undefined ? currentConfig.q1m_long_act_mult : 3.8);
    setSv("cfgQ1mLongCbMult", currentConfig.q1m_long_cb_mult !== undefined ? currentConfig.q1m_long_cb_mult : 1.4);
    setSv("cfgQ1mLongMaxHold", currentConfig.q1m_long_max_hold_bars !== undefined ? currentConfig.q1m_long_max_hold_bars : 240);
    const q1mShortOn = currentConfig.q1m_short_enabled !== undefined ? !!currentConfig.q1m_short_enabled : true;
    const chkQ1mShort = document.getElementById("chkQ1mShortEnabled");
    if (chkQ1mShort) chkQ1mShort.checked = q1mShortOn;
    if (typeof toggleQ1mShort === "function") toggleQ1mShort(q1mShortOn);
    setSv("cfgQ1mShortMinEr60", currentConfig.q1m_short_min_er60 !== undefined ? currentConfig.q1m_short_min_er60 : 0.35);
    setSv("cfgQ1mShortMinSlope", currentConfig.q1m_short_min_slope !== undefined ? currentConfig.q1m_short_min_slope : 2.5);
    setSv("cfgQ1mShortMaxD15", currentConfig.q1m_short_max_d15 !== undefined ? currentConfig.q1m_short_max_d15 : -0.25);
    setSv("cfgQ1mShortSlMult", currentConfig.q1m_short_sl_mult !== undefined ? currentConfig.q1m_short_sl_mult : 2.0);
    setSv("cfgQ1mShortActMult", currentConfig.q1m_short_act_mult !== undefined ? currentConfig.q1m_short_act_mult : 2.2);
    setSv("cfgQ1mShortCbMult", currentConfig.q1m_short_cb_mult !== undefined ? currentConfig.q1m_short_cb_mult : 0.9);
    setSv("cfgQ1mShortMaxHold", currentConfig.q1m_short_max_hold_bars !== undefined ? currentConfig.q1m_short_max_hold_bars : 90);
    if (typeof switchQ1mCoinSource === "function") switchQ1mCoinSource(q1mCm);

    switchBotMode(botMode);

    // Arbitrage Settings (Default Champion: Cross-Pair Mixed-Quote Rolling OLS)
    const appMode = (currentConfig.app_mode || "trade").toLowerCase();
    const arbPreset = (currentConfig.arb_preset || "statarb_vip0_champ").toLowerCase();
    const arbStrategy = (currentConfig.arb_strategy || "cross_pair_ols").toLowerCase();
    if (document.getElementById("cfgArbPreset")) document.getElementById("cfgArbPreset").value = arbPreset;
    if (document.getElementById("cfgArbStrategy")) document.getElementById("cfgArbStrategy").value = arbStrategy;
    if (document.getElementById("cfgArbStatPairs")) document.getElementById("cfgArbStatPairs").value = currentConfig.arb_stat_pairs || "DOGEUSDC/1000SHIBUSDT, BTCUSDC/ETHUSDT, BNBUSDC/ETHUSDT";
    if (document.getElementById("cfgArbOlsTf")) document.getElementById("cfgArbOlsTf").value = currentConfig.arb_ols_tf || "15m";
    if (document.getElementById("cfgArbOlsBars")) document.getElementById("cfgArbOlsBars").value = currentConfig.arb_ols_bars !== undefined ? currentConfig.arb_ols_bars : 48;
    if (document.getElementById("cfgArbEntryZ")) document.getElementById("cfgArbEntryZ").value = currentConfig.arb_entry_z !== undefined ? currentConfig.arb_entry_z : 2.0;
    if (document.getElementById("cfgArbExitZ")) document.getElementById("cfgArbExitZ").value = currentConfig.arb_exit_z !== undefined ? currentConfig.arb_exit_z : 0.25;
    if (document.getElementById("cfgArbMinCorr")) document.getElementById("cfgArbMinCorr").value = currentConfig.arb_min_corr !== undefined ? currentConfig.arb_min_corr : 0.70;

    if (typeof setHelpTip === "function") {
      const pObj = (typeof resolveArbPresetForEnv === "function")
        ? resolveArbPresetForEnv(arbPreset, activeEnv)
        : ((typeof ARB_PRESETS_JS !== "undefined" && ARB_PRESETS_JS[arbPreset]) ? ARB_PRESETS_JS[arbPreset] : null);
      setHelpTip(
        "tipArbPreset",
        pObj
          ? pObj.desc
          : "Pilih preset (*) untuk mengisi parameter Arbitrage rekomendasi VIP 0, atau pilih Custom untuk atur manual."
      );
    }
    if (document.getElementById("cfgArbCoinSource")) document.getElementById("cfgArbCoinSource").value = currentConfig.arb_coin_source || "manual";
    if (document.getElementById("cfgArbCoins")) document.getElementById("cfgArbCoins").value = currentConfig.arb_coins || "NEAR, 1000SHIB";
    if (document.getElementById("cfgArbScanLimit")) document.getElementById("cfgArbScanLimit").value = currentConfig.arb_scan_limit !== undefined ? currentConfig.arb_scan_limit : 12;
    if (document.getElementById("cfgArbMaxActivePairs")) document.getElementById("cfgArbMaxActivePairs").value = currentConfig.arb_max_active_pairs !== undefined ? currentConfig.arb_max_active_pairs : 2;
    if (document.getElementById("cfgArbWindowSec")) document.getElementById("cfgArbWindowSec").value = currentConfig.arb_window_sec !== undefined ? currentConfig.arb_window_sec : 90.0;
    if (document.getElementById("cfgArbMinSamples")) document.getElementById("cfgArbMinSamples").value = currentConfig.arb_min_samples !== undefined ? currentConfig.arb_min_samples : 20;
    if (document.getElementById("cfgArbEntryDevBps")) document.getElementById("cfgArbEntryDevBps").value = currentConfig.arb_entry_dev_bps !== undefined ? currentConfig.arb_entry_dev_bps : 5.0;
    if (document.getElementById("cfgArbExitDevBps")) document.getElementById("cfgArbExitDevBps").value = currentConfig.arb_exit_dev_bps !== undefined ? currentConfig.arb_exit_dev_bps : 0.5;
    if (document.getElementById("cfgArbEstFeeBps")) document.getElementById("cfgArbEstFeeBps").value = currentConfig.arb_est_fee_bps !== undefined ? currentConfig.arb_est_fee_bps : 4.5;
    if (document.getElementById("cfgArbMinNetBps")) document.getElementById("cfgArbMinNetBps").value = currentConfig.arb_min_net_bps !== undefined ? currentConfig.arb_min_net_bps : 4.0;
    if (document.getElementById("chkArbAllowShortUsdc")) document.getElementById("chkArbAllowShortUsdc").checked = currentConfig.arb_allow_short_usdc !== undefined ? !!currentConfig.arb_allow_short_usdc : true;
    if (document.getElementById("cfgArbExecMode")) document.getElementById("cfgArbExecMode").value = currentConfig.arb_exec_mode || "dual_maker";
    if (document.getElementById("cfgArbMakerTimeoutMs")) document.getElementById("cfgArbMakerTimeoutMs").value = currentConfig.arb_maker_timeout_ms !== undefined ? currentConfig.arb_maker_timeout_ms : 800;
    if (document.getElementById("cfgArbExitExecMode")) document.getElementById("cfgArbExitExecMode").value = currentConfig.arb_exit_exec_mode || "maker_both_fallback";
    if (document.getElementById("cfgArbExitMakerTimeoutMs")) document.getElementById("cfgArbExitMakerTimeoutMs").value = currentConfig.arb_exit_maker_timeout_ms !== undefined ? currentConfig.arb_exit_maker_timeout_ms : 1200;
    if (document.getElementById("cfgArbTrailActBps")) document.getElementById("cfgArbTrailActBps").value = currentConfig.arb_trail_act_bps !== undefined ? currentConfig.arb_trail_act_bps : 0.0;
    if (document.getElementById("cfgArbTrailCbBps")) document.getElementById("cfgArbTrailCbBps").value = currentConfig.arb_trail_cb_bps !== undefined ? currentConfig.arb_trail_cb_bps : 2.0;
    if (document.getElementById("cfgArbTpBps")) document.getElementById("cfgArbTpBps").value = currentConfig.arb_tp_bps !== undefined ? currentConfig.arb_tp_bps : 0.0;
    if (document.getElementById("cfgArbMaxHoldSec")) document.getElementById("cfgArbMaxHoldSec").value = currentConfig.arb_max_hold_sec !== undefined ? currentConfig.arb_max_hold_sec : 28800.0;
    if (document.getElementById("cfgArbSlBps")) document.getElementById("cfgArbSlBps").value = currentConfig.arb_sl_bps !== undefined ? currentConfig.arb_sl_bps : 150.0;
    if (document.getElementById("cfgArbCooldownSec")) document.getElementById("cfgArbCooldownSec").value = currentConfig.arb_cooldown_sec !== undefined ? currentConfig.arb_cooldown_sec : 15.0;
    if (typeof switchArbStrategy === "function") switchArbStrategy(arbStrategy);
    if (typeof switchAppMode === "function") switchAppMode(appMode);

    switchSettingsTab("global");
    renderCoinCards();
    refreshHubSummary();
    openSettingsView("hub");

    settingsBackdrop.classList.add("open");
  } catch (err) {
    showToast("Gagal membuka pengaturan: " + err.message, "error");
  }
}

function closeSettings(e) {
  if (e && e.target !== settingsBackdrop) return;
  if (typeof closeHelpTip === "function") closeHelpTip(false);
  settingsBackdrop.classList.remove("open");
}

function toggleFieldVisibility(fieldId, btn) {
  const input = document.getElementById(fieldId);
  if (!input) return;
  if (input.type === "password") {
    input.type = "text";
    btn.textContent = "Sembunyi";
  } else {
    input.type = "password";
    btn.textContent = "Lihat";
  }
}

async function saveSettingsForm() {
  const view = currentSettingsView || "hub";
  if (view === "hub") {
    closeSettings();
    return;
  }

  // View API: simpan kredensial & env saja tanpa menyentuh konfigurasi strategi/mode
  if (view === "api") {
    const curKeyInput = document.getElementById("cfgApiKey");
    const curSecretInput = document.getElementById("cfgApiSecret");
    if (curKeyInput && curSecretInput) {
      currentConfig[activeEnv + "_api_key"] = curKeyInput.value.trim();
      currentConfig[activeEnv + "_api_secret"] = curSecretInput.value.trim();
    }
    const tradingEnv = document.querySelector('input[name="cfgTradingEnv"]:checked')?.value || activeEnv;
    const apiPayload = {
      trading_env: tradingEnv,
      demo_api_key: currentConfig.demo_api_key || "",
      demo_api_secret: currentConfig.demo_api_secret || "",
      live_api_key: currentConfig.live_api_key || "",
      live_api_secret: currentConfig.live_api_secret || "",
    };
    try {
      const res = await fetchWithTimeout("/api/config", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(apiPayload),
      }, 8000);
      const result = await res.json();
      if (result.success) {
        currentConfig = { ...currentConfig, ...apiPayload };
        refreshHubSummary();
        openSettingsView("hub");
        showToast("Kredensial API & lingkungan berhasil disimpan", "success");
        fetchStatus();
      } else {
        showToast(result.message || "Gagal menyimpan API", "error");
      }
    } catch (err) {
      showToast("Error menyimpan kredensial (timeout / jaringan)", "error");
    }
    return;
  }

  if (isBotActivelyRunning() && view !== activeSavedMode) {
    showToast("Hentikan bot terlebih dahulu sebelum berganti mode.", "error");
    return;
  }

  const tradingEnv = currentConfig.trading_env || activeEnv || "demo";
  let trailStrategy = document.getElementById("cfgTrailStrategy")?.value || "classic";
  let trailModeType = "price";
  if (trailStrategy === "single_roi") {
    trailStrategy = "single";
    trailModeType = "roi";
  } else if (trailStrategy === "classic") {
    trailModeType = "price";
  } else if (trailStrategy === "tp_runner") {
    trailModeType = document.getElementById("cfgTpRunnerBasis")?.value || "roi";
  } else {
    trailModeType = "roi";
  }

  const activeSymbols = getActiveSymbolsList();
  const symbolsVal = activeSymbols.length > 0 ? activeSymbols.join(", ") : (document.getElementById("cfgSymbols")?.value.trim() || "BTCUSDT");
  const symInput = document.getElementById("cfgSymbols");
  if (symInput) symInput.value = symbolsVal;

  const isViewCustom = (view === "volstep_custom");
  const isViewFvg = (view === "fvg_er");
  const isViewAtr = (view === "atr_wide_ml");
  const isViewScalp = (view === "atr_scalp_ml");
  const isViewQ2 = (view === "quant_ml_v2");
  const isViewQ1m = (view === "quantum_1m_hft");
  const isViewArb = (view === "arbitrage");
  const execProfile = isViewCustom ? "custom" : "global";
  const finalCoinMode = document.getElementById("cfgCoinMode") ? document.getElementById("cfgCoinMode").value : "manual";
  const botMode = isViewFvg ? "fvg_er_quant" : (isViewAtr ? "atr_wide_ml" : (isViewScalp ? "atr_scalp_ml" : (isViewQ2 ? "quant_ml_v2" : (isViewQ1m ? "quantum_1m_hft" : "classic_volstep"))));
  const isFvgEr = isViewFvg;

  const fullTradePayload = {
    app_mode: "trade",
    bot_mode: botMode,
    execution_profile: execProfile,
    trading_env: tradingEnv,
    demo_api_key: currentConfig.demo_api_key || "",
    demo_api_secret: currentConfig.demo_api_secret || "",
    live_api_key: currentConfig.live_api_key || "",
    live_api_secret: currentConfig.live_api_secret || "",
    trail_strategy: isFvgEr ? "fvg_er_quant" : (isViewAtr ? "atr_wide" : (isViewScalp ? "atr_scalp" : (isViewQ2 ? "quant_v2" : (isViewQ1m ? "quantum_1m" : trailStrategy)))),
    trail_mode_type: trailModeType,
    coin_mode: isFvgEr
      ? (document.getElementById("cfgFvgCoinSource")?.value || "top_gainers_losers")
      : (isViewAtr
          ? (document.getElementById("cfgAtrModeCoinMode")?.value || "top_gainers")
          : (isViewScalp ? (document.getElementById("cfgScalpCoinMode")?.value || "all_coins") : finalCoinMode)),
    max_active_coins: parseInt(
      (isViewAtr
        ? document.getElementById("cfgAtrModeMaxCoins")?.value
        : (isViewScalp ? document.getElementById("cfgScalpMaxCoins")?.value : document.getElementById("cfgMaxActiveCoins")?.value)),
      10
    ) || ((isViewAtr || isViewScalp) ? 3 : 2),
    scanner_rescan_min: (() => {
      const rawV = isViewAtr
        ? document.getElementById("cfgAtrModeRescanMin")?.value
        : (isViewScalp ? document.getElementById("cfgScalpRescanMin")?.value : document.getElementById("cfgScannerRescanMin")?.value);
      const v = parseFloat(rawV);
      return Number.isNaN(v) ? (isViewAtr ? 60 : 10) : Math.max(0, v);
    })(),
    symbols: isViewAtr
      ? (document.getElementById("cfgAtrModeManualSymbols")?.value.trim() || symbolsVal)
      : (isViewScalp ? (document.getElementById("cfgScalpManualSymbols")?.value.trim() || symbolsVal) : symbolsVal),
    interval: isFvgEr
      ? (document.getElementById("cfgFvgInterval")?.value || "5m")
      : (isViewAtr
          ? (document.getElementById("cfgAtrModeInterval")?.value || "3m")
          : (isViewScalp ? (document.getElementById("cfgScalpInterval")?.value || "1m") : document.getElementById("cfgInterval").value)),
    ind_type: isFvgEr
      ? "adaptive_er"
      : ((isViewAtr || isViewScalp) ? "anchor_atr" : (document.getElementById("cfgIndType") ? document.getElementById("cfgIndType").value : "anchor_stdev")),
    line_mode: (isFvgEr || isViewAtr || isViewScalp) ? "Anchor" : (document.getElementById("cfgLineMode") ? document.getElementById("cfgLineMode").value : "Anchor"),
    vol_type: isFvgEr ? "ER" : ((isViewAtr || isViewScalp) ? "ATR" : (document.getElementById("cfgVolType") ? document.getElementById("cfgVolType").value : "Stdev")),
    vol_len: parseInt((isViewAtr ? document.getElementById("cfgAtrModeVolLen")?.value : (isViewScalp ? document.getElementById("cfgScalpVolLen")?.value : document.getElementById("cfgVolLen")?.value)), 10) || (isViewScalp ? 100 : 200),
    vol_mult: parseFloat((isViewAtr ? document.getElementById("cfgAtrModeVolMult")?.value : (isViewScalp ? document.getElementById("cfgScalpVolMult")?.value : document.getElementById("cfgVolMult")?.value))) || (isViewScalp ? 2.0 : 4.0),
    er_tr_len: parseInt(isFvgEr ? document.getElementById("cfgFvgErTrLen")?.value : document.getElementById("cfgErTrLen")?.value, 10) || 100,
    er_base_mult: parseFloat(isFvgEr ? document.getElementById("cfgFvgErBaseMult")?.value : document.getElementById("cfgErBaseMult")?.value) || 1.0,
    er_len: parseInt(isFvgEr ? document.getElementById("cfgFvgErLen")?.value : document.getElementById("cfgErLen")?.value, 10) || 20,
    er_chop_buffer: parseFloat(isFvgEr ? document.getElementById("cfgFvgErChopBuffer")?.value : document.getElementById("cfgErChopBuffer")?.value) || 0.6,
    pos_mode: document.getElementById("cfgPosMode").value,
    leverage_mode: document.getElementById("cfgLeverageMode")?.value || "manual",
    leverage: parseInt(document.getElementById("cfgLeverage").value, 10) || 15,
    margin_type: document.getElementById("cfgMarginType") ? document.getElementById("cfgMarginType").value : "pct",
    margin_pct: parseFloat(document.getElementById("cfgMarginPct").value) || 25.0,
    margin_fixed: parseFloat(document.getElementById("cfgMarginFixed")?.value) || 5.0,
    trail_act_pct: parseFloat(document.getElementById("cfgTrailAct").value) || 0.6,
    trail_cb_pct: parseFloat(document.getElementById("cfgTrailCb").value) || 0.3,
    trail_act_roi: parseFloat(document.getElementById("cfgTrailActRoi").value) || 10.0,
    trail_cb_roi: parseFloat(document.getElementById("cfgTrailCbRoi").value) || 5.0,
    taker_fee_pct: parseFloat(document.getElementById("cfgTakerFee").value) || 0.05,
    step1_act_roi: parseFloat(document.getElementById("cfgStep1Act")?.value) || 12.0,
    step1_cb_roi: parseFloat(document.getElementById("cfgStep1Cb")?.value) || 7.0,
    step2_act_roi: parseFloat(document.getElementById("cfgStep2Act")?.value) || 25.0,
    step2_cb_roi: parseFloat(document.getElementById("cfgStep2Cb")?.value) || 5.0,
    step3_act_roi: parseFloat(document.getElementById("cfgStep3Act")?.value) || 50.0,
    step3_cb_roi: parseFloat(document.getElementById("cfgStep3Cb")?.value) || 3.5,
    hyb_tp_roi: parseFloat(document.getElementById("cfgHybTpRoi")?.value) || 12.0,
    hyb_runner_be_roi: parseFloat(document.getElementById("cfgHybRunnerBeRoi")?.value) || 2.0,
    hyb_runner_cb_roi: parseFloat(document.getElementById("cfgHybRunnerCbRoi")?.value) || 8.0,
    tp_runner_basis: document.getElementById("cfgTpRunnerBasis")?.value || "roi",
    tp1_size_pct: parseFloat(document.getElementById("cfgTp1SizePct")?.value) || 50.0,
    tp2_size_pct: (() => {
      const v = parseFloat(document.getElementById("cfgTp2SizePct")?.value);
      return Number.isNaN(v) ? 25.0 : Math.max(0, v);
    })(),
    tp1_roi: parseFloat(document.getElementById("cfgTp1Roi")?.value) || 12.0,
    tp2_roi: parseFloat(document.getElementById("cfgTp2Roi")?.value) || 25.0,
    tp_be_roi: (() => {
      const v = parseFloat(document.getElementById("cfgTpBeRoi")?.value);
      return Number.isNaN(v) ? 0.0 : v;
    })(),
    tp1_px_pct: parseFloat(document.getElementById("cfgTp1PxPct")?.value) || 1.0,
    tp2_px_pct: parseFloat(document.getElementById("cfgTp2PxPct")?.value) || 2.0,
    tp_be_px_pct: (() => {
      const v = parseFloat(document.getElementById("cfgTpBePxPct")?.value);
      return Number.isNaN(v) ? 0.0 : v;
    })(),
    be_cover_fee: document.getElementById("chkBeCoverFee") ? document.getElementById("chkBeCoverFee").checked : true,
    be_slippage_pct: (() => {
      const v = parseFloat(document.getElementById("cfgBeSlippagePct")?.value);
      return Number.isNaN(v) ? 0.05 : Math.max(0, v);
    })(),
    sr_shift_mode: document.getElementById("cfgSrShiftMode")?.value || "prior",
    sr_sl_buffer_pct: (() => {
      const v = parseFloat(document.getElementById("cfgSrSlBufferPct")?.value);
      return Number.isNaN(v) ? 0.0 : Math.max(0, v);
    })(),
    sr_flip_cooldown_min: (() => {
      const v = parseFloat(document.getElementById("cfgSrFlipCooldownMin")?.value);
      return Number.isNaN(v) ? 3.0 : Math.max(0, v);
    })(),
    atr_sl_mult: (() => {
      const el = isViewAtr ? document.getElementById("cfgAtrModeSlMult") : document.getElementById("cfgAtrSlMult");
      const v = parseFloat(el?.value);
      return Number.isNaN(v) ? 1.2 : Math.max(0, v);
    })(),
    atr_act_mult: (() => {
      const el = isViewAtr ? document.getElementById("cfgAtrModeActMult") : document.getElementById("cfgAtrActMult");
      const v = parseFloat(el?.value);
      return Number.isNaN(v) ? 1.5 : Math.max(0, v);
    })(),
    atr_cb_mult: (() => {
      const el = isViewAtr ? document.getElementById("cfgAtrModeCbMult") : document.getElementById("cfgAtrCbMult");
      const v = parseFloat(el?.value);
      return Number.isNaN(v) ? 0.6 : Math.max(0, v);
    })(),
    atr_max_hold_bars: (() => {
      const el = isViewAtr ? document.getElementById("cfgAtrModeMaxHold") : document.getElementById("cfgAtrMaxHoldBars");
      const v = parseInt(el?.value, 10);
      return Number.isNaN(v) ? 120 : Math.max(0, v);
    })(),
    atr_ml_enabled: isViewAtr
      ? (document.getElementById("chkAtrModeMlEnabled") ? document.getElementById("chkAtrModeMlEnabled").checked : true)
      : (document.getElementById("chkAtrMlEnabled") ? document.getElementById("chkAtrMlEnabled").checked : true),
    atr_ml_top_pct: (() => {
      const el = isViewAtr ? document.getElementById("cfgAtrModeMlTopPct") : document.getElementById("cfgAtrMlTopPct");
      const v = parseFloat(el?.value);
      return Number.isNaN(v) ? 30.0 : Math.min(95, Math.max(5, v));
    })(),
    atr_live_sr_cut_loss: document.getElementById("chkAtrModeLiveSrCutLoss") ? document.getElementById("chkAtrModeLiveSrCutLoss").checked : false,
    emergency_sl_pct: parseFloat(document.getElementById("cfgEmergencySl").value) || 0.0,
    max_session_loss_usd: (() => {
      const v = parseFloat(document.getElementById("cfgMaxSessionLossUsd")?.value);
      return Number.isNaN(v) ? 0.0 : Math.abs(v);
    })(),
    funding_protect_enabled: document.getElementById("chkFundingProtect") ? document.getElementById("chkFundingProtect").checked : true,
    funding_rate_threshold: parseFloat(document.getElementById("cfgFundingThreshold")?.value) || 0.01,
    funding_avoid_entry_min: parseInt(document.getElementById("cfgFundingAvoidMin")?.value, 10) || 5,
    funding_close_sec: parseInt(document.getElementById("cfgFundingCloseSec")?.value, 10) || 25,
    funding_settle_wait_sec: parseInt(document.getElementById("cfgFundingSettleWaitSec")?.value, 10) || 15,
    live_sr_cut_loss: document.getElementById("chkLiveSrCutLoss") ? document.getElementById("chkLiveSrCutLoss").checked : true,
    coin_guard_enabled: document.getElementById("chkCoinGuardEnabled") ? document.getElementById("chkCoinGuardEnabled").checked : false,
    coin_guard_max_dd_mult: (() => {
      const v = parseFloat(document.getElementById("cfgCoinGuardMaxDdMult")?.value);
      return Number.isNaN(v) ? 2.0 : Math.max(0, v);
    })(),
    coin_guard_loss_streak: (() => {
      const v = parseInt(document.getElementById("cfgCoinGuardLossStreak")?.value, 10);
      return Number.isNaN(v) ? 3 : Math.max(0, v);
    })(),
    trail_exec_mode: document.getElementById("cfgTrailExecMode")?.value || "market",
    trail_limit_timeout_sec: (() => {
      const v = parseFloat(document.getElementById("cfgTrailLimitTimeout")?.value);
      return Number.isNaN(v) ? 1.5 : Math.max(0, v);
    })(),
    scalp_tp1_size_pct: parseFloat(document.getElementById("cfgScalpTp1SizePct")?.value) || 50.0,
    scalp_tp1_mult: parseFloat(document.getElementById("cfgScalpTp1Mult")?.value) || 0.80,
    scalp_sl_mult: parseFloat(document.getElementById("cfgScalpSlMult")?.value) || 1.25,
    scalp_act_mult: parseFloat(document.getElementById("cfgScalpActMult")?.value) || 1.30,
    scalp_cb_mult: parseFloat(document.getElementById("cfgScalpCbMult")?.value) || 0.50,
    scalp_max_hold_bars: (() => {
      const v = parseInt(document.getElementById("cfgScalpMaxHold")?.value, 10);
      return Number.isNaN(v) ? 120 : Math.max(0, v);
    })(),
    scalp_min_step_bp: (() => {
      const v = parseFloat(document.getElementById("cfgScalpMinStepBp")?.value);
      return Number.isNaN(v) ? 35.0 : Math.max(0, v);
    })(),
    scalp_max_atr_bp: parseFloat(document.getElementById("cfgScalpMaxAtrBp")?.value) || 95.0,
    scalp_max_spread_bp: parseFloat(document.getElementById("cfgScalpMaxSpreadBp")?.value) || 9.0,
    scalp_hm_min_rank: (() => {
      const v = parseFloat(document.getElementById("cfgScalpHmMinRank")?.value);
      return Number.isNaN(v) ? 0.35 : Math.min(1.0, Math.max(0.0, v));
    })(),
    scalp_ml_enabled: document.getElementById("chkScalpMlEnabled") ? document.getElementById("chkScalpMlEnabled").checked : true,
    scalp_ml_min_prob: (() => {
      const v = parseFloat(document.getElementById("cfgScalpMlMinProb")?.value);
      return Number.isNaN(v) ? 0.55 : Math.min(0.95, Math.max(0.30, v));
    })(),
    scalp_ml_min_ret_bp: (() => {
      const v = parseFloat(document.getElementById("cfgScalpMlMinRetBp")?.value);
      return Number.isNaN(v) ? 2.0 : v;
    })(),
    scalp_anti_destroyer: document.getElementById("chkScalpAntiDestroyer") ? document.getElementById("chkScalpAntiDestroyer").checked : false,
    scalp_max_step_bp: (() => {
      const v = parseFloat(document.getElementById("cfgScalpMaxStepBp")?.value);
      return Number.isNaN(v) ? 130.0 : Math.max(0, v);
    })(),
    scalp_max_loss_roi_pct: (() => {
      const v = parseFloat(document.getElementById("cfgScalpMaxLossRoiPct")?.value);
      return Number.isNaN(v) ? 70.0 : Math.max(0, v);
    })(),
    scalp_min_coin_pf: (() => {
      const v = parseFloat(document.getElementById("cfgScalpMinCoinPf")?.value);
      return Number.isNaN(v) ? 0.95 : Math.max(0, v);
    })(),
    scalp_coin_max_dd_mult: (() => {
      const v = parseFloat(document.getElementById("cfgScalpCoinMaxDdMult")?.value);
      return Number.isNaN(v) ? 2.0 : Math.max(0, v);
    })(),
    scalp_scan_all_coins: (document.getElementById("cfgScalpCoinMode")?.value || "all_coins") === "all_coins",
    q2_preset: document.getElementById("cfgQ2Preset")?.value || "q2_5m_ew",
    q2_interval: document.getElementById("cfgQ2Interval")?.value || "5m",
    q2_vol_len: parseInt(document.getElementById("cfgQ2VolLen")?.value, 10) || 100,
    q2_vol_mult: parseFloat(document.getElementById("cfgQ2VolMult")?.value) || 2.0,
    q2_er_len: parseInt(document.getElementById("cfgQ2ErLen")?.value, 10) || 150,
    q2_chop_buf: (() => {
      const v = parseFloat(document.getElementById("cfgQ2ChopBuf")?.value);
      return Number.isNaN(v) ? 0.0 : Math.max(0, v);
    })(),
    q2_use_dl: (() => {
      const pre = (document.getElementById("cfgQ2Preset")?.value || "q2_5m_ew").toLowerCase();
      if (pre === "q2_1m_dl") return true;
      if (pre === "custom") return (document.getElementById("cfgQ2Interval")?.value || "5m").toLowerCase() === "1m";
      return false;
    })(),
    q2_coin_mode: document.getElementById("cfgQ2CoinMode")?.value || "all_coins",
    q2_manual_symbols: document.getElementById("cfgQ2ManualSymbols")?.value.trim() || "BTCUSDT,ETHUSDT,SOLUSDT,DOGEUSDT,SUIUSDT,BNBUSDT",
    q2_max_active_coins: parseInt(document.getElementById("cfgQ2MaxCoins")?.value, 10) || 3,
    q2_scanner_rescan_min: (() => {
      const v = parseFloat(document.getElementById("cfgQ2RescanMin")?.value);
      return Number.isNaN(v) ? 10.0 : Math.max(0, v);
    })(),
    q2_tp1_size_pct: parseFloat(document.getElementById("cfgQ2Tp1SizePct")?.value) || 50.0,
    q2_tp1_mult: parseFloat(document.getElementById("cfgQ2Tp1Mult")?.value) || 1.30,
    q2_sl_mult: parseFloat(document.getElementById("cfgQ2SlMult")?.value) || 1.00,
    q2_act_mult: parseFloat(document.getElementById("cfgQ2ActMult")?.value) || 1.50,
    q2_cb_mult: parseFloat(document.getElementById("cfgQ2CbMult")?.value) || 0.45,
    q2_max_hold_bars: (() => {
      const v = parseInt(document.getElementById("cfgQ2MaxHold")?.value, 10);
      return Number.isNaN(v) ? 36 : Math.max(0, v);
    })(),
    q2_min_step_bp: (() => {
      const v = parseFloat(document.getElementById("cfgQ2MinStepBp")?.value);
      return Number.isNaN(v) ? 50.0 : Math.max(0, v);
    })(),
    q2_max_step_bp: (() => {
      const v = parseFloat(document.getElementById("cfgQ2MaxStepBp")?.value);
      return Number.isNaN(v) ? 220.0 : Math.max(0, v);
    })(),
    q2_max_atr_bp: parseFloat(document.getElementById("cfgQ2MaxAtrBp")?.value) || 150.0,
    q2_max_spread_bp: parseFloat(document.getElementById("cfgQ2MaxSpreadBp")?.value) || 9.0,
    q2_hm_min_rank: (() => {
      const v = parseFloat(document.getElementById("cfgQ2HmMinRank")?.value);
      return Number.isNaN(v) ? 0.35 : Math.min(1.0, Math.max(0.0, v));
    })(),
    q2_ml_enabled: document.getElementById("chkQ2MlEnabled") ? document.getElementById("chkQ2MlEnabled").checked : true,
    q2_ml_min_prob: (() => {
      const v = parseFloat(document.getElementById("cfgQ2MlMinProb")?.value);
      return Number.isNaN(v) ? 0.55 : Math.min(0.95, Math.max(0.30, v));
    })(),
    q2_ml_min_ret_bp: (() => {
      const v = parseFloat(document.getElementById("cfgQ2MlMinRetBp")?.value);
      return Number.isNaN(v) ? 2.0 : v;
    })(),
    q2_anti_destroyer: document.getElementById("chkQ2AntiDestroyer") ? document.getElementById("chkQ2AntiDestroyer").checked : false,
    q2_max_loss_roi_pct: (() => {
      const v = parseFloat(document.getElementById("cfgQ2MaxLossRoiPct")?.value);
      return Number.isNaN(v) ? 150.0 : Math.max(0, v);
    })(),
    q2_min_coin_pf: (() => {
      const v = parseFloat(document.getElementById("cfgQ2MinCoinPf")?.value);
      return Number.isNaN(v) ? 0.0 : Math.max(0, v);
    })(),
    q2_coin_max_dd_mult: (() => {
      const v = parseFloat(document.getElementById("cfgQ2CoinMaxDdMult")?.value);
      return Number.isNaN(v) ? 2.0 : Math.max(0, v);
    })(),
    q2_scan_all_coins: (document.getElementById("cfgQ2CoinMode")?.value || "all_coins") === "all_coins",
    q1m_preset: document.getElementById("cfgQ1mPreset")?.value || "q1m_champ3",
    q1m_coin_mode: document.getElementById("cfgQ1mCoinMode")?.value || "top_gainers",
    q1m_manual_symbols: document.getElementById("cfgQ1mManualSymbols")?.value.trim() || "BTCUSDT,ETHUSDT,SOLUSDT,DOGEUSDT,SUIUSDT,BNBUSDT",
    q1m_max_active_coins: parseInt(document.getElementById("cfgQ1mMaxCoins")?.value, 10) || 8,
    q1m_scanner_rescan_min: (() => {
      const v = parseFloat(document.getElementById("cfgQ1mRescanMin")?.value);
      return Number.isNaN(v) ? 10.0 : Math.max(0, v);
    })(),
    q1m_capvp_enabled: document.getElementById("chkQ1mCapvpEnabled") ? document.getElementById("chkQ1mCapvpEnabled").checked : true,
    q1m_sl_cooldown_min: (() => {
      const v = parseInt(document.getElementById("cfgQ1mSlCooldownMin")?.value, 10);
      return Number.isNaN(v) ? 30 : Math.max(0, v);
    })(),
    q1m_min_atr_bp: parseFloat(document.getElementById("cfgQ1mMinAtrBp")?.value) || 60.0,
    q1m_long_min_slope: parseFloat(document.getElementById("cfgQ1mLongMinSlope")?.value) || 2.0,
    q1m_long_min_d15: (() => {
      const v = parseFloat(document.getElementById("cfgQ1mLongMinD15")?.value);
      return Number.isNaN(v) ? 0.15 : v;
    })(),
    q1m_long_max_vw240_atr: parseFloat(document.getElementById("cfgQ1mLongMaxVw240Atr")?.value) || 5.0,
    q1m_long_sl_mult: parseFloat(document.getElementById("cfgQ1mLongSlMult")?.value) || 2.8,
    q1m_long_act_mult: parseFloat(document.getElementById("cfgQ1mLongActMult")?.value) || 3.8,
    q1m_long_cb_mult: parseFloat(document.getElementById("cfgQ1mLongCbMult")?.value) || 1.4,
    q1m_long_max_hold_bars: parseInt(document.getElementById("cfgQ1mLongMaxHold")?.value, 10) || 240,
    q1m_short_enabled: document.getElementById("chkQ1mShortEnabled") ? document.getElementById("chkQ1mShortEnabled").checked : true,
    q1m_short_min_er60: (() => {
      const v = parseFloat(document.getElementById("cfgQ1mShortMinEr60")?.value);
      return Number.isNaN(v) ? 0.35 : v;
    })(),
    q1m_short_min_slope: parseFloat(document.getElementById("cfgQ1mShortMinSlope")?.value) || 2.5,
    q1m_short_max_d15: (() => {
      const v = parseFloat(document.getElementById("cfgQ1mShortMaxD15")?.value);
      return Number.isNaN(v) ? -0.25 : v;
    })(),
    q1m_short_sl_mult: parseFloat(document.getElementById("cfgQ1mShortSlMult")?.value) || 2.0,
    q1m_short_act_mult: parseFloat(document.getElementById("cfgQ1mShortActMult")?.value) || 2.2,
    q1m_short_cb_mult: parseFloat(document.getElementById("cfgQ1mShortCbMult")?.value) || 0.9,
    q1m_short_max_hold_bars: parseInt(document.getElementById("cfgQ1mShortMaxHold")?.value, 10) || 90,
    fvg_preset: document.getElementById("cfgFvgPreset")?.value || "scalp_5m",
    fvg_coin_source: document.getElementById("cfgFvgCoinSource")?.value || "top_gainers_losers",
    fvg_manual_symbols: document.getElementById("cfgFvgManualSymbols")?.value.trim() || "BTCUSDT,SOLUSDT,ETHUSDT",
    fvg_min_vol_m: (() => {
      const v = parseFloat(document.getElementById("cfgFvgMinVolM")?.value);
      return Number.isNaN(v) ? 30.0 : Math.max(0, v);
    })(),
    fvg_min_chg_pct: (() => {
      const v = parseFloat(document.getElementById("cfgFvgMinChgPct")?.value);
      return Number.isNaN(v) ? 8.0 : Math.max(0, v);
    })(),
    fvg_scan_pool: parseInt(document.getElementById("cfgFvgScanPool")?.value, 10) || 15,
    fvg_exclude_symbols: document.getElementById("cfgFvgExcludeSymbols")?.value.trim() || "",
    fvg_gap_filter: (() => {
      const v = parseFloat(document.getElementById("cfgFvgGapFilter")?.value);
      return Number.isNaN(v) ? 0.5 : Math.max(0, v);
    })(),
    fvg_mitigate_mode: document.getElementById("cfgFvgMitigateMode")?.value || "candle_close",
    fvg_min_step_pct: (() => {
      const v = parseFloat(document.getElementById("cfgFvgMinStepPct")?.value);
      return Number.isNaN(v) ? 2.0 : Math.max(0.1, v);
    })(),
    fvg_regime_bars: parseInt(document.getElementById("cfgFvgRegimeBars")?.value, 10) || 36,
    fvg_signal_tier: document.getElementById("cfgFvgSignalTier")?.value || "tier_a_combo",
    fvg_allow_retest: document.getElementById("chkFvgAllowRetest") ? document.getElementById("chkFvgAllowRetest").checked : true,
    fvg_retest_max_age: parseInt(document.getElementById("cfgFvgRetestMaxAge")?.value, 10) || 10,
    fvg_allow_sr_inside_opp: document.getElementById("chkFvgAllowSrInsideOpp") ? document.getElementById("chkFvgAllowSrInsideOpp").checked : false,
    fvg_exit_mode: document.getElementById("cfgFvgExitMode")?.value || "sr_reverse",
    fvg_max_hold_bars: (() => {
      const v = parseInt(document.getElementById("cfgFvgMaxHoldBars")?.value, 10);
      return Number.isNaN(v) ? 48 : Math.max(0, v);
    })(),
    app_mode: (typeof currentAppMode !== "undefined" && currentAppMode === "arbitrage") ? "arbitrage" : "trade",
    arb_preset: document.getElementById("cfgArbPreset")?.value || "statarb_vip0_champ",
    arb_strategy: document.getElementById("cfgArbStrategy")?.value || "cross_pair_ols",
    arb_stat_pairs: document.getElementById("cfgArbStatPairs")?.value.trim() || "DOGEUSDC/1000SHIBUSDT, BTCUSDC/ETHUSDT, BNBUSDC/ETHUSDT",
    arb_ols_tf: document.getElementById("cfgArbOlsTf")?.value || "15m",
    arb_ols_bars: parseInt(document.getElementById("cfgArbOlsBars")?.value, 10) || 48,
    arb_entry_z: (() => {
      const v = parseFloat(document.getElementById("cfgArbEntryZ")?.value);
      return Number.isNaN(v) ? 2.0 : Math.max(0.5, v);
    })(),
    arb_exit_z: (() => {
      const v = parseFloat(document.getElementById("cfgArbExitZ")?.value);
      return Number.isNaN(v) ? 0.25 : v;
    })(),
    arb_min_corr: (() => {
      const v = parseFloat(document.getElementById("cfgArbMinCorr")?.value);
      return Number.isNaN(v) ? 0.70 : Math.max(0, Math.min(0.99, v));
    })(),
    arb_coin_source: document.getElementById("cfgArbCoinSource")?.value || "manual",
    arb_coins: document.getElementById("cfgArbCoins")?.value.trim() || "NEAR, 1000SHIB",
    arb_scan_limit: parseInt(document.getElementById("cfgArbScanLimit")?.value, 10) || 12,
    arb_max_active_pairs: parseInt(document.getElementById("cfgArbMaxActivePairs")?.value, 10) || 2,
    arb_window_sec: parseFloat(document.getElementById("cfgArbWindowSec")?.value) || 90.0,
    arb_min_samples: parseInt(document.getElementById("cfgArbMinSamples")?.value, 10) || 20,
    arb_entry_dev_bps: parseFloat(document.getElementById("cfgArbEntryDevBps")?.value) || 5.0,
    arb_exit_dev_bps: (() => {
      const v = parseFloat(document.getElementById("cfgArbExitDevBps")?.value);
      return Number.isNaN(v) ? 0.5 : v;
    })(),
    arb_est_fee_bps: (() => {
      const v = parseFloat(document.getElementById("cfgArbEstFeeBps")?.value);
      return Number.isNaN(v) ? 4.5 : Math.max(0, v);
    })(),
    arb_min_net_bps: (() => {
      const v = parseFloat(document.getElementById("cfgArbMinNetBps")?.value);
      return Number.isNaN(v) ? 4.0 : v;
    })(),
    arb_allow_short_usdc: document.getElementById("chkArbAllowShortUsdc") ? document.getElementById("chkArbAllowShortUsdc").checked : true,
    arb_exec_mode: document.getElementById("cfgArbExecMode")?.value || "dual_maker",
    arb_maker_timeout_ms: parseInt(document.getElementById("cfgArbMakerTimeoutMs")?.value, 10) || 800,
    arb_exit_exec_mode: document.getElementById("cfgArbExitExecMode")?.value || "maker_both_fallback",
    arb_exit_maker_timeout_ms: (() => {
      const v = parseInt(document.getElementById("cfgArbExitMakerTimeoutMs")?.value, 10);
      return Number.isNaN(v) ? 1200 : Math.max(150, v);
    })(),
    arb_trail_act_bps: (() => {
      const v = parseFloat(document.getElementById("cfgArbTrailActBps")?.value);
      return Number.isNaN(v) ? 0.0 : Math.max(0, v);
    })(),
    arb_trail_cb_bps: (() => {
      const v = parseFloat(document.getElementById("cfgArbTrailCbBps")?.value);
      return Number.isNaN(v) ? 2.0 : Math.max(0.2, v);
    })(),
    arb_tp_bps: (() => {
      const v = parseFloat(document.getElementById("cfgArbTpBps")?.value);
      return Number.isNaN(v) ? 0.0 : Math.max(0, v);
    })(),
    arb_max_hold_sec: (() => {
      const v = parseFloat(document.getElementById("cfgArbMaxHoldSec")?.value);
      return Number.isNaN(v) ? 28800.0 : Math.max(0, v);
    })(),
    arb_sl_bps: (() => {
      const v = parseFloat(document.getElementById("cfgArbSlBps")?.value);
      return Number.isNaN(v) ? 150.0 : Math.max(0, v);
    })(),
    arb_cooldown_sec: (() => {
      const v = parseFloat(document.getElementById("cfgArbCooldownSec")?.value);
      return Number.isNaN(v) ? 15.0 : Math.max(0, v);
    })(),
    coin_overrides: coinOverrides,
  };

  const pickKeys = (obj, keys) => {
    const out = {};
    for (const k of keys) {
      if (Object.prototype.hasOwnProperty.call(obj, k)) out[k] = obj[k];
    }
    return out;
  };
  const commonRiskKeys = [
    "app_mode", "bot_mode", "execution_profile", "trading_env",
    "demo_api_key", "demo_api_secret", "live_api_key", "live_api_secret",
    "leverage_mode", "leverage", "margin_type", "margin_pct", "margin_fixed", "max_session_loss_usd",
    "trail_strategy", "trail_mode_type", "trail_exec_mode", "trail_limit_timeout_sec", "emergency_sl_pct",
    "funding_protect_enabled", "funding_rate_threshold", "funding_avoid_entry_min",
    "funding_close_sec", "funding_settle_wait_sec",
    "coin_guard_enabled", "coin_guard_max_dd_mult", "coin_guard_loss_streak",
  ];

  let finalPayload;
  if (isViewArb) {
    finalPayload = {
      app_mode: "arbitrage",
      leverage_mode: fullTradePayload.leverage_mode,
      leverage: fullTradePayload.leverage,
      margin_type: fullTradePayload.margin_type,
      margin_pct: fullTradePayload.margin_pct,
      margin_fixed: fullTradePayload.margin_fixed,
      max_session_loss_usd: fullTradePayload.max_session_loss_usd,
      arb_preset: fullTradePayload.arb_preset,
      arb_strategy: fullTradePayload.arb_strategy,
      arb_stat_pairs: fullTradePayload.arb_stat_pairs,
      arb_ols_tf: fullTradePayload.arb_ols_tf,
      arb_ols_bars: fullTradePayload.arb_ols_bars,
      arb_entry_z: fullTradePayload.arb_entry_z,
      arb_exit_z: fullTradePayload.arb_exit_z,
      arb_min_corr: fullTradePayload.arb_min_corr,
      arb_coin_source: fullTradePayload.arb_coin_source,
      arb_coins: fullTradePayload.arb_coins,
      arb_scan_limit: fullTradePayload.arb_scan_limit,
      arb_max_active_pairs: fullTradePayload.arb_max_active_pairs,
      arb_window_sec: fullTradePayload.arb_window_sec,
      arb_min_samples: fullTradePayload.arb_min_samples,
      arb_entry_dev_bps: fullTradePayload.arb_entry_dev_bps,
      arb_exit_dev_bps: fullTradePayload.arb_exit_dev_bps,
      arb_est_fee_bps: fullTradePayload.arb_est_fee_bps,
      arb_min_net_bps: fullTradePayload.arb_min_net_bps,
      arb_allow_short_usdc: fullTradePayload.arb_allow_short_usdc,
      arb_exec_mode: fullTradePayload.arb_exec_mode,
      arb_maker_timeout_ms: fullTradePayload.arb_maker_timeout_ms,
      arb_exit_exec_mode: fullTradePayload.arb_exit_exec_mode,
      arb_exit_maker_timeout_ms: fullTradePayload.arb_exit_maker_timeout_ms,
      arb_trail_act_bps: fullTradePayload.arb_trail_act_bps,
      arb_trail_cb_bps: fullTradePayload.arb_trail_cb_bps,
      arb_tp_bps: fullTradePayload.arb_tp_bps,
      arb_max_hold_sec: fullTradePayload.arb_max_hold_sec,
      arb_sl_bps: fullTradePayload.arb_sl_bps,
      arb_cooldown_sec: fullTradePayload.arb_cooldown_sec,
    };
  } else if (isViewCustom) {
    finalPayload = {
      ...pickKeys(fullTradePayload, commonRiskKeys),
      pos_mode: fullTradePayload.pos_mode,
      coin_mode: "manual",
      interval: fullTradePayload.interval,
      ind_type: fullTradePayload.ind_type,
      line_mode: fullTradePayload.line_mode,
      vol_type: fullTradePayload.vol_type,
      vol_len: fullTradePayload.vol_len,
      vol_mult: fullTradePayload.vol_mult,
      er_tr_len: fullTradePayload.er_tr_len,
      er_base_mult: fullTradePayload.er_base_mult,
      er_len: fullTradePayload.er_len,
      er_chop_buffer: fullTradePayload.er_chop_buffer,
      live_sr_cut_loss: fullTradePayload.live_sr_cut_loss,
      symbols: symbolsVal,
      coin_overrides: coinOverrides,
    };
  } else if (isViewFvg) {
    finalPayload = pickKeys(fullTradePayload, [
      ...commonRiskKeys, "pos_mode",
      "coin_mode", "max_active_coins", "scanner_rescan_min",
      "interval", "ind_type", "line_mode", "vol_type",
      "er_tr_len", "er_base_mult", "er_len", "er_chop_buffer",
      "fvg_preset", "fvg_coin_source", "fvg_manual_symbols", "fvg_min_vol_m",
      "fvg_min_chg_pct", "fvg_scan_pool", "fvg_exclude_symbols", "fvg_gap_filter",
      "fvg_mitigate_mode", "fvg_min_step_pct", "fvg_regime_bars", "fvg_signal_tier",
      "fvg_allow_retest", "fvg_retest_max_age", "fvg_allow_sr_inside_opp",
      "fvg_exit_mode", "fvg_max_hold_bars",
    ]);
  } else if (isViewAtr) {
    finalPayload = pickKeys(fullTradePayload, [
      ...commonRiskKeys, "pos_mode",
      "coin_mode", "max_active_coins", "scanner_rescan_min", "symbols",
      "interval", "ind_type", "line_mode", "vol_type", "vol_len", "vol_mult",
      "atr_sl_mult", "atr_act_mult", "atr_cb_mult", "atr_max_hold_bars",
      "atr_ml_enabled", "atr_ml_top_pct", "atr_live_sr_cut_loss",
    ]);
  } else if (isViewScalp) {
    finalPayload = pickKeys(fullTradePayload, [
      ...commonRiskKeys, "pos_mode",
      "coin_mode", "max_active_coins", "scanner_rescan_min", "symbols",
      "interval", "ind_type", "line_mode", "vol_type", "vol_len", "vol_mult",
      "scalp_tp1_size_pct", "scalp_tp1_mult", "scalp_sl_mult", "scalp_act_mult",
      "scalp_cb_mult", "scalp_max_hold_bars", "scalp_min_step_bp", "scalp_max_atr_bp",
      "scalp_max_spread_bp", "scalp_hm_min_rank", "scalp_ml_enabled", "scalp_ml_min_prob",
      "scalp_ml_min_ret_bp", "scalp_anti_destroyer", "scalp_max_step_bp",
      "scalp_max_loss_roi_pct", "scalp_min_coin_pf", "scalp_coin_max_dd_mult", "scalp_scan_all_coins",
    ]);
  } else if (isViewQ2) {
    finalPayload = pickKeys(fullTradePayload, [
      ...commonRiskKeys, "pos_mode",
      "q2_preset", "q2_interval", "q2_vol_len", "q2_vol_mult", "q2_er_len", "q2_chop_buf",
      "q2_use_dl", "q2_coin_mode", "q2_manual_symbols", "q2_max_active_coins", "q2_scanner_rescan_min",
      "q2_tp1_size_pct", "q2_tp1_mult", "q2_sl_mult", "q2_act_mult", "q2_cb_mult",
      "q2_max_hold_bars", "q2_min_step_bp", "q2_max_step_bp", "q2_max_atr_bp",
      "q2_max_spread_bp", "q2_hm_min_rank", "q2_ml_enabled", "q2_ml_min_prob", "q2_ml_min_ret_bp",
      "q2_anti_destroyer", "q2_max_loss_roi_pct", "q2_min_coin_pf", "q2_coin_max_dd_mult", "q2_scan_all_coins",
    ]);
  } else if (isViewQ1m) {
    finalPayload = pickKeys(fullTradePayload, [
      ...commonRiskKeys,
      "q1m_preset", "q1m_coin_mode", "q1m_manual_symbols", "q1m_max_active_coins",
      "q1m_scanner_rescan_min", "q1m_capvp_enabled", "q1m_sl_cooldown_min",
      "q1m_min_atr_bp", "q1m_long_min_slope", "q1m_long_min_d15", "q1m_long_max_vw240_atr",
      "q1m_long_sl_mult", "q1m_long_act_mult", "q1m_long_cb_mult", "q1m_long_max_hold_bars",
      "q1m_short_enabled", "q1m_short_min_er60", "q1m_short_min_slope", "q1m_short_max_d15",
      "q1m_short_sl_mult", "q1m_short_act_mult", "q1m_short_cb_mult", "q1m_short_max_hold_bars",
    ]);
  } else {
    finalPayload = pickKeys(fullTradePayload, [
      ...commonRiskKeys, "pos_mode",
      "coin_mode", "max_active_coins", "scanner_rescan_min", "symbols",
      "interval", "ind_type", "line_mode", "vol_type", "vol_len", "vol_mult",
      "er_tr_len", "er_base_mult", "er_len", "er_chop_buffer",
      "trail_act_pct", "trail_cb_pct", "trail_act_roi", "trail_cb_roi", "taker_fee_pct",
      "step1_act_roi", "step1_cb_roi", "step2_act_roi", "step2_cb_roi", "step3_act_roi", "step3_cb_roi",
      "hyb_tp_roi", "hyb_runner_be_roi", "hyb_runner_cb_roi",
      "tp_runner_basis", "tp1_size_pct", "tp2_size_pct", "tp1_roi", "tp2_roi", "tp_be_roi",
      "tp1_px_pct", "tp2_px_pct", "tp_be_px_pct", "be_cover_fee", "be_slippage_pct",
      "sr_shift_mode", "sr_sl_buffer_pct", "sr_flip_cooldown_min", "live_sr_cut_loss",
      "coin_overrides",
    ]);
  }

  try {
    const res = await fetchWithTimeout("/api/config", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(finalPayload),
    }, 8000);
    const result = await res.json();
    if (result.success) {
      currentConfig = { ...currentConfig, ...finalPayload, ...(result.config || {}) };
      refreshHubSummary();
      const mLabel = MODE_VIEW_META[view]?.title || "Mode";
      showToast(`Pengaturan ${mLabel} berhasil disimpan`, "success");
      settingsBackdrop.classList.remove("open");
      fetchStatus();
    } else {
      showToast(result.message || "Gagal menyimpan", "error");
    }
  } catch (err) {
    showToast("Error menyimpan pengaturan (timeout / jaringan)", "error");
  }
}
