(function () {
  const token = new URLSearchParams(location.search).get("token") || "";
  const $ = (id) => document.getElementById(id);

  const listEl = $("records-list");
  const metricsEl = $("pilot-metrics");
  const metaEl = $("records-meta");

  function escapeHtml(value) {
    return String(value ?? "").replace(
      /[&<>"']/g,
      (ch) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[ch])
    );
  }

  async function api(path, options = {}) {
    const headers = { ...(options.headers || {}) };
    if (token) headers["X-Callcraft-Token"] = token;
    const response = await fetch(path, { ...options, headers });
    let data;
    try {
      data = await response.json();
    } catch {
      data = { ok: false, error: `HTTP ${response.status}` };
    }
    if (!response.ok || data.ok === false) {
      throw new Error(data.error || `HTTP ${response.status}`);
    }
    return data;
  }

  function formatPercent(rate) {
    if (rate === null || rate === undefined) return "—";
    return `${Math.round(rate * 100)}%`;
  }

  function formatTime(iso) {
    if (!iso) return "—";
    return iso.replace("T", " ").replace(/Z$/, " UTC").slice(0, 19);
  }

  async function refreshRecords() {
    if (!listEl || !token) return;
    try {
      const data = await api("/api/records");
      renderMetrics(data.metrics);
      renderList(data.records || []);
      if (metaEl) metaEl.textContent = `${(data.records || []).length} saved`;
    } catch (error) {
      if (metaEl) metaEl.textContent = error.message;
    }
  }

  function renderMetrics(metrics) {
    if (!metricsEl) return;
    if (!metrics || !metrics.total_sessions) {
      metricsEl.hidden = true;
      return;
    }
    const parts = [
      `${metrics.total_sessions} session${metrics.total_sessions === 1 ? "" : "s"}`,
      `${metrics.blind_graded_sessions} blind-graded`,
    ];
    if (metrics.overall_agreement_rate !== null && metrics.overall_agreement_rate !== undefined) {
      const critical =
        metrics.critical_all_agree === true
          ? "all critical agree"
          : metrics.critical_all_agree === false
            ? "critical disagreement"
            : null;
      parts.push(
        `agreement ${formatPercent(metrics.overall_agreement_rate)}${critical ? ` (${critical})` : ""}`
      );
    }
    parts.push(`avg cost $${Number(metrics.avg_cost_usd || 0).toFixed(4)}`);
    if (metrics.p50_latency_ms !== null && metrics.p50_latency_ms !== undefined) {
      parts.push(`p50 ${metrics.p50_latency_ms} ms`);
    }
    metricsEl.textContent = `Pilot metrics: ${parts.join(" · ")}`;
    metricsEl.hidden = false;
  }

  function renderList(records) {
    if (!listEl) return;
    if (!records.length) {
      listEl.innerHTML =
        '<p class="meta">No saved sessions yet. Finish a session to store its transcript and report locally.</p>';
      return;
    }

    const rows = records
      .map((rec) => {
        const trainee = rec.trainee_label ? escapeHtml(rec.trainee_label) : "Unlabeled";
        const agreement = rec.has_blind_grade
          ? `${formatPercent(rec.agreement_rate)}${rec.critical_all_agree ? " · crit ok" : " · crit diff"}`
          : "Not graded";
        const overrides = rec.override_count ? ` · ${rec.override_count} override(s)` : "";
        return `
          <div class="library-row record-row">
            <div class="library-main">
              <strong>${escapeHtml(rec.scenario_id)}</strong>
              <span class="meta">${trainee} · ${escapeHtml(formatTime(rec.started_at))} · <span class="result ${escapeHtml(rec.overall)}">${escapeHtml(String(rec.overall).toUpperCase())}</span>${overrides} · $${Number(rec.total_usd || 0).toFixed(4)} · ${escapeHtml(agreement)}</span>
            </div>
            <div class="library-actions">
              <button type="button" class="secondary" data-record-open="${escapeHtml(rec.session_id)}">Open debrief</button>
              <button type="button" class="secondary" data-record-blind="${escapeHtml(rec.session_id)}">${rec.has_blind_grade ? "Re-grade blind" : "Blind grade"}</button>
              <button type="button" class="ghost" data-record-delete="${escapeHtml(rec.session_id)}">Delete</button>
            </div>
          </div>`;
      })
      .join("");
    listEl.innerHTML = rows;
  }

  async function openSavedRecord(sessionId, mode) {
    try {
      const data = await api(`/api/records/${encodeURIComponent(sessionId)}`);
      if (window.openReviewFromReport) {
        window.openReviewFromReport(data.report, mode === "blind");
      }
    } catch (error) {
      if (metaEl) metaEl.textContent = error.message;
    }
  }

  async function deleteSavedRecord(sessionId) {
    if (!window.confirm("Delete this saved local session record?")) return;
    try {
      await api(`/api/records/${encodeURIComponent(sessionId)}`, { method: "DELETE" });
      await refreshRecords();
    } catch (error) {
      if (metaEl) metaEl.textContent = error.message;
    }
  }

  async function submitOverride(sessionId, itemId, result) {
    const by = window.prompt("Reviewer name / initials for this override:", "Trainer");
    if (!by || !by.trim()) return null;
    const note = window.prompt("Reason for override (optional):", "") || "";
    const data = await api(`/api/records/${encodeURIComponent(sessionId)}/override`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ item_id: itemId, result, by: by.trim(), note: note.trim() || null }),
    });
    await refreshRecords();
    return data.report;
  }

  function renderBlindGradeForm(container, report, onComplete) {
    const items = report.evaluation?.items || [];
    const existing = new Map(
      (report.blind_grade?.items || []).map((entry) => [entry.item_id, entry])
    );
    const rows = items
      .map((item) => {
        const prev = existing.get(item.id);
        const passChecked = prev?.result === "pass" ? "checked" : "";
        const failChecked = prev?.result === "fail" ? "checked" : "";
        return `
          <tr>
            <td class="item">
              <strong>${escapeHtml(item.id)}</strong>
              ${item.description ? `<span class="item-description">${escapeHtml(item.description)}</span>` : ""}
              ${item.critical ? ' <span class="critical">critical</span>' : ""}
            </td>
            <td class="blind-choices">
              <label><input type="radio" name="blind-${escapeHtml(item.id)}" value="pass" ${passChecked}> Pass</label>
              <label><input type="radio" name="blind-${escapeHtml(item.id)}" value="fail" ${failChecked}> Fail</label>
            </td>
            <td>
              <input type="text" class="input blind-note" data-blind-note="${escapeHtml(item.id)}" value="${escapeHtml(prev?.note || "")}" placeholder="Optional note">
            </td>
          </tr>`;
      })
      .join("");

    container.innerHTML = `
      <div class="blind-banner">
        <strong>Blind human grading</strong>
        <p class="meta">Machine scores and evidence are hidden until you submit. Grade each item from the transcript alone.</p>
      </div>
      <div class="row blind-header">
        <label class="field">
          <span class="field-label">Grader</span>
          <input id="blind-grader" class="input" type="text" value="${escapeHtml(report.blind_grade?.grader || "")}" placeholder="Trainer name / initials">
        </label>
      </div>
      <table>
        <thead><tr><th>Rubric item</th><th>Grade</th><th>Note</th></tr></thead>
        <tbody>${rows}</tbody>
      </table>
      <p id="blind-error" class="failures" hidden></p>
      <div class="row">
        <button id="blind-submit" class="primary" type="button">Submit blind grade &amp; reveal agreement</button>
        <button id="blind-cancel" class="secondary" type="button">Show machine debrief</button>
      </div>
    `;
    container.hidden = false;

    container.querySelector("#blind-cancel")?.addEventListener("click", () => {
      onComplete(report);
    });

    container.querySelector("#blind-submit")?.addEventListener("click", async () => {
      const errorEl = container.querySelector("#blind-error");
      const grader = (container.querySelector("#blind-grader")?.value || "").trim();
      if (!grader) {
        errorEl.textContent = "Enter a grader name or initials first.";
        errorEl.hidden = false;
        return;
      }
      const graded = [];
      for (const item of items) {
        const chosen = container.querySelector(
          `input[name="blind-${CSS.escape(item.id)}"]:checked`
        );
        if (!chosen) {
          errorEl.textContent = `Select Pass or Fail for "${item.id}" before submitting.`;
          errorEl.hidden = false;
          return;
        }
        const note = container.querySelector(
          `[data-blind-note="${CSS.escape(item.id)}"]`
        )?.value;
        graded.push({
          item_id: item.id,
          result: chosen.value,
          note: note?.trim() || null,
        });
      }
      errorEl.hidden = true;
      try {
        const data = await api(
          `/api/records/${encodeURIComponent(report.session_id)}/blind-grade`,
          {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: JSON.stringify({ grader, items: graded }),
          }
        );
        await refreshRecords();
        onComplete(data.report);
      } catch (error) {
        errorEl.textContent = error.message;
        errorEl.hidden = false;
      }
    });
  }

  if (listEl) {
    listEl.addEventListener("click", (event) => {
      const openBtn = event.target.closest("[data-record-open]");
      if (openBtn) {
        openSavedRecord(openBtn.dataset.recordOpen, "debrief");
        return;
      }
      const blindBtn = event.target.closest("[data-record-blind]");
      if (blindBtn) {
        openSavedRecord(blindBtn.dataset.recordBlind, "blind");
        return;
      }
      const delBtn = event.target.closest("[data-record-delete]");
      if (delBtn) {
        deleteSavedRecord(delBtn.dataset.recordDelete);
      }
    });
  }

  window.refreshRecords = refreshRecords;
  window.submitRecordOverride = submitOverride;
  window.renderBlindGradeForm = renderBlindGradeForm;

  if (token) refreshRecords();
})();
