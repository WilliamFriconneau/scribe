// SPDX-License-Identifier: AGPL-3.0-only
// Registers the search providers of notes, files, tasks and laws with the frame's palette
// (Ctrl K). It runs when the modules are loaded, so the palette finds them from any screen.
import { addSearchProvider } from "../../frame/search.js";
import { fetchBlob } from "../shared/http.js";
import { plainSummary } from "../../core/text.js";

let registered = false;

/** A hit of the search route to a palette item (`group` is the i18n key of the group title). */
export function toItems(answer) {
  const folder = (space, tab, rest = "") => `#/f/${encodeURIComponent(space)}/${tab}${rest}`;
  return [
    ...(answer.notes || []).map((hit) => ({ group: "search.group.notes", title: plainSummary(hit.title), subtitle: hit.place, icon: "notes", hash: folder(hit.space, "memory", `/${encodeURIComponent(hit.id)}`) })),
    ...(answer.files || []).map((hit) => ({ group: "search.group.files", title: hit.name, subtitle: hit.place, icon: "file", hash: `${folder(hit.space, "files")}?file=${encodeURIComponent(hit.id)}` })),
    ...(answer.tasks || []).map((hit) => ({ group: "search.group.tasks", title: plainSummary(hit.title), subtitle: hit.place, icon: "todo", hash: folder(hit.space, "todo", `/${encodeURIComponent(hit.id)}`) })),
    ...(answer.laws || []).map((hit) => ({ group: "search.group.laws", title: plainSummary(hit.title), subtitle: hit.place, icon: hit.kind === "truth" ? "truth" : "law", hash: folder(hit.space, hit.kind === "truth" ? "truths" : "laws") })),
  ];
}

export async function searchAccount(query, signal) {
  if (!query.trim()) return [];
  const blob = await fetchBlob(`search?q=${encodeURIComponent(query)}&limit=6`, { signal });
  return toItems(JSON.parse(await blob.text()));
}

if (!registered) {
  registered = true;
  addSearchProvider((query, signal) => searchAccount(query, signal).catch(() => []));
}
