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
    const costSuffix = metrics.unpriced_sessions ? ` (${metrics.unpriced_sessions} unpriced)` : "";
    parts.push(`avg cost $${Number(metrics.avg_cost_usd || 0).toFixed(4)}${costSuffix}`);
    if (metrics.voice_p50_latency_ms !== null && metrics.voice_p50_latency_ms !== undefined) {
      parts.push(`voice p50 ${metrics.voice_p50_latency_ms} ms (${metrics.voice_sessions} voice)`);
    }
    if (metrics.text_p50_latency_ms !== null && metrics.text_p50_latency_ms !== undefined) {
      parts.push(`text p50 ${metrics.text_p50_latency_ms} ms (${metrics.text_sessions} text)`);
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
        const statusBadge =
          rec.has_blind_grade && rec.overall
            ? `<span class="result ${escapeHtml(rec.overall)}">${escapeHtml(String(rec.overall).toUpperCase())}</span>`
            : `<span class="meta">Pending blind grade</span>`;
        const agreement = rec.has_blind_grade
          ? `${formatPercent(rec.agreement_rate)}${rec.critical_all_agree ? " · crit ok" : " · crit diff"}`
          : "Unrevealed";
        const overrides = rec.override_count ? ` · ${rec.override_count} override(s)` : "";
        const costText = rec.unpriced_usage
          ? `$${Number(rec.total_usd || 0).toFixed(4)}+`
          : `$${Number(rec.total_usd || 0).toFixed(4)}`;
        const blindAction = rec.has_blind_grade
          ? ""
          : `<button type="button" class="secondary" data-record-blind="${escapeHtml(rec.session_id)}">Blind grade</button>`;
        return `
          <div class="library-row record-row">
            <div class="library-main">
              <strong>${escapeHtml(rec.scenario_id)}</strong>
              <span class="meta">${trainee} · ${escapeHtml(formatTime(rec.started_at))} · ${statusBadge}${overrides} · ${costText} · ${escapeHtml(agreement)}</span>
            </div>
            <div class="library-actions">
              ${blindAction}
              <button type="button" class="secondary" data-record-open="${escapeHtml(rec.session_id)}">Open debrief</button>
              <button type="button" class="ghost" data-record-delete="${escapeHtml(rec.session_id)}">Delete</button>
            </div>
          </div>`;
      })
      .join("");
    listEl.innerHTML = rows;
  }

  async function openBlindSessionById(sessionId) {
    const startGen = window.getSessionGeneration ? window.getSessionGeneration() : 0;
    try {
      const data = await api(`/api/records/${encodeURIComponent(sessionId)}/blind`);
      if (window.getSessionGeneration && window.getSessionGeneration() !== startGen) return;
      if (window.openBlindReview) {
        window.openBlindReview(data.blind);
      }
    } catch (error) {
      if (metaEl) metaEl.textContent = error.message;
    }
  }

  async function openSavedRecord(sessionId) {
    const startGen = window.getSessionGeneration ? window.getSessionGeneration() : 0;
    try {
      const data = await api(`/api/records/${encodeURIComponent(sessionId)}`);
      if (window.getSessionGeneration && window.getSessionGeneration() !== startGen) return;
      if (window.openReviewFromReport) {
        window.openReviewFromReport(data.report);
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

  async function submitOverride(
    sessionId,
    itemId,
    result,
    existingEvidence = [],
    availableIds = []
  ) {
    const by = window.prompt("Reviewer name / initials for this override:", "Trainer");
    if (!by || !by.trim()) return null;
    const note = window.prompt("Observable rationale for override (required):", "");
    if (!note || !note.trim()) {
      throw new Error("Override requires a non-empty observable note.");
    }
    let evidence = [];
    if (result === "pass" && existingEvidence.length === 0) {
      const hint = availableIds.length
        ? `\nAvailable IDs in this transcript: ${availableIds.join(", ")}`
        : "";
      const raw = window.prompt(
        `Observable evidence IDs from this transcript/events (comma-separated):${hint}`,
        ""
      );
      if (!raw || !raw.trim()) {
        throw new Error("Positive override requires at least one observable transcript or event ID.");
      }
      evidence = raw
        .split(",")
        .map((entry) => entry.trim())
        .filter(Boolean);
    }
    const data = await api(`/api/records/${encodeURIComponent(sessionId)}/override`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        item_id: itemId,
        result,
        by: by.trim(),
        evidence,
        note: note.trim(),
      }),
    });
    await refreshRecords();
    return data.report;
  }

  function renderBlindGradeForm(container, blindData, onComplete) {
    const items = blindData.items || [];
    const rows = items
      .map((item) => {
        return `
          <tr>
            <td class="item">
              <strong>${escapeHtml(item.id)}</strong>
              ${item.description ? `<span class="item-description">${escapeHtml(item.description)}</span>` : ""}
              ${item.critical ? ' <span class="critical">critical</span>' : ""}
            </td>
            <td class="blind-choices">
              <label><input type="radio" name="blind-${escapeHtml(item.id)}" value="pass"> Pass</label>
              <label><input type="radio" name="blind-${escapeHtml(item.id)}" value="fail"> Fail</label>
            </td>
            <td>
              <input type="text" class="input blind-note" data-blind-note="${escapeHtml(item.id)}" placeholder="Optional note">
            </td>
          </tr>`;
      })
      .join("");

    container.innerHTML = `
      <div class="blind-banner">
        <strong>Blind human grading</strong>
        <p class="meta">Machine scores, evidence links, prior grades, and report downloads are hidden until you submit. Grade every item from the transcript alone.</p>
      </div>
      <div class="row blind-header">
        <label class="field">
          <span class="field-label">Grader</span>
          <input id="blind-grader" class="input" type="text" placeholder="Trainer name / initials">
        </label>
      </div>
      <table>
        <thead><tr><th>Rubric item</th><th>Grade</th><th>Note</th></tr></thead>
        <tbody>${rows}</tbody>
      </table>
      <p id="blind-error" class="failures" hidden></p>
      <div class="row">
        <button id="blind-submit" class="primary" type="button">Submit blind grade &amp; reveal agreement</button>
      </div>
    `;
    container.hidden = false;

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
      const submitGen = window.getSessionGeneration ? window.getSessionGeneration() : 0;
      try {
        const data = await api(
          `/api/records/${encodeURIComponent(blindData.session_id)}/blind-grade`,
          {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: JSON.stringify({ grader, items: graded }),
          }
        );
        await refreshRecords();
        if (window.getSessionGeneration && window.getSessionGeneration() !== submitGen) return;
        onComplete(data.report);
      } catch (error) {
        if (window.getSessionGeneration && window.getSessionGeneration() !== submitGen) return;
        errorEl.textContent = error.message;
        errorEl.hidden = false;
      }
    });
  }

  if (listEl) {
    listEl.addEventListener("click", (event) => {
      const openBtn = event.target.closest("[data-record-open]");
      if (openBtn) {
        openSavedRecord(openBtn.dataset.recordOpen);
        return;
      }
      const blindBtn = event.target.closest("[data-record-blind]");
      if (blindBtn) {
        openBlindSessionById(blindBtn.dataset.recordBlind);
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
  window.openBlindSessionById = openBlindSessionById;

  if (token) refreshRecords();
})();
