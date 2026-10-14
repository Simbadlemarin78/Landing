// @ts-check
// Fenêtre de rangement.
//
// Cycle de vie : la fenêtre est chargée (cachée) au démarrage. À chaque arrivée,
// le cœur émet `queue-changed` ; on lit la file, on dessine, on mesure la hauteur
// et on demande au cœur d'afficher la fenêtre à cette taille, sans voler le focus.

import { invoke, listen, errorText, log } from "./api.js";
import { texts } from "./i18n.js";
import { glyphs, extLabel, esc } from "./glyphs.js";

/** @typedef {{ id: string, detail: string | null, count: number | null }} ReasonView */
/** @typedef {{ path: string, label: string, trail: string, reasons: ReasonView[] }} FolderChoice */
/** @typedef {{ parent: string, parentTrail: string, name: string }} NewFolderChoice */
/**
 * @typedef {{
 *   id: string, path: string, fileName: string, stem: string, ext: string, kind: string, size: number,
 *   host: string | null, detectedAt: number, deferred: boolean, names: string[], folders: FolderChoice[],
 *   newFolder: NewFolderChoice | null, confident: boolean, sensitive: string | null,
 *   duplicateOf: string | null, status: "ready" | "waiting" | "error", message: string | null,
 *   contentStatus: "reading" | "done" | "none"
 * }} Item
 */
/**
 * Choix de l'utilisateur pour un fichier.
 * `touched` : l'utilisateur a choisi lui-même le dossier ; `nameTouched` : il a modifié le nom.
 * Tant qu'il n'a rien touché, les propositions peuvent se mettre à jour (contenu lu plus tard).
 * @typedef {{ choice: number | "new" | "browse", chosenPath: string | null, browsePath: string | null, newName: string, name: string, extract: boolean, error: string | null, touched: boolean, nameTouched: boolean, nav: Nav | null }} Selection
 */
/**
 * Dossier ouvert dans la fenêtre (descendre sous une proposition, créer un sous-dossier).
 * `newName` : sous-dossier à créer au moment de ranger ; `focus` : sous-dossier en surbrillance.
 * @typedef {{ path: string, newName: string | null, typing: boolean, focus: number }} Nav
 * @typedef {{ label: string, path: string }} Crumb
 * @typedef {{ name: string, path: string, files: number, folders: number, likely: boolean }} SubFolder
 * @typedef {{ path: string, label: string, crumbs: Crumb[], children: SubFolder[], recent: string[], parent: string | null }} FolderView
 */

const root = /** @type {HTMLElement} */ (document.getElementById("app"));

/** @type {any} */
let t = texts(navigator.language.startsWith("fr") ? "fr" : "en");
let timeoutMs = 30_000;
/** @type {"arrival" | "all"} */
let mode = "arrival";
/** @type {Item[]} */
let items = [];
/** @type {string | null} */
let activeId = null;
/** @type {Map<string, Selection>} */
const selections = new Map();
let visible = false;
/** @type {"queue" | "done" | "auto" | "welcome"} */
let view = "queue";
let busy = false;

// ---------------------------------------------------------------------------
// Affichage de la fenêtre
// ---------------------------------------------------------------------------

/** Mesure le contenu et (ré)affiche la fenêtre à la bonne hauteur. */
async function present(focus = false) {
  // Mesure immédiate (la mise en page est calculée à la lecture) : pas d'attente
  // d'image d'animation, qu'une fenêtre cachée reçoit au ralenti.
  const shell = /** @type {HTMLElement} */ (root.firstElementChild);
  const height = Math.ceil(shell ? shell.getBoundingClientRect().height : 200);
  visible = true;
  await invoke("popup_show", { height, focus, wide: previewOn && view === "queue" });
}

async function hide() {
  stopTimer();
  visible = false;
  // Une règle proposée sans réponse sera reproposée au prochain rangement semblable.
  proposal = null;
  proposalAnswer = "";
  autoNotes = [];
  trashNotes = [];
  previewOn = false;
  folderViews.clear();
  await invoke("popup_hide");
}

// ---------------------------------------------------------------------------
// Décompte avant « plus tard »
// ---------------------------------------------------------------------------

const timer = { remaining: 0, deadline: 0, handle: 0, running: false, enabled: false };

function bar() {
  return /** @type {HTMLElement | null} */ (document.querySelector(".countdown > span"));
}

function startTimer() {
  if (mode !== "arrival") return;
  timer.enabled = true;
  timer.remaining = timeoutMs;
  resumeTimer();
}

function resumeTimer() {
  if (!timer.enabled || timer.running) return;
  if (document.body.matches(":hover") || root.contains(document.activeElement) && document.activeElement !== document.body) {
    paintTimer(true);
    return;
  }
  timer.running = true;
  timer.deadline = Date.now() + timer.remaining;
  const b = bar();
  if (b) {
    b.style.transition = "none";
    b.style.transform = `scaleX(${timer.remaining / timeoutMs})`;
    void b.offsetWidth;
    b.style.transition = `transform ${timer.remaining}ms linear`;
    b.style.transform = "scaleX(0)";
  }
  document.querySelector(".countdown")?.classList.remove("paused");
  timer.handle = window.setTimeout(onTimeout, timer.remaining);
}

function pauseTimer() {
  if (!timer.running) return;
  clearTimeout(timer.handle);
  timer.running = false;
  timer.remaining = Math.max(1500, timer.deadline - Date.now());
  paintTimer(true);
}

function paintTimer(paused) {
  const b = bar();
  if (b) {
    b.style.transition = "none";
    b.style.transform = `scaleX(${timer.enabled ? timer.remaining / timeoutMs : 0})`;
  }
  document.querySelector(".countdown")?.classList.toggle("paused", paused);
}

function stopTimer() {
  clearTimeout(timer.handle);
  timer.running = false;
  timer.enabled = false;
}

async function onTimeout() {
  timer.running = false;
  timer.enabled = false;
  if (view !== "queue") return hide();
  const ids = items.map((i) => i.id);
  if (ids.length) await invoke("defer_items", { ids });
  await hide();
}

document.documentElement.addEventListener("mouseenter", pauseTimer);
document.documentElement.addEventListener("mouseleave", () => resumeTimer());
document.addEventListener("focusin", pauseTimer);

// ---------------------------------------------------------------------------
// Sélections
// ---------------------------------------------------------------------------

/**
 * Première proposition : le meilleur dossier existant, sauf si le moteur n'a aucun
 * indice (simple repli) et propose un dossier à créer : c'est alors ce dernier.
 * @param {Item} item
 */
function defaultChoice(item) {
  const first = item.folders[0];
  const onlyDefault = first && first.reasons.every((r) => r.id === "default");
  if (item.newFolder && (!first || onlyDefault)) return "new";
  return first ? 0 : "browse";
}

/** @param {Item} item @returns {Selection} */
function selectionFor(item) {
  let s = selections.get(item.id);
  if (!s) {
    s = {
      choice: defaultChoice(item),
      chosenPath: null,
      browsePath: null,
      touched: false,
      nameTouched: false,
      newName: item.newFolder?.name ?? "",
      name: item.names[0] ?? item.stem,
      extract: item.kind === "archive" && ["zip", "7z", "tar", "tgz", "tar.gz", "rar"].includes(item.ext.toLowerCase()),
      error: null,
      nav: null,
    };
    selections.set(item.id, s);
  }
  return s;
}

/**
 * Après une mise à jour des propositions (contenu lu), réaligne le choix de l'utilisateur.
 * @param {Item} item
 */
function reconcile(item) {
  const s = selections.get(item.id);
  if (!s) return;
  if (!s.touched) {
    s.choice = defaultChoice(item);
  } else if (typeof s.choice === "number" && s.chosenPath) {
    const i = item.folders.findIndex((f) => f.path === s.chosenPath);
    if (i >= 0) s.choice = i;
    else {
      s.choice = "browse";
      s.browsePath = s.chosenPath;
    }
  }
  if (!s.nameTouched) s.name = item.names[0] ?? item.stem;
  if (!s.newName && item.newFolder) s.newName = item.newFolder.name;
}

/** @param {Selection} s @param {Item} item @param {number | "new" | "browse"} choice */
function choose(s, item, choice) {
  s.choice = choice;
  s.touched = true;
  s.chosenPath = typeof choice === "number" ? item.folders[choice]?.path ?? null : null;
}

/** Destination effective d'un fichier. @param {Item} item */
function destinationOf(item) {
  const s = selectionFor(item);
  if (s.nav) {
    const base = s.nav.path.replace(/[\\/]+$/, "");
    const sep = base.includes("\\") ? "\\" : "/";
    if (s.nav.newName) return { folder: `${base}${sep}${s.nav.newName}`, create: true, choice: -2, label: s.nav.newName };
    const i = item.folders.findIndex((f) => samePath(f.path, base));
    const label = folderViews.get(viewKey(item, s.nav.path))?.view?.label ?? base.split(/[\\/]/).filter(Boolean).pop() ?? base;
    return { folder: base, create: false, choice: i >= 0 ? i : -1, label };
  }
  if (s.choice === "new" && item.newFolder) {
    const sep = item.newFolder.parent.includes("\\") ? "\\" : "/";
    const parent = item.newFolder.parent.replace(/[\\/]+$/, "");
    return { folder: `${parent}${sep}${s.newName.trim()}`, create: true, choice: -2, label: s.newName.trim() };
  }
  if (s.choice === "browse") {
    if (!s.browsePath) return null;
    const label = s.browsePath.split(/[\\/]/).filter(Boolean).pop() ?? s.browsePath;
    return { folder: s.browsePath, create: false, choice: -1, label };
  }
  const f = item.folders[/** @type {number} */ (s.choice)];
  return f ? { folder: f.path, create: false, choice: /** @type {number} */ (s.choice), label: f.label } : null;
}

// ---------------------------------------------------------------------------
// Rendu
// ---------------------------------------------------------------------------

/** @param {Item} item */
function originLine(item) {
  const parts = [];
  if (item.host) parts.push(`<span>${esc(item.host)}</span>`);
  parts.push(`<span>${esc(t.size(item.size))}</span>`);
  return parts.join("");
}

/** @param {ReasonView[]} reasons */
function reasonText(reasons) {
  const r = reasons.find((x) => x.id !== "default") ?? reasons[0];
  if (!r) return "";
  const f = t.reasons[r.id];
  return f ? f(r.detail ?? "", r.count ?? 0) : "";
}

// ---------------------------------------------------------------------------
// Dossier ouvert : descendre d'un cran, créer un sous-dossier, puis ranger
// ---------------------------------------------------------------------------

/** @type {Map<string, { status: "loading" | "ready" | "error", view?: FolderView, error?: string }>} */
const folderViews = new Map();

/** @param {Item} item @param {string} path */
function viewKey(item, path) {
  return `${item.id}|${path}`;
}

/** @param {string} a @param {string} b */
function samePath(a, b) {
  const n = (/** @type {string} */ p) => p.replace(/[\\/]+$/, "").toLowerCase();
  return n(a) === n(b);
}

/** Caractères interdits dans un nom de dossier Windows. */
const BAD_FOLDER_CHARS = /[<>:"/\\|?*\u0000-\u001f]/;

/** @param {Item} item @param {Selection} s */
function renderNavigator(item, s) {
  const nav = /** @type {Nav} */ (s.nav);
  const v = folderViews.get(viewKey(item, nav.path));
  const fv = v?.view;
  const crumbs = fv?.crumbs ?? [];
  const crumbHtml = crumbs
    .map((c, i) =>
      i === crumbs.length - 1 && !nav.newName
        ? `<span class="crumb current">${esc(c.label)}</span>`
        : `<button class="crumb" data-nav="${esc(c.path)}">${esc(c.label)}</button>`,
    )
    .join(`<span class="crumb-sep">›</span>`);
  const head = `
    <div class="nav-head">
      <button class="icon-btn" data-act="nav-up" ${fv?.parent || nav.newName ? "" : "disabled"} title="${esc(t.navUp)}" aria-label="${esc(t.navUp)}">${glyphs.back}</button>
      <div class="crumbs">${crumbHtml}${nav.newName ? `<span class="crumb-sep">›</span><span class="crumb current">${esc(nav.newName)}</span>` : ""}</div>
      <button class="link-btn nav-exit" data-act="nav-exit">${esc(t.navExit)}</button>
    </div>`;
  const label = nav.newName ?? fv?.label ?? nav.path.split(/[\\/]/).filter(Boolean).pop() ?? nav.path;
  const trail = nav.newName ? t.navNewDest : crumbs.slice(0, -1).map((c) => c.label).join(" › ");
  const why = !nav.newName && fv?.recent.length ? t.reasons.similar_file(fv.recent.join(", ")) : "";
  const sign = `
    <div class="choice nav-sign" aria-checked="true">
      <span class="glyph">${nav.newName ? glyphs.plus : glyphs.folder}</span>
      <span class="label-line"><span class="arrow">${glyphs.land}</span><span class="label">${esc(label)}</span></span>
      ${trail ? `<span class="trail">${esc(trail)}</span>` : ""}
      ${why ? `<span class="why">${esc(why)}</span>` : ""}
    </div>`;
  let list;
  if (nav.newName) {
    list = `<p class="nav-note">${esc(t.navNewNote)} <button class="link-btn" data-act="nav-new-cancel">${esc(t.navNewCancel)}</button></p>`;
  } else if (!v || v.status === "loading") {
    list = `<div class="nav-empty"><span class="spinner" aria-hidden="true"></span>${esc(t.navLoading)}</div>`;
  } else if (v.status === "error" || !fv) {
    list = `<div class="nav-empty">${esc(v.error ?? t.error)}</div>`;
  } else {
    const rows = fv.children.map(
      (c, i) => `
      <li><button class="nav-row ${nav.focus === i ? "focus" : ""}" data-nav="${esc(c.path)}" title="${esc(t.openFolder)}">
        <span class="glyph">${glyphs.folder}</span>
        <span class="nav-name">${esc(c.name)}</span>
        ${c.likely ? `<span class="nav-likely">${esc(t.navLikely)}</span>` : ""}
        <span class="nav-count">${esc(t.navCount(c.files, c.folders))}</span>
        <span class="chev">${glyphs.chevron}</span>
      </button></li>`,
    );
    const newRow = nav.typing
      ? `<li class="nav-new"><span class="glyph">${glyphs.plus}</span><input id="nav-new-name" spellcheck="false" autocomplete="off" placeholder="${esc(t.navNewPlaceholder)}" aria-label="${esc(t.navNew)}"></li>`
      : `<li><button class="nav-row minor" data-act="nav-new"><span class="glyph">${glyphs.plus}</span><span class="nav-name">${esc(t.navNew)}</span></button></li>`;
    list = `
      ${fv.children.length ? "" : `<p class="nav-note">${esc(t.navNoSub)}</p>`}
      <ul class="nav-list">${rows.join("")}</ul>
      <ul class="nav-list nav-tools">${newRow}
        <li><button class="nav-row minor" data-choice="browse"><span class="glyph">${glyphs.reveal}</span><span class="nav-name">${esc(t.browse)}</span></button></li>
      </ul>`;
  }
  return `<div class="nav">${head}${sign}${list}</div>`;
}

/**
 * Ouvre un dossier dans la fenêtre (depuis une proposition, un sous-dossier, le chemin).
 * @param {Item} item @param {string} path
 */
async function openFolder(item, path) {
  const s = selectionFor(item);
  s.nav = { path, newName: null, typing: false, focus: -1 };
  s.touched = true;
  // On cherche le bon dossier : pas de « plus tard » automatique pendant ce temps.
  stopTimer();
  const k = viewKey(item, path);
  const cached = folderViews.get(k);
  if (cached?.status === "ready" && cached.view) s.nav.focus = cached.view.children.findIndex((c) => c.likely);
  render();
  await present(false);
  if (cached?.status === "ready") return;
  folderViews.set(k, { status: "loading" });
  try {
    /** @type {FolderView} */
    const fv = await invoke("list_folder", { id: item.id, path });
    folderViews.set(k, { status: "ready", view: fv });
    if (s.nav?.path === path) s.nav.focus = fv.children.findIndex((c) => c.likely);
  } catch (e) {
    folderViews.set(k, { status: "error", error: errorText(e) });
  }
  if (view === "queue" && activeId === item.id && s.nav?.path === path) {
    render();
    await present(false);
  }
}

/** @param {Item} item */
async function navUp(item) {
  const s = selectionFor(item);
  if (!s.nav) return;
  if (s.nav.newName) {
    s.nav.newName = null;
    render();
    return present(false);
  }
  const parent = folderViews.get(viewKey(item, s.nav.path))?.view?.parent;
  if (parent) await openFolder(item, parent);
}

/** @param {Item} item */
async function navExit(item) {
  const s = selectionFor(item);
  s.nav = null;
  render();
  await present(false);
}

/** Valide le nom tapé pour le nouveau sous-dossier. @param {Item} item */
async function confirmNewSub(item) {
  const s = selectionFor(item);
  const input = /** @type {HTMLInputElement | null} */ (document.getElementById("nav-new-name"));
  if (!s.nav || !input) return;
  const name = input.value.trim().replace(/[. ]+$/, "");
  if (!name || BAD_FOLDER_CHARS.test(name)) {
    s.error = t.navBadName;
    render();
    return present(false);
  }
  s.error = null;
  s.nav.newName = name;
  s.nav.typing = false;
  render();
  await present(false);
}

/** @param {Item} item @param {Selection} s */
function renderChoices(item, s) {
  if (s.nav) return renderNavigator(item, s);
  const openBtn = (/** @type {string} */ path) =>
    `<button class="choice-open" data-open="${esc(path)}" title="${esc(t.openFolder)}" aria-label="${esc(t.openFolder)}">${glyphs.chevron}</button>`;
  const rows = item.folders.map((f, i) => {
    const on = s.choice === i;
    const why = reasonText(f.reasons);
    return `
      <li class="has-open"><button class="choice" role="radio" aria-checked="${on}" data-choice="${i}">
        <kbd>${i + 1}</kbd>
        <span class="label-line"><span class="arrow">${glyphs.land}</span><span class="label">${esc(f.label)}</span></span>
        ${f.trail ? `<span class="trail">${esc(f.trail)}</span>` : ""}
        ${on && why ? `<span class="why">${esc(why)}</span>` : ""}
      </button>${openBtn(f.path)}</li>`;
  });
  if (item.newFolder) {
    const on = s.choice === "new";
    rows.push(`
      <li><button class="choice minor" role="radio" aria-checked="${on}" data-choice="new">
        <span class="glyph">${glyphs.plus}</span>
        <span class="label">${esc(on ? t.newFolderShort : t.newFolder(item.newFolder.name, item.newFolder.parentTrail))}</span>
        ${on ? `<span class="trail">${esc(item.newFolder.parentTrail)}</span>` : ""}
      </button>
      ${on ? `<input class="new-folder-input" id="new-name" value="${esc(s.newName)}" aria-label="${esc(t.newFolderShort)}" spellcheck="false">` : ""}
      </li>`);
  }
  const browsing = s.choice === "browse" && s.browsePath;
  rows.push(`
    <li class="${browsing ? "has-open" : ""}"><button class="choice minor" role="radio" aria-checked="${s.choice === "browse"}" data-choice="browse">
      <span class="glyph">${glyphs.folder}</span>
      <span class="label">${esc(browsing ? (s.browsePath ?? "").split(/[\\/]/).filter(Boolean).pop() : t.browse)}</span>
      ${browsing ? `<span class="trail">${esc(s.browsePath)}</span>` : ""}
    </button>${browsing ? openBtn(/** @type {string} */ (s.browsePath)) : ""}</li>`);
  return `<ol class="choices" role="radiogroup" aria-label="${esc(t.destination)}">${rows.join("")}</ol>`;
}

/** @param {Item} item */
function renderNotices(item) {
  const out = [];
  if (item.status === "waiting") {
    out.push(`<div class="notice warn">${glyphs.clock}<div>${esc(t.waiting)}</div></div>`);
  }
  if (item.status === "error") {
    const msg = item.message === "locked" ? t.lockedFailed : `${t.error} : ${item.message ?? ""}`;
    out.push(`<div class="notice error">${glyphs.alert}<div>${esc(msg)}</div></div>`);
  }
  const s = selections.get(item.id);
  if (s?.error) out.push(`<div class="notice error">${glyphs.alert}<div>${esc(t.error)} : ${esc(s.error)}</div></div>`);
  if (item.duplicateOf) {
    const where = item.duplicateOf.split(/[\\/]/).slice(-3).join(" › ");
    out.push(`
      <div class="notice">${glyphs.copy}<div><strong>${esc(t.duplicate)}</strong><br>${esc(where)}
        <div class="notice-actions">
          <button class="link-btn" data-act="reveal-dup">${esc(t.showIt)}</button>
          <button class="link-btn" data-act="trash">${esc(t.trash)}</button>
        </div></div></div>`);
  }
  if (item.kind === "installer") {
    out.push(`
      <div class="notice">${glyphs.alert}<div>${esc(t.installerNote)}
        <div class="notice-actions">
          <button class="link-btn" data-act="install">${esc(t.install)}</button>
          <button class="link-btn" data-act="trash">${esc(t.trash)}</button>
        </div></div></div>`);
  }
  return out.join("");
}

/** @param {Item} item */
function renderCard(item) {
  const s = selectionFor(item);
  const ext = item.ext ? `.${item.ext}` : "";
  const nameAlts = item.names.length > 1
    ? `<div class="alts">${item.names
        .map((n, i) => `<button class="alt" data-name="${i}" aria-pressed="${n === s.name}" title="${esc(n)}">${esc(n)}</button>`)
        .join("")}</div>`
    : "";
  const extractToggle = item.kind === "archive"
    ? `<label class="toggle"><input type="checkbox" id="extract" ${s.extract ? "checked" : ""}> ${esc(t.extract)}</label>`
    : "";
  const disabled = busy || item.status === "waiting" ? "disabled" : "";
  return `
    <section class="card" data-id="${esc(item.id)}">
      <div class="file">
        <div class="ext">${esc(extLabel(item.ext))}</div>
        <div class="names">
          <div class="original" title="${esc(item.fileName)}">${esc(item.fileName)}</div>
          <div class="origin">${originLine(item)}</div>
        </div>
        <div class="file-tools">
          <button class="icon-btn preview-btn" data-act="preview" aria-pressed="${previewOn}" title="${esc(t.previewHint)}" aria-label="${esc(t.preview)}">${glyphs.eye}</button>
          <button class="icon-btn" data-act="later" title="${esc(t.close)}" aria-label="${esc(t.close)}">${glyphs.close}</button>
        </div>
      </div>
      ${renderNotices(item)}
      <div class="section-label" id="dest-label">${esc(t.destination)}${item.contentStatus === "reading" ? `<span class="reading"> ${esc(t.reading)}</span>` : ""}</div>
      ${renderChoices(item, s)}
      <div class="section-label"><label for="name">${esc(s.extract ? t.extractInto : t.name)}</label></div>
      <div class="name-field">
        <input id="name" value="${esc(s.name)}" spellcheck="false" autocomplete="off">
        ${s.extract ? "" : `<span class="suffix">${esc(ext)}</span>`}
      </div>
      ${nameAlts}
      ${extractToggle}
      ${item.sensitive ? `<div class="notice">${glyphs.lock}<div>${esc(t.sensitive)}</div></div>` : ""}
      <div class="actions">
        <button class="btn btn-primary" data-act="commit" ${disabled}>${esc(t.file)} <kbd>↵</kbd></button>
        ${s.extract ? "" : `<button class="btn btn-secondary" data-act="commit-open" ${disabled}>${esc(t.fileAndOpen)}</button>`}
        <span class="spacer"></span>
        <button class="btn btn-quiet btn-trash" data-act="trash" title="${esc(t.trashTitle)}">${glyphs.trash} ${esc(t.trashShort)}</button>
        <button class="btn btn-quiet" data-act="leave">${esc(t.leave)}</button>
      </div>
    </section>`;
}

/** @param {Item} item */
function renderRow(item) {
  const d = destinationOf(item);
  return `
    <button class="row" data-activate="${esc(item.id)}">
      <span class="ext">${esc(extLabel(item.ext))}</span>
      <span class="row-name" title="${esc(item.fileName)}">${esc(item.fileName)}</span>
      <span class="row-dest">${d ? esc(d.label) : ""}</span>
    </button>`;
}

/** Fichiers repliés affichés sous la carte active ; au-delà, un simple compteur. */
const MAX_ROWS = 4;

/**
 * En-tête d'un lot : un simple compteur. Pas de « Tout ranger » : chaque fichier se
 * range après un coup d'œil sur sa proposition (un rangement en aveugle déplaçait des
 * dizaines de fichiers dans des dossiers mal choisis).
 * @param {string} title
 */
function renderBatchBar(title) {
  return `<div class="batch-bar"><strong>${esc(title)}</strong></div>`;
}

// ---------------------------------------------------------------------------
// Aperçu du document (à gauche de la carte)
// ---------------------------------------------------------------------------

/**
 * @typedef {{ kind: "pages", images: string[], total: number } | { kind: "image", image: string }
 *   | { kind: "text", title: string | null, text: string } | { kind: "none" }} PreviewData
 */

/** Aperçu ouvert : il suit le fichier affiché jusqu'à la fermeture de la fenêtre. */
let previewOn = false;
/** @type {Map<string, { status: "loading" | "ready" | "error", data?: PreviewData }>} */
const previews = new Map();
/** Aperçus gardés en mémoire (les plus récents). */
const PREVIEW_CACHE = 8;

/** @param {Item} item */
function renderPreview(item) {
  const p = previews.get(item.id);
  let body;
  if (!p || p.status === "loading") {
    body = `<div class="preview-empty"><span class="spinner" aria-hidden="true"></span>${esc(t.previewLoading)}</div>`;
  } else if (p.status === "error" || !p.data || p.data.kind === "none") {
    body = `<div class="preview-empty">${glyphs.eye}<span>${esc(t.previewNone)}</span></div>`;
  } else if (p.data.kind === "pages") {
    const more = p.data.total - p.data.images.length;
    body =
      p.data.images.map((src, i) => `<img class="preview-page" src="${esc(src)}" alt="${esc(t.previewPage(i + 1))}">`).join("") +
      (more > 0 ? `<p class="preview-more">${esc(t.previewMore(more))}</p>` : "");
  } else if (p.data.kind === "image") {
    body = `<img class="preview-image" src="${esc(p.data.image)}" alt="${esc(item.fileName)}">`;
  } else {
    body = `<article class="preview-text">${p.data.title ? `<h3>${esc(p.data.title)}</h3>` : ""}<p>${esc(p.data.text)}</p></article>`;
  }
  return `
    <aside class="preview" aria-label="${esc(t.preview)}">
      <div class="preview-scroll">${body}</div>
      <div class="preview-foot">
        <button class="link-btn" data-act="open-file">${esc(t.previewOpen)}</button>
        <span class="spacer"></span>
        <span><kbd>${esc(t.spaceKey)}</kbd> ${esc(t.previewClose)}</span>
      </div>
    </aside>`;
}

/**
 * Charge l'aperçu du fichier affiché (puis, discrètement, celui du suivant).
 * @param {Item} item
 * @param {Item} [next]
 */
function loadPreview(item, next) {
  const fetchOne = (/** @type {Item} */ it, /** @type {boolean} */ shown) => {
    if (previews.has(it.id)) return;
    previews.set(it.id, { status: "loading" });
    while (previews.size > PREVIEW_CACHE) previews.delete(/** @type {string} */ (previews.keys().next().value));
    invoke("preview_item", { id: it.id })
      .then((/** @type {PreviewData} */ data) => previews.set(it.id, { status: "ready", data }))
      .catch(() => previews.set(it.id, { status: "error" }))
      .finally(() => {
        // Toujours le fichier affiché, aperçu toujours ouvert : on montre.
        if (shown && previewOn && view === "queue" && visible && activeId === it.id) {
          const aside = root.querySelector(".preview");
          if (aside) aside.outerHTML = renderPreview(it);
        }
        if (shown && next && previewOn) fetchOne(next, false);
      });
  };
  fetchOne(item, true);
  if (next && previews.get(item.id)?.status === "ready") fetchOne(next, false);
}

async function togglePreview() {
  previewOn = !previewOn;
  // On regarde le document : pas de « plus tard » automatique pendant ce temps.
  if (previewOn) stopTimer();
  render();
  await present(false);
}

function render() {
  view = "queue";
  if (!items.length) return;
  if (!activeId || !items.some((i) => i.id === activeId)) activeId = items[0].id;
  const active = /** @type {Item} */ (items.find((i) => i.id === activeId));
  const others = items.filter((i) => i.id !== activeId);
  const batch = items.length > 1;
  const title = mode === "all" ? t.waitingMany(items.length) : t.arrivedMany(items.length);
  const shell = `
    <div class="shell ${batch ? "batch" : ""}">
      <div class="countdown" aria-hidden="true"><span></span></div>
      ${batch ? renderBatchBar(title) : ""}
      ${renderAutoNotes()}
      ${renderTrashNotes()}
      ${renderProposal()}
      ${renderCard(active)}
      ${others.slice(0, MAX_ROWS).map(renderRow).join("")}
      ${others.length > MAX_ROWS ? `<div class="more-rows">${esc(t.moreFiles(others.length - MAX_ROWS))}</div>` : ""}
    </div>`;
  root.innerHTML = previewOn ? `<div class="with-preview">${renderPreview(active)}${shell}</div>` : shell;
  if (previewOn) loadPreview(active, others[0]);
  paintTimer(!timer.running);
  if (timer.running) {
    // le rendu a recréé la barre : on relance son animation là où elle en était
    timer.running = false;
    timer.remaining = Math.max(1000, timer.deadline - Date.now());
    resumeTimer();
  }
}

// ---------------------------------------------------------------------------
// Actions
// ---------------------------------------------------------------------------

/** @param {Item} item @param {boolean} openAfter */
async function commit(item, openAfter = false) {
  const s = selectionFor(item);
  const dest = destinationOf(item);
  if (!dest) {
    await browse(item);
    return false;
  }
  const name = s.name.trim();
  if (!name || (dest.create && !dest.label)) return false;
  busy = true;
  try {
    const cmd = s.extract ? "extract_item" : "commit_item";
    const args = s.extract
      ? { id: item.id, folder: dest.folder, name, create: dest.create, choice: dest.choice }
      : { id: item.id, folder: dest.folder, name, create: dest.create, openAfter, choice: dest.choice };
    /** @type {{ status: string, path: string | null, entryId: string | null, rule: Proposal | null }} */
    const res = await invoke(cmd, args);
    selections.delete(item.id);
    lastFiled = res.status === "done" ? { name: `${name}${s.extract || !item.ext ? "" : "." + item.ext}`, where: dest.label, entryId: res.entryId } : null;
    if (res.rule) proposal = res.rule;
    return true;
  } catch (e) {
    s.error = errorText(e);
    return false;
  } finally {
    busy = false;
  }
}

/** @type {{ name: string, where: string, entryId: string | null } | null} */
let lastFiled = null;

/**
 * Règle proposée après un 3e rangement identique, en attente de réponse.
 * @typedef {{ key: string, kind: "page" | "source" | "word", label: string, ext: string | null, folder: string, folderLabel: string, count: number }} Proposal
 */
/** @type {Proposal | null} */
let proposal = null;
/** Réponse donnée : message de confirmation affiché à la place de la question. */
let proposalAnswer = "";

function renderProposal() {
  if (proposalAnswer) return `<div class="proposal" role="status"><p>${esc(proposalAnswer)}</p></div>`;
  if (!proposal) return "";
  const p = proposal;
  const q = p.kind === "word" ? t.proposeWord(p.label, p.folderLabel, p.count) : t.proposeSource(p.label, p.folderLabel, p.count);
  return `
    <div class="proposal" role="group" aria-label="${esc(t.rulesTitle)}">
      <p>${esc(q)}</p>
      <div class="actions">
        <button class="btn btn-secondary" data-act="rule-yes">${esc(t.proposeYes)}</button>
        <button class="btn btn-quiet" data-act="rule-no">${esc(t.proposeNo)}</button>
      </div>
    </div>`;
}

/** @param {boolean} accept */
async function answerProposal(accept) {
  if (!proposal) return;
  const key = proposal.key;
  proposal = null;
  try {
    await invoke(accept ? "accept_rule" : "decline_rule", { key });
    proposalAnswer = accept ? t.ruleCreated : "";
  } catch (e) {
    proposalAnswer = "";
  }
  if (view === "done") showDone(true);
  else if (view === "queue" && items.length) {
    render();
    await present(false);
  }
  if (proposalAnswer) {
    window.setTimeout(() => {
      proposalAnswer = "";
      if (view === "done") hide();
      else if (view === "queue" && visible && items.length) {
        render();
        present(false);
      }
    }, 2500);
  } else if (view === "done") {
    hide();
  }
}

/** @param {Item} item */
async function browse(item) {
  const s = selectionFor(item);
  const here = s.nav?.path ?? (typeof s.choice === "number" ? item.folders[s.choice]?.path : null) ?? null;
  /** @type {string | null} */
  const path = await invoke("pick_folder", { start: here });
  if (path) {
    s.nav = null;
    choose(s, item, "browse");
    s.browsePath = path;
  }
  await refresh();
}

async function commitActive(openAfter = false) {
  const item = items.find((i) => i.id === activeId);
  if (!item || busy) return;
  const ok = await commit(item, openAfter);
  await refresh(ok ? "filed" : "update");
}

/** Met le fichier actif à la corbeille ; « Annuler » le fait revenir. */
async function trashActive() {
  const item = items.find((i) => i.id === activeId);
  if (!item || busy) return;
  busy = true;
  try {
    /** @type {{ entryId: string }} */
    const res = await invoke("trash_item", { id: item.id });
    selections.delete(item.id);
    lastTrashed = { name: item.fileName, entryId: res.entryId };
  } catch (e) {
    selectionFor(item).error = errorText(e);
    busy = false;
    return refresh("update");
  }
  busy = false;
  await refresh("trashed");
}

/** @type {{ name: string, entryId: string } | null} */
let lastTrashed = null;
/** Fichiers mis à la corbeille pendant un lot : rappel discret avec « Annuler ». */
/** @type {{ name: string, entryId: string }[]} */
let trashNotes = [];

function renderTrashNotes() {
  return trashNotes
    .map(
      (n) => `
      <div class="proposal trash-note" role="status">
        <p>${esc(t.trashedNote(n.name))}</p>
        <div class="actions"><button class="btn btn-quiet" data-act="undo" data-kind="trash" data-entry="${esc(n.entryId)}">${glyphs.undo} ${esc(t.undo)}</button></div>
      </div>`,
    )
    .join("");
}

/** Confirmation après une mise à la corbeille du dernier fichier affiché. */
function showTrashed() {
  view = "done";
  const n = lastTrashed;
  root.innerHTML = `
    <div class="shell">
      <div class="done" role="status">
        <span class="check">${glyphs.trash}</span>
        <div style="min-width:0">
          <div class="what">${esc(t.trashedTitle)}</div>
          <div class="where" title="${esc(n?.name ?? "")}">${esc(n?.name ?? "")}</div>
        </div>
        ${n ? `<button class="btn btn-quiet" data-act="undo" data-kind="trash" data-entry="${esc(n.entryId)}">${glyphs.undo} ${esc(t.undo)}</button>` : ""}
      </div>
    </div>`;
  stopTimer();
  present(false);
  closeDoneLater(4000);
}

let doneToken = 0;

/**
 * Ferme la confirmation après `ms`, sauf si la souris est dessus (on attend qu'elle parte).
 * @param {number} ms
 */
function closeDoneLater(ms) {
  const token = ++doneToken;
  window.setTimeout(() => {
    if (token !== doneToken || (view !== "done" && view !== "auto")) return;
    if (!document.body.matches(":hover")) hide();
    else document.body.addEventListener("mouseleave", () => token === doneToken && (view === "done" || view === "auto") && hide(), { once: true });
  }, ms);
}

/**
 * Confirmation brève avec « Annuler », puis fermeture.
 * @param {boolean} [keep] redessine sans relancer la fermeture automatique
 */
function showDone(keep = false) {
  view = "done";
  const f = lastFiled;
  root.innerHTML = `
    <div class="shell">
      <div class="done" role="status">
        <span class="check">${glyphs.check}</span>
        <div style="min-width:0">
          <div class="what">${esc(t.filed)}</div>
          <div class="where">${f ? esc(`${f.name} ${t.filedIn(f.where)}`) : ""}</div>
        </div>
        ${f?.entryId ? `<button class="btn btn-quiet" data-act="undo" data-entry="${esc(f.entryId)}">${glyphs.undo} ${esc(t.undo)}</button>` : ""}
      </div>
      ${renderProposal()}
    </div>`;
  stopTimer();
  present(false);
  if (!keep) closeDoneLater(proposal ? 20_000 : 3500);
}

/**
 * Fichier rangé par une règle : notification discrète avec « Annuler ».
 * @typedef {{ entryId: string, name: string, folderLabel: string, trail: string, ruleId: string, ruleLabel: string, ruleKind: string }} AutoFiled
 * @param {AutoFiled} a
 */
function showAuto(a) {
  // Une fenêtre de rangement est ouverte : on ne l'interrompt pas, la notification
  // s'affiche en tête de la liste.
  if (view === "queue" && visible && items.length) {
    autoNotes.push(a);
    render();
    present(false);
    window.setTimeout(() => {
      autoNotes = autoNotes.filter((n) => n !== a);
      if (view === "queue" && visible && items.length) {
        render();
        present(false);
      }
    }, 8000);
    return;
  }
  view = "auto";
  const where = a.trail ? `${a.folderLabel} (${a.trail})` : a.folderLabel;
  root.innerHTML = `
    <div class="shell">
      <div class="done" role="status">
        <span class="check">${glyphs.check}</span>
        <div style="min-width:0">
          <div class="what" title="${esc(where)}">${esc(`${t.autoFiled} ${t.filedIn(a.folderLabel)}`)}</div>
          <div class="where" title="${esc(a.name)}">${esc(a.name)}</div>
          <div class="auto-note">${esc(t.autoBy(a.ruleLabel))}</div>
        </div>
        <button class="btn btn-quiet" data-act="undo" data-entry="${esc(a.entryId)}">${glyphs.undo} ${esc(t.undo)}</button>
      </div>
    </div>`;
  stopTimer();
  present(false);
  closeDoneLater(7000);
}

/** @type {AutoFiled[]} */
let autoNotes = [];

function renderAutoNotes() {
  return autoNotes
    .map(
      (a) => `
      <div class="proposal" role="status">
        <p><strong>${esc(t.autoFiled)}</strong> : ${esc(`${a.name} ${t.filedIn(a.folderLabel)}`)}</p>
        <div class="actions"><button class="btn btn-quiet" data-act="undo" data-entry="${esc(a.entryId)}">${glyphs.undo} ${esc(t.undo)}</button></div>
      </div>`,
    )
    .join("");
}

/** Bienvenue : enregistre le choix du démarrage automatique. */
async function saveWelcomeChoices() {
  const auto = /** @type {HTMLInputElement | null} */ (document.getElementById("welcome-autostart"));
  await invoke("mark_welcomed");
  if (auto) await invoke("update_settings", { patch: { autostart: auto.checked } }).catch((e) => log("error", `démarrage automatique : ${errorText(e)}`));
}

function showWelcome() {
  view = "welcome";
  root.innerHTML = `
    <div class="shell">
      <div class="welcome">
        <div class="sign-strip">${glyphs.land} ${esc(t.welcomeTitle)}</div>
        <p>${esc(t.welcomeBody)}</p>
        <p>${esc(t.welcomeTray)}</p>
        <label class="toggle"><input type="checkbox" id="welcome-autostart" checked> ${esc(t.welcomeAutostart)}</label>
        <div class="actions">
          <button class="btn btn-primary" data-act="try">${esc(t.welcomeTry)}</button>
          <span class="spacer"></span>
          <button class="btn btn-quiet" data-act="welcome-later">${esc(t.welcomeLater)}</button>
        </div>
      </div>
    </div>`;
  present(false);
}

/**
 * Relit la file et redessine.
 * @param {"arrival" | "open" | "update" | "filed" | "content" | "trashed"} reason
 */
async function refresh(reason = "update") {
  /** @type {Item[]} */
  const fresh = await invoke("get_queue", { mode });
  items = fresh;
  for (const id of [...selections.keys()]) if (!items.some((i) => i.id === id)) selections.delete(id);
  for (const item of items) reconcile(item);

  if (!items.length) {
    if (reason === "filed" && view === "queue") return showDone();
    if (reason === "trashed" && view === "queue") return showTrashed();
    if (view === "queue" && visible) return hide();
    return;
  }
  if (view === "welcome" && reason === "update") return;
  if (reason === "filed" && lastFiled) {
    // Il reste des fichiers : on enchaîne directement sur le suivant.
    lastFiled = null;
  }
  if (reason === "trashed" && lastTrashed) {
    // Il reste des fichiers : rappel discret en tête, avec « Annuler ».
    const note = lastTrashed;
    lastTrashed = null;
    trashNotes = [note, ...trashNotes].slice(0, 2);
    window.setTimeout(() => {
      trashNotes = trashNotes.filter((n) => n !== note);
      if (view === "queue" && visible && items.length) {
        render();
        present(false);
      }
    }, 6000);
  }
  if (reason === "arrival") {
    // Un nouveau téléchargement passe devant les fichiers en attente.
    const newest = items.filter((i) => !i.deferred).sort((a, b) => b.detectedAt - a.detectedAt)[0];
    if (newest) activeId = newest.id;
  }
  const keepFocus = root.contains(document.activeElement) ? document.activeElement?.id : null;
  render();
  if (keepFocus) /** @type {HTMLElement | null} */ (document.getElementById(keepFocus))?.focus();
  if (visible || reason === "arrival" || reason === "open") await present(reason === "open");
}

// ---------------------------------------------------------------------------
// Événements
// ---------------------------------------------------------------------------

root.addEventListener("click", async (ev) => {
  const target = /** @type {HTMLElement} */ (ev.target);
  const item = items.find((i) => i.id === activeId);

  const activate = target.closest("[data-activate]");
  if (activate) {
    activeId = activate.getAttribute("data-activate");
    render();
    return present(false);
  }
  const openBtn = target.closest("[data-open]");
  if (openBtn && item) return openFolder(item, /** @type {string} */ (openBtn.getAttribute("data-open")));
  const navBtn = target.closest("[data-nav]");
  if (navBtn && item) return openFolder(item, /** @type {string} */ (navBtn.getAttribute("data-nav")));
  const choiceBtn = target.closest("[data-choice]");
  if (choiceBtn && item) {
    const c = choiceBtn.getAttribute("data-choice");
    const s = selectionFor(item);
    if (c === "browse") return browse(item);
    choose(s, item, c === "new" ? "new" : Number(c));
    render();
    await present(false);
    if (c === "new") /** @type {HTMLInputElement | null} */ (document.getElementById("new-name"))?.select();
    return;
  }
  const alt = target.closest("[data-name]");
  if (alt && item) {
    const s = selectionFor(item);
    s.name = item.names[Number(alt.getAttribute("data-name"))] ?? s.name;
    s.nameTouched = true;
    render();
    return present(false);
  }
  const act = target.closest("[data-act]")?.getAttribute("data-act");
  switch (act) {
    case "commit":
      return commitActive(false);
    case "commit-open":
      return commitActive(true);
    case "later":
      if (item) await invoke("defer_items", { ids: items.map((i) => i.id) });
      return hide();
    case "leave":
      if (item) await invoke("dismiss_item", { id: item.id });
      return refresh();
    case "preview":
      return togglePreview();
    case "nav-up":
      return item ? navUp(item) : undefined;
    case "nav-exit":
      return item ? navExit(item) : undefined;
    case "nav-new": {
      if (!item) return;
      const s = selectionFor(item);
      if (s.nav) s.nav.typing = true;
      render();
      await present(false);
      /** @type {HTMLInputElement | null} */ (document.getElementById("nav-new-name"))?.focus();
      return;
    }
    case "nav-new-cancel":
      return item ? navUp(item) : undefined;
    case "open-file":
      if (item) await invoke("open_item", { id: item.id }).catch(() => {});
      return;
    case "install":
      if (item) await invoke("open_item", { id: item.id }).catch(() => {});
      return;
    case "trash":
      return trashActive();
    case "reveal-dup":
      if (item?.duplicateOf) await invoke("reveal_path", { path: item.duplicateOf }).catch(() => {});
      return;
    case "undo": {
      const btn = target.closest("[data-entry]");
      const entry = btn?.getAttribute("data-entry");
      if (entry) {
        /** @type {{ rulePaused: string | null } | null} */
        const res = await invoke("undo_entry", { id: entry }).catch(() => null);
        const wasTrash = btn?.getAttribute("data-kind") === "trash";
        const msg = res?.rulePaused ? t.rulePaused(res.rulePaused) : wasTrash ? t.untrashed : t.undone;
        trashNotes = trashNotes.filter((n) => n.entryId !== entry);
        const box = btn?.closest(".done, .proposal");
        // Le rangement est annulé : la règle qu'il aurait justifiée n'a plus lieu d'être.
        if (box?.classList.contains("done") && view === "done" && proposal) {
          proposal = null;
          root.querySelector(".proposal")?.remove();
        }
        const where = box?.querySelector(".where, p");
        if (where) where.textContent = msg;
        box?.querySelector(".auto-note")?.remove();
        btn?.remove();
        autoNotes = autoNotes.filter((n) => n.entryId !== entry);
        await present(false);
      }
      return;
    }
    case "rule-yes":
      return answerProposal(true);
    case "rule-no":
      return answerProposal(false);
    case "try": {
      await saveWelcomeChoices();
      /** @type {number} */
      const n = await invoke("try_recent", { count: 5 });
      if (!n) {
        const p = root.querySelector(".welcome p");
        if (p) p.textContent = t.nothingToTry;
        return present(false);
      }
      view = "queue";
      mode = "arrival";
      return; // les fichiers arrivent par `queue-changed`
    }
    case "welcome-later":
      await saveWelcomeChoices();
      view = "queue";
      return hide();
  }
});

root.addEventListener("input", (ev) => {
  const target = /** @type {HTMLInputElement} */ (ev.target);
  const item = items.find((i) => i.id === activeId);
  if (!item) return;
  const s = selectionFor(item);
  if (target.id === "name") {
    s.name = target.value;
    s.nameTouched = true;
    root.querySelectorAll(".alt").forEach((b) => b.setAttribute("aria-pressed", String(b.textContent === s.name)));
  }
  if (target.id === "new-name") {
    s.newName = target.value;
    s.touched = true;
  }
});

root.addEventListener("change", (ev) => {
  const target = /** @type {HTMLInputElement} */ (ev.target);
  const item = items.find((i) => i.id === activeId);
  if (item && target.id === "extract") {
    selectionFor(item).extract = target.checked;
    render();
    present(false);
  }
});

document.addEventListener("keydown", async (ev) => {
  if ((view === "done" || view === "auto") && ev.key === "Escape") return hide();
  if (view !== "queue") return;
  const item = items.find((i) => i.id === activeId);
  if (!item) return;
  const inInput = /** @type {HTMLElement} */ (ev.target).tagName === "INPUT" && /** @type {HTMLInputElement} */ (ev.target).type !== "checkbox";
  const sel = selectionFor(item);
  // Nom du nouveau sous-dossier : Entrée le valide (on range ensuite), Échap renonce.
  if (/** @type {HTMLElement} */ (ev.target).id === "nav-new-name") {
    if (ev.key === "Enter") {
      ev.preventDefault();
      return confirmNewSub(item);
    }
    if (ev.key === "Escape" && sel.nav) {
      ev.preventDefault();
      sel.nav.typing = false;
      render();
      return present(false);
    }
    return;
  }
  if (ev.key === "Enter") {
    ev.preventDefault();
    return commitActive(ev.ctrlKey);
  }
  if (ev.key === "Escape") {
    ev.preventDefault();
    if (inInput) return /** @type {HTMLElement} */ (ev.target).blur();
    if (sel.nav) return sel.nav.newName ? navUp(item) : navExit(item);
    if (previewOn) return togglePreview();
    await invoke("defer_items", { ids: items.map((i) => i.id) });
    return hide();
  }
  if (inInput) return;
  // Espace : regarder le document, comme l'aperçu rapide d'un Mac.
  if (ev.key === " " && /** @type {HTMLElement} */ (ev.target).tagName !== "INPUT") {
    ev.preventDefault();
    return togglePreview();
  }
  if (ev.key === "Delete") {
    ev.preventDefault();
    return trashActive();
  }
  const s = selectionFor(item);
  // Dossier ouvert : ↑↓ parcourent les sous-dossiers, → y entre, ← remonte.
  if (s.nav) {
    const fv = folderViews.get(viewKey(item, s.nav.path))?.view;
    const n = fv?.children.length ?? 0;
    if ((ev.key === "ArrowDown" || ev.key === "ArrowUp") && n && !s.nav.newName) {
      ev.preventDefault();
      s.nav.focus = ev.key === "ArrowDown" ? (s.nav.focus + 1) % n : (s.nav.focus <= 0 ? n - 1 : s.nav.focus - 1);
      render();
      await present(false);
      root.querySelector(".nav-row.focus")?.scrollIntoView({ block: "nearest" });
    } else if (ev.key === "ArrowRight" && fv && s.nav.focus >= 0 && !s.nav.newName) {
      ev.preventDefault();
      return openFolder(item, fv.children[s.nav.focus].path);
    } else if (ev.key === "ArrowLeft") {
      ev.preventDefault();
      return navUp(item);
    }
    return;
  }
  // → : ouvrir le dossier choisi pour descendre d'un cran.
  if (ev.key === "ArrowRight") {
    const path = typeof s.choice === "number" ? item.folders[s.choice]?.path : s.choice === "browse" ? s.browsePath : null;
    if (path) {
      ev.preventDefault();
      return openFolder(item, path);
    }
    return;
  }
  const order = [...item.folders.map((_, i) => i), ...(item.newFolder ? ["new"] : [])];
  if (/^[1-9]$/.test(ev.key) && Number(ev.key) <= item.folders.length) {
    choose(s, item, Number(ev.key) - 1);
  } else if (ev.key === "ArrowDown" || ev.key === "ArrowUp") {
    const pos = order.indexOf(/** @type {any} */ (s.choice));
    const next = order[(pos + (ev.key === "ArrowDown" ? 1 : order.length - 1)) % order.length];
    if (next === undefined) return;
    choose(s, item, /** @type {any} */ (next));
  } else {
    return;
  }
  ev.preventDefault();
  render();
  await present(false);
  /** @type {HTMLElement | null} */ (root.querySelector('.choice[aria-checked="true"]'))?.focus();
});

// ---------------------------------------------------------------------------
// Démarrage
// ---------------------------------------------------------------------------

async function main() {
  /** @type {{ lang: string, timeoutSecs: number, welcomed: boolean }} */
  const boot = await invoke("get_bootstrap");
  t = texts(boot.lang);
  document.documentElement.lang = boot.lang;
  timeoutMs = Math.max(5, boot.timeoutSecs) * 1000;

  await listen("queue-changed", async (e) => {
    const reason = e.payload?.reason ?? "update";
    if (reason === "open") {
      mode = "all";
      stopTimer();
      view = "queue";
      await refresh("open");
      /** @type {HTMLElement | null} */ (root.querySelector("#name"))?.focus();
      return;
    }
    if (reason === "arrival") {
      const received = Date.now();
      if (!visible) mode = "arrival";
      if (view !== "queue") view = "queue";
      await refresh("arrival");
      startTimer();
      const newest = items.reduce((m, i) => Math.max(m, i.detectedAt), 0);
      if (newest) {
        const shown = Date.now();
        log("info", `fenêtre affichée ${shown - newest} ms après le début de l'analyse (événement reçu à +${received - newest} ms, affichage ${shown - received} ms, ${items.length} fichier(s))`);
      }
      return;
    }
    if (visible) await refresh(reason === "content" ? "content" : "update");
  });

  await listen("auto-filed", (e) => showAuto(/** @type {AutoFiled} */ (e.payload)));
  await listen("settings-changed", async () => {
    /** @type {{ lang: string, timeoutSecs: number }} */
    const b = await invoke("get_bootstrap");
    timeoutMs = Math.max(5, b.timeoutSecs) * 1000;
    if (b.lang !== document.documentElement.lang) {
      t = texts(b.lang);
      document.documentElement.lang = b.lang;
      if (visible && view === "queue" && items.length) {
        render();
        await present(false);
      }
    }
  });

  if (!boot.welcomed) showWelcome();
}

main();
