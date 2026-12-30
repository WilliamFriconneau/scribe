// SPDX-License-Identifier: AGPL-3.0-only
// "All files": the explicit, global and read-only view of every file, grouped by folder.
import { allFilesApi, KIND_ICON } from "./data.js";
import { openPreview } from "./preview.js";
import { debounce } from "../shared/http.js";
import { formatSize, shortDate } from "../../core/text.js";

const PAGE = 300;

export function mountAllFiles(container, ctx, tx) {
  const { ui } = ctx;
  const { h, icon } = ui;
  ctx.useStyle(new URL("./files.css", import.meta.url));
  const api = allFilesApi(ctx.api);
  const lang = ctx.i18n.lang;
  let controller = new AbortController();
  let files = [];
  let total = 0;
  let q = "";
  let loaded = false;
  let error = null;

  const search = ui.input("search", { placeholder: tx("files.global.search"), "aria-label": tx("files.global.search"), autocomplete: "off" });
  const content = h("div", { class: "ga-content" });
  const page = h("div", { class: "page wide all-files" },
    h("header", { class: "ga-head" }, h("h1", { class: "title-2" }, tx("files.global.title"))),
    ui.banner({ kind: "info", inline: true, text: tx("files.global.banner") }),
    h("div", { class: "search-entry" }, icon("search"), search),
    content);
  container.append(h("div", { class: "module-root" }, page));

  async function load(more = false) {
    if (!more) {
      controller.abort();
      controller = new AbortController();
    }
    try {
      const answer = await api.list({ q: q.trim(), offset: more ? files.length : 0, limit: PAGE }, { signal: controller.signal });
      files = more ? [...files, ...answer.files] : answer.files;
      total = answer.total;
      loaded = true;
      error = null;
    } catch (failure) {
      if (failure?.name === "AbortError") return;
      error = failure;
    }
    paint();
  }

  function paint() {
    content.replaceChildren();
    if (error && !loaded) return content.append(ui.banner({ kind: "danger", text: tx("files.err.load"), action: { label: ctx.t("a.retry"), onClick: () => load() } }));
    if (!loaded) return content.append(ui.skeleton({ rows: 6 }));
    if (!files.length) return content.append(q ? ui.statusPage({ icon: "search", title: tx("files.nomatch.title"), text: tx("files.global.nomatch"), compact: true }) : ui.statusPage({ icon: "files", title: tx("files.global.empty.title"), text: tx("files.global.empty.text") }));
    const groups = new Map();
    for (const file of files) {
      if (!groups.has(file.space)) groups.set(file.space, []);
      groups.get(file.space).push(file);
    }
    content.append(h("p", { class: "caption", role: "status" }, tx("files.global.count", { n: total })));
    for (const [space, list] of groups) {
      const rows = list.map((file) => h("li", { class: "row frow" }, h("button", { type: "button", class: "frow-hit", onclick: () => openPreview({ ctx, tx, file, siblings: list, api, actions: null }) },
        h("span", { class: "prefix" }, icon(KIND_ICON[file.kind] || "file")),
        h("span", { class: "body" }, h("span", { class: "rt clamp-1", "data-tip": file.name }, file.name), h("span", { class: "rs clamp-1" }, `${formatSize(file.size, lang)} · ${shortDate(file.created_at, lang)}`)))));
      content.append(h("section", { class: "group" },
        h("header", { class: "ga-group" }, h("h3", { class: "clamp-1", "data-tip": list[0].path.join(" / ") }, list[0].path.join(" / ")), h("a", { href: ctx.router.href({ view: "folder", folder: space, tab: "files" }) }, tx("files.global.open"))),
        h("ul", { class: "boxed frows", "aria-label": list[0].path.join(" / ") }, rows)));
    }
    if (files.length < total) content.append(ui.button({ label: tx("files.more", { n: total - files.length }), onClick: () => load(true) }));
  }

  const apply = debounce(() => {
    q = search.value;
    load();
  }, 250);
  search.addEventListener("input", apply);
  paint();
  load();
  return () => controller.abort();
}
