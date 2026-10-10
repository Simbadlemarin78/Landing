// @ts-check
// Historique : où sont partis les fichiers, avec recherche, ouverture et annulation.

import { invoke, listen, errorText } from "./api.js";
import { texts } from "./i18n.js";
import { glyphs, esc } from "./glyphs.js";

/**
 * @typedef {{
 *   id: string, ts: number, action: "move" | "extract" | "trash", originalName: string,
 *   finalName: string | null, from: string, to: string | null, folderTrail: string | null,
 *   host: string | null, size: number, undone: boolean, canUndo: boolean, exists: boolean
 * }} Entry
 */

/** @type {any} */
let t = texts("fr");
let lang = "fr";
let query = "";
/** @type {Entry[]} */
let entries = [];

const list = /** @type {HTMLElement} */ (document.getElementById("list"));
const search = /** @type {HTMLInputElement} */ (document.getElementById("search"));

/** @param {number} ts */
function dayLabel(ts) {
  const d = new Date(ts);
  const today = new Date();
  const startOf = (x) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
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

function render() {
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

async function load() {
  entries = await invoke("get_history", { query, limit: 500 });
  render();
}

let debounce = 0;
search.addEventListener("input", () => {
  clearTimeout(debounce);
  debounce = window.setTimeout(() => {
    query = search.value.trim();
    load();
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
      await load();
    }
  } catch (e) {
    btn.setAttribute("title", errorText(e));
  }
});

document.addEventListener("keydown", (ev) => {
  if ((ev.ctrlKey && ev.key.toLowerCase() === "f") || (ev.key === "/" && document.activeElement !== search)) {
    ev.preventDefault();
    search.focus();
  }
});

async function main() {
  /** @type {{ lang: string }} */
  const boot = await invoke("get_bootstrap");
  lang = boot.lang;
  t = texts(lang);
  document.documentElement.lang = lang;
  document.title = `Landing : ${t.historyTitle.toLowerCase()}`;
  /** @type {HTMLElement} */ (document.getElementById("title")).textContent = t.historyTitle;
  search.placeholder = t.search;
  search.setAttribute("aria-label", t.search);
  await listen("history-changed", () => load());
  await load();
}

main();
