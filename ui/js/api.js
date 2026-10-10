// @ts-check
// Accès au cœur de l'application (Rust). Hors de Landing (aperçu dans un navigateur
// avec `?mock`), un faux cœur permet de travailler l'interface.

/** @type {any} */
const TAURI = /** @type {any} */ (window).__TAURI__;

/** @type {Promise<any> | null} */
let mockModule = null;
function mock() {
  if (!mockModule) mockModule = import("./mock.js");
  return mockModule;
}

/**
 * @template T
 * @param {string} cmd
 * @param {Record<string, unknown>} [args]
 * @returns {Promise<T>}
 */
export async function invoke(cmd, args = {}) {
  if (TAURI) return TAURI.core.invoke(cmd, args);
  return (await mock()).invoke(cmd, args);
}

/**
 * @param {string} event
 * @param {(e: { payload: any }) => void} handler
 */
export async function listen(event, handler) {
  if (TAURI) return TAURI.event.listen(event, handler);
  return (await mock()).listen(event, handler);
}

/** Message lisible d'une erreur renvoyée par le cœur. */
export function errorText(e) {
  if (typeof e === "string") return e;
  if (e && typeof e.message === "string") return e.message;
  return String(e);
}

/** Recopie un message dans le journal de l'application. */
export function log(level, message) {
  if (TAURI) TAURI.core.invoke("ui_log", { level, message: String(message) }).catch(() => {});
  else console[level === "error" ? "error" : "log"](message);
}

window.addEventListener("error", (e) => log("error", `${e.message} (${e.filename}:${e.lineno})`));
window.addEventListener("unhandledrejection", (e) => log("error", `promesse rejetée : ${errorText(e.reason)}`));
