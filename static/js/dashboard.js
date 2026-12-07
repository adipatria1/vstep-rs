/* dashboard.js - Rendering status dashboard, market monitor, pagination, trades & console logs */

// =====================================================================
// STATUS POLLING & RENDERING
// =====================================================================
async function fetchStatus(isManual = false) {
  if (isStatusFetching) return;
  isStatusFetching = true;
  if (isManual && equityFetchState === "error") {
    equityFetchState = "loading";
    renderEquityCurveSection(null);
  }
  try {
    const res = await fetchWithTimeout("/api/status", {}, 4500);
    if (!res.ok) {
      statusFetchErrorCount += 1;
      if (statusFetchErrorCount >= 2 || isManual) {
        equityFetchState = "error";
        renderEquityCurveSection(null);
      }
      return;
    }
    const data = await res.json();
    statusFetchErrorCount = 0;
    equityFetchState = data.status === "ERROR" && (!Array.isArray(data.equity_history) || data.equity_history.length === 0)
      ? "error"
      : "ready";
    renderDashboard(data);
  } catch (err) {
    statusFetchErrorCount += 1;
    if (statusFetchErrorCount >= 2 || isManual) {
      equityFetchState = "error";
      renderEquityCurveSection(null);
    }
  } finally {
    isStatusFetching = false;
  }
}


function renderDashboard(data) {
  // Notify Android native layer for instant lockscreen / status bar notification update
  if (window.AndroidBridge && typeof window.AndroidBridge.updateStatus === "function") {
    try {
      window.AndroidBridge.updateStatus(JSON.stringify(data));
    } catch (e) {}
  }

  // If app is hidden (screen locked or minimized), skip heavy DOM & cat animations
  if (document.hidden) {
    return;
  }

  // 1. Environment Badge (Demo vs Live)
  const env = (data.trading_env || "demo").toLowerCase();
  if (topEnvBadge) {
    if (env === "live") {
      topEnvBadge.textContent = "LIVE";
      topEnvBadge.classList.add("live");
    } else {
      topEnvBadge.textContent = "DEMO";
      topEnvBadge.classList.remove("live");
    }
  }

  // 2. Engine Status & Mode + Transition Notifications
  const sg = data.session_guard || {};
  const st = data.status || "STOPPED";
  const chopNow = !!data.config_summary?.market_chop_active;
  if (typeof window._lastChopState === "boolean" && !window._lastChopState && chopNow) {
    showToast("Market Chop Brake aktif: entry baru ditahan 15m untuk hindari pasar choppy.", "warning");
  }
  window._lastChopState = chopNow;
  if (lastBotStatus !== null && lastBotStatus !== st) {
    if (st === "RUNNING" && (lastBotStatus === "STARTING" || lastBotStatus === "STOPPED" || lastBotStatus === "ERROR")) {
      showToast("Bot berhasil dijalankan dan memantau pasar!", "success");
    } else if (st === "STOPPED" && sg.triggered) {
      showToast(sg.reason || data.status_msg || "Bot berhenti otomatis karena batas Max Loss tercapai.", "error");
    } else if (st === "STOPPED" && (lastBotStatus === "RUNNING" || lastBotStatus === "STARTING" || lastBotStatus === "STOPPING")) {
      showToast("Bot berhasil dihentikan.", "success");
    } else if (st === "ERROR") {
      showToast(data.status_msg || "Bot gagal dijalankan.", "error");
    }
  }
  lastBotStatus = st;

  statusLabel.textContent = st;
  engineMode.textContent = data.mode || "STANDBY";

  statusDot.className = "status-dot";
  if (st === "RUNNING") {
    statusDot.classList.add("active");
    btnStart.style.display = "none";
    btnStop.style.display = "inline-flex";
    if (btnCloseAll) btnCloseAll.style.display = "inline-flex";
  } else if (st === "STARTING" || st === "STOPPING") {
    statusDot.classList.add("starting");
    btnStart.style.display = "none";
    btnStop.style.display = st === "STARTING" ? "inline-flex" : "none";
    if (btnCloseAll) btnCloseAll.style.display = "none";
  } else if (st === "ERROR") {
    statusDot.classList.add("error");
    btnStart.style.display = "inline-flex";
    btnStop.style.display = "none";
    if (btnCloseAll) btnCloseAll.style.display = "none";
  } else {
    btnStart.style.display = "inline-flex";
    btnStop.style.display = "none";
    if (btnCloseAll) btnCloseAll.style.display = "none";
  }

  // 3. Account Metrics Strip
  if (data.account) {
    accWallet.textContent = data.account.wallet_str;
    accAvail.textContent = data.account.available_str;
    
    // uPnL
    const upnl = data.account.upnl || 0;
    accUpnl.textContent = data.account.upnl_str;
    accUpnl.style.color = upnl >= 0 ? "var(--color-green)" : "var(--color-red)";

    // Session PnL
    const spnl = data.account.session_pnl || 0;
    accSessionPnl.textContent = data.account.session_pnl_str;
    accSessionPnl.style.color = spnl >= 0 ? "var(--color-green)" : "var(--color-red)";
    if (data.account.session_realized_pnl_str) {
      accSessionPnl.title = `Realized: ${data.account.session_realized_pnl_str} | Fee: -${data.account.session_fees_str || "0.00"}`;
    }

    accWinLoss.textContent = `${data.account.wins}W / ${data.account.losses}L`;
    accActiveLegs.textContent = data.account.active_legs;
  }

  // 4. Environment Blinking Dot (Kuning = Demo, Hijau = Riil)
  if (configMeta) {
    const isLive = (env === "live");
    const dotClass = isLive ? "env-dot-live" : "env-dot-demo";
    const dotTitle = isLive ? "Akun Riil Binance Futures" : "Akun Demo Binance Futures (Testnet)";
    configMeta.innerHTML = `<span class="env-badge ${dotClass}" title="${dotTitle}"><span class="blinking-dot"></span></span>`;
  }
  if (data.server_offset_ms !== undefined) {
    serverOffset.textContent = `Offset: ${data.server_offset_ms}ms | Weight: ${data.used_weight || 0}`;
  }

  // 4b. Pixelated Real-Time Equity Curve
  renderEquityCurveSection(data);

  // 5. Market / Arbitrage Monitor & History Toggle
  const isArbMode = (data.app_mode === "arbitrage");
  const tradePanel = document.getElementById("tradeMarketPanel");
  const arbPanel = document.getElementById("arbMonitorSection");
  const tradeHist = document.getElementById("tradeHistoryPanel");
  const arbHist = document.getElementById("arbHistoryPanel");
  if (tradePanel) tradePanel.style.display = isArbMode ? "none" : "";
  if (arbPanel) arbPanel.style.display = isArbMode ? "" : "none";
  if (tradeHist) tradeHist.style.display = isArbMode ? "none" : "";
  if (arbHist) arbHist.style.display = isArbMode ? "" : "none";

  if (isArbMode) {
    if (data.arb_summary && typeof data.arb_summary.net_usd === "number" && (data.arb_summary.total_trades || 0) > 0) {
      const as = data.arb_summary;
      accSessionPnl.textContent = `${as.net_usd >= 0 ? "+" : "-"}$${Math.abs(as.net_usd).toFixed(2)}`;
      accSessionPnl.style.color = as.net_usd >= 0 ? "var(--color-green)" : "var(--color-red)";
      accWinLoss.textContent = `${as.wins || 0}W / ${as.losses || 0}L`;
    }
    if (typeof renderArbitrageMonitor === "function") {
      renderArbitrageMonitor(data.arb_pairs, data.arb_trades, data.arb_summary, st === "RUNNING");
    }
    const hmSec = document.getElementById("heatmapSection");
    if (hmSec) hmSec.style.display = "none";
  } else {
    renderMarketData(data.market);
    const hmSamples = data.config_summary?.bot_mode === "quant_ml_v2"
      ? data.config_summary?.quant_v2_ml_samples
      : data.config_summary?.scalp_ml_samples;
    renderHeatmapSection(data.heatmap, hmSamples, data.config_summary, false, st);
    renderTradesTable(data.trades);
  }

  const upnlEstHintEl = document.getElementById("accUpnlEstHint");
  if (upnlEstHintEl) {
    if (isArbMode && data.account && Number(data.account.active_legs || 0) > 0 && data.account.arb_est_net_str) {
      const estNet = Number(data.account.arb_est_net_usd || 0);
      upnlEstHintEl.style.display = "block";
      upnlEstHintEl.textContent = `Est Net: ${data.account.arb_est_net_str}`;
      upnlEstHintEl.style.color = estNet >= 0 ? "var(--color-green)" : "var(--color-red)";
    } else {
      upnlEstHintEl.style.display = "none";
    }
  }

  const maxLossHintEl = document.getElementById("accMaxLossHint");
  if (maxLossHintEl) {
    const ml = Number(sg.max_loss_usd || 0);
    if (ml > 0) {
      const runPnl = Number(sg.live_run_pnl || 0);
      const runSign = runPnl >= 0 ? "+" : "-";
      maxLossHintEl.style.display = "block";
      maxLossHintEl.textContent = `Sesi: ${runSign}$${Math.abs(runPnl).toFixed(2)} | Stop: -$${ml.toFixed(2)}`;
      maxLossHintEl.style.color = runPnl <= -(ml * 0.7) ? "var(--color-red)" : "var(--text-muted)";
    } else {
      maxLossHintEl.style.display = "none";
    }
  }

  const sgBanner = document.getElementById("sessionGuardBanner");
  const sgBannerText = document.getElementById("sessionGuardBannerText");
  if (sgBanner && sgBannerText) {
    if (st === "STOPPED" && sg.triggered) {
      sgBannerText.textContent = sg.reason || data.status_msg || "Batas rugi sesi tercapai.";
      sgBanner.style.display = "block";
    } else {
      sgBanner.style.display = "none";
    }
  }
}


function sortByNewestEntry(items, hasActiveFn, getTsFn) {
  return (items || [])
    .map((item, idx) => ({ item, idx, active: !!hasActiveFn(item), ts: Number(getTsFn(item) || 0) }))
    .sort((a, b) => {
      if (a.active !== b.active) return a.active ? -1 : 1;
      if (a.active && b.ts !== a.ts) return b.ts - a.ts;
      return a.idx - b.idx;
    })
    .map(x => x.item);
}

function _getMarketEntryTs(r) {
  if (r && Number(r.latest_entry_ts || 0) > 0) return Number(r.latest_entry_ts);
  const legs = r?.legs || [];
  let maxTs = 0;
  for (const lg of legs) {
    const ts = Number(lg?.opened_at || 0);
    if (ts > maxTs) maxTs = ts;
  }
  return maxTs;
}

function renderMarketData(rows, fromPaginator = false) {
  lastMarketRows = rows || [];
  if (!lastMarketRows || lastMarketRows.length === 0) {
    currentMarketPage = 1;
    lastNewestMarketEntryTs = 0;
    const emptyTableHtml = `
      <tr class="empty-row">
        <td colspan="9">Menunggu bot dijalankan untuk memuat instrumen...</td>
      </tr>
    `;
    if (lastMarketHtmlCache !== emptyTableHtml) {
      marketTableBody.innerHTML = emptyTableHtml;
      lastMarketHtmlCache = emptyTableHtml;
    }
    const emptyCardHtml = `<div class="card-empty-state">Menunggu bot dijalankan untuk memuat instrumen...</div>`;
    if (marketCardsList && lastCardsHtmlCache !== emptyCardHtml) {
      marketCardsList.innerHTML = emptyCardHtml;
      lastCardsHtmlCache = emptyCardHtml;
    }
    const pagEl = document.getElementById("marketPagination");
    if (pagEl) pagEl.style.display = "none";
    return;
  }

  const sortedRows = sortByNewestEntry(lastMarketRows, r => (r?.legs?.length || 0) > 0, _getMarketEntryTs);
  let topActiveTs = 0;
  for (const r of sortedRows) {
    if ((r?.legs?.length || 0) > 0) {
      topActiveTs = Math.max(topActiveTs, _getMarketEntryTs(r));
    }
  }
  if (!fromPaginator) {
    if (topActiveTs > 0 && topActiveTs > lastNewestMarketEntryTs) {
      currentMarketPage = 1;
    }
    lastNewestMarketEntryTs = topActiveTs;
  }

  const totalItems = sortedRows.length;
  const totalPages = Math.max(1, Math.ceil(totalItems / MARKET_PAGE_SIZE));

  if (currentMarketPage > totalPages) currentMarketPage = totalPages;
  if (currentMarketPage < 1) currentMarketPage = 1;

  const startIndex = (currentMarketPage - 1) * MARKET_PAGE_SIZE;
  const endIndex = Math.min(startIndex + MARKET_PAGE_SIZE, totalItems);
  const pageRows = sortedRows.slice(startIndex, endIndex);

  let tableHtml = "";
  let cardsHtml = "";

  for (const r of pageRows) {
    // Price with direction indicator
    let priceClass = "price-neutral";
    let arrow = "•";
    if (r.tick_dir > 0) {
      priceClass = "price-up";
      arrow = "▲";
    } else if (r.tick_dir < 0) {
      priceClass = "price-down";
      arrow = "▼";
    }

    // SR Confirmed
    let srCell = "-";
    if (r.sr_confirmed) {
      const isLong = r.sr_confirmed.dir === "LONG";
      const pctClass = isLong ? "sr-pct-long" : "sr-pct-short";
      const arr = isLong ? "▲" : "▼";
      const erBadge = (r.sr_confirmed.vol_type === "ER")
        ? `<span class="badge-er" title="Adaptive Efficiency Ratio (Chop Filter)">ER ${Math.round((r.sr_confirmed.eff_ratio || 0) * 100)}%</span>`
        : "";
      srCell = `
        <div class="sr-tag">
          <span>${r.sr_confirmed.level_str}</span>
          <span class="${pctClass}">[${r.sr_confirmed.dir || ""} ${arr} ${Math.abs(r.sr_confirmed.pct || 0).toFixed(2)}%]</span>
          ${erBadge}
        </div>
      `;
    }

    // SR Next (Live) + Corridor Trigger Distances & Flow
    let nextCell = "-";
    if (r.sr_next && r.sr_next.active) {
      const isLong = r.sr_next.dir === "LONG";
      const pillClass = isLong ? "next-sr-long" : "next-sr-short";
      const arr = isLong ? "▲" : "▼";
      nextCell = `
        <span class="next-sr-pill ${pillClass}">
          ${escapeHtml(r.sr_next.dir || "")} ${arr} ${escapeHtml(r.sr_next.price_str || "")} (${Math.abs(r.sr_next.pct || 0).toFixed(2)}%)
        </span>
      `;
    } else if (r.sr_next) {
      const sn = r.sr_next;
      const upTxt = sn.up_dist_pct !== null && sn.up_dist_pct !== undefined ? `+${sn.up_dist_pct.toFixed(2)}%` : "-";
      const dnTxt = sn.dn_dist_pct !== null && sn.dn_dist_pct !== undefined ? `-${sn.dn_dist_pct.toFixed(2)}%` : "-";
      const parts = [];
      if (sn.agg_buy_pct !== null && sn.agg_buy_pct !== undefined) {
        const bPct = Math.round(sn.agg_buy_pct);
        const fCol = bPct >= 55 ? "var(--color-green)" : (bPct <= 45 ? "var(--color-red)" : "var(--text-secondary)");
        parts.push(`<span style="color: ${fCol};">AggBuy ${bPct}%</span>`);
      }
      if (sn.oi_delta_pct !== null && sn.oi_delta_pct !== undefined) {
        const oiSign = sn.oi_delta_pct >= 0 ? "+" : "";
        const oiCol = sn.oi_delta_pct >= 0 ? "var(--text-secondary)" : "var(--color-amber)";
        parts.push(`<span style="color: ${oiCol};">OI ${oiSign}${sn.oi_delta_pct.toFixed(1)}%</span>`);
      }
      const flowLine = parts.length > 0 ? `<div class="aq-sub-line">${parts.join(" | ")}</div>` : "";
      const feLine = r.fvg_er
        ? `<div class="aq-sub-line">FVG ${r.fvg_er.bull_fvgs}B/${r.fvg_er.bear_fvgs}S | Step ${Number(r.fvg_er.step_pct || 0).toFixed(1)}% | Rank ${r.fvg_er.rank_score || 0}${r.fvg_er.skip_reason ? " | " + escapeHtml(r.fvg_er.skip_reason) : ""}</div>`
        : "";
      nextCell = `
        <div class="sr-corridor-wrap">
          <div class="aq-dist-line">
            <span style="color: var(--color-green);">Naik ${upTxt}</span>
            <span class="aq-sep-pipe">|</span>
            <span style="color: var(--color-red);">Turun ${dnTxt}</span>
          </div>
          ${flowLine}
          ${feLine}
        </div>
      `;
    }

    // Funding Protection Info
    let fundingHtml = `<span style="color: var(--text-muted); font-size: 11px;">-</span>`;
    if (r.funding && r.funding.rate_str && r.funding.rate_str !== "--") {
      const f = r.funding;
      let condClass = "funding-neutral";
      let condText = "NEUTRAL";
      if (f.condition === "AVOID_PAYING") {
        condClass = f.is_danger ? "funding-avoid-danger" : "funding-avoid";
        condText = f.is_danger ? "AVOID (DANGER)" : "AVOID";
      } else if (f.condition === "RECEIVE_FUNDING") {
        condClass = "funding-receive";
        condText = "RECEIVE +FEE";
      }

      const rateVal = f.rate_pct || 0;
      const rateCol = rateVal > 0 ? "var(--color-green)" : (rateVal < 0 ? "var(--color-red)" : "var(--text-muted)");
      fundingHtml = `
        <div class="funding-cell">
          <div class="funding-rate" style="color: ${rateCol};">${f.rate_str}</div>
          <div class="funding-countdown">${f.countdown_str}</div>
          <span class="funding-cond-pill ${condClass}">${condText}</span>
        </div>
      `;
    }

    // Position & Exit
    let posHtml = `<span style="color: var(--text-muted); font-size: 12px;">FLAT • Menunggu step</span>`;
    let exitHtml = `<span style="color: var(--text-muted);">-</span>`;
    let upnlHtml = `<span style="color: var(--text-muted);">-</span>`;

    if (r.pos_status && r.pos_status !== "FLAT" && r.pos_status !== "ACTIVE") {
      posHtml = `<span style="color: var(--color-amber);">${r.pos_status}</span>`;
    } else if (r.legs && r.legs.length > 0) {
      posHtml = "";
      exitHtml = "";
      upnlHtml = "";

      for (const leg of r.legs) {
        const isLong = leg.side === 1;
        const tagClass = isLong ? "tag-long" : "tag-short";
        const arr = isLong ? "▲" : "▼";

        posHtml += `
          <div class="leg-row">
            <span class="tag-side ${tagClass}">${arr} ${leg.tag}</span>
            <span>${leg.qty_str} @ ${leg.entry_str}</span>
          </div>
        `;

        if (leg.limit_exit_price_str) {
          exitHtml += `
            <div class="leg-row">
              <span class="tag-trail" style="color: var(--color-cyan); border-color: var(--color-cyan);">LIMIT EXIT @ ${leg.limit_exit_price_str}</span>
            </div>
          `;
        } else if ((leg.trail_strategy === "auto_quant" || leg.trail_strategy === "auto_quant_v2") && leg.aq_state) {
          const aqSt = String(leg.aq_state || "MONITOR").toUpperCase();
          let stClass = "aq-state-monitor";
          if (aqSt === "HOLD") stClass = "aq-state-hold";
          else if (aqSt === "LOCK") stClass = "aq-state-lock";
          else if (aqSt === "WATCH") stClass = "aq-state-watch";
          else if (aqSt === "EXIT") stClass = "aq-state-exit";

          const lvlTxt = leg.aq_floor_str
            ? `Floor ${leg.aq_floor_str}${leg.trail_roi_hint || ""}`
            : (leg.aq_sl_str ? `SL ${leg.aq_sl_str}${leg.act_hint || ""}` : "");
          const tgtTxt = (leg.aq_target_px_str && leg.aq_target_label)
            ? `${escapeHtml(leg.aq_target_label)} @ ${escapeHtml(leg.aq_target_px_str)}${leg.aq_target_pct !== null && leg.aq_target_pct !== undefined ? ` (${leg.aq_target_pct >= 0 ? "+" : ""}${leg.aq_target_pct.toFixed(1)}%)` : ""}`
            : "";

          exitHtml += `
            <div class="leg-row aq-exit-col">
              <div class="aq-exit-top">
                <span class="aq-state-tag ${stClass}">${escapeHtml(aqSt)}</span>
                <span class="aq-lvl-txt">${escapeHtml(lvlTxt)}</span>
              </div>
              <div class="aq-sub-line">${escapeHtml(leg.aq_reason || "")}${tgtTxt ? ` | ${tgtTxt}` : ""}</div>
            </div>
          `;
        } else if (leg.trail_active || ((leg.trail_strategy === "follow_sr" || leg.trail_strategy === "sr_flip" || leg.trail_strategy === "fvg_er_quant" || leg.trail_strategy === "atr_wide" || leg.trail_strategy === "atr_scalp" || leg.trail_strategy === "quant_v2") && leg.trail_level_str)) {
          const roiHint = leg.trail_roi_hint ? ` ${leg.trail_roi_hint}` : "";
          const trTag = leg.trail_strategy === "follow_sr" ? "SR SL ≈" : (leg.trail_strategy === "sr_flip" ? "HOLD -> EXIT " : (leg.trail_strategy === "fvg_er_quant" ? "FVG+ER " : (leg.trail_strategy === "atr_wide" ? "ATR-W ≈" : (leg.trail_strategy === "quant_v2" ? "Q2 ≈" : (leg.trail_strategy === "atr_scalp" ? "SCALP ≈" : "TRAIL ≈")))));
          exitHtml += `
            <div class="leg-row">
              <span class="tag-trail">${trTag}${leg.trail_level_str}${roiHint}</span>
            </div>
          `;
        } else {
          let slDarurat = leg.sl_price_str ? ` | SL ${leg.sl_price_str}` : "";
          const actHint = leg.act_hint ? ` ${leg.act_hint}` : "";
          const isLiveOpposing = r.sr_next && r.sr_next.active && ((leg.side === -1 && r.sr_next.dir === "LONG") || (leg.side === 1 && r.sr_next.dir === "SHORT"));
          const canLiveSl = r.live_sr_cut_loss !== false;
          const slTag = (isLiveOpposing && canLiveSl)
            ? `<span class="tag-sl-next" style="background: var(--pill-red-bg); border-color: var(--color-red); color: var(--color-red); font-weight: 700;">CUT LOSS LIVE</span>`
            : (canLiveSl
                ? `<span class="tag-sl-next" title="SL Next S/R bar close & Cut loss instan saat S/R berlawanan live">SL Next / Live S/R</span>`
                : `<span class="tag-sl-next" title="SL Next S/R bar close saja (Live Cut nonaktif)">SL Next S/R (Bar Close)</span>`);
          exitHtml += `
            <div class="leg-row">
              ${slTag}
              <span style="color: var(--color-cyan); font-size: 11px;">Act ${leg.act_price_str}${actHint}${slDarurat}</span>
            </div>
          `;
        }

        const upnlCol = leg.upnl >= 0 ? "var(--color-green)" : "var(--color-red)";
        upnlHtml += `
          <div class="leg-row" style="justify-content: flex-end; color: ${upnlCol}; font-weight: 600;">
            <span>${leg.upnl_str} (${leg.roi >= 0 ? "+" : ""}${leg.roi.toFixed(1)}%)</span>
          </div>
        `;
      }
    }

    const tfBadge = r.interval ? ` <span class="tag-tf" title="Timeframe koin">${r.interval.toUpperCase()}</span>` : "";
    const levBadge = r.leverage ? ` <span class="tag-lev" title="Leverage aktif koin">x${r.leverage}</span>` : "";

    // Badge Sinyal / Indikator per koin
    let indBadge = "";
    if (r.vol_type === "ER") {
      indBadge = ` <span class="tag-ind-er" title="Adaptive Efficiency Ratio">ER ${r.er_len || 20}|${r.er_tr_len || 100}</span>`;
    } else if (r.vol_type === "ATR") {
      const isAnchor = (r.line_mode || "Anchor").toLowerCase().includes("anchor") && !(r.line_mode || "").toLowerCase().includes("without");
      const name = isAnchor ? "Anchor+ATR" : "ATR";
      indBadge = ` <span class="tag-ind-atr" title="ATR VolStep">${name}(${r.vol_len || 200})</span>`;
    } else {
      const isAnchor = (r.line_mode || "Anchor").toLowerCase().includes("anchor") && !(r.line_mode || "").toLowerCase().includes("without");
      const name = isAnchor ? "Anchor+StDev" : "StDev";
      indBadge = ` <span class="tag-ind-stdev" title="StDev VolStep">${name}(${r.vol_len || 200})</span>`;
    }
    if (r.fvg_er) {
      const fe = r.fvg_er;
      const regCls = fe.passed
        ? (fe.regime === "UP" ? "reg-up" : "reg-down")
        : "reg-chop";
      const regTxt = fe.passed ? `${fe.regime} ${fe.top_score}/3` : `${fe.regime || "CHOP"}`;
      indBadge += ` <span class="badge-fvg-reg ${regCls}" title="${escapeHtml(fe.skip_reason || "Clean Regime")} | FVG ${fe.bull_fvgs}B/${fe.bear_fvgs}S | Rank ${fe.rank_score}">${regTxt}</span>`;
    }

    // 1. Table HTML (Desktop)
    tableHtml += `
      <tr>
        <td class="cell-coin">${r.symbol}${tfBadge}${levBadge}${indBadge}</td>
        <td>
          <div class="cell-price ${priceClass}">
            <span>${arrow}</span>
            <span>${r.price_str}</span>
          </div>
        </td>
        <td class="cell-countdown">${r.countdown}</td>
        <td>${srCell}</td>
        <td>${nextCell}</td>
        <td>${posHtml}</td>
        <td>${exitHtml}</td>
        <td class="cell-funding">${fundingHtml}</td>
        <td style="text-align: right;">${upnlHtml}</td>
      </tr>
    `;

    // 2. Mobile Cards HTML (Mobile-Friendly Reflow)
    cardsHtml += `
      <div class="market-card">
        <div class="market-card-top">
          <div class="market-card-coin-wrap">
            <span class="market-card-sym">${r.symbol}${tfBadge}${levBadge}${indBadge}</span>
            <span class="market-card-timer">${r.countdown}</span>
          </div>
          <div class="market-card-price ${priceClass}">
            <span>${arrow}</span>
            <span>${r.price_str}</span>
          </div>
        </div>

        <div class="market-card-grid">
          <div class="market-card-cell">
            <span class="cell-heading">SR Confirmed</span>
            <div class="cell-content">${srCell}</div>
          </div>
          <div class="market-card-cell">
            <span class="cell-heading">SR Next (Live)</span>
            <div class="cell-content">${nextCell}</div>
          </div>
          <div class="market-card-cell">
            <span class="cell-heading">Posisi Aktif</span>
            <div class="cell-content">${posHtml}</div>
          </div>
          <div class="market-card-cell">
            <span class="cell-heading">Exit / Trailing</span>
            <div class="cell-content">${exitHtml}</div>
          </div>
          <div class="market-card-cell" style="grid-column: 1 / -1;">
            <span class="cell-heading">Funding Fee (Settlement)</span>
            <div class="cell-content">${fundingHtml}</div>
          </div>
        </div>

        <div class="market-card-footer">
          <span class="cell-heading">Unrealized PnL</span>
          <div class="cell-content">${upnlHtml}</div>
        </div>
      </div>
    `;
  }

  if (lastMarketHtmlCache !== tableHtml) {
    marketTableBody.innerHTML = tableHtml;
    lastMarketHtmlCache = tableHtml;
  }
  if (marketCardsList && lastCardsHtmlCache !== cardsHtml) {
    marketCardsList.innerHTML = cardsHtml;
    lastCardsHtmlCache = cardsHtml;
  }

  // Render Pagination (Max 3 Coins per Page)
  renderMarketPagination(totalItems, totalPages, startIndex, endIndex);
}

let lastHeatmapHtmlCache = "";
let lastHeatmapCardsCache = "";
let lastHeatmapRows = [];
let lastHeatmapScalpSamples = null;
let lastHeatmapCfgSum = null;
let currentHeatmapPage = 1;
const HEATMAP_PAGE_SIZE = 5;

function renderHeatmapSection(rows, scalpSamples, cfgSum, fromPaginator = false, botStatus = lastBotStatus) {
  const sec = document.getElementById("heatmapSection");
  if (!sec) return;
  if (!fromPaginator) {
    lastHeatmapScalpSamples = scalpSamples;
    lastHeatmapCfgSum = cfgSum;
  }
  const st = (botStatus || "STOPPED").toUpperCase();
  if (st === "STOPPED") {
    lastHeatmapRows = [];
    lastHeatmapHtmlCache = "";
    lastHeatmapCardsCache = "";
    currentHeatmapPage = 1;
    sec.style.display = "none";
    return;
  }
  const list = Array.isArray(rows) ? rows : [];
  lastHeatmapRows = list;
  const isQ2Mode = (cfgSum?.bot_mode === "quant_ml_v2") || (cfgSum?.trail_strategy === "quant_v2");
  const isScalpMode = isQ2Mode || (cfgSum?.bot_mode === "atr_scalp_ml") || (cfgSum?.trail_strategy === "atr_scalp");
  if (list.length === 0 && !isScalpMode) {
    sec.style.display = "none";
    return;
  }
  sec.style.display = "";

  const eligCount = list.filter(x => x.eligible).length;
  const badge = document.getElementById("heatmapMetaBadge");
  if (badge) {
    const mlArch = isQ2Mode
      ? ((cfgSum?.quant_v2_use_dl || cfgSum?.q2_use_dl) ? "1m ResMLP+EW" : "5m EW-ML")
      : "Dual-ML";
    const mlInfo = (scalpSamples && scalpSamples > 0) ? `${mlArch} ${scalpSamples} sampel` : `${mlArch} standby`;
    const poolN = cfgSum?.all_coin_pool_len ? ` | WS ${cfgSum.all_coin_pool_len} koin` : "";
    const mutedN = cfgSum?.scalp_muted_count > 0 ? ` | Muted ${cfgSum.scalp_muted_count}` : "";
    const chopTag = cfgSum?.market_chop_active ? " | CHOP BRAKE!" : "";
    badge.textContent = `${eligCount}/${list.length} lolos gate | ${mlInfo}${poolN}${mutedN}${chopTag}`;
  }

  const tbody = document.getElementById("heatmapTableBody");
  const cardsEl = document.getElementById("heatmapCardsList");
  const pagEl = document.getElementById("heatmapPagination");
  if (list.length === 0) {
    currentHeatmapPage = 1;
    if (pagEl) pagEl.style.display = "none";
    const emptyT = `<tr class="empty-row"><td colspan="10">Menunggu bar tertutup pertama untuk menyusun Heatmap 20 koin...</td></tr>`;
    if (tbody && lastHeatmapHtmlCache !== emptyT) {
      tbody.innerHTML = emptyT;
      lastHeatmapHtmlCache = emptyT;
    }
    const emptyC = `<div class="card-empty-state">Menunggu bar tertutup pertama untuk menyusun Heatmap 20 koin...</div>`;
    if (cardsEl && lastHeatmapCardsCache !== emptyC) {
      cardsEl.innerHTML = emptyC;
      lastHeatmapCardsCache = emptyC;
    }
    return;
  }

  const totalItems = list.length;
  const totalPages = Math.max(1, Math.ceil(totalItems / HEATMAP_PAGE_SIZE));
  if (currentHeatmapPage > totalPages) currentHeatmapPage = totalPages;
  if (currentHeatmapPage < 1) currentHeatmapPage = 1;
  const startIndex = (currentHeatmapPage - 1) * HEATMAP_PAGE_SIZE;
  const endIndex = Math.min(startIndex + HEATMAP_PAGE_SIZE, totalItems);
  const pageRows = list.slice(startIndex, endIndex);

  let tHtml = "";
  let cHtml = "";
  pageRows.forEach((h, i) => {
    const rankPos = startIndex + i + 1;
    const rankPct = Math.round((h.hm_rank || 0) * 100);
    const chg = Number(h.chg_24h_pct || 0);
    const chgCol = chg >= 0 ? "var(--color-green)" : "var(--color-red)";
    const heatBg = h.eligible
      ? (rankPct >= 70 ? "rgba(74, 222, 128, 0.20)" : "rgba(56, 189, 248, 0.18)")
      : "rgba(148, 163, 184, 0.12)";
    const heatCol = h.eligible
      ? (rankPct >= 70 ? "var(--color-green)" : "var(--color-cyan)")
      : "var(--text-muted)";
    const gatePill = h.eligible
      ? `<span class="pill" style="background: var(--pill-green-bg); color: var(--color-green); border-color: var(--color-green);">LOLOS</span>`
      : `<span class="pill" style="background: rgba(148,163,184,0.12); color: var(--text-muted);" title="${escapeHtml(h.reason || "")}">${escapeHtml(h.reason || "FILTER")}</span>`;
    const oiD = Number(h.oi_delta_pct || 0);
    const liqUsd = Number(h.liq_5m_usd || 0);
    const liqTxt = liqUsd >= 1_000_000
      ? `$${(liqUsd / 1_000_000).toFixed(1)}M`
      : (liqUsd >= 1000 ? `$${(liqUsd / 1000).toFixed(1)}k` : (liqUsd > 0 ? `$${Math.round(liqUsd)}` : "$0"));

    const pfVal = Number(h.coin_pf !== undefined ? h.coin_pf : 1.0);
    const pfCol = pfVal >= 1.1 ? "var(--color-green)" : (pfVal < 0.9 ? "var(--color-red)" : "var(--text-primary)");
    const spBp = Number(h.spread_bp || 0);
    const spTxt = spBp > 0 ? `${spBp.toFixed(1)}bp` : "-";

    tHtml += `
      <tr>
        <td style="font-weight: 700;">#${rankPos}</td>
        <td><strong>${escapeHtml(h.symbol)}</strong></td>
        <td style="text-align: right; color: ${chgCol}; font-weight: 600;">${chg >= 0 ? "+" : ""}${chg.toFixed(1)}%</td>
        <td style="text-align: right;"><span style="padding: 2px 6px; border-radius: 4px; background: ${heatBg}; color: ${heatCol}; font-weight: 700;">${rankPct}%</span></td>
        <td style="text-align: right;">${Number(h.step_bp || 0).toFixed(0)}bp</td>
        <td style="text-align: right;">${Number(h.atr14_bp || 0).toFixed(0)}bp</td>
        <td style="text-align: right;"><span style="color: ${pfCol}; font-weight: 600;">${pfVal.toFixed(2)}</span> / ${Number(h.er30 || 0).toFixed(2)}</td>
        <td style="text-align: right;">${oiD >= 0 ? "+" : ""}${oiD.toFixed(2)}% / ${liqTxt}</td>
        <td style="text-align: right;">${spTxt}</td>
        <td style="text-align: center;">${gatePill}</td>
      </tr>
    `;

    cHtml += `
      <div class="market-card" style="padding: 10px 12px;">
        <div class="market-card-header" style="margin-bottom: 6px;">
          <div><strong>#${rankPos} ${escapeHtml(h.symbol)}</strong> <span style="color: ${chgCol}; font-size: 12px;">(${chg >= 0 ? "+" : ""}${chg.toFixed(1)}%)</span></div>
          <div><span style="padding: 2px 6px; border-radius: 4px; background: ${heatBg}; color: ${heatCol}; font-weight: 700; font-size: 11px;">Heat ${rankPct}%</span> ${gatePill}</div>
        </div>
        <div style="display: flex; flex-wrap: wrap; gap: 10px; font-size: 11px; color: var(--text-muted);">
          <span>Step: ${Number(h.step_bp || 0).toFixed(0)}bp</span>
          <span>ATR14: ${Number(h.atr14_bp || 0).toFixed(0)}bp</span>
          <span style="color: ${pfCol};">PF: ${pfVal.toFixed(2)}</span>
          <span>ER30: ${Number(h.er30 || 0).toFixed(2)}</span>
          <span>OI Δ: ${oiD >= 0 ? "+" : ""}${oiD.toFixed(2)}%</span>
          <span>Liq5m: ${liqTxt}</span>
          <span>Sprd: ${spTxt}</span>
        </div>
      </div>
    `;
  });

  if (tbody && lastHeatmapHtmlCache !== tHtml) {
    tbody.innerHTML = tHtml;
    lastHeatmapHtmlCache = tHtml;
  }
  if (cardsEl && lastHeatmapCardsCache !== cHtml) {
    cardsEl.innerHTML = cHtml;
    lastHeatmapCardsCache = cHtml;
  }
  renderPaginationBar({
    pagId: "heatmapPagination",
    infoId: "heatmapPaginationInfo",
    prevId: "btnPrevHeatmapPage",
    nextId: "btnNextHeatmapPage",
    numsId: "heatmapPageNumbers",
    total: totalItems,
    pageSize: HEATMAP_PAGE_SIZE,
    currentPage: currentHeatmapPage,
    totalPages,
    start: startIndex,
    end: endIndex,
    unitLabel: "Koin",
    goToFnName: "goToHeatmapPage",
  });
}

function changeHeatmapPage(delta) {
  const totalPages = Math.max(1, Math.ceil((lastHeatmapRows?.length || 0) / HEATMAP_PAGE_SIZE));
  const next = currentHeatmapPage + delta;
  if (next >= 1 && next <= totalPages) {
    currentHeatmapPage = next;
    renderHeatmapSection(lastHeatmapRows, lastHeatmapScalpSamples, lastHeatmapCfgSum || { bot_mode: "atr_scalp_ml" }, true, lastBotStatus);
  }
}

function goToHeatmapPage(p) {
  currentHeatmapPage = p;
  renderHeatmapSection(lastHeatmapRows, lastHeatmapScalpSamples, lastHeatmapCfgSum || { bot_mode: "atr_scalp_ml" }, true, lastBotStatus);
}

function buildPaginationTokens(currentPage, totalPages, isCompact) {
  if (totalPages <= 1) return [{ type: "page", page: 1 }];
  if (isCompact) {
    if (totalPages <= 4) {
      return Array.from({ length: totalPages }, (_, i) => ({ type: "page", page: i + 1 }));
    }
    if (currentPage <= 2) {
      return [
        { type: "page", page: 1 },
        { type: "page", page: 2 },
        { type: "ellipsis" },
        { type: "page", page: totalPages },
      ];
    }
    if (currentPage >= totalPages - 1) {
      return [
        { type: "page", page: 1 },
        { type: "ellipsis" },
        { type: "page", page: totalPages - 1 },
        { type: "page", page: totalPages },
      ];
    }
    return [
      { type: "page", page: 1 },
      { type: "ellipsis" },
      { type: "page", page: currentPage },
      { type: "ellipsis" },
      { type: "page", page: totalPages },
    ];
  }

  if (totalPages <= 7) {
    return Array.from({ length: totalPages }, (_, i) => ({ type: "page", page: i + 1 }));
  }
  if (currentPage <= 3) {
    return [1, 2, 3, 4].map(page => ({ type: "page", page }))
      .concat([{ type: "ellipsis" }, { type: "page", page: totalPages }]);
  }
  if (currentPage >= totalPages - 2) {
    return [{ type: "page", page: 1 }, { type: "ellipsis" }].concat(
      [totalPages - 3, totalPages - 2, totalPages - 1, totalPages].map(page => ({ type: "page", page }))
    );
  }
  return [
    { type: "page", page: 1 },
    { type: "ellipsis" },
    { type: "page", page: currentPage - 1 },
    { type: "page", page: currentPage },
    { type: "page", page: currentPage + 1 },
    { type: "ellipsis" },
    { type: "page", page: totalPages },
  ];
}

const activePaginationOpts = {};

function renderPaginationBar(opts) {
  const pagEl = document.getElementById(opts.pagId);
  if (!pagEl) return;
  activePaginationOpts[opts.pagId] = opts;
  if (opts.total <= opts.pageSize) {
    pagEl.style.display = "none";
    return;
  }
  pagEl.style.display = "flex";

  const infoEl = document.getElementById(opts.infoId);
  if (infoEl) {
    infoEl.textContent = `Menampilkan ${opts.start + 1}-${opts.end} dari ${opts.total} ${opts.unitLabel} (Hal ${opts.currentPage}/${opts.totalPages})`;
  }

  const btnPrev = document.getElementById(opts.prevId);
  const btnNext = document.getElementById(opts.nextId);
  if (btnPrev) btnPrev.disabled = (opts.currentPage === 1);
  if (btnNext) btnNext.disabled = (opts.currentPage === opts.totalPages);

  const pageNumsEl = document.getElementById(opts.numsId);
  if (pageNumsEl) {
    const isCompact = (typeof window !== "undefined" ? window.innerWidth <= 640 : false);
    const tokens = buildPaginationTokens(opts.currentPage, opts.totalPages, isCompact);
    let numHtml = "";
    for (const tok of tokens) {
      if (tok.type === "ellipsis") {
        numHtml += `<span class="page-ellipsis" aria-hidden="true">..</span>`;
      } else {
        const p = tok.page;
        const isAct = (p === opts.currentPage);
        const curAttr = isAct ? ` aria-current="page"` : "";
        numHtml += `<button type="button" class="btn-page-num ${isAct ? "active" : ""}" aria-label="Halaman ${p}"${curAttr} onclick="${opts.goToFnName}(${p})">${p}</button>`;
      }
    }
    pageNumsEl.innerHTML = numHtml;
  }
}

function renderMarketPagination(total, totalPages, start, end) {
  renderPaginationBar({
    pagId: "marketPagination",
    infoId: "marketPaginationInfo",
    prevId: "btnPrevMarketPage",
    nextId: "btnNextMarketPage",
    numsId: "marketPageNumbers",
    total,
    pageSize: MARKET_PAGE_SIZE,
    currentPage: currentMarketPage,
    totalPages,
    start,
    end,
    unitLabel: "Koin",
    goToFnName: "goToMarketPage",
  });
}

function changeMarketPage(delta) {
  const totalPages = Math.max(1, Math.ceil((lastMarketRows?.length || 0) / MARKET_PAGE_SIZE));
  const next = currentMarketPage + delta;
  if (next >= 1 && next <= totalPages) {
    currentMarketPage = next;
    renderMarketData(lastMarketRows, true);
  }
}

function goToMarketPage(p) {
  currentMarketPage = p;
  renderMarketData(lastMarketRows, true);
}


function switchTradeView(view) {
  currentTradeView = view;
  const btnList = document.getElementById("btnTabTradesList");
  const btnLeaderboard = document.getElementById("btnTabCoinLeaderboard");
  const viewList = document.getElementById("viewTradesList");
  const viewLeaderboard = document.getElementById("viewCoinLeaderboard");

  if (view === "leaderboard") {
    btnLeaderboard?.classList.add("active");
    btnList?.classList.remove("active");
    if (viewLeaderboard) viewLeaderboard.style.display = "block";
    if (viewList) viewList.style.display = "none";
    renderCoinLeaderboard(lastTradesData);
  } else {
    btnList?.classList.add("active");
    btnLeaderboard?.classList.remove("active");
    if (viewList) viewList.style.display = "block";
    if (viewLeaderboard) viewLeaderboard.style.display = "none";
  }
}

function renderTradesTable(trades) {
  lastTradesData = trades || [];

  if (currentTradeView === "leaderboard") {
    renderCoinLeaderboard(lastTradesData);
  }

  if (!trades || trades.length === 0) {
    tradesTableBody.innerHTML = `
      <tr class="empty-row">
        <td colspan="8">Belum ada trade yang ditutup pada sesi ini.</td>
      </tr>
    `;
    tradeCountBadge.textContent = "0 trade";
    return;
  }

  tradeCountBadge.textContent = `${trades.length} trade`;
  let html = "";
  for (const t of trades) {
    const realizedVal = (t.realized_pnl !== undefined) ? t.realized_pnl : (t.pnl || 0);
    const netVal = (t.net_pnl !== undefined) ? t.net_pnl : realizedVal;
    const feeVal = (t.fee !== undefined) ? t.fee : 0;
    const isWin = realizedVal > 0;
    const col = isWin ? "var(--color-green)" : "var(--color-red)";
    const netCol = netVal >= 0 ? "var(--color-green)" : "var(--color-red)";
    const sideCol = t.side.includes("LONG") ? "var(--color-green)" : "var(--color-red)";

    let reasonHtml = `<div>${t.reason}</div>`;
    if (t.fills_count > 1 && t.fills_str) {
      reasonHtml += `<div style="font-size: 10px; color: var(--color-cyan); margin-top: 2px; font-family: monospace;">${t.fills_count} fills: ${t.fills_str}</div>`;
    }

    let pnlHtml = `
      <div style="font-weight: 600; color: ${col};">${realizedVal >= 0 ? "+" : ""}${realizedVal.toFixed(2)}</div>
    `;
    if (t.net_pnl !== undefined && t.fee !== undefined) {
      const entryFee = (t.entry_fee !== undefined) ? t.entry_fee : (feeVal / 2);
      const exitFee = (t.exit_fee !== undefined) ? t.exit_fee : (feeVal / 2);
      const feeDetail = (entryFee > 0 && exitFee > 0) ? ` [Buka: ${entryFee.toFixed(2)}, Tutup: ${exitFee.toFixed(2)}]` : "";
      pnlHtml += `
        <div style="font-size: 10.5px; color: var(--text-muted); font-weight: 400; margin-top: 2px;">
          Net: <span style="color: ${netCol}; font-weight: 500;">${netVal >= 0 ? "+" : ""}${netVal.toFixed(2)}</span>
          <span style="opacity: 0.85;" title="Total Fee: -$${Math.abs(feeVal).toFixed(2)}${feeDetail}">(Fee: -$${Math.abs(feeVal).toFixed(2)}${feeDetail})</span>
        </div>
      `;
    }

    html += `
      <tr>
        <td>${t.time}</td>
        <td style="font-weight: 600;">${t.sym}</td>
        <td style="color: ${sideCol}; font-weight: 500;">${t.side}</td>
        <td style="text-align: right;">${t.entry_str}</td>
        <td style="text-align: right;">${t.exit_str}</td>
        <td>${reasonHtml}</td>
        <td style="text-align: right; color: ${col};">${t.move >= 0 ? "+" : ""}${t.move.toFixed(2)}%</td>
        <td style="text-align: right;">${pnlHtml}</td>
      </tr>
    `;
  }
  tradesTableBody.innerHTML = html;
}

function renderCoinLeaderboard(trades) {
  const container = document.getElementById("coinLeaderboardCards");
  const summaryBar = document.getElementById("coinLeaderboardSummaryBar");
  if (!container) return;

  if (!trades || trades.length === 0) {
    if (summaryBar) summaryBar.innerHTML = "";
    container.innerHTML = `
      <div style="padding: 24px; text-align: center; color: var(--text-muted); font-size: 13px; border: 1px dashed var(--border-subtle); grid-column: 1 / -1;">
        Belum ada histori trade untuk menghitung rapor PnL per-koin pada sesi ini.
      </div>
    `;
    return;
  }

  // Aggregate by sym
  const statsBySym = {};
  let totalGross = 0;
  let totalFees = 0;
  let totalNet = 0;
  let totalWins = 0;
  let totalLosses = 0;

  for (const t of trades) {
    const sym = t.sym || "UNKNOWN";
    if (!statsBySym[sym]) {
      statsBySym[sym] = {
        sym: sym,
        tradesCount: 0,
        wins: 0,
        losses: 0,
        realizedPnl: 0,
        netPnl: 0,
        fee: 0,
        entryFee: 0,
        exitFee: 0,
        interval: t.interval || (coinOverrides[sym]?.interval) || (currentConfig?.interval) || "1m",
        strategy: t.strategy || (coinOverrides[sym]?.trail_strategy) || (currentConfig?.trail_strategy) || "SINGLE",
        marginInfo: t.margin_info || (coinOverrides[sym]?.margin_type === "fixed" ? `$${coinOverrides[sym]?.margin_fixed} Fixed` : `${coinOverrides[sym]?.margin_pct || currentConfig?.margin_pct || 25}% Pct`),
      };
    }

    const s = statsBySym[sym];
    s.tradesCount += 1;

    const realizedVal = (t.realized_pnl !== undefined) ? t.realized_pnl : (t.pnl || 0);
    const netVal = (t.net_pnl !== undefined) ? t.net_pnl : realizedVal;
    const feeVal = (t.fee !== undefined) ? Math.abs(t.fee) : 0;
    const entryFee = (t.entry_fee !== undefined) ? Math.abs(t.entry_fee) : (feeVal / 2);
    const exitFee = (t.exit_fee !== undefined) ? Math.abs(t.exit_fee) : (feeVal / 2);

    s.realizedPnl += realizedVal;
    s.netPnl += netVal;
    s.fee += feeVal;
    s.entryFee += entryFee;
    s.exitFee += exitFee;

    if (netVal > 0) {
      s.wins += 1;
      totalWins += 1;
    } else {
      s.losses += 1;
      totalLosses += 1;
    }

    totalGross += realizedVal;
    totalFees += feeVal;
    totalNet += netVal;
  }

  // Render Aggregate Summary Bar
  if (summaryBar) {
    const aggNetCol = totalNet >= 0 ? "var(--color-green)" : "var(--color-red)";
    const aggWinRate = (trades.length > 0) ? ((totalWins / trades.length) * 100).toFixed(1) : "0.0";
    summaryBar.innerHTML = `
      <div class="summary-metric">
        <span class="summary-metric-lbl">Total Koin Ditrading</span>
        <span class="summary-metric-val">${Object.keys(statsBySym).length} Koin</span>
      </div>
      <div class="summary-metric">
        <span class="summary-metric-lbl">Total Trade Selesai</span>
        <span class="summary-metric-val">${trades.length} (${totalWins}W / ${totalLosses}L • ${aggWinRate}%)</span>
      </div>
      <div class="summary-metric">
        <span class="summary-metric-lbl">Total Realized (Kotor)</span>
        <span class="summary-metric-val" style="color: ${totalGross >= 0 ? 'var(--color-green)' : 'var(--color-red)'};">${totalGross >= 0 ? '+' : ''}${totalGross.toFixed(2)} USDT</span>
      </div>
      <div class="summary-metric">
        <span class="summary-metric-lbl">Total Fee Binance</span>
        <span class="summary-metric-val" style="color: var(--color-amber);">-${totalFees.toFixed(2)} USDT</span>
      </div>
      <div class="summary-metric" style="border-left: 2px solid var(--border-subtle); padding-left: 8px;">
        <span class="summary-metric-lbl">Total Net Profit Riil</span>
        <span class="summary-metric-val" style="color: ${aggNetCol}; font-size: 15px;">${totalNet >= 0 ? '+' : ''}${totalNet.toFixed(2)} USDT</span>
      </div>
    `;
  }

  // Sort coins by netPnl descending (most profitable at top)
  const sorted = Object.values(statsBySym).sort((a, b) => b.netPnl - a.netPnl);

  let cardsHtml = "";
  sorted.forEach((c, idx) => {
    const isProfitable = c.netPnl >= 0;
    const netColor = isProfitable ? "var(--color-green)" : "var(--color-red)";
    const grossColor = c.realizedPnl >= 0 ? "var(--color-green)" : "var(--color-red)";
    const winRate = c.tradesCount > 0 ? ((c.wins / c.tradesCount) * 100).toFixed(1) : "0.0";
    const rankBadgeClass = idx === 0 && isProfitable ? "rank-badge-top" : "rank-badge-normal";

    cardsHtml += `
      <div class="leaderboard-card ${isProfitable ? 'card-win' : 'card-loss'}">
        <div class="leaderboard-card-header">
          <div class="leaderboard-coin-group">
            <span class="leaderboard-rank ${rankBadgeClass}">#${idx + 1}</span>
            <span class="leaderboard-sym">${escapeHtml(c.sym)}</span>
          </div>
          <div class="leaderboard-net-badge" style="color: ${netColor};">
            ${c.netPnl >= 0 ? '+' : ''}${c.netPnl.toFixed(2)} USDT
          </div>
        </div>

        <div class="leaderboard-pills-row">
          <span class="coin-param-pill">TF: <strong>${escapeHtml(c.interval)}</strong></span>
          <span class="coin-param-pill">Strategi: <strong>${escapeHtml(String(c.strategy).toUpperCase())}</strong></span>
          <span class="coin-param-pill">Margin: <strong>${escapeHtml(c.marginInfo)}</strong></span>
        </div>

        <div class="leaderboard-stats-grid">
          <div class="stat-box">
            <span class="stat-lbl">Win Rate</span>
            <span class="stat-val" style="color: ${Number(winRate) >= 50 ? 'var(--color-green)' : 'var(--color-red)'};">
              ${winRate}% <span class="stat-sub">(${c.wins}W / ${c.losses}L)</span>
            </span>
          </div>
          <div class="stat-box">
            <span class="stat-lbl">Realized PnL</span>
            <span class="stat-val" style="color: ${grossColor};">
              ${c.realizedPnl >= 0 ? '+' : ''}${c.realizedPnl.toFixed(2)}
            </span>
          </div>
          <div class="stat-box" style="grid-column: 1 / -1;">
            <div style="display: flex; justify-content: space-between; align-items: baseline;">
              <span class="stat-lbl">Total Fee (Buka + Tutup)</span>
              <span class="stat-val" style="color: var(--text-muted); font-size: 11px;">
                -${c.fee.toFixed(2)} USDT <span class="stat-sub" style="font-size: 10px;">[Buka: -${c.entryFee.toFixed(2)}, Tutup: -${c.exitFee.toFixed(2)}]</span>
              </span>
            </div>
          </div>
        </div>
      </div>
    `;
  });

  container.innerHTML = cardsHtml;
}

// =====================================================================
// CONSOLE LOGS POLLING & RENDERING
// =====================================================================
async function fetchLogs() {
  if (isLogsFetching) return;
  isLogsFetching = true;
  try {
    const res = await fetchWithTimeout(`/api/logs?after=${lastLogId}`, {}, 4500);
    if (!res.ok) return;
    const data = await res.json();
    if (data.logs && data.logs.length > 0) {
      appendLogs(data.logs);
      lastLogId = data.latest_id;
    }
  } catch (err) {
    // Ignore polling errors
  } finally {
    isLogsFetching = false;
  }
}

function appendLogs(logs) {
  const frag = document.createDocumentFragment();
  for (const l of logs) {
    const div = document.createElement("div");
    let lineClass = "line-info";
    if (l.level === "success" || l.style.includes("green")) lineClass = "line-success";
    else if (l.level === "error" || l.style.includes("red")) lineClass = "line-error";
    else if (l.level === "warning" || l.style.includes("yellow")) lineClass = "line-warning";
    else if (l.style.includes("dim")) lineClass = "line-dim";

    div.className = `console-line ${lineClass}`;
    div.innerHTML = `
      <span class="log-time">${l.time}</span>
      <span class="log-msg">${escapeHtml(l.msg)}</span>
    `;
    frag.appendChild(div);
  }
  consoleBox.appendChild(frag);

  if (chkAutoScroll.checked) {
    consoleBox.scrollTop = consoleBox.scrollHeight;
  }
}

function clearConsoleView() {
  consoleBox.innerHTML = `
    <div class="console-line line-dim">
      <span class="log-time">--:--:--</span>
      <span class="log-msg">Tampilan console dibersihkan.</span>
    </div>
  `;
}

// No-op stubs for backward-compatibility
function switchMonitorTab() {}
function handleCatClick() {}

// =====================================================================
// PIXELATED REAL-TIME EQUITY CURVE LINE RENDERER
// =====================================================================
function fmtUsdtAbs(val) {
  const n = Number(val || 0);
  const sign = n < 0 ? "-" : "";
  return `${sign}$${Math.abs(n).toLocaleString("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 2 })}`;
}

function fmtUsdtSigned(val) {
  const n = Number(val || 0);
  const sign = n >= 0 ? "+" : "-";
  return `${sign}$${Math.abs(n).toLocaleString("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 2 })}`;
}

function switchEquityView(mode) {
  equityViewMode = (mode === "session_pnl") ? "session_pnl" : "equity";
  const bEq = document.getElementById("btnEqModeEquity");
  const bSes = document.getElementById("btnEqModeSession");
  const isSes = (equityViewMode === "session_pnl");
  if (bEq) {
    bEq.classList.toggle("active", !isSes);
    bEq.setAttribute("aria-selected", String(!isSes));
  }
  if (bSes) {
    bSes.classList.toggle("active", isSes);
    bSes.setAttribute("aria-selected", String(isSes));
  }
  equitySelectedIdx = null;
  renderEquityStatsAndChart();
}

function renderEquityCurveSection(data) {
  if (data && Array.isArray(data.equity_history)) {
    const pts = data.equity_history.map(p => ({
      ts_ms: Number(p.ts_ms || 0),
      time: String(p.time || "--:--:--"),
      equity: Number(p.equity || 0),
      wallet: Number(p.wallet || 0),
      session_pnl: Number(p.session_pnl || 0),
    })).filter(p => Number.isFinite(p.equity) && p.equity > 0);

    // Extend rightmost point with live wallet+uPnL when bot is actively running
    if (data.account && data.status === "RUNNING") {
      const w = Number(data.account.wallet);
      const u = Number(data.account.upnl || 0);
      const liveEq = (Number.isFinite(w) && w > 0) ? Number((w + (Number.isFinite(u) ? u : 0)).toFixed(2)) : 0;
      const isArb = data.app_mode === "arbitrage";
      const liveSes = isArb && data.arb_summary && typeof data.arb_summary.net_usd === "number"
        ? Number(data.arb_summary.net_usd.toFixed(2))
        : Number(Number(data.account.session_pnl || 0).toFixed(2));
      if (liveEq > 0) {
        const lastPt = pts[pts.length - 1];
        if (!lastPt || Math.abs(liveEq - lastPt.equity) >= 0.01 || Math.abs(liveSes - lastPt.session_pnl) >= 0.01) {
          const d = new Date();
          const hh = String(d.getUTCHours()).padStart(2, "0");
          const mm = String(d.getUTCMinutes()).padStart(2, "0");
          const ss = String(d.getUTCSeconds()).padStart(2, "0");
          pts.push({
            ts_ms: Date.now(),
            time: `${hh}:${mm}:${ss}`,
            equity: liveEq,
            wallet: Number(w.toFixed(2)),
            session_pnl: liveSes,
          });
        }
      }
    }
    lastEquityPoints = pts;
    if (equitySelectedIdx !== null && equitySelectedIdx >= lastEquityPoints.length) {
      equitySelectedIdx = null;
    }
  }
  renderEquityStatsAndChart();
}

function getEquityPointValue(pt) {
  return equityViewMode === "session_pnl" ? Number(pt.session_pnl || 0) : Number(pt.equity || 0);
}

function renderEquityStatsAndChart() {
  const stateBox = document.getElementById("equityChartState");
  const stateMsg = document.getElementById("equityChartStateMsg");
  const retryBtn = document.getElementById("btnRetryEquity");
  const badge = document.getElementById("equityDeltaBadge");
  const sStart = document.getElementById("eqStatStart");
  const sCurr = document.getElementById("eqStatCurrent");
  const sPeak = document.getElementById("eqStatPeak");
  const sDd = document.getElementById("eqStatMaxDd");
  const readoutEl = document.getElementById("equityPointReadout");

  const pts = lastEquityPoints || [];

  if (equityFetchState === "loading") {
    if (stateBox) {
      stateBox.hidden = false;
      stateBox.classList.remove("is-error");
    }
    if (stateMsg) stateMsg.textContent = "Memuat riwayat kurva ekuitas dari server...";
    if (retryBtn) retryBtn.hidden = true;
    if (badge) {
      badge.textContent = "MEMUAT";
      badge.className = "panel-badge equity-delta-badge is-flat";
    }
    if (sStart) sStart.textContent = "-";
    if (sCurr) sCurr.textContent = "-";
    if (sPeak) sPeak.textContent = "-";
    if (sDd) sDd.textContent = "-";
    if (readoutEl) readoutEl.textContent = "Memuat titik ekuitas real-time...";
    drawPixelEquityCurve();
    return;
  }

  if (equityFetchState === "error") {
    if (stateBox) {
      stateBox.hidden = false;
      stateBox.classList.add("is-error");
    }
    if (stateMsg) stateMsg.textContent = "Gagal mengambil data status dari server. Periksa koneksi lalu klik Muat Ulang.";
    if (retryBtn) retryBtn.hidden = false;
    if (badge) {
      badge.textContent = "ERROR KONEKSI";
      badge.className = "panel-badge equity-delta-badge is-down";
    }
    if (readoutEl) readoutEl.textContent = "Data ekuitas tertunda karena gangguan koneksi.";
    drawPixelEquityCurve();
    return;
  }

  if (pts.length === 0) {
    if (stateBox) {
      stateBox.hidden = false;
      stateBox.classList.remove("is-error");
    }
    if (stateMsg) stateMsg.textContent = "Belum ada riwayat saldo terekam. Klik 'Mulai Bot' untuk mencatat grafik ekuitas real-time.";
    if (retryBtn) retryBtn.hidden = true;
    if (badge) {
      badge.textContent = "MENUNGGU DATA";
      badge.className = "panel-badge equity-delta-badge is-flat";
    }
    if (sStart) sStart.textContent = "-";
    if (sCurr) sCurr.textContent = "-";
    if (sPeak) sPeak.textContent = "-";
    if (sDd) sDd.textContent = "-";
    if (readoutEl) readoutEl.textContent = "Menunggu titik saldo awal setelah bot terhubung ke Binance.";
    drawPixelEquityCurve();
    return;
  }

  if (stateBox) {
    stateBox.hidden = true;
    stateBox.classList.remove("is-error");
  }
  if (retryBtn) retryBtn.hidden = true;

  const isSes = (equityViewMode === "session_pnl");
  const startVal = isSes ? 0.0 : getEquityPointValue(pts[0]);
  const curVal = getEquityPointValue(pts[pts.length - 1]);
  const delta = curVal - startVal;
  const pct = (Math.abs(pts[0].equity) > 0) ? (delta / pts[0].equity) * 100.0 : 0.0;

  let peak = isSes ? 0.0 : getEquityPointValue(pts[0]);
  let maxDdUsd = 0.0;
  let maxDdPct = 0.0;
  for (const pt of pts) {
    const v = getEquityPointValue(pt);
    if (v > peak) peak = v;
    const ddUsd = peak - v;
    if (ddUsd > maxDdUsd) maxDdUsd = ddUsd;
    const denom = isSes ? Math.max(pts[0].equity, 1e-6) : Math.max(peak, 1e-6);
    const ddP = (ddUsd / denom) * 100.0;
    if (ddP > maxDdPct) maxDdPct = ddP;
  }

  if (sStart) sStart.textContent = isSes ? "$0.00" : fmtUsdtAbs(startVal);
  if (sCurr) {
    sCurr.textContent = isSes ? fmtUsdtSigned(curVal) : fmtUsdtAbs(curVal);
    sCurr.style.color = delta > 0.005 ? "var(--color-green)" : (delta < -0.005 ? "var(--color-red)" : "var(--text-primary)");
  }
  if (sPeak) sPeak.textContent = isSes ? fmtUsdtSigned(peak) : fmtUsdtAbs(peak);
  if (sDd) {
    sDd.textContent = maxDdUsd > 0.005 ? `-${fmtUsdtAbs(maxDdUsd)} (-${maxDdPct.toFixed(2)}%)` : "$0.00 (0.00%)";
    sDd.style.color = maxDdUsd > 0.005 ? "var(--color-red)" : "var(--text-primary)";
  }

  if (badge) {
    const dirLbl = delta > 0.005 ? "NAIK" : (delta < -0.005 ? "TURUN" : "DATAR");
    const cls = delta > 0.005 ? "is-up" : (delta < -0.005 ? "is-down" : "is-flat");
    const pctStr = `${delta >= 0 ? "+" : ""}${pct.toFixed(2)}%`;
    badge.textContent = `${dirLbl} ${fmtUsdtSigned(delta)} (${pctStr})`;
    badge.className = `panel-badge equity-delta-badge ${cls}`;
  }

  updateEquityReadout();
  drawPixelEquityCurve();
}

function updateEquityReadout() {
  const readoutEl = document.getElementById("equityPointReadout");
  if (!readoutEl) return;
  const pts = lastEquityPoints || [];
  if (pts.length === 0) return;

  const idx = (equitySelectedIdx !== null && equitySelectedIdx >= 0 && equitySelectedIdx < pts.length)
    ? equitySelectedIdx
    : (pts.length - 1);
  const pt = pts[idx];
  const baseVal = (equityViewMode === "session_pnl") ? 0.0 : Number(pts[0].equity || 0);
  const val = getEquityPointValue(pt);
  const d = val - baseVal;
  const tag = idx === pts.length - 1 ? "Terkini" : `Titik ${idx + 1}/${pts.length}`;
  if (pts.length === 1) {
    readoutEl.textContent = `[${pt.time} UTC] Anchor Awal | Ekuitas: ${fmtUsdtAbs(pt.equity)} | Wallet: ${fmtUsdtAbs(pt.wallet)} - menunggu tick berikutnya.`;
    return;
  }
  const modeLbl = equityViewMode === "session_pnl" ? `PnL Sesi: ${fmtUsdtSigned(pt.session_pnl)}` : `Ekuitas: ${fmtUsdtAbs(pt.equity)}`;
  readoutEl.textContent = `[${pt.time} UTC | ${tag}] ${modeLbl} | Wallet: ${fmtUsdtAbs(pt.wallet)} | Perubahan: ${fmtUsdtSigned(d)} (Gunakan sentuh/hover atau panah kiri-kanan)`;
}

function drawPixelEquityCurve() {
  const canvas = document.getElementById("equityCurveCanvas");
  if (!canvas) return;
  const rect = canvas.getBoundingClientRect();
  if (rect.width < 10 || rect.height < 10) return;

  const dpr = Math.max(1, Math.min(3, window.devicePixelRatio || 1));
  const w = Math.floor(rect.width);
  const h = Math.floor(rect.height);
  if (canvas.width !== Math.floor(w * dpr) || canvas.height !== Math.floor(h * dpr)) {
    canvas.width = Math.floor(w * dpr);
    canvas.height = Math.floor(h * dpr);
  }
  const ctx = canvas.getContext("2d");
  if (!ctx) return;

  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.imageSmoothingEnabled = false;

  const cs = getComputedStyle(document.documentElement);
  const bgCol = cs.getPropertyValue("--console-bg").trim() || "#d5a392";
  const greenCol = cs.getPropertyValue("--color-green").trim() || "#044026";
  const redCol = cs.getPropertyValue("--color-red").trim() || "#6b0824";
  const mutedCol = cs.getPropertyValue("--console-muted").trim() || "#471e3f";
  const inkCol = cs.getPropertyValue("--text-primary").trim() || "#1a091e";
  const yellowCol = cs.getPropertyValue("--color-yellow").trim() || "#ffd15c";

  ctx.fillStyle = bgCol;
  ctx.fillRect(0, 0, w, h);

  const pts = lastEquityPoints || [];
  if (pts.length === 0 || equityFetchState !== "ready") return;

  const px = 3; // Crisp 3px pixel block step
  const padL = 10;
  const padR = 72;
  const padT = 18;
  const padB = 20;
  const plotW = Math.max(30, w - padL - padR);
  const plotH = Math.max(30, h - padT - padB);
  const snap = (v) => Math.floor(v / px) * px;

  const isSes = (equityViewMode === "session_pnl");
  const vals = pts.map(getEquityPointValue);
  const baseVal = isSes ? 0.0 : vals[0];
  let minV = Math.min(baseVal, ...vals);
  let maxV = Math.max(baseVal, ...vals);
  if (Math.abs(maxV - minV) < 0.02) {
    const padRange = Math.max(1.0, Math.abs(baseVal) * 0.005);
    minV -= padRange;
    maxV += padRange;
  } else {
    const spanPad = (maxV - minV) * 0.14;
    minV -= spanPad;
    maxV += spanPad;
  }

  const yFor = (val) => {
    const norm = (val - minV) / Math.max(1e-9, maxV - minV);
    return snap(padT + (1.0 - norm) * plotH);
  };
  const xFor = (idx) => {
    if (pts.length <= 1) return snap(padL + plotW * 0.5);
    return snap(padL + (idx / (pts.length - 1)) * plotW);
  };

  // Horizontal stepped dotted reference baseline + min/max axis labels for readability
  const baseY = yFor(baseVal);
  ctx.fillStyle = mutedCol;
  for (let gx = padL; gx <= padL + plotW; gx += px * 3) {
    ctx.fillRect(gx, baseY, px, 2);
  }
  ctx.font = "bold 10px 'Space Mono', monospace";
  ctx.textAlign = "right";
  ctx.textBaseline = "top";
  ctx.fillText(isSes ? fmtUsdtSigned(maxV) : fmtUsdtAbs(maxV), w - 6, 4);
  ctx.textBaseline = "bottom";
  ctx.fillText(isSes ? fmtUsdtSigned(minV) : fmtUsdtAbs(minV), w - 6, h - 4);
  ctx.textAlign = "left";
  ctx.fillText(pts[0].time.slice(0, 5), padL, h - 4);
  if (pts.length > 1) {
    ctx.textAlign = "right";
    ctx.fillText(pts[pts.length - 1].time.slice(0, 5), padL + plotW, h - 4);
  }

  const lastVal = vals[vals.length - 1];
  const isUp = lastVal >= baseVal;
  const lineCol = isUp ? greenCol : redCol;

  // Pixel coordinates per point
  const coords = pts.map((_, i) => ({ x: xFor(i), y: yFor(vals[i]) }));

  // Subtle 8-bit dithered checkerboard fill between baseline and curve
  ctx.save();
  ctx.globalAlpha = 0.22;
  ctx.fillStyle = lineCol;
  for (let i = 0; i < coords.length; i++) {
    const c1 = coords[i];
    const c2 = coords[Math.min(i + 1, coords.length - 1)];
    const xEnd = i < coords.length - 1 ? c2.x : c1.x + px;
    for (let x = c1.x; x <= xEnd; x += px) {
      const yTop = Math.min(c1.y, baseY);
      const yBot = Math.max(c1.y, baseY);
      for (let y = yTop; y <= yBot; y += px) {
        if (((Math.floor(x / px) + Math.floor(y / px)) % 2) === 0) {
          ctx.fillRect(x, y, px, px);
        }
      }
    }
  }
  ctx.restore();

  // Crisp Bresenham staircase pixel line
  ctx.fillStyle = lineCol;
  const drawPixelSegment = (x0, y0, x1, y1) => {
    let cx = x0;
    let cy = y0;
    const dx = Math.abs(x1 - x0);
    const dy = Math.abs(y1 - y0);
    const sx = x0 < x1 ? px : -px;
    const sy = y0 < y1 ? px : -px;
    let err = dx - dy;
    let guard = 0;
    while (guard++ < 4000) {
      ctx.fillRect(cx, cy, px, px);
      if (cx === x1 && cy === y1) break;
      const e2 = 2 * err;
      if (e2 > -dy) {
        err -= dy;
        cx += sx;
      }
      if (e2 < dx) {
        err += dx;
        cy += sy;
      }
    }
  };

  for (let i = 0; i < coords.length - 1; i++) {
    drawPixelSegment(coords[i].x, coords[i].y, coords[i + 1].x, coords[i + 1].y);
  }

  // Highlight start and end square pixel markers
  const drawSquareNode = (x, y, fill, border, half) => {
    ctx.fillStyle = border;
    ctx.fillRect(x - half - 1, y - half - 1, (half + 1) * 2 + 1, (half + 1) * 2 + 1);
    ctx.fillStyle = fill;
    ctx.fillRect(x - half, y - half, half * 2 + 1, half * 2 + 1);
  };
  drawSquareNode(coords[0].x, coords[0].y, yellowCol, inkCol, 2);

  const curIdx = (equitySelectedIdx !== null && equitySelectedIdx >= 0 && equitySelectedIdx < coords.length)
    ? equitySelectedIdx
    : (coords.length - 1);
  const selCoord = coords[curIdx];

  if (equitySelectedIdx !== null && coords.length > 1) {
    ctx.fillStyle = mutedCol;
    for (let gy = padT; gy <= padT + plotH; gy += px * 2) {
      ctx.fillRect(selCoord.x, gy, 2, px);
    }
  }
  drawSquareNode(selCoord.x, selCoord.y, lineCol, inkCol, 3);
}

function selectEquityPointFromClientX(clientX) {
  const canvas = document.getElementById("equityCurveCanvas");
  const pts = lastEquityPoints || [];
  if (!canvas || pts.length <= 1 || equityFetchState !== "ready") return;
  const rect = canvas.getBoundingClientRect();
  const padL = 10;
  const padR = 72;
  const plotW = Math.max(30, rect.width - padL - padR);
  const rel = (clientX - rect.left - padL) / plotW;
  const clamped = Math.max(0, Math.min(1, rel));
  const idx = Math.round(clamped * (pts.length - 1));
  if (idx !== equitySelectedIdx) {
    equitySelectedIdx = idx;
    updateEquityReadout();
    drawPixelEquityCurve();
  }
}

document.addEventListener("DOMContentLoaded", () => {
  renderEquityStatsAndChart();
  const canvas = document.getElementById("equityCurveCanvas");
  if (canvas) {
    canvas.addEventListener("pointermove", (e) => {
      if (e.pointerType === "mouse") selectEquityPointFromClientX(e.clientX);
    });
    canvas.addEventListener("pointerdown", (e) => {
      selectEquityPointFromClientX(e.clientX);
    });
    canvas.addEventListener("pointerleave", () => {
      if (equitySelectedIdx !== null) {
        equitySelectedIdx = null;
        updateEquityReadout();
        drawPixelEquityCurve();
      }
    });
    canvas.addEventListener("keydown", (e) => {
      const pts = lastEquityPoints || [];
      if (pts.length === 0) return;
      let cur = equitySelectedIdx !== null ? equitySelectedIdx : (pts.length - 1);
      if (e.key === "ArrowLeft") {
        e.preventDefault();
        cur = Math.max(0, cur - 1);
      } else if (e.key === "ArrowRight") {
        e.preventDefault();
        cur = Math.min(pts.length - 1, cur + 1);
      } else if (e.key === "Home") {
        e.preventDefault();
        cur = 0;
      } else if (e.key === "End" || e.key === "Escape") {
        e.preventDefault();
        equitySelectedIdx = null;
        updateEquityReadout();
        drawPixelEquityCurve();
        return;
      } else {
        return;
      }
      equitySelectedIdx = cur;
      updateEquityReadout();
      drawPixelEquityCurve();
    });
  }

  let resizeTimer = null;
  window.addEventListener("resize", () => {
    clearTimeout(resizeTimer);
    resizeTimer = setTimeout(() => {
      for (const key of Object.keys(activePaginationOpts)) {
        renderPaginationBar(activePaginationOpts[key]);
      }
      drawPixelEquityCurve();
    }, 80);
  });
});

