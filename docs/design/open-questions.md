# Open questions

Decisions were made and recorded instead of left open. The questions below can only be answered by the owner or by measurements the prototype cannot make.

1. Native GTK 4 and libadwaita client. Not in scope now. After the web interface ships, is a native client of the same API wanted (for the desktop, with the same navigation split view)? It would reuse this information architecture and the tokens, and would need its own icon set decisions.
2. Real folder count and depth. The prototype uses 46 sample folders over three levels. The live memory has about 55. Is a fourth level expected? The tree handles it by indentation, but the breadcrumb collapse pattern is the only rule beyond three.
3. Engine names. The labels shown for harnesses and models (and which of them are installable on the server) are sample values. The final list must come from the server.
4. Push notifications on iPhone. They need the web app installed and a server-side push key. Is a self-hosted push acceptable, or should the first release rely on in-app badges only?
5. Reading the Git tickets. The prototype assumes the official GitHub server for reads and a read-write mode for one folder. Which repositories are allowed to be written to, and by which token, is a security decision for the owner.

## Decisions recorded (not questions)

| Decision | Reason |
|---|---|
| Six folder tabs; the code map is a view inside Files, git tickets are a source of Todo | The owner capped tabs at six and wants code concepts absent from non-code folders |
| Tab named Todo, not Tickets | Owner wording; native and proxied sources share the name |
| Accent is a desaturated ink blue | Not violet, not orange-red, not acid green, not yellow; good contrast on both themes |
| Chat is not a tab | It is the main surface of a folder; the panel is its workbench |
| Phone bottom bar: Chat, Memory, Files, Todo, Laws, More | Files must not hide; Search lives in the header bars; Truths and Config in More |
| Panel width 480 px default, 340 to 720 px range, one width for all tabs | Removes the width jump between tabs; six text labels fit from 440 px |
| Dense 34 px desktop rows | Linear-like density with a pointer; 44 px on touch |
| Toast duration 6 s | Time to reach Undo |
| Geist | Already vendored under an open licence |
| Prototype data in French, interface in French with English switch | The owner is French speaking; sample content stays French |

| Custom tabs are sandboxed frames with a scoped token and no network | The owner writes or generates apps; they must not reach outside the folder subtree |
| Browser access is opt-in per folder, isolated by default, public Internet only | Page text is external data; credentials never pass through Scribe |
| Approvals are a first-level screen | Approving is a daily task and must not depend on finding a chat |
| Two grey surfaces per theme | Clear roles, less visual noise |
| Harness wording kept, with an explanation line | Owner's word, one concrete sentence |

## Still to decide with measurements
Real push delivery on iPhone, the cost of the sandbox frame on a mid-range phone, and the keyboard behaviour of the frame.

## Decisions of the tree pass
| Decision | Reason |
|---|---|
| Arbre is the start page and a global entry | The owner wants the organisation visible like a company seen from above |
| Left-to-right org chart with orthogonal lines | Calm, readable at 55 folders and 6 levels, no illustration |
| Assignment dialog doubles as the preview | One place to choose and to see the consequences |
| Subscriptions cannot be imported, only re-signed | They are not copyable; one line says so |
| Veilleur is a global entry and a chip on the Assistants node | Reachable from navigation and from the tree root |

Open: the exact cost model (per token or per run) behind the daily cap and the cost shown on each node, and how a stuck bot is detected.
