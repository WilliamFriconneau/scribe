// SPDX-License-Identifier: AGPL-3.0-only
// Files tab: the sub-folders and files of the selected folder and its subtree only (#290).
// Going above the folder is done by selecting its parent in the tree; the server refuses anything
// outside the subtree, the interface just never offers it.
import { filesApi, KIND_ICON } from "./data.js";
import { openPreview } from "./preview.js";
import { renderCodeMap } from "./codemap.js";
import { pickFolder } from "../shared/picker.js";
import { fetchBlob, toDataUrl, saveBlob, upload, debounce } from "../shared/http.js";
import { formatSize, shortDate, uniqueName } from "../../core/text.js";
import { store } from "../../core/store.js";

const PAGE = 200;
const SORTS = [["date", "desc", "files.sort.date"], ["name", "asc", "files.sort.name"], ["size", "desc", "files.sort.size"], ["type", "asc", "files.sort.type"]];

function subtreeIds(node) {
  return new Set([node.id, ...(node.children || []).flatMap((child) => [...subtreeIds(child)])]);
}

export function mountFiles(container, ctx, tx) {
  const { ui } = ctx;
  const { h, icon } = ui;
  ctx.useStyle(new URL("./files.css", import.meta.url));
  const folder = ctx.folder;
  const api = filesApi(ctx.api, folder.id);
  const lang = () => ctx.i18n.lang;
  const allowed = subtreeIds(folder.node);
  const state = {
    here: folder.id,
    q: "",
    sort: store.get("files.sort", "date"),
    dir: store.get("files.dir", "desc"),
    mode: store.get("files.view", "list"),
    code: null,
    showCode: false,
    data: { folders: [], files: [], total: 0, trail: [{ id: folder.id, label: folder.label }], searching: false },
    loaded: false,
    error: null,
  };
  let controller = new AbortController();
  let uploads = [];
  let uploadId = 0;
  let csrf;
  const thumbs = new Map();

  // ---- skeleton ------------------------------------------------------------------------------
  const search = ui.input("search", { placeholder: tx("files.search"), "aria-label": tx("files.search"), autocomplete: "off", enterkeyhint: "search" });
  const input = h("input", { type: "file", multiple: true, class: "sr-only", tabindex: "-1", "aria-hidden": "true" });
  const addButton = ui.button({ label: tx("files.add"), icon: "upload", variant: "suggested", ariaLabel: tx("files.add"), onClick: () => input.click() });
  const views = ui.segmented({ label: tx("files.views"), options: [{ value: "files", label: tx("files.views.files") }, { value: "code", label: tx("files.views.code") }], value: "files", onChange: (value) => navigate({ v: value === "code" ? "code" : "" }) });
  const viewsWrap = h("div", { class: "fl-views", hidden: true }, views.el);
  const layout = ui.segmented({ label: tx("files.layout"), options: [{ value: "list", label: tx("files.layout.list") }, { value: "grid", label: tx("files.layout.grid") }], value: state.mode, onChange: (value) => {
    state.mode = value;
    store.set("files.view", value);
    paint();
  } });
  const sortButton = h("button", { type: "button", class: "chip filter", "aria-haspopup": "menu", onclick: (event) => sortMenu(event.currentTarget) }, icon("sort"), h("span"), icon("chevD"));
  const scope = h("div", { class: "fl-scope", role: "note" }, icon("lock"), h("span", null, tx("files.scope", { name: folder.label })), h("a", { href: "#/files" }, tx("files.scope.all")));
  const trail = h("nav", { class: "fl-trail", "aria-label": tx("files.trail") });
  const uploadBox = h("div", { class: "fl-uploads", "aria-label": tx("files.uploads") });
  const status = h("div", { class: "fl-status", role: "status", "aria-live": "polite" });
  const body = h("div", { class: "fl-body", tabindex: "-1" });
  const code = h("div", { class: "fl-code", hidden: true });
  const drop = h("div", { class: "fl-drop", hidden: true, "aria-hidden": "true" }, icon("upload", "xl"), h("p", null, tx("files.drop", { name: folder.label })));
  const toolbar = h("div", { class: "fl-toolbar" }, h("div", { class: "fl-top" }, h("div", { class: "search-entry grow" }, icon("search"), search), addButton), h("div", { class: "fl-row2" }, viewsWrap, h("div", { class: "fl-tools" }, sortButton, layout.el)));
  const root = h("div", { class: "files-root" }, toolbar, scope, trail, uploadBox, status, body, code, drop, input);
  container.append(h("div", { class: "module-root files" }, root));

  // ---- loading -----------------------------------------------------------------------------------
  async function load(more = false) {
    if (!more) {
      controller.abort();
      controller = new AbortController();
    }
    const { signal } = controller;
    try {
      const answer = await api.list({ in: state.here === folder.id ? "" : state.here, q: state.q.trim(), sort: state.sort, dir: state.dir, offset: more ? state.data.files.length : 0, limit: PAGE }, { signal });
      state.data = more ? { ...answer, files: [...state.data.files, ...answer.files] } : answer;
      state.loaded = true;
      state.error = null;
    } catch (error) {
      if (error?.name === "AbortError") return;
      state.error = error;
      if (error.status === 403 && state.here !== folder.id) {
        state.here = folder.id;
        navigate({ in: "" }, true);
      }
    }
    paint();
  }

  async function loadCode() {
    try {
      const answer = await api.code({ signal: controller.signal });
      state.code = answer.linked ? answer : null;
    } catch {
      state.code = null;
    }
    viewsWrap.hidden = !state.code;
    if (!state.code) state.showCode = false;
    paint();
  }

  function navigate(query, replace = false) {
    const next = { ...(ctx.router.current.query || {}), ...query };
    for (const key of Object.keys(next)) if (!next[key]) delete next[key];
    ctx.router.go({ view: "folder", folder: folder.id, tab: "files", query: next }, { replace });
  }

  // ---- painting ------------------------------------------------------------------------------------
  const iconFor = (file) => KIND_ICON[file.kind] || "file";

  function sortMenu(anchor) {
    ui.openMenu(anchor, SORTS.map(([sort, dir, key]) => ({ label: tx(key), checked: state.sort === sort, onSelect: () => {
      state.sort = sort;
      state.dir = dir;
      store.set("files.sort", sort);
      store.set("files.dir", dir);
      load();
    } })), { label: tx("files.sort") });
  }

  function paintTrail() {
    const parts = state.data.trail;
    trail.replaceChildren(...parts.flatMap((part, at) => {
      const last = at === parts.length - 1;
      const node = last
        ? h("span", { class: "c last", "aria-current": "page", "data-tip": part.label }, icon("folder"), h("span", null, part.label))
        : h("button", { type: "button", class: "c", "data-tip": part.label, onclick: () => navigate({ in: part.id === folder.id ? "" : part.id, file: "" }) }, at === 0 ? icon("folder") : null, h("span", null, part.label));
      return at ? [h("span", { class: "sep", "aria-hidden": "true" }, icon("chevR")), node] : [node];
    }));
  }

  function fileMenu(anchor, file) {
    ui.openMenu(anchor, [
      { label: tx("files.preview"), icon: "eye", onSelect: () => openFile(file) },
      { label: tx("files.download"), icon: "download", onSelect: () => save(file) },
      { label: tx("files.rename"), icon: "edit", onSelect: () => rename(file) },
      { label: tx("files.move"), icon: "move", onSelect: () => moveFile(file) },
      "-",
      { label: tx("files.trash"), icon: "trash", danger: true, onSelect: () => trash(file) },
    ], { align: "end", label: file.name });
  }

  function folderRow(item) {
    const hit = h("button", { type: "button", class: "frow-hit", onclick: () => navigate({ in: item.id, file: "" }) },
      h("span", { class: "prefix" }, icon("folder")),
      h("span", { class: "body" }, h("span", { class: "rt clamp-1", "data-tip": item.label }, item.label), item.files > 0 ? h("span", { class: "rs clamp-1" }, tx("files.count", { n: item.files })) : null),
      icon("chevR"));
    const li = h("li", { class: "row frow folder-row", "data-folder": item.id }, hit);
    li.addEventListener("dragover", (event) => {
      if (event.dataTransfer.types.includes("application/x-scribe-file")) {
        event.preventDefault();
        li.classList.add("over");
      }
    });
    li.addEventListener("dragleave", () => li.classList.remove("over"));
    li.addEventListener("drop", (event) => {
      li.classList.remove("over");
      const id = event.dataTransfer.getData("application/x-scribe-file");
      const file = state.data.files.find((other) => other.id === id);
      if (file) {
        event.preventDefault();
        relocate(file, item.id);
      }
    });
    return li;
  }

  function fileRow(file) {
    const where = state.data.searching ? file.path.slice(-2).join(" / ") : "";
    const hit = h("button", { type: "button", class: "frow-hit", onclick: () => openFile(file) },
      h("span", { class: "prefix" }, icon(iconFor(file))),
      h("span", { class: "body" }, h("span", { class: "rt clamp-1", "data-tip": file.name }, file.name), h("span", { class: "rs clamp-1" }, [formatSize(file.size, lang()), shortDate(file.created_at, lang()), where].filter(Boolean).join(" · "))));
    const more = ui.iconButton({ icon: "more", label: tx("files.actions", { name: file.name }), ariaHasPopup: "menu", onClick: (event) => fileMenu(event.currentTarget, file) });
    const li = h("li", { class: "row frow", draggable: "true", "data-id": file.id }, hit, more);
    li.addEventListener("dragstart", (event) => {
      event.dataTransfer.setData("application/x-scribe-file", file.id);
      event.dataTransfer.effectAllowed = "move";
    });
    return li;
  }

  const observer = new IntersectionObserver((entries) => {
    for (const entry of entries) {
      if (!entry.isIntersecting) continue;
      observer.unobserve(entry.target);
      thumbnail(entry.target);
    }
  }, { rootMargin: "200px" });
  let busyThumbs = 0;
  const waiting = [];
  async function thumbnail(box) {
    if (busyThumbs >= 3) return void waiting.push(box);
    const file = state.data.files.find((other) => other.id === box.dataset.id);
    if (!file) return;
    busyThumbs += 1;
    try {
      if (!thumbs.has(file.id)) thumbs.set(file.id, await toDataUrl(await fetchBlob(api.contentPath(file.id), { signal: controller.signal })));
      box.replaceChildren(h("img", { src: thumbs.get(file.id), alt: "", loading: "lazy" }));
    } catch {
      /* the icon stays */
    } finally {
      busyThumbs -= 1;
      const nextBox = waiting.shift();
      if (nextBox?.isConnected) thumbnail(nextBox);
    }
  }

  function card(file) {
    const box = h("span", { class: "fg-thumb", "data-id": file.id }, icon(iconFor(file), "xl"));
    if (file.kind === "image" && file.size < 2_000_000) observer.observe(box);
    const hit = h("button", { type: "button", class: "fg-hit", onclick: () => openFile(file), "data-tip": file.name }, box, h("span", { class: "fg-name clamp-2" }, file.name), h("span", { class: "caption clamp-1" }, formatSize(file.size, lang())));
    const more = ui.iconButton({ icon: "more", label: tx("files.actions", { name: file.name }), size: "sm", ariaHasPopup: "menu", onClick: (event) => fileMenu(event.currentTarget, file) });
    more.classList.add("fg-more");
    const li = h("li", { class: "fg-card", draggable: "true" }, hit, more);
    li.addEventListener("dragstart", (event) => {
      event.dataTransfer.setData("application/x-scribe-file", file.id);
      event.dataTransfer.effectAllowed = "move";
    });
    return li;
  }

  function folderCard(item) {
    return h("li", { class: "fg-card folder-row", "data-folder": item.id }, h("button", { type: "button", class: "fg-hit", onclick: () => navigate({ in: item.id, file: "" }), "data-tip": item.label }, h("span", { class: "fg-thumb" }, icon("folder", "xl")), h("span", { class: "fg-name clamp-2" }, item.label), item.files > 0 ? h("span", { class: "caption clamp-1" }, tx("files.count", { n: item.files })) : null));
  }

  function paint() {
    sortButton.querySelector("span").textContent = tx(SORTS.find(([sort]) => sort === state.sort)[2]);
    paintTrail();
    scope.hidden = false;
    const showCode = state.showCode && state.code;
    body.hidden = Boolean(showCode);
    code.hidden = !showCode;
    toolbar.querySelector(".fl-tools").hidden = Boolean(showCode);
    toolbar.querySelector(".fl-top .search-entry").hidden = Boolean(showCode);
    trail.hidden = Boolean(showCode);
    addButton.hidden = Boolean(showCode);
    if (showCode) {
      if (!code.dataset.drawn) {
        code.dataset.drawn = "1";
        renderCodeMap({ ctx, tx, answer: state.code, container: code });
      }
      return;
    }
    status.replaceChildren();
    body.replaceChildren();
    if (state.error && !state.loaded) {
      status.append(ui.banner({ kind: "danger", text: state.error.status === 403 ? tx("files.err.scope") : state.error.offline ? tx("files.err.offline") : tx("files.err.load"), action: { label: ctx.t("a.retry"), onClick: () => load() } }));
      return;
    }
    if (!state.loaded) {
      body.append(ui.skeleton({ rows: 6 }));
      return;
    }
    const { folders, files, total, searching } = state.data;
    if (!folders.length && !files.length) {
      body.append(searching
        ? ui.statusPage({ icon: "search", title: tx("files.nomatch.title"), text: tx("files.nomatch.text"), compact: true })
        : ui.statusPage({ icon: "folder", title: tx("files.empty.title"), text: tx("files.empty.text", { name: state.data.trail.at(-1).label }), action: { label: tx("files.add"), onClick: () => input.click() } }));
      return;
    }
    status.append(h("span", { class: "caption" }, searching ? tx("files.found", { n: total }) : ""));
    const grid = state.mode === "grid";
    const list = h("ul", { class: grid ? "fgrid" : "boxed frows", "aria-label": tx("files.list") }, folders.map(grid ? folderCard : folderRow), files.map(grid ? card : fileRow));
    body.append(h("div", { class: "fl-pad" }, list));
    if (files.length < total) body.firstChild.append(ui.button({ label: tx("files.more", { n: total - files.length }), onClick: () => load(true) }));
  }

  // ---- actions ---------------------------------------------------------------------------------------
  const say = (message, undo) => ctx.toast({ message, undo });
  const failure = (error) => say(error?.status === 403 ? tx("files.err.scope") : error?.code === "name_taken" ? tx("files.err.taken") : error?.offline ? tx("files.err.offline") : tx("files.err.action"));

  function openFile(file) {
    const dialog = openPreview({ ctx, tx, file, siblings: state.data.files, api, actions: { rename, move: moveFile, trash } });
    dialog.closed.then(() => {
      if (ctx.router.current.query?.file) navigate({ file: "" }, true);
    });
  }

  async function save(file) {
    try {
      saveBlob(await fetchBlob(api.contentPath(file.id, true)), file.name);
    } catch {
      say(tx("files.download.failed"));
    }
  }

  function rename(file) {
    const field = ui.input("text", { value: file.name, autocomplete: "off", spellcheck: "false", maxlength: "255" });
    const wrap = h("div");
    const render = (error) => wrap.replaceChildren(ui.field({ label: tx("files.rename.label"), control: field, error }));
    render();
    const save = ui.button({ label: tx("files.rename.save"), variant: "suggested" });
    const cancel = ui.button({ label: ctx.t("a.cancel") });
    const dialog = ui.openDialog({ title: tx("files.rename"), body: wrap, footer: [cancel, save], initialFocus: "input" });
    const dot = file.name.lastIndexOf(".");
    field.setSelectionRange(0, dot > 0 ? dot : file.name.length);
    cancel.addEventListener("click", () => dialog.close());
    const submit = async () => {
      const name = field.value.trim();
      if (!name || name === file.name) return dialog.close();
      if (/[\\/]/.test(name)) return render(tx("files.rename.slash")), wrap.querySelector("input").focus();
      save.classList.add("pending");
      try {
        await api.rename(file.id, name);
        dialog.close();
        say(tx("files.renamed"));
        load();
      } catch (error) {
        save.classList.remove("pending");
        if (error.code === "name_taken") {
          render(tx("files.err.taken"));
          wrap.querySelector("input").value = name;
          wrap.querySelector("input").focus();
        } else failure(error);
      }
    };
    save.addEventListener("click", submit);
    field.addEventListener("keydown", (event) => {
      if (event.key === "Enter") {
        event.preventDefault();
        submit();
      }
    });
  }

  async function relocate(file, to) {
    const from = file.space;
    try {
      await api.move(file.id, to);
      const label = (function find(node) {
        if (node.id === to) return node.label;
        for (const child of node.children || []) {
          const hit = find(child);
          if (hit) return hit;
        }
        return "";
      })(folder.node) || to;
      say(tx("files.moved", { name: file.name, to: label }), async () => {
        try {
          await api.move(file.id, from);
          load();
        } catch (error) {
          failure(error);
        }
      });
      load();
    } catch (error) {
      failure(error);
    }
  }

  async function moveFile(file) {
    const to = await pickFolder({ ctx, tx, nodes: [folder.node], current: file.space, allowed, title: tx("files.move.title"), hint: tx("files.move.hint", { name: folder.label }), confirmLabel: tx("files.move.confirm") });
    if (to) relocate(file, to);
  }

  async function trash(file) {
    try {
      await api.trash(file.id);
    } catch (error) {
      return failure(error);
    }
    load();
    say(tx("files.trashed", { name: file.name }), async () => {
      try {
        await api.restore(file.id);
        load();
      } catch (error) {
        failure(error);
      }
    });
  }

  // ---- uploads -----------------------------------------------------------------------------------------
  function paintUploads() {
    uploadBox.replaceChildren();
    if (!uploads.length) return;
    const rows = uploads.map((item) => {
      const percent = Math.round(item.progress * 100);
      const meter = h("progress", { max: "100", value: String(percent), "aria-label": tx("files.uploading", { name: item.name }) });
      const text = item.state === "error" ? item.message : item.state === "done" ? tx("files.upload.done") : item.state === "queued" ? tx("files.upload.queued") : `${percent} %`;
      const end = item.state === "running" || item.state === "queued"
        ? ui.iconButton({ icon: "x", label: tx("files.upload.cancel", { name: item.name }), size: "sm", onClick: () => cancelUpload(item) })
        : ui.iconButton({ icon: item.state === "error" ? "refresh" : "check", label: item.state === "error" ? tx("files.upload.retry", { name: item.name }) : tx("files.upload.dismiss", { name: item.name }), size: "sm", onClick: () => (item.state === "error" ? retryUpload(item) : dismiss(item)) });
      return h("li", { class: "row upload" }, h("span", { class: "prefix" }, icon("upload")), h("span", { class: "body" }, h("span", { class: "rt clamp-1", "data-tip": item.name }, item.name), h("span", { class: `rs clamp-1${item.state === "error" ? " bad" : ""}` }, `${formatSize(item.file.size, lang())} · ${text}`), item.state === "running" || item.state === "queued" ? meter : null), end);
    });
    uploadBox.append(h("ul", { class: "boxed", "aria-label": tx("files.uploads") }, rows));
  }
  const dismiss = (item) => {
    uploads = uploads.filter((other) => other !== item);
    paintUploads();
  };
  function cancelUpload(item) {
    item.handle?.abort();
    item.state = "error";
    item.message = tx("files.upload.cancelled");
    paintUploads();
    pump();
  }
  function retryUpload(item) {
    item.state = "queued";
    item.progress = 0;
    paintUploads();
    pump();
  }
  let completed = 0;
  async function start(item) {
    item.state = "running";
    try {
      if (csrf === undefined) csrf = (await ctx.api.get("session")).csrf;
      item.handle = upload(api.uploadPath(item.name, state.here), item.file, { csrf, onProgress: (value) => {
        item.progress = value;
        paintUploads();
      } });
      await item.handle.done;
      item.state = "done";
      item.progress = 1;
      completed += 1;
      setTimeout(() => dismiss(item), 4000);
    } catch (error) {
      if (item.state !== "error") {
        item.state = "error";
        item.message = error.status === 413 ? tx("files.upload.big") : error.status === 507 ? tx("files.upload.quota") : error.status === 403 ? tx("files.err.scope") : error.offline ? tx("files.err.offline") : tx("files.upload.failed");
      }
    }
    paintUploads();
    pump();
  }
  function pump() {
    const running = uploads.filter((item) => item.state === "running").length;
    const next = uploads.filter((item) => item.state === "queued").slice(0, Math.max(0, 2 - running));
    for (const item of next) start(item);
    if (!running && !next.length && completed) {
      say(tx("files.upload.summary", { n: completed }));
      completed = 0;
      load();
    }
  }
  function add(list) {
    const files = [...list].filter((file) => file.size >= 0);
    if (!files.length) return;
    const taken = new Set([...state.data.files.map((file) => file.name), ...uploads.map((item) => item.name)]);
    let renamed = 0;
    for (const file of files) {
      const name = uniqueName(file.name, taken);
      if (name !== file.name) renamed += 1;
      taken.add(name);
      uploads.push({ id: (uploadId += 1), file, name, progress: 0, state: "queued" });
    }
    if (renamed) say(tx("files.upload.renamed", { n: renamed }));
    paintUploads();
    pump();
  }
  input.addEventListener("change", () => {
    add(input.files);
    input.value = "";
  });
  let depth = 0;
  const hasFiles = (event) => [...(event.dataTransfer?.types || [])].includes("Files");
  root.addEventListener("dragenter", (event) => {
    if (!hasFiles(event)) return;
    depth += 1;
    drop.hidden = false;
  });
  root.addEventListener("dragover", (event) => hasFiles(event) && event.preventDefault());
  root.addEventListener("dragleave", (event) => {
    if (!hasFiles(event)) return;
    depth = Math.max(0, depth - 1);
    if (!depth) drop.hidden = true;
  });
  root.addEventListener("drop", (event) => {
    if (!hasFiles(event)) return;
    event.preventDefault();
    depth = 0;
    drop.hidden = true;
    add(event.dataTransfer.files);
  });

  const applySearch = debounce(() => {
    state.q = search.value;
    load();
  }, 220);
  search.addEventListener("input", applySearch);

  // ---- route ------------------------------------------------------------------------------------------------
  let opened = "";
  async function sync(route) {
    const query = route.query || {};
    const wanted = query.in && allowed.has(query.in) ? query.in : folder.id;
    const changed = wanted !== state.here;
    state.here = wanted;
    state.showCode = query.v === "code" && Boolean(state.code);
    views.set(state.showCode ? "code" : "files");
    if (query.file && query.file !== opened) {
      opened = query.file;
      try {
        const { file } = await api.one(query.file);
        if (file.space !== state.here && !query.in) {
          state.here = file.space;
          navigate({ in: file.space === folder.id ? "" : file.space }, true);
          return;
        }
        await load();
        openFile(file);
      } catch (error) {
        failure(error);
      }
      return;
    }
    if (!query.file) opened = "";
    if (changed || !state.loaded) {
      search.value = "";
      state.q = "";
      await load();
    } else paint();
  }

  const off = ctx.router.onChange((route) => {
    if (route.view === "folder" && route.folder === folder.id && route.tab === "files") sync(route);
  });
  paint();
  loadCode().then(() => sync(ctx.router.current));
  return () => {
    off();
    observer.disconnect();
    controller.abort();
    for (const item of uploads) item.handle?.abort();
  };
}
