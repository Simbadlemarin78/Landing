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
    kind: "archive", size: 4_812_000, host: "moodle.hec.fr", detectedAt: Date.now(), deferred: false,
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
    detectedAt: Date.now(), deferred: false, names: ["VSCodeUserSetup x64 1.105"],
    folders: [{ path: docs, label: "Documents", trail: "", reasons: [{ id: "default", detail: null }] }],
    newFolder: { parent: docs, parentTrail: "Documents", name: "Installeurs" }, confident: false,
    sensitive: null, duplicateOf: null, status: "ready", message: null, contentStatus: "done",
  },
];
if (scenario === "single") queue = queue.slice(0, 1);
if (scenario === "installer") queue = queue.slice(2);
if (scenario === "dup") queue = [{ ...queue[0], duplicateOf: `${docs}${sep}Factures${sep}EDF${sep}Facture EDF octobre.pdf`, sensitive: "keyword" }];

const history = [
  { id: "h1", ts: Date.now() - 60_000, action: "move", originalName: "facture_edf_septembre.pdf", finalName: "Facture EDF septembre.pdf", from: "", to: `${docs}${sep}Factures${sep}EDF${sep}Facture EDF septembre.pdf`, folderTrail: "Documents › Factures › EDF", host: "particulier.edf.fr", size: 1, undone: false, canUndo: true, exists: true },
  { id: "h2", ts: Date.now() - 3_600_000, action: "move", originalName: "IMG_20261009_181502.jpg", finalName: "Photo 2026-10-09 18h15.jpg", from: "", to: "C:\\Users\\Jean\\Pictures\\Photo 2026-10-09 18h15.jpg", folderTrail: "Images", host: null, size: 1, undone: false, canUndo: true, exists: true },
  { id: "h3", ts: Date.now() - 86_400_000 - 5000, action: "trash", originalName: "ChromeSetup.exe", finalName: null, from: "", to: null, folderTrail: null, host: "google.com", size: 1, undone: false, canUndo: false, exists: false },
  { id: "h4", ts: Date.now() - 86_400_000 - 9000, action: "move", originalName: "TD2 micro.pdf", finalName: "TD2 micro.pdf", from: "", to: `${docs}${sep}HEC${sep}Cours${sep}Microéconomie${sep}TD2 micro.pdf`, folderTrail: "Documents › HEC › Cours › Microéconomie", host: "moodle.hec.fr", size: 1, undone: true, canUndo: false, exists: true },
];

/** @type {Map<string, Function[]>} */
const listeners = new Map();

export async function listen(event, handler) {
  const arr = listeners.get(event) ?? [];
  arr.push(handler);
  listeners.set(event, arr);
  if (event === "queue-changed" && scenario !== "welcome" && scenario !== "empty") {
    setTimeout(() => handler({ payload: { reason: "arrival", count: queue.length } }), 50);
  }
  return () => {};
}

function emit(event, payload) {
  for (const h of listeners.get(event) ?? []) h({ payload });
}

export async function invoke(cmd, args) {
  switch (cmd) {
    case "get_bootstrap":
      return { lang, downloads: "C:\\Users\\Jean\\Downloads", timeoutSecs: 30, paused: false, welcomed: scenario !== "welcome" };
    case "get_queue":
      return queue.filter((i) => args.mode === "all" || !i.deferred);
    case "popup_show":
      document.body.dataset.height = String(args.height);
      return null;
    case "popup_hide":
      document.body.dataset.hidden = "1";
      return null;
    case "commit_item":
    case "extract_item":
      queue = queue.filter((i) => i.id !== args.id);
      setTimeout(() => emit("queue-changed", { reason: "update", count: queue.length }), 0);
      return { status: "done", path: `${args.folder}${sep}${args.name}`, entryId: "h9" };
    case "defer_items":
      queue.forEach((i) => args.ids.includes(i.id) && (i.deferred = true));
      return null;
    case "dismiss_item":
    case "trash_item":
      queue = queue.filter((i) => i.id !== args.id);
      return null;
    case "get_history": {
      const q = (args.query || "").toLowerCase();
      return scenario === "empty" ? [] : history.filter((h) => !q || JSON.stringify(h).toLowerCase().includes(q));
    }
    default:
      return null;
  }
}
