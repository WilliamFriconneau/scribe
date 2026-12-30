// SPDX-License-Identifier: AGPL-3.0-only
// "Danger zone": retire the folder, behind a confirmation that asks for the folder name.
// Contract: `POST spaces/<id>/retire` (not served yet; the route answers 404 and the screen says so).

export function dangerGroup(ctx, folder) {
  const { ui } = ctx;
  const { h, boxedList, row, group, button, input, field, openDialog } = ui;
  const tr = ctx.t;

  function confirm() {
    const entry = input("text", { autocomplete: "off", spellcheck: "false", autocapitalize: "off" });
    const go = button({ label: tr("config.danger.confirm.go"), variant: "destructive", disabled: true });
    entry.addEventListener("input", () => { go.disabled = entry.value.trim() !== folder.label; });
    go.addEventListener("click", async () => {
      dialog.close();
      try {
        await ctx.api.post(`spaces/${encodeURIComponent(folder.id)}/retire`, {});
        ctx.toast({ message: tr("config.danger.done") });
        ctx.router.go("#/");
      } catch (error) {
        ctx.toast({ message: error?.status === 404 ? tr("config.danger.soon") : tr("config.danger.failed") });
      }
    });
    const dialog = openDialog({
      title: tr("config.danger.confirm.title"),
      body: [h("p", null, tr("config.danger.confirm.text", { name: folder.label })), field({ label: tr("config.danger.confirm.field"), control: entry })],
      footer: [button({ label: ctx.t("a.cancel"), onClick: () => dialog.close() }), go],
    });
  }

  return group({
    title: tr("config.danger.title"),
    content: boxedList([row({ icon: "trash", title: tr("config.danger.retire"), subtitle: tr("config.danger.retire.text"), suffix: button({ label: tr("config.danger.action"), variant: "destructive", size: "sm", ariaLabel: tr("config.danger.retire"), onClick: confirm }) })], { label: tr("config.danger.title") }),
  });
}
