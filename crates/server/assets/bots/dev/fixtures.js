// SPDX-License-Identifier: AGPL-3.0-only
// Example payload for each widget kind (dev only). Also documents the props
// in docs/bots-api-draft.md.

export const FIXTURES = {
  choices: { prompt: "What should we look at next?", options: [
    { label: "A table", value: "show me a table" },
    { label: "A chart", value: "show me a chart" },
    { label: "Everything", value: "demo" }] },
  approval: { tool: "notes.read", summary: "Read notes inside the current space (read only).", args: { space: "garden", query: "decisions", limit: 3 } },
  ticket: { ticket_id: "t1", title: "Check the widget rendering", state: "open", space: "garden", claimed: false, claimed_by: null, version: 1, comments: [{ author: "bot", text: "Created from chat." }] },
  table: { title: "Spaces in scope", columns: ["Space", "Provider", "Notes"], rows: [["Garden", "demo", "12"], ["Budget", "demo", "7"], ["Alpha", "demo", "31"]] },
  bar_chart: { title: "Notes per space", unit: "notes", data: [{ label: "Alpha", value: 31 }, { label: "Garden", value: 12 }, { label: "Budget", value: 7 }] },
  line_chart: { title: "Notes per week", unit: "notes", data: [{ label: "W1", value: 3 }, { label: "W2", value: 8 }, { label: "W3", value: 5 }, { label: "W4", value: 11 }] },
  form: { title: "New ticket", submit: "Create ticket", fields: [
    { name: "title", label: "Title", type: "text", required: true, min: 3, max: 80 },
    { name: "priority", label: "Priority", type: "select", options: ["low", "normal", "high"], default: "normal" },
    { name: "checked", label: "I checked that no personal data is included", type: "checkbox", required: true }] },
  note: { title: "Decision: weekly review", space: "garden", excerpt: "The review moves to Friday morning. Open items are carried over as tickets." },
  tasks: { title: "Widget catalogue", items: [
    { label: "Schema and validation", done: true }, { label: "Rendering", done: true },
    { label: "Action round trip", done: false }, { label: "Accessibility check", done: false }] },
  code: { title: "chat.rs", lang: "diff", code: "@@ enum ChatEvent @@\n     Delta { text: String },\n+    Widget { id: String, kind: String },\n-    // text only\n     Done," },
  attachment: { name: "decision.md", mime: "text/markdown", size: "4.2 KB", space: "garden" },
};

export const KIND_ORDER = Object.keys(FIXTURES);

/** Hostile and malformed payloads the renderer must neutralise. */
export const HOSTILE = {
  note: { title: "<img src=x onerror=window.__pwned=1>", space: "<script>window.__pwned=1</script>", excerpt: "<b>bold?</b> <a href=\"javascript:window.__pwned=1\">x</a>", href: "javascript:window.__pwned=1" },
  attachment: { name: "<svg onload=window.__pwned=1>", mime: "text/html", size: "1 B", space: "x", href: "//evil.example/file" },
};
