// SPDX-License-Identifier: AGPL-3.0-only
// A dialog with numbered steps: a progress bar with its step label, a body and a footer that each
// step fills. Used by the two add flows.

export function openWizard(ctx, { title, total }) {
  const { h, openDialog } = ctx.ui;
  const tr = ctx.t;
  const label = h("p", { class: "conn-steplabel" });
  const bar = h("div", { class: "conn-steps", role: "progressbar", "aria-valuemin": "1", "aria-valuemax": String(total), "aria-label": title });
  for (let i = 0; i < total; i += 1) bar.append(h("span", { class: "conn-seg" }));
  const content = h("div", { class: "conn-wizard-body" });
  const footer = h("div", { class: "conn-wizard-foot" });
  const dialog = openDialog({ title, wide: true, body: [bar, label, content], footer });
  const api = {
    dialog, content, footer,
    set(n, node, buttons) {
      bar.setAttribute("aria-valuenow", String(n));
      const text = tr("conn.step", { n, total });
      bar.setAttribute("aria-valuetext", text);
      label.textContent = text;
      [...bar.children].forEach((seg, i) => seg.classList.toggle("done", i < n));
      content.replaceChildren(...[].concat(node).filter(Boolean));
      footer.replaceChildren(...[].concat(buttons).filter(Boolean));
      (content.querySelector("[autofocus], input, textarea, select, [role=radio]") || footer.querySelector(".btn.suggested"))?.focus();
    },
  };
  return api;
}
