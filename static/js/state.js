/**
 * app.js - Frontend Controller for VolStep Trend Trail Web Dashboard
 * Pure Vanilla JavaScript: Fast, minimal, smooth slow-motion transitions
 * Full Mobile-First Responsive Reflow & Censored Credentials Management
 */

let lastLogId = 0;
let statusPollingInterval = null;
let logsPollingInterval = null;
let isStarting = false;
let currentConfig = {};
let activeEnv = "demo";

// DOM Elements
const topEnvBadge = document.getElementById("topEnvBadge");
const statusDot = document.getElementById("statusDot");
const statusLabel = document.getElementById("statusLabel");
const engineMode = document.getElementById("engineMode");
const btnStart = document.getElementById("btnStart");
const btnStop = document.getElementById("btnStop");
const btnCloseAll = document.getElementById("btnCloseAll");

const accWallet = document.getElementById("accWallet");
const accAvail = document.getElementById("accAvail");
const accUpnl = document.getElementById("accUpnl");
const accSessionPnl = document.getElementById("accSessionPnl");
const accWinLoss = document.getElementById("accWinLoss");
const accActiveLegs = document.getElementById("accActiveLegs");

const configMeta = document.getElementById("configMeta");
const serverOffset = document.getElementById("serverOffset");
const marketTableBody = document.getElementById("marketTableBody");
const marketCardsList = document.getElementById("marketCardsList");
const tradesTableBody = document.getElementById("tradesTableBody");
const tradeCountBadge = document.getElementById("tradeCountBadge");
const consoleBox = document.getElementById("consoleBox");
const chkAutoScroll = document.getElementById("chkAutoScroll");

const settingsBackdrop = document.getElementById("settingsBackdrop");
const stopModalBackdrop = document.getElementById("stopModalBackdrop");
const closeAllModalBackdrop = document.getElementById("closeAllModalBackdrop");
const toastContainer = document.getElementById("toastContainer");
const consoleContainer = document.getElementById("consoleContainer");
const consoleActions = document.getElementById("consoleActions");

// =====================================================================
// INITIALIZATION
// =====================================================================
let isStatusFetching = false;
let isLogsFetching = false;

async function fetchWithTimeout(url, options = {}, timeoutMs = 4500) {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), timeoutMs);
  try {
    return await fetch(url, { ...options, signal: controller.signal });
  } finally {
    clearTimeout(timer);
  }
}

function scheduleStatusPoll() {
  if (statusPollingInterval) clearTimeout(statusPollingInterval);
  const delay = document.hidden ? 8000 : 750;
  statusPollingInterval = setTimeout(async () => {
    await fetchStatus();
    scheduleStatusPoll();
  }, delay);
}

function scheduleLogsPoll() {
  if (logsPollingInterval) clearTimeout(logsPollingInterval);
  if (document.hidden) {
    logsPollingInterval = null;
    return;
  }
  logsPollingInterval = setTimeout(async () => {
    await fetchLogs();
    scheduleLogsPoll();
  }, 1100);
}

let lastBotStatus = null;
let currentMarketPage = 1;
const MARKET_PAGE_SIZE = 3;
let lastMarketRows = [];
let lastNewestMarketEntryTs = 0;
let currentArbPage = 1;
const ARB_PAGE_SIZE = 3;
let lastArbPairs = [];
let lastNewestArbEntryTs = 0;
let lastArbTrades = [];
let lastArbSummary = null;
let lastArbRunning = false;
let lastMarketHtmlCache = "";
let lastCardsHtmlCache = "";
let currentTradeView = "list";
let lastTradesData = [];
let coinOverrides = {};
let editingCoinSymbol = null;

function handleVisibilityChange() {
  if (document.hidden) {
    // Screen is locked or app minimized: reduce polling frequency to save battery
    if (statusPollingInterval) clearTimeout(statusPollingInterval);
    if (logsPollingInterval) clearTimeout(logsPollingInterval);
    logsPollingInterval = null;
    scheduleStatusPoll();
  } else {
    // Screen active: resume high-frequency real-time updates instantly
    if (statusPollingInterval) clearTimeout(statusPollingInterval);
    if (logsPollingInterval) clearTimeout(logsPollingInterval);
    fetchStatus().then(scheduleStatusPoll);
    fetchLogs().then(scheduleLogsPoll);
  }
}

// =====================================================================
// MODERN POPUP TOAST SYSTEM
// =====================================================================
const navNotifHistory = [];
let navNotifUnread = 0;

function renderNavNotifList() {
  const listEl = document.getElementById("navNotifList");
  const badgeEl = document.getElementById("navNotifBadge");
  if (badgeEl) {
    if (navNotifUnread > 0) {
      badgeEl.textContent = navNotifUnread > 99 ? "99+" : String(navNotifUnread);
      badgeEl.style.display = "inline-flex";
    } else {
      badgeEl.style.display = "none";
    }
  }
  if (!listEl) return;
  if (navNotifHistory.length === 0) {
    listEl.innerHTML = `<div class="nav-notif-empty">Belum ada notifikasi sesi.</div>`;
    return;
  }
  listEl.innerHTML = navNotifHistory
    .map(n => {
      const col = n.type === "error" ? "var(--color-red)" : (n.type === "success" ? "var(--color-green)" : (n.type === "warning" ? "var(--color-yellow)" : "var(--color-cyan)"));
      return `<div class="nav-notif-item" style="border-left: 4px solid ${col};"><span>${escapeHtml(n.msg)}</span><span style="color: var(--text-muted); white-space: nowrap; font-size: 10px;">${escapeHtml(n.time)}</span></div>`;
    })
    .join("");
}

function recordNavNotif(message, type = "info") {
  const d = new Date();
  const hh = String(d.getHours()).padStart(2, "0");
  const mm = String(d.getMinutes()).padStart(2, "0");
  const ss = String(d.getSeconds()).padStart(2, "0");
  navNotifHistory.unshift({ msg: String(message || ""), type, time: `${hh}:${mm}:${ss}` });
  if (navNotifHistory.length > 25) navNotifHistory.pop();
  const panel = document.getElementById("navNotifPanel");
  if (!panel || panel.style.display === "none") {
    navNotifUnread += 1;
  }
  renderNavNotifList();
}

function showToast(message, type = "info") {
  recordNavNotif(message, type);
  const toast = document.createElement("div");
  toast.className = `toast toast-${type}`;

  toast.innerHTML = `
    <span class="toast-indicator"></span>
    <span class="toast-msg">${escapeHtml(message)}</span>
    <button class="toast-close" onclick="dismissToast(this.parentElement)">&times;</button>
  `;

  toastContainer.appendChild(toast);

  // Trigger silky entrance
  requestAnimationFrame(() => {
    toast.classList.add("show");
  });

  // Auto-dismiss after 4.5s
  setTimeout(() => {
    dismissToast(toast);
  }, 4500);
}

function dismissToast(toast) {
  if (!toast || !toast.parentElement) return;
  toast.classList.remove("show");
  setTimeout(() => {
    if (toast.parentElement) {
      toast.parentElement.removeChild(toast);
    }
  }, 400);
}

// Helper: Escape HTML
function escapeHtml(str) {
  if (!str) return "";
  const map = {
    "&": "&amp;",
    "<": "&lt;",
    ">": "&gt;",
    '"': "&quot;",
    "'": "&#039;",
  };
  return String(str).replace(/[&<>"']/g, (m) => map[m]);
}

// =====================================================================
// CLICK-TO-OPEN (?) HELP TIP POPOVER CONTROLLER
// =====================================================================
let activeHelpTipBtn = null;

function setHelpTip(btnOrId, text) {
  const btn = typeof btnOrId === "string" ? document.getElementById(btnOrId) : btnOrId;
  if (!btn) return;
  const clean = String(text || "").trim();
  btn.dataset.tip = clean;
  if (activeHelpTipBtn === btn) {
    const bodyEl = document.getElementById("helpTipPopoverBody");
    if (bodyEl) bodyEl.textContent = clean;
  }
}

function positionHelpTip(btn) {
  const pop = document.getElementById("helpTipPopover");
  if (!pop || !btn) return;
  pop.style.visibility = "hidden";
  pop.hidden = false;

  const btnRect = btn.getBoundingClientRect();
  const popRect = pop.getBoundingClientRect();
  const pad = 12;
  const gap = 8;

  let top = btnRect.bottom + gap;
  if (top + popRect.height > window.innerHeight - pad) {
    const aboveTop = btnRect.top - popRect.height - gap;
    if (aboveTop >= pad) {
      top = aboveTop;
    } else {
      top = Math.max(pad, window.innerHeight - popRect.height - pad);
    }
  }
  const maxLeft = Math.max(pad, window.innerWidth - popRect.width - pad);
  const left = Math.min(Math.max(pad, btnRect.left), maxLeft);

  pop.style.top = `${Math.round(top)}px`;
  pop.style.left = `${Math.round(left)}px`;
  pop.style.visibility = "visible";
}

function closeHelpTip(restoreFocus = false) {
  const pop = document.getElementById("helpTipPopover");
  if (pop) pop.hidden = true;
  const prevBtn = activeHelpTipBtn;
  activeHelpTipBtn = null;
  if (prevBtn) {
    prevBtn.setAttribute("aria-expanded", "false");
    if (restoreFocus && typeof prevBtn.focus === "function") {
      prevBtn.focus();
    }
  }
}

function toggleHelpTip(btn) {
  const pop = document.getElementById("helpTipPopover");
  if (!pop || !btn) return;
  const isSameOpen = activeHelpTipBtn === btn && !pop.hidden;
  if (isSameOpen) {
    closeHelpTip(false);
    return;
  }
  closeHelpTip(false);
  const tipText = btn.dataset.tip || "";
  if (!tipText) return;

  const titleEl = document.getElementById("helpTipPopoverTitle");
  const bodyEl = document.getElementById("helpTipPopoverBody");
  if (titleEl) {
    const rawLbl = (btn.getAttribute("aria-label") || "Tips").replace(/^Tips\s+/i, "");
    titleEl.textContent = rawLbl || "Tips";
  }
  if (bodyEl) bodyEl.textContent = tipText;

  activeHelpTipBtn = btn;
  btn.setAttribute("aria-expanded", "true");
  positionHelpTip(btn);
}

// =====================================================================
// DOWNLOAD RUNTIME LOG (log.txt)
// =====================================================================
async function downloadLogFile() {
  try {
    showToast("Menyiapkan file log.txt...", "info");
    const resp = await fetch("/api/logs?after=0");
    const data = await resp.json();
    const logs = data.logs || [];
    
    let text = "=======================================================\n";
    text += "TradeBot VolStep Trend Trail - System Runtime Log\n";
    text += `Waktu Unduh : ${new Date().toLocaleString("id-ID")}\n`;
    text += `Total Entri : ${logs.length} baris\n`;
    text += "=======================================================\n\n";

    for (const l of logs) {
      const t = l.time || "--:--:--";
      const lvl = (l.level || "info").toUpperCase();
      text += `[${t}] [${lvl.padEnd(5)}] ${l.msg}\n`;
    }

    // 1. Integrasi langsung Android (Simpan ke Downloads via AndroidBridge)
    if (window.AndroidBridge && typeof window.AndroidBridge.saveLogFile === "function") {
      window.AndroidBridge.saveLogFile(text);
      return;
    }

    // 2. Browser standard Blob Download
    const blob = new Blob([text], { type: "text/plain;charset=utf-8" });
    const blobUrl = URL.createObjectURL(blob);
    const link = document.createElement("a");
    link.href = blobUrl;
    link.download = "log.txt";
    document.body.appendChild(link);
    link.click();
    document.body.removeChild(link);
    URL.revokeObjectURL(blobUrl);

    showToast("File log.txt berhasil diunduh!", "success");
  } catch (err) {
    console.error("Gagal unduh log:", err);
    window.location.href = "/api/logs/download";
  }
}
