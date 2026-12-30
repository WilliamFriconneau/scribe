// SPDX-License-Identifier: AGPL-3.0-only
// "Danger zone": retiring the folder. This interface has no route for it, so it asks for nothing:
// it says so and links to the way that exists.

export function dangerGroup(ctx, folder) {
  const { ui } = ctx;
  const { boxedList, row, group, button } = ui;
  const tr = ctx.t;
  // The file explorer can bin a folder that sits inside another one. A top folder only leaves
  // through a connected assistant.
  const way = folder.parent
    ? { text: "config.danger.retire.explorer", label: "config.danger.explorer", href: `/app/explorer/${encodeURIComponent(folder.id)}/fichiers` }
    : { text: "config.danger.retire.assistant", label: "config.danger.assistant", href: "#/connections?add=client" };

  const retire = row({ icon: "trash", title: tr("config.danger.retire"), subtitle: `${tr("config.danger.retire.text")} ${tr(way.text)}`, whole: true, suffix: button({ label: tr(way.label), size: "sm", href: way.href }) });
  retire.classList.add("cfg-danger");

  return group({
    title: tr("config.danger.title"),
    content: boxedList([retire], { label: tr("config.danger.title") }),
  });
}
