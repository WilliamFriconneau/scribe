// SPDX-License-Identifier: AGPL-3.0-only
// Code map: blocks sized by lines, three depths, for a folder linked to a repository.
// Only drawn when the server says the folder is linked (see files/index.js).

/** Directory tree from `[path, lines]` pairs. */
export function buildTree(files) {
  const root = { name: "", children: new Map(), lines: 0, files: 0 };
  for (const [path, lines] of files) {
    let node = root;
    const parts = path.split("/");
    node.lines += lines;
    node.files += 1;
    parts.forEach((part, at) => {
      if (!node.children.has(part)) node.children.set(part, { name: part, children: new Map(), lines: 0, files: 0, leaf: at === parts.length - 1 });
      node = node.children.get(part);
      node.lines += lines;
      node.files += 1;
    });
  }
  return root;
}

/** Squarified layout: rectangles `{ node, x, y, w, h }` filling `box` for items sized by `lines`. */
export function squarify(items, box) {
  const out = [];
  let rest = [...items].sort((a, b) => b.lines - a.lines);
  let { x, y, w, h } = box;
  let area = w * h;
  let total = 0;
  const scale = (item) => (Math.max(item.lines, 1) / total) * area;
  const worst = (row, side) => {
    const sum = row.reduce((s, item) => s + scale(item), 0);
    const max = Math.max(...row.map(scale));
    const min = Math.min(...row.map(scale));
    return Math.max((side * side * max) / (sum * sum), (sum * sum) / (side * side * min));
  };
  while (rest.length) {
    total = rest.reduce((sum, item) => sum + Math.max(item.lines, 1), 0);
    const side = Math.min(w, h);
    const row = [rest[0]];
    let at = 1;
    while (at < rest.length && worst([...row, rest[at]], side) <= worst(row, side)) {
      row.push(rest[at]);
      at += 1;
    }
    const sum = row.reduce((s, item) => s + scale(item), 0);
    const thick = side ? sum / side : 0;
    let offset = 0;
    for (const item of row) {
      const length = thick ? scale(item) / thick : 0;
      out.push(w >= h ? { node: item, x, y: y + offset, w: thick, h: length } : { node: item, x: x + offset, y, w: length, h: thick });
      offset += length;
    }
    if (w >= h) {
      x += thick;
      w -= thick;
    } else {
      y += thick;
      h -= thick;
    }
    area = w * h;
    rest = rest.slice(at);
    if (w <= 0 || h <= 0) break;
  }
  return out;
}

export function renderCodeMap({ ctx, tx, answer, container }) {
  const { h, icon } = ctx.ui;
  const tree = buildTree(answer.files);
  let path = [];
  const trail = h("nav", { class: "cm-trail", "aria-label": tx("files.code.trail") });
  const map = h("div", { class: "cm-map", role: "group", "aria-label": tx("files.code.map") });
  const meta = h("div", { class: "cm-meta" },
    ctx.ui.chip({ label: answer.name, icon: "code", outline: true }),
    ctx.ui.chip({ label: String(answer.revision || "").slice(0, 8), icon: "history", outline: true, title: answer.revision }),
    h("span", { class: "caption" }, answer.date ? new Intl.DateTimeFormat(ctx.i18n.lang, { dateStyle: "medium" }).format(new Date(answer.date * 1000)) : ""),
    h("span", { class: "caption" }, tx("files.code.size", { files: ctx.i18n.number(tree.files), lines: ctx.i18n.number(tree.lines) })));
  const skipped = answer.skipped && (answer.skipped.secret || answer.skipped.large || answer.skipped.unreadable)
    ? ctx.ui.banner({ kind: "info", inline: true, text: tx("files.code.skipped", { n: answer.skipped.secret + answer.skipped.large + answer.skipped.unreadable }) }) : null;
  const dirs = h("ul", { class: "cm-list", "aria-label": tx("files.code.dirs") });
  container.append(...[meta, skipped, trail, map, dirs].filter(Boolean));

  const here = () => path.reduce((node, part) => node.children.get(part), tree);

  function block(rect, depth, wide, high, at) {
    const { node } = rect;
    const dir = !node.leaf;
    const where = [...at, node.name];
    const open = () => {
      path = where;
      draw();
    };
    const el = h("div", {
      class: `cm-block d${depth}${dir ? " dir" : " file"}`,
      style: { left: `${rect.px}%`, top: `${rect.py}%`, width: `${rect.pw}%`, height: `${rect.ph}%` },
      "data-tip": `${node.name} · ${ctx.i18n.number(node.lines)}`,
    });
    const text = [node.name, wide >= 90 ? h("span", { class: "caption" }, ctx.i18n.number(node.lines)) : null];
    if (dir && wide >= 60 && high >= 28) {
      // One real button per directory (its label); a click anywhere on the block does the same.
      el.append(h("button", { type: "button", class: "cm-label", "aria-label": tx("files.code.open", { name: node.name, n: ctx.i18n.number(node.lines) }), onclick: (event) => {
        event.stopPropagation();
        open();
      } }, text));
    } else if (!dir && wide >= 44 && high >= 16) el.append(h("span", { class: "cm-label" }, text));
    // The pointer opens a directory from anywhere on its block; the keyboard uses the list under the map.
    if (dir) {
      el.addEventListener("click", (event) => {
        if (event.target === el || event.target.closest(".cm-label") === null) {
          event.stopPropagation();
          open();
        }
      });
    }
    return el;
  }

  /** Lays out one level in percent of the parent block, then nests the next level inside directories. */
  function layout(node, depth, outer) {
    const kids = [...node.children.values()];
    if (!kids.length) return [];
    const header = depth > 1 ? 14 : 0;
    const box = { x: 0, y: 0, w: 100, h: 100 };
    const rects = squarify(kids, box);
    return rects.map((rect) => ({ ...rect, px: rect.x, py: rect.y, pw: rect.w, ph: rect.h, header, outer }));
  }

  function fill(parent, node, depth, wide, high, at) {
    for (const rect of layout(node, depth)) {
      const w = (rect.pw / 100) * wide;
      const hh = (rect.ph / 100) * high;
      const el = block(rect, depth, w, hh, at);
      parent.append(el);
      if (!rect.node.leaf && depth < 3 && rect.node.children.size && w >= 70 && hh >= 50) {
        const inner = h("div", { class: "cm-inner" });
        el.append(inner);
        fill(inner, rect.node, depth + 1, w - 2, hh - 26, [...at, rect.node.name]);
      }
    }
  }

  function draw() {
    trail.replaceChildren(h("button", { type: "button", class: "chip filter", onclick: () => {
      path = [];
      draw();
    } }, icon("code"), h("span", null, tx("files.code.root"))), ...path.map((part, at) => h("button", { type: "button", class: "chip filter", "aria-current": at === path.length - 1 ? "true" : undefined, onclick: () => {
      path = path.slice(0, at + 1);
      draw();
    } }, h("span", null, part))));
    map.replaceChildren();
    fill(map, here(), 1, map.clientWidth || 400, map.clientHeight || 300, path);
    if (!map.children.length) map.append(h("p", { class: "caption cm-none" }, tx("files.code.none")));
    dirs.replaceChildren(...[...here().children.values()].filter((child) => !child.leaf).sort((a, b) => b.lines - a.lines).map((child) => h("li", null, h("button", {
      type: "button",
      class: "chip filter",
      "aria-label": tx("files.code.open", { name: child.name, n: ctx.i18n.number(child.lines) }),
      onclick: () => {
        path = [...path, child.name];
        draw();
      },
    }, icon("folder"), h("span", null, `${child.name} · ${ctx.i18n.number(child.lines)}`)))));
  }
  draw();
}
