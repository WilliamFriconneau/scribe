// SPDX-License-Identifier: AGPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { slugify, TEMPLATES } from "../../crates/server/assets/bots/ui/js/frame/new-folder.js";
import fr from "../../crates/server/assets/bots/ui/locales/fr.js";
import en from "../../crates/server/assets/bots/ui/locales/en.js";

test("new folder: the visible name becomes a short folder identifier", () => {
  assert.equal(slugify("Jardin partagé"), "jardin-partage");
  assert.equal(slugify("  Été 2026 ! "), "ete-2026");
  assert.equal(slugify("Weekend campaign"), "weekend-campaign");
  assert.equal(slugify("---"), "");
  assert.equal(slugify("a".repeat(70)).length, 48);
  assert.ok(!slugify(`${"a".repeat(47)} b`).endsWith("-"));
});

test("new folder: every template has its label and prefilled texts in both languages", () => {
  assert.deepEqual(TEMPLATES, ["blank", "software", "object", "game"]);
  for (const lang of [fr, en]) {
    for (const id of TEMPLATES) {
      assert.ok(lang[`newfolder.template.${id}`], id);
      assert.ok(lang[`newfolder.template.${id}.text`], id);
      assert.equal(typeof lang[`newfolder.template.${id}.job`], "string", id);
      assert.equal(typeof lang[`newfolder.template.${id}.workflow`], "string", id);
      assert.ok(lang[`newfolder.template.${id}.job`].length <= 1200, id);
      assert.ok(lang[`newfolder.template.${id}.workflow`].length <= 1200, id);
    }
  }
  for (const id of ["software", "object", "game"]) {
    assert.ok(fr[`newfolder.template.${id}.job`].length > 40, id);
    assert.ok(fr[`newfolder.template.${id}.workflow`].includes("Compétences"), id);
    assert.ok(en[`newfolder.template.${id}.workflow`].includes("Skills"), id);
  }
});
