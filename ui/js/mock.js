// @ts-check
// Faux cœur pour travailler l'interface dans un navigateur (`popup.html?mock`).
// N'est jamais chargé dans l'application.

const params = new URLSearchParams(location.search);
const scenario = params.get("mock") || "single";
const lang = params.get("lang") || "fr";

const sep = "\\";
const docs = "C:\\Users\\Jean\\Documents";

/** @type {any[]} */
let queue = [
  {
    id: "f1", path: "C:\\Users\\Jean\\Downloads\\facture_edf_octobre (1).pdf", fileName: "facture_edf_octobre (1).pdf",
    stem: "facture_edf_octobre (1)", ext: "pdf", kind: "document", size: 184_320, host: "particulier.edf.fr",
    detectedAt: Date.now(), deferred: false, names: ["Facture edf octobre", "facture_edf_octobre (1)"],
    folders: [
      { path: `${docs}${sep}Factures${sep}EDF`, label: "EDF", trail: "Documents › Factures", reasons: [{ id: "same_source", detail: "particulier.edf.fr", count: 3 }] },
      { path: `${docs}${sep}Factures`, label: "Factures", trail: "Documents", reasons: [{ id: "content_match", detail: "facture, électricité", count: null }] },
      { path: `${docs}${sep}Administratif`, label: "Administratif", trail: "Documents", reasons: [{ id: "frequent", detail: null }] },
    ],
    newFolder: null, confident: true, sensitive: null, duplicateOf: null, status: "ready", message: null, contentStatus: "done",
  },
  {
    id: "f2", path: "C:\\Users\\Jean\\Downloads\\TD3_micro.zip", fileName: "TD3_micro.zip", stem: "TD3_micro", ext: "zip",
    kind: "archive", size: 4_812_000, host: "moodle.hec.fr", detectedAt: Date.now() - 1000, deferred: false,
    names: ["TD3 micro", "TD3_micro"],
    folders: [
      { path: `${docs}${sep}HEC${sep}Cours${sep}Microéconomie`, label: "Microéconomie", trail: "Documents › HEC › Cours", reasons: [{ id: "similar_file", detail: "TD2 micro.pdf", count: null }] },
      { path: `${docs}${sep}HEC${sep}Cours`, label: "Cours", trail: "Documents › HEC", reasons: [{ id: "same_page", detail: "moodle.hec.fr", count: 2 }] },
    ],
    newFolder: null, confident: true, sensitive: null, duplicateOf: null, status: "ready", message: null, contentStatus: "done",
  },
  {
    id: "f3", path: "C:\\Users\\Jean\\Downloads\\VSCodeUserSetup-x64-1.105.exe", fileName: "VSCodeUserSetup-x64-1.105.exe",
    stem: "VSCodeUserSetup-x64-1.105", ext: "exe", kind: "installer", size: 98_000_000, host: "code.visualstudio.com",
    detectedAt: Date.now() - 2000, deferred: false, names: ["VSCodeUserSetup x64 1.105"],
    folders: [{ path: docs, label: "Documents", trail: "", reasons: [{ id: "default", detail: null }] }],
    newFolder: { parent: docs, parentTrail: "Documents", name: "Installeurs" }, confident: false,
    sensitive: null, duplicateOf: null, status: "ready", message: null, contentStatus: "done",
  },
];
if (scenario === "single" || scenario === "rule1") queue = queue.slice(0, 1);
if (scenario === "installer") queue = queue.slice(2);
if (scenario === "dup") queue = [{ ...queue[0], duplicateOf: `${docs}${sep}Factures${sep}EDF${sep}Facture EDF octobre.pdf`, sensitive: "keyword" }];

const history = [
  { id: "h1", ts: Date.now() - 60_000, action: "move", originalName: "facture_edf_septembre.pdf", finalName: "Facture EDF septembre.pdf", from: "", to: `${docs}${sep}Factures${sep}EDF${sep}Facture EDF septembre.pdf`, folderTrail: "Documents › Factures › EDF", host: "particulier.edf.fr", size: 1, undone: false, canUndo: true, exists: true },
  { id: "h2", ts: Date.now() - 3_600_000, action: "move", originalName: "IMG_20261009_181502.jpg", finalName: "Photo 2026-10-09 18h15.jpg", from: "", to: "C:\\Users\\Jean\\Pictures\\Photo 2026-10-09 18h15.jpg", folderTrail: "Images", host: null, size: 1, undone: false, canUndo: true, exists: true },
  { id: "h3", ts: Date.now() - 86_400_000 - 5000, action: "trash", originalName: "ChromeSetup.exe", finalName: null, from: "", to: null, folderTrail: null, host: "google.com", size: 1, undone: false, canUndo: false, exists: false },
  { id: "h4", ts: Date.now() - 86_400_000 - 9000, action: "move", originalName: "TD2 micro.pdf", finalName: "TD2 micro.pdf", from: "", to: `${docs}${sep}HEC${sep}Cours${sep}Microéconomie${sep}TD2 micro.pdf`, folderTrail: "Documents › HEC › Cours › Microéconomie", host: "moodle.hec.fr", size: 1, undone: true, canUndo: false, exists: true },
];

function zeroStats() {
  return { filed: 0, first: 0, otherSuggestion: 0, newFolder: 0, browsed: 0, firstName: 0, automatic: 0, trashed: 0, undone: 0 };
}

let rules = [
  { id: "r1", kind: "source", label: "particulier.edf.fr", ext: null, folder: `${docs}${sep}Factures${sep}EDF`, folderLabel: "EDF", trail: "Documents › Factures", enabled: true, applied: 4, lastApplied: Date.now() - 86_400_000, created: Date.now() - 20 * 86_400_000, missing: false },
  { id: "r2", kind: "word", label: "Eurobot", ext: "pdf", folder: "C:\\Users\\Jean\\Desktop\\Projet\\Coupe de france Robotique 2027", folderLabel: "Coupe de france Robotique 2027", trail: "Bureau › Projet", enabled: true, applied: 0, lastApplied: null, created: Date.now() - 3 * 86_400_000, missing: false },
  { id: "r3", kind: "page", label: "moodle.hec.fr", ext: null, folder: `${docs}${sep}HEC${sep}Cours${sep}Finance`, folderLabel: "Finance", trail: "Documents › HEC › Cours", enabled: false, applied: 7, lastApplied: Date.now() - 9 * 86_400_000, created: Date.now() - 40 * 86_400_000, missing: false },
];

const settings = {
  paused: false, autostart: true, timeoutSecs: 30, readFolderContents: true, ocr: true, language: "auto", lang,
  downloads: "C:\\Users\\Jean\\Downloads",
  roots: [
    { path: docs, label: "Documents", role: "documents", custom: false },
    { path: "C:\\Users\\Jean\\Desktop", label: "Desktop", role: "desktop", custom: false },
    { path: "C:\\Users\\Jean\\Pictures", label: "Pictures", role: "pictures", custom: false },
    { path: "C:\\Users\\Jean\\OneDrive", label: "OneDrive", role: "cloud", custom: false },
    { path: "D:\\Projets", label: "Projets", role: "custom", custom: true },
  ],
  foldersIndexed: 312, foldersDescribed: 66, version: "0.2.0",
};

/** @type {Map<string, Function[]>} */
const listeners = new Map();

export async function listen(event, handler) {
  const arr = listeners.get(event) ?? [];
  arr.push(handler);
  listeners.set(event, arr);
  if (event === "auto-filed" && scenario === "auto") {
    setTimeout(() => handler({ payload: { entryId: "h7", name: "Facture EDF octobre 2026.pdf", folderLabel: "EDF", trail: "Documents › Factures", ruleId: "r1", ruleLabel: "particulier.edf.fr", ruleKind: "source" } }), 50);
  }
  if (event === "queue-changed" && scenario !== "welcome" && scenario !== "empty" && scenario !== "auto") {
    setTimeout(() => handler({ payload: { reason: "arrival", count: queue.length } }), 50);
  }
  return () => {};
}

function emit(event, payload) {
  for (const h of listeners.get(event) ?? []) h({ payload });
}

/** Arborescence factice pour « ouvrir un dossier ». */
const MOCK_TREE = {
  Factures: ["EDF", "Free", "Orange"],
  EDF: ["2025", "2026"],
  Cours: ["Finance d'entreprise", "Microéconomie", "Statistiques"],
  Microéconomie: ["Cours", "Partiels", "TD"],
  HEC: ["Cours", "Parcours Engagement"],
  Documents: ["Administratif", "Factures", "HEC"],
};
const MOCK_LIKELY = { EDF: "2026", Cours: "Microéconomie", Microéconomie: "TD", Factures: "EDF" };

/** @param {string} path */
function mockFolder(path) {
  const base = path.replace(/[\\/]+$/, "");
  const parts = base.split(/[\\/]/);
  const i = parts.indexOf("Documents");
  const from = i >= 0 ? i : parts.length - 1;
  const crumbs = parts.slice(from).map((label, k) => ({ label, path: parts.slice(0, from + k + 1).join(sep) }));
  const name = parts[parts.length - 1];
  const kids = (MOCK_TREE[name] ?? ["Archives"]).map((n, k) => ({
    name: n,
    path: `${base}${sep}${n}`,
    files: (k * 7 + 3) % 15,
    folders: MOCK_TREE[n] ? MOCK_TREE[n].length : 0,
    likely: MOCK_LIKELY[name] === n,
  }));
  kids.sort((a, b) => Number(b.likely) - Number(a.likely));
  return {
    path: base,
    label: name,
    crumbs,
    children: kids,
    recent: name === "EDF" ? ["Facture EDF septembre.pdf", "Facture EDF août.pdf"] : [],
    parent: crumbs.length >= 2 ? crumbs[crumbs.length - 2].path : null,
  };
}

/** Page de document factice pour l'aperçu (SVG en `data:` URL). */
function mockPage(title, subtitle) {
  const lines = Array.from({ length: 14 }, (_, i) => `<rect x="48" y="${200 + i * 26}" width="${300 - (i % 3) * 60}" height="8" rx="4" fill="#dfe3ea"/>`).join("");
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="420" height="594" viewBox="0 0 420 594"><rect width="420" height="594" fill="#fff"/><text x="48" y="110" font-family="Segoe UI, sans-serif" font-size="30" font-weight="700" fill="#1c2230">${title}</text><text x="48" y="146" font-family="Segoe UI, sans-serif" font-size="16" fill="#5b6474">${subtitle}</text>${lines}</svg>`;
  return `data:image/svg+xml;base64,${btoa(unescape(encodeURIComponent(svg)))}`;
}

export async function invoke(cmd, args) {
  switch (cmd) {
    case "get_bootstrap":
      return { lang, downloads: "C:\\Users\\Jean\\Downloads", timeoutSecs: 30, paused: false, welcomed: scenario !== "welcome" };
    case "get_queue":
      return queue.filter((i) => args.mode === "all" || !i.deferred);
    case "popup_show":
      document.body.dataset.height = String(args.height);
      document.body.dataset.wide = args.wide ? "1" : "";
      return null;
    case "list_folder": {
      await new Promise((r) => setTimeout(r, 120));
      return mockFolder(args.path);
    }
    case "pick_folder":
      return null;
    case "preview_item": {
      const item = queue.find((i) => i.id === args.id);
      await new Promise((r) => setTimeout(r, 150));
      if (!item) return { kind: "none" };
      if (item.ext === "pdf") return { kind: "pages", images: [mockPage("FACTURE", "Électricité — octobre 2026"), mockPage("Détail", "Consommation")], total: 3 };
      if (item.kind === "archive") return { kind: "text", title: "TD 3 — Microéconomie", text: "Exercice 1. Élasticité-prix de la demande.\nOn considère la fonction de demande D(p) = 120 − 4p.\n\n1) Calculer l'élasticité en p = 10.\n2) Interpréter." };
      return { kind: "none" };
    }
    case "popup_hide":
      document.body.dataset.hidden = "1";
      return null;
    case "commit_item":
    case "extract_item": {
      queue = queue.filter((i) => i.id !== args.id);
      setTimeout(() => emit("queue-changed", { reason: "update", count: queue.length }), 0);
      const rule = scenario.startsWith("rule")
        ? { key: "src:host:particulier.edf.fr", kind: "source", label: "particulier.edf.fr", ext: null, folder: `${docs}${sep}Factures${sep}EDF`, folderLabel: "EDF", count: 3 }
        : null;
      return { status: "done", path: `${args.folder}${sep}${args.name}`, entryId: "h9", rule };
    }
    case "get_stats":
      return scenario === "empty"
        ? { days: 30, recent: zeroStats(), allTime: zeroStats() }
        : { days: 30, recent: { filed: 42, first: 32, otherSuggestion: 5, newFolder: 3, browsed: 2, firstName: 30, automatic: 6, trashed: 4, undone: 1 }, allTime: zeroStats() };
    case "downloads_status":
      return scenario === "empty" ? { waiting: 0, queued: 0, tidying: false } : { waiting: scenario === "both" ? 1815 : 37, queued: scenario === "both" ? 296 : 0, tidying: false };
    case "tidy_downloads":
      setTimeout(() => emit("tidy-progress", { done: 12, total: 37 }), 50);
      return 37;
    case "get_rules":
      return scenario === "empty" ? [] : rules;
    case "set_rule_enabled":
      rules.forEach((r) => r.id === args.id && (r.enabled = args.enabled));
      return null;
    case "delete_rule":
      rules = rules.filter((r) => r.id !== args.id);
      return null;
    case "get_settings":
      return settings;
    case "update_settings":
      Object.assign(settings, args.patch, args.patch.timeoutSecs ? { timeoutSecs: args.patch.timeoutSecs } : {});
      if ("paused" in args.patch) settings.paused = args.patch.paused;
      return settings;
    case "add_root":
      throw "Ce dossier fait déjà partie de « Documents ».";
    case "remove_root":
      settings.roots = settings.roots.filter((r) => r.path !== args.path);
      return settings;
    case "undo_entry":
      return { rulePaused: scenario === "auto" ? "particulier.edf.fr" : null };
    case "defer_items":
      queue.forEach((i) => args.ids.includes(i.id) && (i.deferred = true));
      return null;
    case "dismiss_item":
      queue = queue.filter((i) => i.id !== args.id);
      return null;
    case "trash_item":
      queue = queue.filter((i) => i.id !== args.id);
      setTimeout(() => emit("queue-changed", { reason: "update", count: queue.length }), 0);
      return { entryId: "h8" };
    case "get_history": {
      const q = (args.query || "").toLowerCase();
      return scenario === "empty" ? [] : history.filter((h) => !q || JSON.stringify(h).toLowerCase().includes(q));
    }
    default:
      return null;
  }
}
