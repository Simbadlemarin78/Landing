// @ts-check
// Fenêtre principale : historique (où sont partis les fichiers), règles automatiques,
// réglages. Un onglet par sujet ; l'onglet d'ouverture vient de l'adresse (`#rules`).

import { invoke, listen, errorText } from "./api.js";
import { texts } from "./i18n.js";
import { glyphs, esc } from "./glyphs.js";

/**
 * @typedef {{
 *   id: string, ts: number, action: "move" | "extract" | "trash", originalName: string,
 *   finalName: string | null, from: string, to: string | null, folderTrail: string | null,
 *   host: string | null, size: number, undone: boolean, canUndo: boolean, exists: boolean, auto: boolean
 * }} Entry
 */
/**
 * @typedef {{ filed: number, first: number, otherSuggestion: number, newFolder: number, browsed: number,
 *   firstName: number, automatic: number, trashed: number, undone: number }} Stats
 */
/**
 * @typedef {{ id: string, kind: "page" | "source" | "word", label: string, ext: string | null, folder: string,
 *   folderLabel: string, trail: string, enabled: boolean, applied: number, lastApplied: number | null,
 *   created: number, missing: boolean }} RuleView
 */
/** @typedef {{ path: string, label: string, role: string, custom: boolean }} RootView */
/**
 * @typedef {{ paused: boolean, autostart: boolean, timeoutSecs: number, readFolderContents: boolean, ocr: boolean,
 *   language: string, lang: string, downloads: string, roots: RootView[], foldersIndexed: number,
 *   foldersDescribed: number, version: string }} SettingsView
 */

/** @type {any} */
let t = texts("fr");
let lang = "fr";
let query = "";
/** @type {"history" | "rules" | "settings"} */
let tab = "history";
/** @type {Entry[]} */
let entries = [];

const $ = (/** @type {string} */ id) => /** @type {HTMLElement} */ (document.getElementById(id));
const list = $("list");
const search = /** @type {HTMLInputElement} */ ($("search"));

// ---------------------------------------------------------------------------
// Onglets
// ---------------------------------------------------------------------------

/** @param {string} name */
function showTab(name) {
  tab = name === "rules" || name === "settings" ? name : "history";
  for (const b of document.querySelectorAll(".tab")) {
    const on = b.getAttribute("data-tab") === tab;
    b.setAttribute("aria-selected", String(on));
    b.setAttribute("tabindex", on ? "0" : "-1");
  }
  $("panel-history").hidden = tab !== "history";
  $("panel-rules").hidden = tab !== "rules";
  $("panel-settings").hidden = tab !== "settings";
  $("history-tools").hidden = tab !== "history";
  $("rules-tools").hidden = tab !== "rules";
  $("settings-tools").hidden = tab !== "settings";
  if (location.hash !== `#${tab}`) window.history.replaceState(null, "", `#${tab}`);
  return loadTab();
}

function loadTab() {
  if (tab === "rules") return loadRules();
  if (tab === "settings") return loadSettings();
  return loadHistory();
}

document.querySelector(".tabs")?.addEventListener("click", (ev) => {
  const b = /** @type {HTMLElement} */ (ev.target).closest("[data-tab]");
  if (b) showTab(b.getAttribute("data-tab") ?? "history");
});

document.querySelector(".tabs")?.addEventListener("keydown", (ev) => {
  const e = /** @type {KeyboardEvent} */ (ev);
  if (e.key !== "ArrowRight" && e.key !== "ArrowLeft") return;
  const order = ["history", "rules", "settings"];
  const next = order[(order.indexOf(tab) + (e.key === "ArrowRight" ? 1 : order.length - 1)) % order.length];
  showTab(next).then(() => /** @type {HTMLElement | null} */ (document.querySelector(`[data-tab="${next}"]`))?.focus());
});

// ---------------------------------------------------------------------------
// Historique
// ---------------------------------------------------------------------------

/** @param {number} ts */
function dayLabel(ts) {
  const d = new Date(ts);
  const today = new Date();
  const startOf = (/** @type {Date} */ x) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const diff = Math.round((startOf(today) - startOf(d)) / 86_400_000);
  if (diff === 0) return t.today;
  if (diff === 1) return t.yesterday;
  const s = d.toLocaleDateString(lang, { weekday: "long", day: "numeric", month: "long", year: d.getFullYear() === today.getFullYear() ? undefined : "numeric" });
  return s.charAt(0).toUpperCase() + s.slice(1);
}

/** @param {Entry} e */
function renderEntry(e) {
  const time = new Date(e.ts).toLocaleTimeString(lang, { hour: "2-digit", minute: "2-digit" });
  const title = e.action === "trash" ? e.originalName : e.finalName ?? e.originalName;
  const renamed = e.finalName && e.finalName !== e.originalName;
  const sub = e.action === "trash" ? "" : e.action === "extract" ? `${t.extracted} : ${e.originalName}` : renamed ? t.was(e.originalName) : "";
  const where =
    e.action === "trash"
      ? `<span class="tag">${esc(t.trashed)}</span>`
      : `<button class="where" data-act="reveal" data-path="${esc(e.to)}" title="${esc(t.show)}">
           ${esc(e.folderTrail ?? "")}${e.host ? `<span class="site">${esc(e.host)}</span>` : ""}
         </button>`;
  const ops = [];
  if (e.auto && !e.undone) ops.push(`<span class="tag tag-auto" title="${esc(t.autoTagTitle)}">${esc(t.autoTag)}</span>`);
  if (e.exists && e.to) {
    ops.push(`<button class="icon-btn" data-act="open" data-path="${esc(e.to)}" title="${esc(t.open)}" aria-label="${esc(t.open)}">${glyphs.open}</button>`);
  }
  if (e.undone) ops.push(`<span class="tag">${esc(t.undoneTag)}</span>`);
  if (e.canUndo) {
    ops.push(`<button class="btn btn-quiet" data-act="undo" data-id="${esc(e.id)}" title="${esc(t.undoTitle)}">${glyphs.undo} ${esc(t.undo)}</button>`);
  }
  return `
    <div class="entry ${e.undone ? "undone" : ""}">
      <span class="time">${esc(time)}</span>
      <div class="what">
        <div class="final" title="${esc(title)}">${esc(title)}</div>
        ${sub ? `<div class="was" title="${esc(sub)}">${esc(sub)}</div>` : ""}
      </div>
      ${where}
      <div class="ops">${ops.join("")}</div>
    </div>`;
}

function renderHistory() {
  if (!entries.length) {
    list.innerHTML = query
      ? `<p class="empty">${esc(t.noResult(query))}</p>`
      : `<div class="empty"><div class="sign-strip">${glyphs.land} ${esc(t.emptyTitle)}</div><p>${esc(t.emptyBody)}</p></div>`;
    return;
  }
  let html = "";
  let current = "";
  for (const e of entries) {
    const label = dayLabel(e.ts);
    if (label !== current) {
      current = label;
      html += `<h2 class="day">${esc(label)}</h2>`;
    }
    html += renderEntry(e);
  }
  list.innerHTML = html;
}

/** @param {{ days: number, recent: Stats, allTime: Stats }} s */
function renderStats(s) {
  const el = $("stats");
  const r = s.recent.filed + s.recent.automatic > 0 ? s.recent : s.allTime;
  const days = r === s.recent ? s.days : null;
  const total = r.filed;
  if (total + r.automatic === 0 || query) {
    el.innerHTML = "";
    return;
  }
  const pct = total ? Math.round((r.first / total) * 100) : 0;
  const seg = (/** @type {number} */ n) => (total ? (n / total) * 100 : 0).toFixed(2);
  el.innerHTML = `
    <div class="stats" aria-label="${esc(t.statsLabel)}">
      <div class="stat stat-main">
        <div class="stat-num">${total ? `${pct}<small> %</small>` : "–"}</div>
        <div class="stat-cap">${esc(t.statsFirst)}</div>
        <div class="split" role="img" aria-label="${esc(t.statsSplit(r.first, r.otherSuggestion, r.newFolder, r.browsed))}">
          <span class="s-first" style="width:${seg(r.first)}%"></span><span class="s-other" style="width:${seg(r.otherSuggestion)}%"></span><span class="s-new" style="width:${seg(r.newFolder)}%"></span><span class="s-browse" style="width:${seg(r.browsed)}%"></span>
        </div>
      </div>
      <div class="stat">
        <div class="stat-num">${total}</div>
        <div class="stat-cap">${esc(days ? t.statsFiledDays(total, days) : t.statsFiledAll(total))}</div>
      </div>
      <div class="stat">
        <div class="stat-num">${r.automatic}</div>
        <div class="stat-cap">${esc(t.statsAuto(r.automatic))}</div>
      </div>
    </div>
    <p class="stats-hint">${esc(t.statsHint)}</p>`;
}

/** @typedef {{ waiting: number, queued: number, tidying: boolean }} DownloadsStatus */

/** @type {{ done: number, total: number } | null} */
let tidy = null;

/**
 * Où en est le rangement de Téléchargements : fichiers déjà prêts dans la file
 * (analysés, en attente d'un clic) et fichiers pas encore analysés.
 * @param {DownloadsStatus} d
 */
function renderTidy(d) {
  const el = $("tidy");
  if (query) {
    el.innerHTML = "";
    return;
  }
  if (tidy && tidy.done < tidy.total) {
    const pct = Math.round((tidy.done / Math.max(1, tidy.total)) * 100);
    el.innerHTML = `
      <div class="banner" role="status">
        <div class="banner-text"><strong>${esc(t.tidyRunning(tidy.done, tidy.total))}</strong>
          <div class="split"><span class="s-first" style="width:${pct}%"></span></div></div>
      </div>`;
    return;
  }
  const rows = [];
  if (d.queued > 0) {
    rows.push(`
      <div class="banner">
        <div class="banner-text"><strong>${esc(t.queuedTitle(d.queued))}</strong><p>${esc(t.queuedBody)}</p></div>
        <button class="btn btn-primary" data-act="show-queue">${esc(t.queuedGo)}</button>
      </div>`);
  }
  if (d.waiting > 0) {
    rows.push(`
      <div class="banner ${d.queued > 0 ? "banner-quiet" : ""}">
        <div class="banner-text"><strong>${esc(d.queued > 0 ? t.tidyMore(d.waiting) : t.tidyTitle(d.waiting))}</strong><p>${esc(t.tidyBody(Math.min(150, d.waiting)))}</p></div>
        <button class="btn ${d.queued > 0 ? "btn-secondary" : "btn-primary"}" data-act="tidy">${esc(t.tidyGo(Math.min(150, d.waiting)))}</button>
      </div>`);
  }
  el.innerHTML = rows.join("");
}

let statusTimer = 0;
/** Relit l'état de Téléchargements, au plus deux fois par seconde. */
function refreshTidySoon() {
  clearTimeout(statusTimer);
  statusTimer = window.setTimeout(() => {
    if (tab === "history" && !tidy) invoke("downloads_status").then((d) => renderTidy(/** @type {DownloadsStatus} */ (d)));
  }, 500);
}

async function loadHistory() {
  const [fresh, stats, dl] = await Promise.all([
    invoke("get_history", { query, limit: 500 }),
    invoke("get_stats", { days: 30 }),
    invoke("downloads_status"),
  ]);
  entries = /** @type {Entry[]} */ (fresh);
  renderTidy(/** @type {DownloadsStatus} */ (dl));
  renderStats(/** @type {any} */ (stats));
  renderHistory();
}

$("tidy").addEventListener("click", async (ev) => {
  const act = /** @type {HTMLElement} */ (ev.target).closest("[data-act]")?.getAttribute("data-act");
  if (act === "tidy") {
    /** @type {number} */
    const total = await invoke("tidy_downloads");
    if (total) tidy = { done: 0, total };
    await loadHistory();
  }
  if (act === "show-queue") await invoke("show_queue");
});

let debounce = 0;
search.addEventListener("input", () => {
  clearTimeout(debounce);
  debounce = window.setTimeout(() => {
    query = search.value.trim();
    loadHistory();
  }, 120);
});

list.addEventListener("click", async (ev) => {
  const btn = /** @type {HTMLElement} */ (ev.target).closest("[data-act]");
  if (!btn) return;
  const act = btn.getAttribute("data-act");
  const path = btn.getAttribute("data-path");
  try {
    if (act === "reveal" && path) await invoke("reveal_path", { path });
    if (act === "open" && path) await invoke("open_path", { path });
    if (act === "undo") {
      await invoke("undo_entry", { id: btn.getAttribute("data-id") });
      await loadHistory();
    }
  } catch (e) {
    btn.setAttribute("title", errorText(e));
  }
});

// ---------------------------------------------------------------------------
// Règles automatiques
// ---------------------------------------------------------------------------

/** @param {RuleView} r */
function ruleCondition(r) {
  if (r.kind === "word") return t.ruleWord(r.label, r.ext ?? "");
  if (r.kind === "page") return t.rulePage(r.label);
  return t.ruleSource(r.label);
}

/** @param {number} ts */
function relative(ts) {
  const d = dayLabel(ts);
  return d === t.today || d === t.yesterday ? d.toLowerCase() : new Date(ts).toLocaleDateString(lang, { day: "numeric", month: "long" });
}

/** @param {RuleView} r */
function renderRule(r) {
  const meta = r.missing ? t.ruleMissing : r.applied ? t.ruleApplied(r.applied, r.lastApplied ? relative(r.lastApplied) : "") : t.ruleNever;
  return `
    <div class="rule ${r.enabled && !r.missing ? "" : "off"}">
      <div class="rule-if">${esc(ruleCondition(r))}</div>
      <div class="rule-then">
        <span class="rule-arrow">${glyphs.land}</span>
        <span class="rule-dest" title="${esc(r.folder)}"><strong>${esc(r.folderLabel)}</strong>${r.trail ? `<span>${esc(r.trail)}</span>` : ""}</span>
      </div>
      <div class="rule-meta ${r.missing ? "warn-text" : ""}">${esc(meta)}</div>
      <div class="rule-ops">
        <label class="switch" title="${esc(r.enabled ? t.rulePause : t.ruleResume)}">
          <input type="checkbox" role="switch" data-rule-toggle="${esc(r.id)}" ${r.enabled ? "checked" : ""} aria-label="${esc(t.ruleActive)}">
          <span aria-hidden="true"></span>
        </label>
        <button class="icon-btn" data-rule-delete="${esc(r.id)}" title="${esc(t.ruleDelete)}" aria-label="${esc(t.ruleDelete)}">${glyphs.close}</button>
      </div>
    </div>`;
}

async function loadRules() {
  /** @type {RuleView[]} */
  const rules = await invoke("get_rules");
  const panel = $("panel-rules");
  const intro = `<p class="lead">${esc(t.rulesIntro)}</p>`;
  if (!rules.length) {
    panel.innerHTML = `${intro}<div class="empty"><div class="sign-strip">${glyphs.land} ${esc(t.rulesEmptyTitle)}</div><p>${esc(t.rulesEmptyBody)}</p></div>`;
    return;
  }
  panel.innerHTML = `${intro}<div class="rules">${rules.map(renderRule).join("")}</div>`;
}

$("panel-rules").addEventListener("change", async (ev) => {
  const input = /** @type {HTMLInputElement} */ (ev.target);
  const id = input.getAttribute("data-rule-toggle");
  if (!id) return;
  try {
    await invoke("set_rule_enabled", { id, enabled: input.checked });
  } catch (e) {
    input.checked = !input.checked;
  }
  await loadRules();
});

$("panel-rules").addEventListener("click", async (ev) => {
  const btn = /** @type {HTMLElement} */ (ev.target).closest("[data-rule-delete]");
  if (!btn) return;
  const id = btn.getAttribute("data-rule-delete");
  if (btn.getAttribute("data-confirm") !== "1") {
    // Deuxième clic pour confirmer : pas de boîte de dialogue.
    btn.setAttribute("data-confirm", "1");
    btn.classList.add("confirm");
    btn.innerHTML = esc(t.ruleDeleteConfirm);
    window.setTimeout(() => {
      if (btn.isConnected) {
        btn.removeAttribute("data-confirm");
        btn.classList.remove("confirm");
        btn.innerHTML = glyphs.close;
      }
    }, 4000);
    return;
  }
  await invoke("delete_rule", { id }).catch(() => {});
  await loadRules();
});

// ---------------------------------------------------------------------------
// Réglages
// ---------------------------------------------------------------------------

/** @param {string} id @param {string} label @param {string} hint @param {boolean} on */
function switchRow(id, label, hint, on) {
  return `
    <div class="setting">
      <div class="setting-text">
        <label for="${id}">${esc(label)}</label>
        ${hint ? `<p>${esc(hint)}</p>` : ""}
      </div>
      <label class="switch">
        <input type="checkbox" role="switch" id="${id}" ${on ? "checked" : ""}>
        <span aria-hidden="true"></span>
      </label>
    </div>`;
}

/** @param {string} id @param {string} label @param {[string, string][]} options @param {string} value */
function selectRow(id, label, options, value) {
  return `
    <div class="setting">
      <div class="setting-text"><label for="${id}">${esc(label)}</label></div>
      <select id="${id}" class="select">
        ${options.map(([v, l]) => `<option value="${esc(v)}" ${v === value ? "selected" : ""}>${esc(l)}</option>`).join("")}
      </select>
    </div>`;
}

/** @param {number} s */
function secsLabel(s) {
  return s < 60 ? `${s} s` : `${Math.round(s / 60)} min`;
}

/**
 * @param {SettingsView} s
 * @param {string | null} error
 * @param {"top" | "roots"} where près de quel réglage afficher l'erreur
 */
function renderSettings(s, error = null, where = "top") {
  const notice = error ? `<div class="notice error settings-error" role="alert">${glyphs.alert}<div>${esc(error)}</div></div>` : "";
  const timeouts = [15, 30, 60, 120];
  if (!timeouts.includes(s.timeoutSecs)) timeouts.push(s.timeoutSecs);
  timeouts.sort((a, b) => a - b);
  const roots = s.roots
    .map(
      (r) => `
      <li class="root">
        <span class="root-icon">${glyphs.folder}</span>
        <span class="root-text"><strong>${esc(r.label)}</strong><span title="${esc(r.path)}">${esc(r.path)}</span></span>
        ${r.custom || r.role === "cloud" ? `<span class="tag">${esc(t.roles[r.role] ?? r.role)}</span>` : `<span></span>`}
        ${r.custom ? `<button class="btn btn-quiet" data-remove-root="${esc(r.path)}">${esc(t.removeRoot)}</button>` : `<span></span>`}
      </li>`,
    )
    .join("");
  $("panel-settings").innerHTML = `
    ${where === "top" ? notice : ""}
    <section class="settings-group">
      <h2>${esc(t.secGeneral)}</h2>
      ${switchRow("set-watch", t.watchLabel, s.paused ? t.watchPaused : t.watchHint, !s.paused)}
      ${switchRow("set-autostart", t.autostartLabel, "", s.autostart)}
      ${selectRow("set-timeout", t.timeoutLabel, timeouts.map((n) => [String(n), secsLabel(n)]), String(s.timeoutSecs))}
      ${selectRow("set-language", t.languageLabel, [["auto", t.langAuto], ["fr", "Français"], ["en", "English"]], s.language)}
    </section>
    <section class="settings-group">
      <h2>${esc(t.secSmart)}</h2>
      ${switchRow("set-read", t.readFoldersLabel, t.readFoldersHint(s.foldersDescribed, s.foldersIndexed), s.readFolderContents)}
      ${switchRow("set-ocr", t.ocrLabel, t.ocrHint, s.ocr)}
    </section>
    <section class="settings-group">
      <h2>${esc(t.secRoots)}</h2>
      <p class="group-hint">${esc(t.rootsHint(s.downloads))}</p>
      <ul class="roots">${roots}</ul>
      ${where === "roots" ? notice : ""}
      <button class="btn btn-secondary" id="add-root">${glyphs.plus} ${esc(t.addRoot)}</button>
    </section>
    <p class="version">${esc(t.version(s.version))}</p>`;
}

/** @param {string | null} error @param {"top" | "roots"} where */
async function loadSettings(error = null, where = "top") {
  /** @type {SettingsView} */
  const s = await invoke("get_settings");
  renderSettings(s, error, where);
  if (error && where === "top") window.scrollTo(0, 0);
}

/** @param {Record<string, unknown>} patch */
async function patchSettings(patch) {
  try {
    /** @type {SettingsView} */
    const s = await invoke("update_settings", { patch });
    if (s.lang !== lang) {
      location.reload();
      return;
    }
    renderSettings(s);
  } catch (e) {
    await loadSettings(errorText(e));
  }
}

$("panel-settings").addEventListener("change", (ev) => {
  const el = /** @type {HTMLInputElement} */ (ev.target);
  switch (el.id) {
    case "set-watch":
      return patchSettings({ paused: !el.checked });
    case "set-autostart":
      return patchSettings({ autostart: el.checked });
    case "set-timeout":
      return patchSettings({ timeoutSecs: Number(el.value) });
    case "set-language":
      return patchSettings({ language: el.value });
    case "set-read":
      return patchSettings({ readFolderContents: el.checked });
    case "set-ocr":
      return patchSettings({ ocr: el.checked });
  }
});

$("panel-settings").addEventListener("click", async (ev) => {
  const target = /** @type {HTMLElement} */ (ev.target);
  if (target.closest("#add-root")) {
    try {
      /** @type {SettingsView} */
      const s = await invoke("add_root");
      renderSettings(s);
    } catch (e) {
      await loadSettings(errorText(e), "roots");
    }
    return;
  }
  const rm = target.closest("[data-remove-root]");
  if (rm) {
    /** @type {SettingsView} */
    const s = await invoke("remove_root", { path: rm.getAttribute("data-remove-root") });
    renderSettings(s);
  }
});

// ---------------------------------------------------------------------------
// Démarrage
// ---------------------------------------------------------------------------

document.addEventListener("keydown", (ev) => {
  if (tab !== "history") return;
  if ((ev.ctrlKey && ev.key.toLowerCase() === "f") || (ev.key === "/" && document.activeElement !== search)) {
    ev.preventDefault();
    search.focus();
  }
});

function applyTexts() {
  document.documentElement.lang = lang;
  document.title = "Landing";
  $("tab-history").textContent = t.tabHistory;
  $("tab-rules").textContent = t.tabRules;
  $("tab-settings").textContent = t.tabSettings;
  $("title").textContent = t.historyTitle;
  $("rules-title").textContent = t.rulesTitle;
  $("settings-title").textContent = t.settingsTitle;
  search.placeholder = t.search;
  search.setAttribute("aria-label", t.search);
}

async function main() {
  /** @type {{ lang: string }} */
  const boot = await invoke("get_bootstrap");
  lang = boot.lang;
  t = texts(lang);
  applyTexts();
  await listen("history-changed", () => tab === "history" && loadHistory());
  await listen("rules-changed", () => tab === "rules" && loadRules());
  await listen("settings-changed", async () => {
    /** @type {{ lang: string }} */
    const b = await invoke("get_bootstrap");
    if (b.lang !== lang) return location.reload();
    if (tab === "settings") await loadSettings();
  });
  await listen("show-tab", (e) => showTab(String(e.payload ?? "history")));
  await listen("tidy-progress", async (e) => {
    tidy = /** @type {{ done: number, total: number }} */ (e.payload);
    if (tab !== "history") return;
    if (tidy.done >= tidy.total) {
      tidy = null;
      await loadHistory();
    } else {
      renderTidy({ waiting: 0, queued: 0, tidying: true });
    }
  });
  await listen("queue-changed", () => refreshTidySoon());
  // Après un rechargement (changement de langue), on garde l'onglet affiché.
  const initial = location.hash.replace("#", "") || /** @type {any} */ (window).__LANDING_TAB || "history";
  await showTab(initial);
}

main();
