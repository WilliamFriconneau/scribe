// SPDX-License-Identifier: AGPL-3.0-only
// Folder chat, the central surface of a folder: history, live stream of the chat WebSocket, widgets,
// composer, rules chip, message menu. The parts live in `chat/`; this file wires them together.
import { h } from "../core/dom.js";
import { modelName } from "../core/text.js";
import { icon } from "../icons.js";
import { STRINGS } from "../../locales/chat.js";
import { applyAction, applyEvent, findWidget, fromStored, newMessage, plainText, retryTextFor } from "./chat/events.js";
import { createChatSocket, sessionBearer } from "./chat/socket.js";
import { createThread } from "./chat/thread.js";
import { createComposer } from "./chat/composer.js";
import { createFormatters, createRules } from "./chat/rules.js";
import { providerHealth } from "./harness/data.js";

const SUGGESTIONS = ["chat.s1", "chat.s2", "chat.s3", "chat.s4"];

export default {
  id: "chat",
  kind: "chat",
  icon: "chat",
  titleKey: "chat.title",
  async mount(container, ctx) {
    ctx.i18n.add(STRINGS);
    ctx.useStyle(new URL("./chat/chat.css", import.meta.url));
    const { ui } = ctx;
    const tr = ctx.t;
    const folder = ctx.folder;
    const id = folder.id;
    const fmt = createFormatters(ctx.i18n);
    const folderHref = (space, tab, rest = []) => ctx.router.href({ view: "folder", folder: space || id, tab, rest });
    const disposers = [];
    const signal = ctx.signal;

    // ---- state -------------------------------------------------------------------------
    let messages = [];
    let nextBefore = null;
    let live = null; // the assistant message being streamed
    let turnRunning = false;
    let connection = "connecting";
    let engineHealth = "connected"; // the provider of the folder, by the same rule as Connections and Config
    const owners = new Map(); // widget id to the message that holds it
    const echoes = new Map(); // answers to widgets of messages not loaded yet

    // ---- layout ------------------------------------------------------------------------
    const root = h("div", { class: "module-root chat-root" });
    const slot = h("div", { class: "thread-slot" });
    const announcer = h("div", { class: "sr-only", role: "status", "aria-live": "polite" });
    root.append(slot, announcer);
    container.append(root);
    slot.append(ui.skeleton({ rows: 5, label: tr("chat.loading") }));

    // ---- actions on rules ------------------------------------------------------------------
    const rules = createRules(ctx, { folderId: id, folderLabel: folder.label, folderHref, onLawsChanged: () => refreshLaws() });

    const widgetEnv = {
      tr,
      ui,
      act(widget, action, values) {
        const message = owners.get(widget.id);
        const body = { ...values };
        if (widget.props.version !== undefined && body.version === undefined) body.version = widget.props.version;
        widget.error = null;
        widget.field = null;
        widget.pending = true;
        widget.rev += 1;
        if (!socket.send({ type: "widget_action", widget: widget.id, action, values: body })) {
          widget.pending = false;
          widget.error = tr("chat.err.offline");
          widget.rev += 1;
        } else if (action === "choose" || action === "allow" || action === "deny" || action === "submit") {
          // The reply to an answer is what the person is waiting for: follow it.
          turnRunning = true;
          thread.toBottom();
          paintRun();
        }
        if (message) thread.touch(message);
      },
      folderHref,
      copy: rules.copy,
      now: () => Math.floor(Date.now() / 1000),
      number: fmt.number,
      time: fmt.time,
    };

    const env = {
      tr,
      ui,
      folderId: id,
      folderLabel: folder.label,
      folderHref,
      number: fmt.number,
      cost: fmt.cost,
      time: fmt.time,
      widgetEnv,
      rememberSelection: (el) => rules.rememberSelection(el),
      messageMenu(message, anchor) {
        const text = message.role === "assistant" && !turnRunning ? retryTextFor(messages, message) : null;
        rules.openMenu(message, anchor, { retry: text ? () => sendText(text) : null });
      },
      retry() {
        const last = [...messages].reverse().find((m) => m.role === "user");
        const text = last && plainText(last);
        if (text) sendText(text);
      },
    };

    const thread = createThread({
      env,
      label: tr("chat.log"),
      jumpLabel: tr("chat.jump"),
      onNearTop: loadOlder,
    });

    const composer = createComposer({
      tr,
      ui,
      placeholder: tr("chat.ph", { name: folder.label }),
      shortPlaceholder: tr("chat.ph.short"),
      draftKey: `scribe.chat.draft.${id}`,
      suggestions: SUGGESTIONS.map((key) => tr(key)),
      onSend: (text) => sendText(text),
      onStop: () => socket.send({ type: "cancel" }),
      onLaw: (text) => rules.openLawDialog({ kind: "law", text, source: null }),
    });
    root.append(composer.el);

    // ---- header: state, harness and rules chips (the frame owns the breadcrumb) -----------
    const pane = container.closest(".chat-pane");
    const end = pane?.querySelector(".hb .end");
    const statusEl = h("span", { class: "status chat-state" });
    const rulesChip = h("button", { type: "button", class: "chip outline rules", "data-tip": tr("chat.rules.tip"), onclick: () => ctx.router.go({ view: "folder", folder: id, tab: "laws" }) });
    const node = folder.node || {};
    const engineName = h("span");
    const engineChip = h("button", { type: "button", class: "chip outline engine-chip", "data-tip": tr("chat.engine.tip"), onclick: () => ctx.router.go({ view: "folder", folder: id, tab: "config" }) }, icon("bot"), engineName);
    function paintEngine({ provider, model }) {
      const label = provider ? (model ? `${provider} · ${modelName(model)}` : provider) : tr("chat.engine.default");
      engineName.textContent = label;
      engineChip.setAttribute("aria-label", tr("chat.engine.label", { name: label }));
    }
    paintEngine(node);
    const headerItems = [statusEl, engineChip, rulesChip];
    if (end) {
      end.prepend(...headerItems);
      pane.dataset.chatChips = "";
      disposers.push(() => {
        for (const el of headerItems) el.remove();
        delete pane.dataset.chatChips;
      });
    }
    function paintRules(count) {
      rulesChip.replaceChildren(icon("law"), h("span", { class: "num" }, count === null ? "–" : String(count)), h("span", { class: "rl" }, tr("tab.laws")));
      rulesChip.setAttribute("aria-label", count === null ? tr("chat.rules.unknown") : tr("chat.rules.chip", { n: count }));
    }
    paintRules(null);
    async function refreshLaws() {
      try {
        const data = await ctx.api.laws(id, { signal });
        const count = data?.effective?.laws?.length;
        paintRules(typeof count === "number" ? count : null);
      } catch (error) {
        if (error?.name !== "AbortError") paintRules(null);
      }
    }

    let engineRow = null;
    let unbound = false; // no engine of its own and none above
    /** The provider chip and the state agree with Connections: one rule, `providerHealth`. */
    async function refreshEngine() {
      // The tree node holds the folder's own settings only, where `demo` means "not set": the
      // server says which binding, own or inherited, the turns really run on. With none at all,
      // its demo assistant answers, and the header says so.
      let engine = node.provider;
      try {
        const bindings = await ctx.api.get("overview", { signal });
        const space = bindings?.spaces?.[id];
        if (space) {
          unbound = !space.effective;
          engine = space.effective?.provider;
          paintEngine(space.effective || { provider: tr("chat.demo.chip") });
        }
      } catch { /* the folder's own settings stay on the chip */ }
      let row = null;
      let health = "connected";
      if (engine) {
        try {
          const overview = await ctx.api.get("harness/overview", { signal });
          row = (overview?.providers || []).find((entry) => entry.id === engine);
          health = providerHealth(row);
        } catch { /* health unknown: the header claims no fault */ }
      }
      engineRow = row;
      engineHealth = health;
      engineChip.classList.toggle("bad", engineHealth === "error");
      paintState();
    }

    function paintState() {
      let kind = "ok";
      let label = tr("chat.state.ready");
      if (connection === "unauthorized") {
        kind = "danger";
        label = tr("chat.state.signedout");
      } else if (connection !== "open") {
        kind = "warn";
        label = tr("chat.state.reconnecting");
      } else if (engineHealth === "error") {
        kind = "danger";
        // Says what is missing and opens the screen that sets it up.
        label = h("a", { class: "chat-fix", href: "#/settings/harnesses", "data-tip": tr("chat.state.fix.tip") }, tr(engineRow?.executable_present === false ? "chat.state.noprogram" : "chat.state.nocred"));
      } else if (turnRunning) {
        kind = "busy";
        label = tr("chat.state.writing");
      } else if (unbound) {
        kind = "warn";
        label = h("a", { class: "chat-fix", href: "#/settings/harnesses", "data-tip": tr("chat.state.fix.tip") }, tr("chat.state.noengine"));
      }
      statusEl.replaceChildren(h("span", { class: `dot ${kind}`, "aria-hidden": "true" }), label);
      composer.setDisabled(connection === "open" ? null : connection === "unauthorized" ? tr("chat.signedout") : tr("chat.offline"));
    }

    function paintRun() {
      composer.setRunning(turnRunning);
      paintState();
    }

    // ---- showing the thread ------------------------------------------------------------
    function showMain() {
      slot.replaceChildren(messages.length ? thread.el : emptyState());
    }

    function emptyState() {
      return ui.statusPage({ icon: "folder", title: tr("chat.empty.t", { name: folder.label }), text: tr("chat.empty.s") });
    }

    function showFirst() {
      if (slot.firstChild !== thread.el) slot.replaceChildren(thread.el);
    }

    async function load() {
      slot.replaceChildren(ui.skeleton({ rows: 5, label: tr("chat.loading") }));
      try {
        const page = await ctx.api.messages(id, undefined, { signal });
        echoes.clear();
        messages = fromStored(page.messages || [], echoes);
        nextBefore = page.next_before || null;
        live = null;
        owners.clear();
        indexWidgets(messages);
        showMain();
        thread.set(messages, { more: Boolean(nextBefore) });
        triage();
      } catch (error) {
        if (error?.name === "AbortError") return;
        slot.replaceChildren(ui.statusPage({ icon: "offline", title: tr("chat.error.t"), text: error.offline ? tr("chat.err.offline") : tr("chat.error.s"), action: { label: tr("a.retry"), onClick: load } }));
      }
    }

    function indexWidgets(list) {
      for (const message of list) {
        if (message.role !== "assistant") continue;
        const walk = (items) => {
          for (const item of items) {
            if (item.kind === "widget") owners.set(item.id, message);
            else if (item.kind === "agent") walk(item.items);
          }
        };
        walk(message.items);
      }
    }

    async function loadOlder() {
      if (!nextBefore) return;
      try {
        const page = await ctx.api.messages(id, nextBefore, { signal });
        const older = fromStored(page.messages || [], echoes);
        nextBefore = page.next_before || null;
        indexWidgets(older);
        messages = [...older, ...messages];
        thread.prepend(older, { more: Boolean(nextBefore) });
      } catch (error) {
        if (error?.name !== "AbortError") ui.toast({ message: tr("chat.older.failed") });
      }
    }

    /** `?s=triage`: the sort proposal is the last pending approval of the thread. */
    function triage() {
      if (ctx.router.current.query?.s !== "triage") return;
      for (let at = messages.length - 1; at >= 0; at -= 1) {
        const widget = findPending(messages[at]);
        if (widget) {
          thread.scrollToMessage(messages[at]);
          requestAnimationFrame(() => requestAnimationFrame(() => {
            if (thread.reveal(widget.id)) {
              const el = root.querySelector(`[data-widget="${CSS.escape(widget.id)}"]`);
              el?.classList.add("attn");
              el?.querySelector("button")?.focus({ preventScroll: true });
            }
          }));
          return;
        }
      }
      ui.toast({ message: tr("chat.triage.none") });
    }

    function findPending(message) {
      if (message.role !== "assistant") return null;
      const walk = (items) => {
        for (const item of [...items].reverse()) {
          if (item.kind === "widget" && item.widgetKind === "approval" && !item.settled) return item;
          if (item.kind === "agent") {
            const found = walk(item.items);
            if (found) return found;
          }
        }
        return null;
      };
      return walk(message.items);
    }

    // ---- sending and streaming ---------------------------------------------------------------
    function sendText(text) {
      if (!socket.ready) {
        ui.toast({ message: tr("chat.offline") });
        return false;
      }
      if (turnRunning) return false;
      const user = newMessage("user", { items: [{ kind: "text", text }] });
      live = newMessage("assistant", { running: true });
      if (!socket.send({ type: "message", text })) return false;
      messages.push(user, live);
      turnRunning = true;
      if (slot.firstChild !== thread.el) {
        showFirst();
        thread.set(messages, { more: false });
      } else thread.appended(messages);
      thread.toBottom();
      paintRun();
      return true;
    }

    function finishTurn() {
      turnRunning = false;
      if (live) {
        const text = plainText(live);
        announcer.textContent = text ? tr("chat.announce", { text: text.slice(0, 200) }) : tr("chat.announce.done");
        live = null;
      }
      paintRun();
    }

    function onFrame(frame) {
      if (frame.type === "widget_action") {
        const message = owners.get(String(frame.widget));
        if (message) {
          applyAction(message, frame);
          thread.touch(message);
        }
        return;
      }
      if (frame.type === "done") {
        if (live) {
          applyEvent(live, frame);
          thread.touch(live);
        }
        finishTurn();
        return;
      }
      if (!live) {
        live = newMessage("assistant", { running: true });
        messages.push(live);
        if (slot.firstChild !== thread.el) {
          showFirst();
          thread.set(messages, { more: false });
        } else thread.appended(messages);
        if (!turnRunning) {
          turnRunning = true;
          paintRun();
        }
      }
      const outcome = applyEvent(live, frame);
      if (outcome === "widget" && frame.type === "widget") owners.set(String(frame.id), live);
      if (outcome === "error") announcer.textContent = String(frame.message || "");
      thread.touch(live);
    }

    const socket = createChatSocket(id, {
      event: onFrame,
      status: (status) => {
        const was = connection;
        connection = status;
        // A turn that was running when the line dropped is over for this client until frames resume.
        if (status === "open" && was !== "open" && was !== "connecting") refreshLaws();
        paintState();
      },
      resync: () => {
        turnRunning = false;
        paintRun();
        load();
      },
    }, { bearer: sessionBearer() });
    socket.open();
    disposers.push(() => socket.close());

    // ---- environment -----------------------------------------------------------------------
    const nudge = () => socket.nudge();
    addEventListener("online", nudge, { signal });
    document.addEventListener("visibilitychange", () => document.visibilityState === "visible" && nudge(), { signal });
    // The virtual keyboard resizes the visual viewport: keep the latest message in view.
    visualViewport?.addEventListener("resize", () => thread.stuck && thread.toBottom(), { signal });

    // Arriving on this chat with `?s=triage` while it is already open: show the proposal.
    disposers.push(ctx.router.onChange((route) => route.view === "folder" && route.folder === id && messages.length && triage()));

    paintState();
    refreshLaws();
    refreshEngine();
    document.addEventListener("scribe:engine", () => refreshEngine(), { signal });
    await load();
    // An empty chat takes the focus, except when the person is moving through the folder tree with the keyboard.
    if (!signal.aborted && messages.length === 0 && !document.activeElement?.closest?.(".sidebar")) composer.focus();

    return () => {
      for (const dispose of disposers) dispose();
      composer.destroy();
      thread.destroy();
    };
  },
};
