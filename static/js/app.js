/* app.js - Bootstrap aplikasi, aksi Start/Stop/CloseAll, & window exports */

document.addEventListener("DOMContentLoaded", () => {
  applyTheme(getSavedTheme());
  checkAndroidBridge();
  fetchStatus().then(scheduleStatusPoll);
  fetchLogs().then(scheduleLogsPoll);

  // Setup smart background throttling (saves CPU & battery on lockscreen)
  document.addEventListener("visibilitychange", handleVisibilityChange);
});

function getSavedTheme() {
  try {
    return localStorage.getItem("vstep_theme") === "dark" ? "dark" : "light";
  } catch (e) {
    return "light";
  }
}

function applyTheme(theme) {
  const isDark = theme === "dark";
  if (isDark) {
    document.documentElement.dataset.theme = "dark";
  } else {
    delete document.documentElement.dataset.theme;
  }
  const btn = document.getElementById("btnThemeToggle");
  const sunIcon = document.getElementById("themeIconSun");
  const moonIcon = document.getElementById("themeIconMoon");
  const lbl = document.getElementById("themeToggleLabel");
  if (btn) btn.setAttribute("aria-pressed", String(isDark));
  if (sunIcon) sunIcon.style.display = isDark ? "none" : "inline-block";
  if (moonIcon) moonIcon.style.display = isDark ? "inline-block" : "none";
  if (lbl) lbl.textContent = isDark ? "Tema: Gelap" : "Tema: Cerah";
  if (window.AndroidBridge && typeof window.AndroidBridge.onThemeChanged === "function") {
    try {
      window.AndroidBridge.onThemeChanged(isDark ? "dark" : "light");
    } catch (e) {}
  }
}

function checkAndroidBridge() {
  if (window.AndroidBridge) {
    const btn = document.getElementById("btnServerMode");
    if (btn) btn.style.display = "inline-flex";
    const banner = document.getElementById("androidServerBanner");
    if (banner) {
      banner.style.display = "flex";
      const lbl = document.getElementById("lblAndroidConnMode");
      if (lbl && typeof window.AndroidBridge.getConnectionMode === "function") {
        const mode = window.AndroidBridge.getConnectionMode();
        const rUrl = typeof window.AndroidBridge.getRemoteServerUrl === "function" ? window.AndroidBridge.getRemoteServerUrl() : "";
        lbl.textContent = mode === "remote" ? ("Remote VPS: " + (rUrl || "")) : "Server Lokal HP (Rust Engine)";
      }
    }
  }
}

function toggleNavNotifPanel(forceState) {
  const panel = document.getElementById("navNotifPanel");
  const btn = document.getElementById("btnNavNotif");
  if (!panel) return;
  const isOpen = panel.style.display !== "none";
  const next = typeof forceState === "boolean" ? forceState : !isOpen;
  panel.style.display = next ? "block" : "none";
  if (btn) btn.setAttribute("aria-expanded", String(next));
  if (next && typeof navNotifUnread !== "undefined") {
    navNotifUnread = 0;
    if (typeof renderNavNotifList === "function") renderNavNotifList();
  }
}

function clearNavNotifs() {
  if (typeof navNotifHistory !== "undefined") navNotifHistory.length = 0;
  if (typeof navNotifUnread !== "undefined") navNotifUnread = 0;
  if (typeof renderNavNotifList === "function") renderNavNotifList();
}

function openServerConfigFromWeb() {
  if (window.AndroidBridge && typeof window.AndroidBridge.openServerConfigDialog === "function") {
    window.AndroidBridge.openServerConfigDialog();
  } else {
    showToast("Fitur ini khusus aplikasi Android untuk beralih antara Server Lokal & Remote VPS", "info");
  }
}

function toggleTheme() {
  const cur = document.documentElement.dataset.theme === "dark" ? "dark" : "light";
  const next = cur === "dark" ? "light" : "dark";
  try {
    localStorage.setItem("vstep_theme", next);
  } catch (e) {}
  applyTheme(next);
}

// =====================================================================
// BOT ACTIONS (START, STOP, CLOSE ALL)
// =====================================================================
async function handleStartBot() {
  try {
    btnStart.disabled = true;
    showToast("Menginisialisasi bot & warmup klines...", "info");
    const res = await fetchWithTimeout("/api/action/start", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({}),
    }, 8000);
    const result = await res.json();
    if (result.success) {
      lastBotStatus = "STARTING";
    } else {
      showToast(result.message || "Gagal memulai bot", "error");
    }
    fetchStatus();
  } catch (err) {
    showToast("Gagal menghubungi server (timeout)", "error");
  } finally {
    btnStart.disabled = false;
  }
}

function openStopModal() {
  if (stopModalBackdrop) stopModalBackdrop.classList.add("open");
}

function closeStopModal(e) {
  if (e && e.target !== stopModalBackdrop && !e.target.classList.contains("btn-outline")) return;
  if (stopModalBackdrop) stopModalBackdrop.classList.remove("open");
}

async function confirmStopBot() {
  closeStopModal();
  const closeLegs = document.getElementById("chkCloseLegsOnStop").checked;
  showToast("Menghentikan bot...", "info");
  try {
    const res = await fetchWithTimeout("/api/action/stop", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ close_legs: closeLegs }),
    }, 8000);
    const result = await res.json();
    if (result.success) {
      lastBotStatus = "STOPPING";
    } else {
      showToast(result.message || "Gagal menghentikan bot", "error");
    }
    fetchStatus();
  } catch (err) {
    showToast("Error saat menghentikan bot", "error");
  }
}

// =====================================================================
// CLOSE ALL POSITIONS MODAL (Aesthetic Antislop UI, No Native Confirm)
// =====================================================================
function openCloseAllModal() {
  if (closeAllModalBackdrop) closeAllModalBackdrop.classList.add("open");
}

function closeCloseAllModal(e) {
  if (e && e.target !== closeAllModalBackdrop && !e.target.classList.contains("btn-outline")) return;
  if (closeAllModalBackdrop) closeAllModalBackdrop.classList.remove("open");
}

function handleCloseAll() {
  openCloseAllModal();
}

async function confirmCloseAll() {
  closeCloseAllModal();
  const btnConfirm = document.getElementById("btnConfirmCloseAll");
  if (btnConfirm) btnConfirm.disabled = true;

  showToast("Mengirim instruksi penutupan seluruh posisi...", "info");
  try {
    const res = await fetch("/api/action/close_all", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({}),
    });
    const result = await res.json();
    showToast(result.message, result.success ? "success" : "error");
    fetchStatus();
  } catch (err) {
    showToast("Gagal menghubungi server untuk menutup posisi", "error");
  } finally {
    if (btnConfirm) btnConfirm.disabled = false;
  }
}

// Global Window Exports for Inline HTML Event Listeners
window.switchEnvCredentials = switchEnvCredentials;
window.switchCoinMode = switchCoinMode;
window.switchMarginType = switchMarginType;
window.switchTrailingStrategy = switchTrailingStrategy;
window.toggleSingleSubsections = toggleSingleSubsections;
window.toggleStrategySections = toggleStrategySections;
window.toggleFieldVisibility = toggleFieldVisibility;
window.openSettings = openSettings;
window.closeSettings = closeSettings;
window.openSettingsView = openSettingsView;
window.inspectSettingsMode = inspectSettingsMode;
window.cancelOrBackSettings = cancelOrBackSettings;
window.saveSettingsForm = saveSettingsForm;
window.handleStartBot = handleStartBot;
window.openStopModal = openStopModal;
window.closeStopModal = closeStopModal;
window.confirmStopBot = confirmStopBot;
window.openCloseAllModal = openCloseAllModal;
window.closeCloseAllModal = closeCloseAllModal;
window.confirmCloseAll = confirmCloseAll;
window.handleCloseAll = handleCloseAll;
window.switchMonitorTab = switchMonitorTab;
window.clearConsoleView = clearConsoleView;
window.dismissToast = dismissToast;
window.changeMarketPage = changeMarketPage;
window.goToMarketPage = goToMarketPage;
window.changeArbPage = changeArbPage;
window.goToArbPage = goToArbPage;
window.handleCatClick = handleCatClick;
window.switchSettingsTab = switchSettingsTab;
window.switchExecutionProfile = switchExecutionProfile;
window.setExecutionProfile = setExecutionProfile;
window.renderCoinCards = renderCoinCards;
window.addNewCoinCard = addNewCoinCard;
window.removeCoinConfig = removeCoinConfig;
window.openCoinEditor = openCoinEditor;
window.closeCoinEditor = closeCoinEditor;
window.toggleCoinCustomFields = toggleCoinCustomFields;
window.switchCoinEditorMargin = switchCoinEditorMargin;
window.switchCoinEditorStrategy = switchCoinEditorStrategy;
window.switchGlobalTrailExecMode = switchGlobalTrailExecMode;
window.switchCoinTrailExecMode = switchCoinTrailExecMode;
window.switchGlobalLeverageMode = switchGlobalLeverageMode;
window.switchCoinLeverageMode = switchCoinLeverageMode;
window.switchGlobalTpRunnerBasis = switchGlobalTpRunnerBasis;
window.switchCoinTpRunnerBasis = switchCoinTpRunnerBasis;
window.saveCoinEditor = saveCoinEditor;

window.switchTradeView = switchTradeView;
window.applyAtrWidePreset = applyAtrWidePreset;
window.applyAtrModePreset = applyAtrModePreset;
window.markAtrModeCustom = markAtrModeCustom;
window.switchAtrModeCoinSource = switchAtrModeCoinSource;
window.renderCoinLeaderboard = renderCoinLeaderboard;
window.switchBotMode = switchBotMode;
window.applyFvgPreset = applyFvgPreset;
window.markFvgCustom = markFvgCustom;
window.switchFvgCoinSource = switchFvgCoinSource;
window.previewFvgScreener = previewFvgScreener;
window.switchAppMode = switchAppMode;
window.applyArbPreset = applyArbPreset;
window.markArbCustom = markArbCustom;
window.switchArbCoinSource = switchArbCoinSource;
window.switchArbExecMode = switchArbExecMode;
window.switchArbExitExecMode = switchArbExitExecMode;
window.previewArbPairs = previewArbPairs;

window.downloadLogFile = downloadLogFile;
window.toggleTheme = toggleTheme;
window.checkAndroidBridge = checkAndroidBridge;
window.openServerConfigFromWeb = openServerConfigFromWeb;
window.toggleNavNotifPanel = toggleNavNotifPanel;
window.clearNavNotifs = clearNavNotifs;
window.setHelpTip = setHelpTip;
window.closeHelpTip = closeHelpTip;
window.toggleHelpTip = toggleHelpTip;

document.addEventListener("click", (e) => {
  const targetEl = e.target instanceof Element ? e.target : e.target?.parentElement;
  const tipBtn = targetEl ? targetEl.closest(".help-tip-btn") : null;
  if (tipBtn) {
    e.preventDefault();
    e.stopPropagation();
    toggleHelpTip(tipBtn);
    return;
  }
  const closeTipBtn = targetEl ? targetEl.closest("#helpTipPopoverClose") : null;
  if (closeTipBtn) {
    e.preventDefault();
    e.stopPropagation();
    closeHelpTip(true);
    return;
  }
  const pop = document.getElementById("helpTipPopover");
  if (pop && !pop.hidden && targetEl && !pop.contains(targetEl)) {
    closeHelpTip(false);
  }
}, true);

window.addEventListener("resize", () => closeHelpTip(false));
document.addEventListener("scroll", () => closeHelpTip(false), true);

// Keyboard Accessibility: Escape closes tip popover first, then active modal/drawer
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape") {
    const pop = document.getElementById("helpTipPopover");
    if (pop && !pop.hidden) {
      closeHelpTip(true);
      return;
    }
    const coinModal = document.getElementById("coinEditorModalBackdrop");
    if (coinModal && coinModal.classList.contains("open")) {
      closeCoinEditor();
    } else if (closeAllModalBackdrop && closeAllModalBackdrop.classList.contains("open")) {
      closeCloseAllModal();
    } else if (stopModalBackdrop && stopModalBackdrop.classList.contains("open")) {
      closeStopModal();
    } else if (settingsBackdrop && settingsBackdrop.classList.contains("open")) {
      closeSettings();
    }
  }
});
