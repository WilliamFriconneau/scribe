// SPDX-License-Identifier: AGPL-3.0-only
// Preview dialog of a file: image, PDF, text; anything else offers the download.
import { fetchBlob, fetchText, toDataUrl, saveBlob, cookieSession, apiUrl } from "../shared/http.js";
import { formatSize, longDate } from "../../core/text.js";
import { KIND_ICON } from "./data.js";

/**
 * `openPreview({ ctx, tx, file, siblings, api, actions })`
 *   api.contentPath(id, download)   path of the bytes
 *   actions                         { rename, move, trash } callbacks, or null for a read-only view
 */
export function openPreview({ ctx, tx, file, siblings = [], api, actions = null }) {
  const { ui } = ctx;
  const { h, icon } = ui;
  const lang = ctx.i18n.lang;
  const controller = new AbortController();
  let current = file;
  const viewer = h("div", { class: "pv-viewer", "aria-live": "polite" });
  const details = h("div", { class: "pv-details" });
  const download = ui.button({ label: tx("files.download"), icon: "download", onClick: () => save() });
  const footer = [download];
  if (actions) {
    footer.push(ui.button({ label: tx("files.rename"), icon: "edit", variant: "flat", onClick: () => act("rename") }));
    footer.push(ui.button({ label: tx("files.move"), icon: "move", variant: "flat", onClick: () => act("move") }));
    footer.push(ui.button({ label: tx("files.trash"), icon: "trash", variant: "flat", onClick: () => act("trash") }));
  }
  const title = h("span", { class: "pv-title" });
  const dialog = ui.openDialog({ title: "", body: [viewer, details], footer, wide: true, onClose: () => controller.abort() });
  const heading = dialog.el.querySelector("header h2");
  heading.replaceChildren(title);
  const previous = ui.iconButton({ icon: "chevL", label: tx("files.previous"), onClick: () => step(-1) });
  const next = ui.iconButton({ icon: "chevR", label: tx("files.next"), onClick: () => step(1) });
  if (siblings.length > 1) dialog.el.querySelector("header").insertBefore(h("div", { class: "pv-nav" }, previous, next), dialog.el.querySelector("header .btn"));

  function act(kind) {
    dialog.close();
    actions[kind](current);
  }

  async function save() {
    try {
      saveBlob(await fetchBlob(api.contentPath(current.id, true)), current.name);
    } catch {
      ctx.toast({ message: tx("files.download.failed") });
    }
  }

  function step(delta) {
    const at = siblings.findIndex((item) => item.id === current.id);
    if (at < 0) return;
    show(siblings[(at + delta + siblings.length) % siblings.length]);
  }

  dialog.el.addEventListener("keydown", (event) => {
    if (/input|textarea|select/i.test(event.target.tagName) || siblings.length < 2) return;
    if (event.key === "ArrowLeft") step(-1);
    else if (event.key === "ArrowRight") step(1);
  });

  let run = 0;
  async function show(item) {
    current = item;
    const mine = ++run;
    title.textContent = item.name;
    title.dataset.tip = item.name;
    viewer.replaceChildren(ui.skeleton({ rows: 3 }));
    const where = item.path.join(" / ");
    details.replaceChildren(ui.boxedList([
      ui.row({ icon: "folder", title: tx("files.detail.folder"), subtitle: where, clamp: 1 }),
      ui.row({ icon: "info", title: tx("files.detail.size"), subtitle: formatSize(item.size, lang), clamp: 1 }),
      ui.row({ icon: "clock", title: tx("files.detail.date"), subtitle: longDate(item.created_at, lang), clamp: 1 }),
      item.attachment ? ui.row({ icon: "clip", title: tx("files.detail.attachment"), clamp: 1 }) : null,
    ].filter(Boolean)));
    const fallback = (text) => viewer.replaceChildren(ui.statusPage({ icon: KIND_ICON[item.kind] || "file", title: item.name, text, compact: true }));
    try {
      if (item.kind === "image") {
        if (item.size > 25_000_000) return fallback(tx("files.preview.big"));
        const url = await toDataUrl(await fetchBlob(api.contentPath(item.id), { signal: controller.signal }));
        if (mine === run) viewer.replaceChildren(h("img", { class: "pv-image", src: url, alt: item.name }));
      } else if (item.kind === "text") {
        const { text, cutOff } = await fetchText(api.contentPath(item.id), { signal: controller.signal });
        if (mine === run) viewer.replaceChildren(...[h("pre", { class: "pv-text", tabindex: "0", "aria-label": item.name }, text), cutOff ? h("p", { class: "caption" }, tx("files.preview.cut")) : null].filter(Boolean));
      } else if (item.kind === "pdf" && cookieSession()) {
        viewer.replaceChildren(h("iframe", { class: "pv-pdf", title: item.name, src: apiUrl(api.contentPath(item.id)).pathname }));
      } else if (item.kind === "pdf") {
        fallback(tx("files.preview.pdf"));
      } else if (item.kind === "model") {
        fallback(tx("files.preview.model"));
      } else {
        fallback(tx("files.preview.none"));
      }
    } catch (error) {
      if (error?.name === "AbortError" || mine !== run) return;
      viewer.replaceChildren(ui.banner({ kind: "danger", text: error.status === 403 ? tx("files.err.scope") : tx("files.err.load") }));
    }
  }
  show(file);
  void icon;
  return dialog;
}
