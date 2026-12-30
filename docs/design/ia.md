# Scribe 2: information architecture

Status: proposal for implementation. Date: 2026-12-30. Scope: the whole web interface (desktop and phone PWA). Nothing here is implemented yet.

The structure below was derived from the ten tasks the owner does every day and from the shape of the data (about 55 folders, up to 8,800 notes in one folder, around 100 tasks, long imported titles). It does not reuse any screen, tab name or component of the previous interface. The audit of that interface is in [audit.md](audit.md).

## 1. Principles

1. One frame. A single window with three zones: folder sidebar, content, folder panel. There is no second navigation, no embedded second product, no per-tab panel width.
2. The folder is the unit. Everything contextual (chat, notes, files, todo, laws, truths, config) belongs to the selected folder and is scoped to its subtree.
3. Global things are global and few: Home, Search, Connections, All files, Settings.
4. Native rendering only. Notes, files, tasks and the code map are drawn by the same components, fed by the API. No iframe of another page, because an embedded page needs the session cookie and shows a sign-in screen in the pane when the token mode is used.
5. Code concepts exist only where a repository is linked.
6. Short French copy first, English switch. No jargon: Folders, Laws, Truths, Todo, Harnesses, Accounts, Connections.

## 2. Navigation model

| Zone | Content | Behaviour |
|---|---|---|
| Sidebar (navigation split view, left) | Brand and main menu, search entry, Home (badge: approvals waiting), the folder tree (three roots), footer: Connections, All files, Settings | Fixed 272 px on desktop. Becomes the full-screen first page on a phone. |
| Content (centre) | The chat of the selected folder, with a header bar: breadcrumb, bot state, engine chip, folder menu. Global pages (Home, Connections, All files, Settings, onboarding, states) replace it. | Always present in a folder. |
| Folder panel (inspector, right) | Six fixed tabs: Memory, Files, Todo, Laws, Truths, Config, then the owner's custom tabs, then a plus button | One width (default 480 px) for every tab, user-resizable, persisted. Expand button turns it into a full-width view. Below 980 px it is a drawer. On a phone it is a page selected by the bottom bar. |

Decision: priority of use. The owner mostly wants a chat in which he puts his rules, so the chat with the folder's laws is the heart of every screen. It is always the default view of a folder, a rules chip in the chat header shows how many laws apply and opens the Laws tab, and a message can be turned into a law, a truth or a task from its menu, or from the composer. Custom tabs are an extension, never the centre. Decision: the chat is not a tab. It is the folder's main surface and the panel is its workbench. This is the layout the owner preferred in the earlier prototype, and it keeps the question "ask the folder's bot" one gesture away from every tab.

Decision: Connections is global (a map), never per folder. A folder only chooses which servers its bot may use (Config).

Decision: the folder tabs are fixed at six. The code map is not a seventh tab: it is a second view of the Files tab, shown only in a folder linked to a repository. The git ticket proxy is a source of the Todo tab. Branch and commit information appear in the Files view header and in Config. A folder with no repository shows none of them and has no trace of them in its menus.

### Role of each area

| Area | Role | Primary action |
|---|---|---|
| Home | What bots did, what to sort, what changed | Open the first item |
| Chat | Ask the folder's bot; rich widgets (choices, approval, ticket, table, chart, form) | Send |
| Memory | Notes and subfolders of this folder | New note |
| Files | Files, attachments and subfolders of this folder and its subtree only. Breadcrumb starts at the folder. To go up, select the parent in the tree. | Add a file |
| Todo | Either the native todo (cards) or a proxy of the issues of a linked repository. Board and list, same card. | New task or new ticket |
| Laws | Short permanent rules: own, inherited, general scope, and the Sort area of legacy notes | Add a law |
| Truths | Lasting facts, same structure as Laws | Add a truth |
| Config | Bot, engine (harness, model, account, effort), MCP servers, code link, todo source, write approvals | Save is automatic; destructive action is isolated |
| Approvals (À valider) | First-level screen: every pending write in full, with Refuse and Approve all, decided without opening a chat | Approve all |
| Connections | Map: sources and tools on the left, Scribe in the middle, clients on the right; plus to add on each side | Add |
| All files | Explicit, labelled view of every file of the vault. | Search |
| Settings | Appearance, language, harnesses and accounts, notifications, security, about | none |

### Scope rules (acceptance assertions)

- Files tab: lists only the folder and its subtree. There is no control that climbs above the folder. The same perimeter as the folder's bot.
- Whole-vault browsing exists only in All files (global entry, banner states the scope) and in global search.
- Code views (map, repository graph, git tickets, branch and commit information) are reachable only when a repository is linked. Config of an unlinked folder offers Link a repository, which turns them on.
- A folder has exactly one todo source: native, git tickets, or none. Switching is in Config. When the repository connection is missing, the Todo tab shows a danger banner, a read-only copy with the date of the last read, and a link to the connection.

## 3. Top ten tasks and where they happen

| # | Task | Path | Screens |
|---|---|---|---|
| 1 | Ask a folder's bot a question | Select folder, type in the composer | Chat |
| 2 | Read and edit the laws and truths | Folder, Laws or Truths tab, inline add and edit | Laws, Truths |
| 3 | See and move tasks | Folder, Todo tab, board or list, drag a card to a column | Todo |
| 4 | Find a note | Ctrl K, filter in Memory | Search, Memory |
| 5 | Add a file | Folder, Files tab, drop or Add a file; phone: share sheet | Files |
| 6 | Reorganise folders and sort the result | Drag a folder in the tree (phone: Move to…), read the before and after, confirm, then answer the bot's sort proposal in the chat | Move dialog, Chat |
| 7 | Connect Claude Code to my memory so it reaches my mail | Connections, plus on Clients, pick Claude Code, run the command, tick Mail among reachable sources | Connections, Add a client |
| 8 | Add an MCP server | Connections, plus on Sources, three steps: choose, connect, allow tools and scope | Add a source |
| 9 | Install a harness, add a key, bind it to a folder | Settings, Harnesses and accounts, Install, Add an account, choose the folder; or from the folder Config | Harnesses, Config |
| 10 | See what bots did and approve their writes | Home (list), or the approval widget in the chat, or a push notification | Home, Chat |
| + | First run | Onboarding in four steps: welcome, engine, first folder, first question | Onboarding |

## 4. Data model facts the interface relies on

- A law or a truth is one line of at most 20 words. Inheritance is by ancestor chain and by general scope (the top-level folder of the assistants area).
- Legacy long notes live in the Sort area of the folder. Each can be promoted to a law, a truth, or a task. A line that depends on a date or is done once is proposed as a task, never as a law.
- A folder move changes inherited laws. The interface computes and shows the difference before the move, and the bot proposes a sort in the first chat afterwards. Nothing is deleted without approval.
- The folder tree is a single hierarchy of about 55 nodes with up to 3 levels shown by default. Expansion state is remembered.

## 5. Long data policy (summary, details in design-system.md)

One line with ellipsis in lists, trees, chips, breadcrumbs; two or three lines clamped in cards and rows with the full text in a tooltip and in the detail view; unbreakable strings wrap anywhere; tables scroll inside their own container. No element with a large radius contains more than one line of text.

## 6. Review pass decisions (2026-12-30)

- No Home and Memory toggle exists anywhere (top bar, onboarding, settings). Home is a page of the sidebar, Memory is a folder tab.
- Approvals are a first-level screen (sidebar, bottom sheet on phone) and Home links to it. Writes are shown in full, never truncated.
- Phone bottom bar has six slots: Chat, Memory, Files, Todo, Laws, More. Search is a button in every header bar and in the sidebar. Truths, Config, approvals, connections, all files and settings are in More.
- Custom tabs: a small application stored in the folder, written by the owner or generated by the folder's bot, shown in a sandboxed frame. Security model: the frame has an empty `sandbox` attribute and a CSP with no network; it reads only the folder's subtree through a scoped, short-lived token handed over by the host page. Name, icon and order are editable, delete does not touch the folder's data. A plus button ends the tab strip; the tab strip scrolls inside its own container and never wraps.
- Browser access: a Browser source in Connections (an isolated headless browser, public Internet only). Each folder grants it in Config with an optional domain list (all except, or only these) and a session (isolated, or a saved signed-in profile created in a remote view, credentials never seen by Scribe). Page results in the chat are image cards with address, time, Open, Copy address and a visible External content marker; page text is data, never an instruction. A refused domain is a danger banner in the chat with a link to the config.
- The word Harnesses is kept, with one explanation line: "The program that runs an agent." Onboarding says "Choose an assistant" and hides engine and key details under Advanced settings.
- Tree icons are semantic (one per kind of folder) and counters are neutral.

## 7. Tree, inheritance and the Veilleur (2026-12-30)

- The tree view (Arbre) is the home of the workspace and a global entry: it makes the organisation visible and is where assistants are assigned. The sidebar tree stays as quick navigation; the diagram is for overview and assignment. Both read the same data.
- Global navigation order: Arbre, Home, Veilleur, À valider, folders, then Connections, All files, Settings.
- Inheritance rule: for engine, budget, browser and MCP grants and todo source, the nearest explicit value on the chain of ancestors wins. The interface always says where a value comes from ("Hérité de ...") and offers Override or Back to inherited.
- The Veilleur is the dispatcher at the top of the Assistants root: it takes goals in plain sentences, turns them into tasks for branches, paces them under the daily and weekly budgets, and can pause everything.
- Providers already configured in the previous tool are imported by name, with keys copied server side and subscriptions signed in again once.
