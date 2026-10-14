// @ts-check
// Pictogrammes (SVG en ligne, couleur héritée du texte).

const svg = (body, size = 16) =>
  `<svg width="${size}" height="${size}" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${body}</svg>`;

export const glyphs = {
  // La flèche qui « atterrit » : le motif de l'icône de l'app.
  land: svg('<path d="M3.5 3.5l7 7"/><path d="M5.5 10.8h5.3V5.5"/><path d="M2.8 13.6h10.4"/>'),
  close: svg('<path d="M4 4l8 8M12 4l-8 8"/>'),
  chevron: svg('<path d="M6.2 3.5L10.7 8l-4.5 4.5"/>'),
  back: svg('<path d="M9.8 3.5L5.3 8l4.5 4.5"/>'),
  eye: svg('<path d="M1.6 8S4 3.6 8 3.6 14.4 8 14.4 8 12 12.4 8 12.4 1.6 8 1.6 8z"/><circle cx="8" cy="8" r="2.1"/>'),
  plus: svg('<path d="M8 3v10M3 8h10"/>'),
  folder: svg('<path d="M2 4.5c0-.6.4-1 1-1h3l1.5 1.5H13c.6 0 1 .4 1 1V12c0 .6-.4 1-1 1H3c-.6 0-1-.4-1-1z"/>'),
  lock: svg('<rect x="3.5" y="7" width="9" height="6.5" rx="1.2"/><path d="M5.5 7V5.2a2.5 2.5 0 0 1 5 0V7"/>'),
  copy: svg('<rect x="5" y="5" width="8" height="8" rx="1.2"/><path d="M3 10.5V4c0-.6.4-1 1-1h6.5"/>'),
  clock: svg('<circle cx="8" cy="8" r="5.6"/><path d="M8 5v3.2l2 1.3"/>'),
  alert: svg('<path d="M8 2.5l6 10.5H2z"/><path d="M8 6.5v3M8 11.3v.2"/>'),
  check: svg('<path d="M3.5 8.5l3 3 6-7"/>', 14),
  undo: svg('<path d="M5 6H10a3 3 0 0 1 0 6H7"/><path d="M7 3.5L4.5 6 7 8.5"/>'),
  open: svg('<path d="M9 3h4v4"/><path d="M13 3L7.5 8.5"/><path d="M11.5 9.5V12c0 .6-.4 1-1 1H4c-.6 0-1-.4-1-1V5.5c0-.6.4-1 1-1h2.5"/>'),
  trash: svg('<path d="M2.8 4.5h10.4"/><path d="M6.3 4.5V3.2c0-.4.3-.7.7-.7h2c.4 0 .7.3.7.7v1.3"/><path d="M4.2 4.5l.6 8.3c0 .4.4.7.8.7h4.8c.4 0 .8-.3.8-.7l.6-8.3"/><path d="M6.8 7v4M9.2 7v4"/>'),
  reveal: svg('<path d="M2 4.5c0-.6.4-1 1-1h3l1.5 1.5H13c.6 0 1 .4 1 1V12c0 .6-.4 1-1 1H3c-.6 0-1-.4-1-1z"/><path d="M6.5 9h4M9 7l2 2-2 2"/>'),
};

/** Libellé court de l'extension, pour la vignette de fichier. */
export function extLabel(ext) {
  const e = (ext || "").toUpperCase();
  return e.length > 4 ? e.slice(0, 4) : e || "?";
}

/** Échappe un texte pour l'insérer dans du HTML. */
export function esc(s) {
  return String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c] || c);
}
