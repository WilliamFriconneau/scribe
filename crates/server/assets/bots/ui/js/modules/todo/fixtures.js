// SPDX-License-Identifier: AGPL-3.0-only
// Synthetic payloads of the git proxy (contract: docs/ui/todo-proxy.md), shown only when the address
// carries `?fixture=<name>` and the server has no proxy yet. Invented data, no real repository.
//   rw       read-write connection, 24 issues, hostile titles and reasons
//   ro       read-only connection
//   failing  connection failing, stale copy of the last read
//   empty    connected, no open issue
//   missing  no repository connected

const LONG_TITLE = `${"A title that goes on and on without ever stopping ".repeat(8)}end`.slice(0, 300);
const LONG_REASON = `${"Blocked until the supplier answers and the review is done. ".repeat(8)}`.slice(0, 400);
const NOW = Math.floor(Date.now() / 1000);

const dayFromNow = (offset) => new Date(Date.now() + offset * 86400000).toISOString().slice(0, 10);
const MILESTONES = [{ title: "v2.1", due_on: dayFromNow(5) }, { title: "v2.2", due_on: dayFromNow(19) }, "Later"];

function issues() {
  const milestones = ["v2.1", "v2.2", "Later", null];
  const priorities = ["P1", "P2", "P3", null];
  const list = [];
  for (let at = 0; at < 24; at += 1) {
    list.push({
      number: 400 - at * 3,
      title: at === 2 ? LONG_TITLE : at === 5 ? "https://example.test/a/very/long/address/without/any/space/that/keeps/going/and/going/and/going" : `Invented ticket ${at + 1}: ${["navigation bar", "offline cache", "voice input", "sort proposals", "global search", "push notices"][at % 6]}`,
      state: at % 9 === 8 ? "closed" : "open",
      milestone: milestones[at % 4],
      priority: priorities[(at * 7) % 4],
      labels: [],
      assignee: at % 3 === 0 ? "ab" : null,
      comments: at % 5,
      blocked_reason: at === 3 || at === 11 ? LONG_REASON : null,
      url: `https://github.com/example-org/example-repo/issues/${400 - at * 3}`,
      updated_at: NOW - at * 3600,
      body: at === 2 ? LONG_REASON : "Invented description of the ticket.",
    });
  }
  return list;
}

export function proxyFixture(name) {
  const base = { source: { kind: "github", repo: "example-org/example-repo", url: "https://github.com/example-org/example-repo", access: "read" }, milestones: MILESTONES, connection: { state: "ok", last_read_at: NOW - 120 }, tickets: issues() };
  if (name === "rw") return { ...base, source: { ...base.source, access: "read_write" } };
  if (name === "ro") return base;
  if (name === "failing") return { ...base, connection: { state: "failing", last_read_at: NOW - 2 * 86400, message: "The connection answered 401." } };
  if (name === "empty") return { ...base, tickets: [] };
  if (name === "missing") return null;
  return null;
}
