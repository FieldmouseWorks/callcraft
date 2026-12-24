const token = new URLSearchParams(location.search).get("token") || "";
const $ = (id) => document.getElementById(id);

const scenarioInput = $("scenario");
const scenarioOutput = $("scenario-output");
const statusEl = $("status");
const sessionPanel = $("session-panel");
const transcriptEl = $("transcript");
const eventBar = $("event-bar");
const turnInput = $("turn-input");
const recordButton = $("record");
const voiceMeta = $("voice-meta");
const callerAudio = $("caller-audio");
const scorecard = $("scorecard");
const briefTitle = $("brief-title");
const briefSubtitle = $("brief-subtitle");
const briefId = $("brief-id");
const briefIncident = $("brief-incident");
const briefDifficulty = $("brief-difficulty");
const briefDuration = $("brief-duration");
const briefVoice = $("brief-voice");
const briefCounts = $("brief-counts");
const sessionScenario = $("session-scenario");
const sessionApproval = $("session-approval");

let sessionId = null;
let scenarioId = null;
let sessionGeneration = 0;
let recordedEvents = new Set();
let renderedUtteranceIds = new Set();
let report = null;
let reportSaved = true;
let reportSaveError = null;
let finished = false;
let recorder = null;
let recorderStarting = false;
let activeStreams = new Set();
let recordingAborted = false;
let sessionStartedAt = null;
let briefTimer = null;
let briefRequest = 0;

function setStatus(text, kind = "") {
  statusEl.textContent = text;
  statusEl.className = `status ${kind}`;
  const dot = document.querySelector(".status-dot");
  if (dot) dot.className = `status-dot ${kind}`;
}

function setSessionStatus(text, kind = "") {
  const el = $("session-meta");
  el.textContent = text;
  el.className = `meta ${kind}`;
}

function yamlScalar(key) {
  const match = scenarioInput.value.match(new RegExp(`^${key}:\\s*(.+)$`, "m"));
  if (!match) return "";
  return match[1]
    .replace(/\s+#.*$/, "")
    .trim()
    .replace(/^["']|["']$/g, "");
}

function updateBrief() {
  const text = scenarioInput.value.trim();
  const title = yamlScalar("title") || (text ? "Untitled scenario" : "No scenario loaded");
  briefTitle.textContent = title;
  briefSubtitle.textContent = text
    ? title === "Untitled scenario"
      ? "YAML present. Add a title before authoring."
      : "Ready to start the session."
    : "Load a file or the example to see the brief.";
  briefId.textContent = yamlScalar("id") || "—";
  briefIncident.textContent = yamlScalar("incident_type") || "—";
  briefDifficulty.textContent = yamlScalar("difficulty") || "—";
  const duration = yamlScalar("duration_minutes");
  briefDuration.textContent = duration ? `${duration} min` : "—";
  $("start").disabled = !text;
  $("scenario-meta").textContent = text ? "Checking..." : "";
  scheduleBrief();
}

function scheduleBrief() {
  clearTimeout(briefTimer);
  briefTimer = setTimeout(refreshBrief, 350);
}

async function refreshBrief() {
  const text = scenarioInput.value.trim();
  const request = ++briefRequest;
  if (!text) {
    briefCounts.textContent = "";
    $("scenario-meta").textContent = "";
    return;
  }
  try {
    const data = await api("/api/scenario/parse", {
      method: "POST",
      headers: { "Content-Type": "text/plain; charset=utf-8" },
      body: text,
    });
    if (request !== briefRequest) return;
    const scenario = data.scenario || {};
    const facts = (scenario.facts || []).length;
    const items = scenario.rubric?.items || [];
    const critical = items.filter((item) => item.critical).length;
    briefTitle.textContent = scenario.title || "Untitled scenario";
    briefSubtitle.textContent = "Ready to start the session.";
    briefId.textContent = scenario.id || "—";
    briefIncident.textContent = scenario.incident_type || "—";
    briefDifficulty.textContent = scenario.difficulty || "—";
    briefDuration.textContent = scenario.duration_minutes
      ? `${scenario.duration_minutes} min`
      : "—";
    briefCounts.textContent = `${facts} facts · ${items.length} rubric items · ${critical} critical`;
    const warnings = data.warnings || [];
    $("scenario-meta").textContent = warnings.length ? `${warnings.length} warning(s)` : "Valid";
    $("start").disabled = false;
  } catch (error) {
    if (request !== briefRequest) return;
    briefCounts.textContent = "";
    $("scenario-meta").textContent = "Invalid";
    $("start").disabled = true;
  }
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

function elapsedLogTime() {
  if (!sessionStartedAt) return "00:00";
  const total = Math.floor((Date.now() - sessionStartedAt) / 1000);
  const minutes = String(Math.floor(total / 60)).padStart(2, "0");
  const seconds = String(total % 60).padStart(2, "0");
  return `${minutes}:${seconds}`;
}

function formatUtteranceTime(ms) {
  const total = Math.floor((ms || 0) / 1000);
  return `${String(Math.floor(total / 60)).padStart(2, "0")}:${String(total % 60).padStart(2, "0")}`;
}

function appendLogRow(kind, text, time, utteranceId) {
  const row = document.createElement("li");
  row.className = `log-row ${kind}`;
  if (utteranceId) row.dataset.utteranceId = utteranceId;
  const timeEl = document.createElement("span");
  timeEl.className = "log-time";
  timeEl.textContent = utteranceId
    ? time
      ? `${time} · ${utteranceId}`
      : utteranceId
    : time || "";
  const speaker = document.createElement("span");
  speaker.className = "log-speaker";
  speaker.textContent = kind === "trainee" ? "Trainee" : kind === "caller" ? "Caller" : "Note";
  const body = document.createElement("p");
  body.className = "log-text";
  body.textContent = text;
  row.append(timeEl, speaker, body);
  transcriptEl.appendChild(row);
  transcriptEl.scrollTop = transcriptEl.scrollHeight;
}

function bubble(kind, text, time, utteranceId) {
  appendLogRow(kind, text, time ?? elapsedLogTime(), utteranceId);
}

function syncTranscript(utterances) {
  for (const utterance of utterances || []) {
    if (utterance.id && renderedUtteranceIds.has(utterance.id)) continue;
    if (utterance.id) renderedUtteranceIds.add(utterance.id);
    appendLogRow(
      utterance.speaker,
      utterance.text,
      formatUtteranceTime(utterance.t_ms),
      utterance.id
    );
  }
  transcriptEl.scrollTop = transcriptEl.scrollHeight;
}

function cancelRecording() {
  recordingAborted = true;
  recorderStarting = false;
  if (recorder && recorder.state !== "inactive") {
    try {
      recorder.stop();
    } catch {
      // Ignore stop errors if the recorder already transitioned.
    }
  }
  for (const stream of activeStreams) {
    stream.getTracks().forEach((track) => track.stop());
  }
  activeStreams.clear();
  recorder = null;
  recordButton.classList.remove("recording");
  recordButton.textContent = "Record turn";
}

function renderEvents(events) {
  eventBar.innerHTML = "";
  for (const name of events) {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "chip";
    button.textContent = name;
    button.addEventListener("click", async () => {
      if (finished || recordedEvents.has(name) || !sessionId) return;
      const myGen = sessionGeneration;
      const targetSessionId = sessionId;
      button.disabled = true;
      try {
        const res = await api(`/api/sessions/${targetSessionId}/events`, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ name }),
        });
        if (myGen !== sessionGeneration || targetSessionId !== sessionId) return;
        recordedEvents.add(name);
        button.classList.add("recorded");
        const time = res.t_ms !== undefined ? formatUtteranceTime(res.t_ms) : elapsedLogTime();
        bubble("system", `event recorded: ${name}`, time, `event:${name}`);
        setSessionStatus("Event recorded", "ok");
      } catch (error) {
        if (myGen !== sessionGeneration || targetSessionId !== sessionId) return;
        button.disabled = false;
        setSessionStatus(error.message, "bad");
      }
    });
    eventBar.appendChild(button);
  }
}

async function populateExamples() {
  const selects = [$("example-select"), $("author-example-select")].filter(Boolean);
  if (!selects.length) return;
  try {
    const data = await api("/api/examples");
    const examples = data.examples || [];
    const options = examples
      .map(
        (example) =>
          `<option value="${escapeHtml(example.id)}">${escapeHtml(example.title)} (${escapeHtml(example.incident_type)})</option>`
      )
      .join("");
    for (const select of selects) {
      select.innerHTML = options;
    }
  } catch {
    for (const select of selects) {
      select.innerHTML = `<option value="chest-pain-001">Chest Pain — Adult, Alone at Home (medical)</option>`;
    }
  }
}

async function loadExample() {
  const select = $("example-select");
  const selectedId = select?.value;
  setStatus("Loading example...");
  try {
    const endpoint = selectedId
      ? `/api/examples/${encodeURIComponent(selectedId)}`
      : "/api/example";
    const data = await api(endpoint);
    scenarioInput.value = data.yaml;
    scenarioOutput.textContent = "";
    updateBrief();
    setStatus("Example loaded", "ok");
  } catch (error) {
    setStatus(error.message, "bad");
  }
}

async function startSession() {
  if (!scenarioInput.value.trim()) {
    setStatus("Paste a scenario first", "bad");
    return;
  }
  setStatus("Starting session...");
  $("start").disabled = true;

  try {
    const trainee = $("trainee-label")?.value?.trim() || "";
    const payload = { yaml: scenarioInput.value };
    if (trainee) payload.trainee_label = trainee;
    const data = await api("/api/sessions", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    });
    beginSession(data);
  } catch (error) {
    $("start").disabled = !scenarioInput.value.trim();
    setStatus(error.message, "bad");
    scenarioOutput.textContent = error.message;
  }
}

function beginSession(data) {
  sessionGeneration += 1;
  cancelRecording();
  sessionId = data.session_id;
  scenarioId = data.scenario.id;
  recordedEvents = new Set();
  renderedUtteranceIds = new Set();
  report = null;
  reportSaved = true;
  reportSaveError = null;
  finished = false;
  sessionStartedAt = Date.now();
  document.body.classList.add("session-live");
  document.body.classList.remove("session-review");

  transcriptEl.replaceChildren();
  scorecard.hidden = true;
  scorecard.innerHTML = "";
  $("download").disabled = true;
  $("finish").disabled = false;
  $("send").disabled = false;
  turnInput.disabled = false;
  recordButton.disabled = true;
  recordButton.textContent = "Record turn";
  refreshVoiceStatus();
  $("session-title").textContent = data.scenario.title;
  $("session-stage-label").textContent = "Run / Live call";
  const approval = data.approval || "none";
  sessionApproval.textContent = approval === "none" ? "UNAPPROVED" : approval.toUpperCase();
  sessionApproval.className = `approval-tag ${approval === "approved" ? "approved" : "unapproved"}`;
  const traineeLine = data.trainee_label
    ? `<p class="meta">Trainee: ${escapeHtml(data.trainee_label)}</p>`
    : "";
  sessionScenario.innerHTML = `
    <strong>${escapeHtml(data.scenario.title)}</strong>
    <p class="meta mono">${escapeHtml(data.scenario.id)}</p>
    ${traineeLine}
    <p>${escapeHtml(data.scenario.disclaimer)}</p>
  `;
  sessionPanel.hidden = false;

  renderEvents(data.events || []);
  bubble("system", data.scenario.disclaimer, "00:00");
  for (const warning of data.warnings || []) bubble("system", `warning: ${warning}`, "00:00");

  setStatus("Session running", "ok");
  setSessionStatus("In progress");
  turnInput.focus();
}

async function sendTurn() {
  const text = turnInput.value.trim();
  if (!text || !sessionId || finished) return;
  const myGen = sessionGeneration;
  const targetSessionId = sessionId;
  turnInput.value = "";

  try {
    const data = await api(`/api/sessions/${targetSessionId}/turns`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ text }),
    });
    if (myGen !== sessionGeneration || targetSessionId !== sessionId) return;
    if (Array.isArray(data.transcript)) {
      syncTranscript(data.transcript);
    } else {
      bubble("trainee", text);
      bubble("caller", data.caller);
    }
    setSessionStatus("In progress");
  } catch (error) {
    if (myGen !== sessionGeneration || targetSessionId !== sessionId) return;
    turnInput.value = text;
    setSessionStatus(error.message, "bad");
  }
  turnInput.focus();
}

async function refreshVoiceStatus() {
  try {
    const status = await api("/api/voice/status");
    const callerMode = status.caller === "llm" ? " · LLM caller" : "";
    if (status.stt) {
      recordButton.disabled = finished;
      voiceMeta.textContent = `Voice ready${callerMode}`;
      voiceMeta.className = "meta ok";
      briefVoice.textContent = `Speech-to-text ready${callerMode}. Record turns from the live call.`;
      briefVoice.className = "meta ok";
    } else {
      recordButton.disabled = true;
      voiceMeta.textContent = `Voice not configured — text only${callerMode}`;
      voiceMeta.className = "meta";
      briefVoice.textContent = `Text only${callerMode}. Configure speech in Settings when needed.`;
      briefVoice.className = "meta";
    }
  } catch (error) {
    recordButton.disabled = true;
    voiceMeta.textContent = error.message;
    voiceMeta.className = "meta bad";
  }
}

async function toggleRecording() {
  if (finished || !sessionId) return;
  if (recorder && recorder.state === "recording") {
    recorder.stop();
    return;
  }
  if (recorderStarting) return;
  if (!navigator.mediaDevices?.getUserMedia || typeof MediaRecorder === "undefined") {
    voiceMeta.textContent = "Recording is unavailable in this webview";
    voiceMeta.className = "meta bad";
    return;
  }
  const myGen = sessionGeneration;
  const targetSessionId = sessionId;
  recorderStarting = true;
  recordingAborted = false;
  let acquiredStream = null;
  try {
    const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
    acquiredStream = stream;
    recorderStarting = false;
    if (myGen !== sessionGeneration || targetSessionId !== sessionId || finished || recordingAborted) {
      stream.getTracks().forEach((track) => track.stop());
      return;
    }
    activeStreams.add(stream);
    const localChunks = [];
    const currentRecorder = new MediaRecorder(stream);
    recorder = currentRecorder;
    currentRecorder.ondataavailable = (event) => {
      if (event.data.size) localChunks.push(event.data);
    };
    currentRecorder.onstop = async () => {
      stream.getTracks().forEach((track) => track.stop());
      activeStreams.delete(stream);
      if (recorder === currentRecorder) recorder = null;
      if (
        recordingAborted ||
        myGen !== sessionGeneration ||
        !sessionId ||
        sessionId !== targetSessionId ||
        finished
      ) {
        return;
      }
      const blob = new Blob(localChunks, { type: currentRecorder.mimeType || "audio/webm" });
      await sendVoice(blob, targetSessionId, myGen);
    };
    currentRecorder.start();
    recordButton.classList.add("recording");
    recordButton.textContent = "Stop recording";
    voiceMeta.textContent = "Recording...";
    voiceMeta.className = "meta warn";
  } catch (error) {
    recorderStarting = false;
    if (acquiredStream) {
      acquiredStream.getTracks().forEach((track) => track.stop());
      activeStreams.delete(acquiredStream);
    }
    recorder = null;
    if (myGen !== sessionGeneration) return;
    recordButton.classList.remove("recording");
    recordButton.textContent = "Record turn";
    voiceMeta.textContent = `microphone: ${error.name}: ${error.message}`;
    voiceMeta.className = "meta bad";
  }
}

async function sendVoice(blob, targetSessionId, myGen) {
  if (myGen !== sessionGeneration || !targetSessionId || targetSessionId !== sessionId || finished) {
    recordButton.classList.remove("recording");
    recordButton.textContent = "Record turn";
    return;
  }
  recordButton.disabled = true;
  voiceMeta.textContent = "Transcribing...";
  voiceMeta.className = "meta";
  try {
    const response = await fetch(`/api/sessions/${targetSessionId}/voice-turn`, {
      method: "POST",
      headers: {
        "Content-Type": blob.type || "audio/webm",
        "X-Callcraft-Token": token,
      },
      body: blob,
    });
    let data;
    try {
      data = await response.json();
    } catch {
      data = { ok: false, error: `HTTP ${response.status}` };
    }
    if (!response.ok || data.ok === false) {
      throw new Error(data.error || `HTTP ${response.status}`);
    }
    if (myGen !== sessionGeneration || targetSessionId !== sessionId) return;
    if (Array.isArray(data.utterances)) {
      syncTranscript(data.utterances);
    } else {
      bubble("trainee", data.transcript);
      bubble("caller", data.caller);
    }
    if (data.audio_base64) {
      callerAudio.hidden = false;
      callerAudio.src = `data:${data.audio_mime || "audio/wav"};base64,${data.audio_base64}`;
      callerAudio.play().catch(() => {});
    }
    voiceMeta.textContent = data.audio_error ? "Reply text only (TTS failed)" : "Voice ready";
    voiceMeta.className = data.audio_error ? "meta warn" : "meta ok";
  } catch (error) {
    if (myGen !== sessionGeneration || targetSessionId !== sessionId) return;
    voiceMeta.textContent = error.message;
    voiceMeta.className = "meta bad";
  }
  if (myGen !== sessionGeneration) return;
  recordButton.classList.remove("recording");
  recordButton.textContent = "Record turn";
  recordButton.disabled = finished;
}

async function finishSession() {
  if (!sessionId || finished) return;
  const myGen = sessionGeneration;
  const targetSessionId = sessionId;
  setStatus("Scoring...");
  try {
    const data = await api(`/api/sessions/${targetSessionId}/finish`, { method: "POST" });
    if (myGen !== sessionGeneration || targetSessionId !== sessionId) return;
    report = data.report;
    reportSaved = data.saved !== false;
    reportSaveError = data.save_error || null;
    finished = true;
    cancelRecording();
    $("finish").disabled = true;
    $("send").disabled = true;
    $("record").disabled = true;
    turnInput.disabled = true;
    document.querySelectorAll(".chip").forEach((chip) => {
      chip.disabled = true;
    });
    document.body.classList.add("session-review");
    $("session-stage-label").textContent = "Review / Debrief";
    renderScorecard(report);
    $("download").disabled = false;
    setStatus(reportSaved ? "Scored" : "Scored (not saved locally)", reportSaved ? "ok" : "warn");
    setSessionStatus(
      report.evaluation.overall.toUpperCase(),
      report.evaluation.overall === "pass" ? "ok" : "bad"
    );
    if (window.refreshRecords) window.refreshRecords();
    window.scrollTo({
      top: window.innerWidth > 900 ? 0 : Math.max(0, scorecard.offsetTop - 72),
    });
  } catch (error) {
    if (myGen !== sessionGeneration || targetSessionId !== sessionId) return;
    setStatus(error.message, "bad");
  }
}

function populateReviewTimeline(transcript, eventRecords) {
  transcriptEl.replaceChildren();
  const timeline = [];
  for (const utterance of transcript || []) {
    timeline.push({
      t_ms: utterance.t_ms || 0,
      kind: utterance.speaker,
      text: utterance.text,
      id: utterance.id,
    });
  }
  for (const ev of eventRecords || []) {
    timeline.push({
      t_ms: ev.t_ms || 0,
      kind: "system",
      text: `event recorded: ${ev.name}`,
      id: `event:${ev.name}`,
    });
  }
  timeline.sort((a, b) => a.t_ms - b.t_ms);
  for (const row of timeline) {
    if (row.id) renderedUtteranceIds.add(row.id);
    appendLogRow(row.kind, row.text, formatUtteranceTime(row.t_ms), row.id);
  }
}

function enterReviewShell(meta, stageLabel, allowDownload) {
  sessionGeneration += 1;
  cancelRecording();
  sessionId = meta.session_id;
  scenarioId = meta.scenario_id;
  finished = true;
  renderedUtteranceIds = new Set();
  recordedEvents = new Set((meta.event_records || []).map((ev) => ev.name));
  document.body.classList.add("session-live", "session-review");
  sessionPanel.hidden = false;
  $("session-title").textContent = meta.scenario_id;
  $("session-stage-label").textContent = stageLabel;
  const approval = meta.approval || "none";
  sessionApproval.textContent = approval === "none" ? "UNAPPROVED" : approval.toUpperCase();
  sessionApproval.className = `approval-tag ${approval === "approved" ? "approved" : "unapproved"}`;
  const traineeLine = meta.trainee_label
    ? `<p class="meta">Trainee: ${escapeHtml(meta.trainee_label)}</p>`
    : "";
  sessionScenario.innerHTML = `
    <strong>${escapeHtml(meta.scenario_id)}</strong>
    <p class="meta mono">v${escapeHtml(meta.scenario_version)} · ${escapeHtml(meta.mode)}</p>
    ${traineeLine}
  `;
  eventBar.innerHTML = "";
  $("finish").disabled = true;
  $("send").disabled = true;
  $("record").disabled = true;
  turnInput.disabled = true;
  $("download").disabled = !allowDownload;
  populateReviewTimeline(meta.transcript, meta.event_records);
}

function openReviewFromReport(savedReport) {
  report = savedReport;
  reportSaved = true;
  reportSaveError = null;
  enterReviewShell(savedReport, "Review / Debrief", true);
  renderScorecard(savedReport);
  setStatus("Loaded saved debrief", "ok");
  setSessionStatus(
    savedReport.evaluation.overall.toUpperCase(),
    savedReport.evaluation.overall === "pass" ? "ok" : "bad"
  );
  window.scrollTo({ top: 0 });
}

function openBlindReview(blindData) {
  report = null;
  reportSaved = true;
  reportSaveError = null;
  enterReviewShell(blindData, "Review / Blind grading", false);
  setStatus("Blind grading", "warn");
  setSessionStatus("Blind grading");
  if (window.renderBlindGradeForm) {
    window.renderBlindGradeForm(scorecard, blindData, (updated) => {
      openReviewFromReport(updated);
    });
  }
  window.scrollTo({ top: 0 });
}

function renderScorecard(data) {
  const evaluation = data.evaluation;
  const items = evaluation.items || [];
  const passed = items.filter((item) => item.result === "pass").length;
  const failed = items.filter((item) => item.result === "fail").length;
  const human = items.filter((item) => item.result === "needs_human").length;
  const overall = String(evaluation.overall || "needs_human").toUpperCase();
  const blindMap = new Map(
    (data.blind_grade?.items || []).map((entry) => [entry.item_id, entry])
  );
  const disablePersist = reportSaved ? "" : "disabled";
  const rows = items
    .map((item) => {
      const label =
        item.result === "pass" ? "PASS" : item.result === "fail" ? "FAIL" : "NEEDS HUMAN";
      const overrideTag = item.overridden_by
        ? `<span class="meta">overridden by ${escapeHtml(item.overridden_by)}</span>`
        : "";
      const blindEntry = blindMap.get(item.id);
      const blindTag = blindEntry
        ? `<span class="meta">blind: ${escapeHtml(blindEntry.result.toUpperCase())}</span>`
        : "";
      const evidence = (item.evidence || [])
        .map(
          (entry) =>
            `<button type="button" class="evidence-link" data-evidence="${escapeHtml(entry)}">${escapeHtml(entry)}</button>`
        )
        .join(" ");
      return `<tr>
        <td class="result ${item.result}">${label}${overrideTag}${blindTag}</td>
        <td class="item"><strong>${escapeHtml(item.id)}</strong>${item.description ? `<span class="item-description">${escapeHtml(item.description)}</span>` : ""}${item.critical ? ' <span class="critical">critical</span>' : ""}</td>
        <td>${evidence || "—"}</td>
        <td class="override-actions">
          <button type="button" class="ghost" ${disablePersist} data-override-item="${escapeHtml(item.id)}" data-override-result="pass">Override pass</button>
          <button type="button" class="ghost" ${disablePersist} data-override-item="${escapeHtml(item.id)}" data-override-result="fail">Override fail</button>
        </td>
      </tr>`;
    })
    .join("");

  const saveBanner = reportSaved
    ? ""
    : `<p class="failures">Record was not saved locally (${escapeHtml(reportSaveError || "storage error")}). Download the JSON report now; overrides and blind grading require local storage.</p>`;
  const failures = evaluation.critical_failures.length
    ? `<p class="failures">Critical failures: ${escapeHtml(evaluation.critical_failures.join(", "))}</p>`
    : `<p class="clean">No critical failures.</p>`;
  const agreementBlock = data.agreement
    ? `<p class="${data.agreement.critical_all_agree ? "clean" : "failures"}">Blind human agreement (${escapeHtml(data.blind_grade?.grader || "trainer")}): ${Math.round(data.agreement.agreement_rate * 100)}% (${data.agreement.agreed_items}/${data.agreement.comparable_items}) · critical ${data.agreement.critical_agreed}/${data.agreement.critical_comparable}</p>`
    : "";
  const latency = data.latency_ms?.p50_ms;
  const p95 = data.latency_ms?.p95_ms;
  const costText = data.cost?.unpriced_usage
    ? `cost $${Number(data.cost?.total_usd || 0).toFixed(4)}+ (unpriced remote usage)`
    : `cost $${Number(data.cost?.total_usd || 0).toFixed(4)}`;
  const meta = [
    `Session ${escapeHtml(data.session_id.slice(0, 12))}`,
    data.trainee_label ? `trainee ${escapeHtml(data.trainee_label)}` : null,
    costText,
    `drift ${evaluation.drift_rejections}`,
    `adapter faults ${evaluation.adapter_failures || 0}`,
    `approval ${data.approval || "none"}`,
    `scenario ${String(data.scenario_sha256 || "").slice(0, 12)}`,
    latency !== null && latency !== undefined ? `p50 ${latency} ms` : null,
    p95 !== null && p95 !== undefined ? `p95 ${p95} ms` : null,
  ]
    .filter(Boolean)
    .join(" · ");

  scorecard.innerHTML = `
    ${saveBanner}
    <div class="score-summary">
      <div class="score-stat"><span>Overall</span><strong class="result ${evaluation.overall}">${overall}</strong></div>
      <div class="score-stat"><span>Checklist</span><strong>${passed}/${items.length}</strong></div>
      <div class="score-stat"><span>Failed</span><strong>${failed}</strong></div>
      <div class="score-stat"><span>Human review</span><strong>${human}</strong></div>
    </div>
    <div class="sheet-head">
      <h3>Debrief</h3>
      ${data.blind_grade ? '<span class="meta">Blind grade recorded</span>' : `<button id="open-blind-grade" class="secondary" type="button" ${disablePersist}>Blind grade</button>`}
    </div>
    <table>
      <thead><tr><th>Result</th><th>Item</th><th>Evidence</th><th>Override</th></tr></thead>
      <tbody>${rows}</tbody>
    </table>
    ${agreementBlock}
    ${failures}
    <p class="meta">${meta}</p>
  `;
  scorecard.hidden = false;
}

function escapeHtml(value) {
  return String(value ?? "").replace(
    /[&<>"']/g,
    (character) =>
      ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[character])
  );
}

scorecard.addEventListener("click", async (event) => {
  const blindButton = event.target.closest("#open-blind-grade");
  if (blindButton && report && reportSaved && window.openBlindSessionById) {
    await window.openBlindSessionById(report.session_id);
    return;
  }
  const overrideButton = event.target.closest("[data-override-item]");
  if (overrideButton && report && reportSaved && window.submitRecordOverride) {
    const myGen = sessionGeneration;
    const targetId = report.session_id;
    const item = (report.evaluation?.items || []).find(
      (entry) => entry.id === overrideButton.dataset.overrideItem
    );
    const availableIds = [
      ...(report.transcript || []).map((u) => u.id),
      ...(report.events || []).map((name) => `event:${name}`),
    ];
    try {
      const updated = await window.submitRecordOverride(
        targetId,
        overrideButton.dataset.overrideItem,
        overrideButton.dataset.overrideResult,
        item?.evidence || [],
        availableIds
      );
      if (updated && myGen === sessionGeneration && report?.session_id === targetId) {
        report = updated;
        renderScorecard(updated);
        setSessionStatus(
          updated.evaluation.overall.toUpperCase(),
          updated.evaluation.overall === "pass" ? "ok" : "bad"
        );
      }
    } catch (error) {
      if (myGen === sessionGeneration) setStatus(error.message, "bad");
    }
    return;
  }
  const link = event.target.closest("[data-evidence]");
  if (!link) return;
  const evidence = link.dataset.evidence;
  const target = [...transcriptEl.querySelectorAll(".log-row")].find(
    (row) => row.dataset.utteranceId === evidence
  );
  if (!target) return;
  target.scrollIntoView({ block: "center" });
  target.classList.add("highlight");
  setTimeout(() => target.classList.remove("highlight"), 1600);
});

function downloadReport() {
  if (!report) return;
  const blob = new Blob([JSON.stringify(report, null, 2)], { type: "application/json" });
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = `${scenarioId || "callcraft"}-${report.session_id.slice(0, 8)}.report.json`;
  document.body.appendChild(link);
  link.click();
  link.remove();
  URL.revokeObjectURL(url);
}

$("load-example").addEventListener("click", loadExample);
scenarioInput.addEventListener("input", updateBrief);
$("start").addEventListener("click", startSession);
$("send").addEventListener("click", sendTurn);
$("record").addEventListener("click", toggleRecording);
$("finish").addEventListener("click", finishSession);
$("download").addEventListener("click", downloadReport);
$("back-to-brief").addEventListener("click", () => {
  if (!finished && sessionId && !window.confirm("Leave this session without scoring?")) return;
  sessionGeneration += 1;
  cancelRecording();
  document.body.classList.remove("session-live", "session-review");
  $("session-stage-label").textContent = "Run / Live call";
  sessionPanel.hidden = true;
  sessionId = null;
  renderedUtteranceIds = new Set();
  report = null;
  reportSaved = true;
  reportSaveError = null;
  finished = false;
  sessionStartedAt = null;
  scorecard.hidden = true;
  scorecard.innerHTML = "";
  $("download").disabled = true;
  setStatus("Ready");
  setSessionStatus("");
  updateBrief();
  window.scrollTo({ top: 0 });
});

$("file").addEventListener("change", async (event) => {
  const file = event.target.files?.[0];
  if (!file) return;
  scenarioInput.value = await file.text();
  updateBrief();
  setStatus(`Loaded ${file.name}`, "ok");
});

turnInput.addEventListener("keydown", (event) => {
  if (event.key === "Enter") {
    event.preventDefault();
    sendTurn();
  }
});

const diagnosticsOutput = $("diagnostics-output");
const diagnosticsMeta = $("diagnostics-meta");

async function runDiagnostics() {
  diagnosticsMeta.textContent = "Running...";
  diagnosticsMeta.className = "meta";
  diagnosticsOutput.textContent = "";

  const lines = [];
  lines.push(`origin: ${location.origin}`);
  lines.push(`secure context: ${window.isSecureContext}`);
  lines.push(`media devices: ${Boolean(navigator.mediaDevices?.getUserMedia)}`);
  lines.push(`user agent: ${navigator.userAgent}`);

  if (window.__TAURI__?.core?.invoke) {
    try {
      const info = await window.__TAURI__.core.invoke("app_info");
      lines.push(`tauri ipc: ${info}`);
    } catch (error) {
      lines.push(`tauri ipc error: ${error}`);
    }
  } else {
    lines.push("tauri ipc: not in desktop shell (browser mode)");
  }

  if (navigator.mediaDevices?.getUserMedia) {
    try {
      const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
      const tracks = stream.getAudioTracks().map(
        (track) => `${track.label || "unnamed"} (${track.readyState})`
      );
      lines.push(`microphone: granted${tracks.length ? ` — ${tracks.join(", ")}` : ""}`);
      stream.getTracks().forEach((track) => track.stop());
    } catch (error) {
      lines.push(`microphone: ${error.name}: ${error.message}`);
    }
  } else {
    lines.push("microphone: unavailable in this webview");
  }

  diagnosticsOutput.textContent = lines.join("\n");
  diagnosticsMeta.textContent = "Complete";
  diagnosticsMeta.className = "meta ok";
}

$("run-diagnostics").addEventListener("click", runDiagnostics);

$("toggle-observer")?.addEventListener("click", () => {
  const sheet = $("events-sheet");
  const button = $("toggle-observer");
  if (!sheet || !button) return;
  sheet.hidden = !sheet.hidden;
  button.setAttribute("aria-pressed", String(sheet.hidden));
  button.textContent = sheet.hidden ? "Show observer marks" : "Hide observer marks";
});

window.refreshVoiceStatus = refreshVoiceStatus;
window.openReviewFromReport = openReviewFromReport;
window.openBlindReview = openBlindReview;
window.getSessionGeneration = () => sessionGeneration;

updateBrief();
if (token) {
  refreshVoiceStatus();
  populateExamples();
}

if (!token) {
  setStatus("Missing session token — open the URL printed by `callcraft serve`.", "bad");
  $("start").disabled = true;
}
