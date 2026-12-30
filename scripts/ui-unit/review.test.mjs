// SPDX-License-Identifier: AGPL-3.0-only
// Rules fixed after the review of the new interface with real data: one health rule for providers,
// old accesses kept out of the way, the todo badge, the tree dot.
import test from "node:test";
import assert from "node:assert/strict";
import { providerHealth } from "../../crates/server/assets/bots/ui/js/modules/harness/data.js";
import { buildNodes, isStale } from "../../crates/server/assets/bots/ui/js/modules/connections/model.js";
import { openCount } from "../../crates/server/assets/bots/ui/js/modules/todo/model.js";

test("a provider fails only when the server says its program or credentials are missing", () => {
  assert.equal(providerHealth({ credentials_present: true, executable_present: true }), "connected");
  assert.equal(providerHealth({ credentials_present: null, executable_present: null }), "connected", "nothing to check is not a failure");
  assert.equal(providerHealth({ credentials_present: false }), "error");
  assert.equal(providerHealth({ credentials_present: true, executable_present: false }), "error");
  assert.equal(providerHealth({ enabled: false, credentials_present: false }), "disabled");
  assert.equal(providerHealth(undefined), "connected");
});

test("connections: an expired key is not an error, and old accesses go after the working ones", () => {
  const nodes = buildNodes({
    connections: { nodes: [
      { id: "k1", side: "clients", kind: "key", label: "old", status: "error", expired: true },
      { id: "k2", side: "clients", kind: "key", label: "live", status: "connected" },
      { id: "k3", side: "clients", kind: "key", label: "gone", status: "revoked" },
      { id: "k4", side: "clients", kind: "key", label: "broken", status: "error" },
    ] },
    overview: { harnesses: [], accounts: [], providers: [{ id: "pi-go", kind: "pi-go", label: "pi-go", credentials_present: null, executable_present: null }] },
  });
  const clients = nodes.filter((n) => n.side === "clients");
  assert.deepEqual(clients.map((n) => n.id), ["k2", "k4", "k1", "k3"]);
  assert.equal(nodes.find((n) => n.id === "k1").status, "expired");
  assert.ok(isStale(nodes.find((n) => n.id === "k1")) && isStale(nodes.find((n) => n.id === "k3")));
  assert.equal(nodes.find((n) => n.id === "k4").status, "error", "a failing connection stays an error");
  assert.equal(nodes.find((n) => n.id === "account-pi-go").status, "connected");
  assert.equal(nodes.find((n) => n.id === "account-pi-go").kind, "setup", "a setup with no saved account is not called an account");
});

test("todo: done and closed cards are not counted", () => {
  assert.equal(openCount([{ state: "open" }, { state: "done" }, { state: "closed" }, { state: "waiting" }]), 2);
});
