// SPDX-License-Identifier: AGPL-3.0-only
// Host: the single rendering path of a module into a container.
//
// One host per container (the chat pane, the panel body, the global page area). `show`
// unmounts what is there, then mounts the new module. Guarantees:
//   - `ctx.signal` is aborted when the module is unmounted: cancel fetches and listeners with it;
//   - an async `mount` that finishes after another `show` is discarded (its cleanup still runs);
//   - an error in `mount` or `unmount` never breaks the frame: `onError` draws a status page.

export function createHost({ onError } = {}) {
  let active = null;
  let generation = 0;

  async function dispose(entry) {
    if (!entry) return;
    entry.controller.abort();
    try {
      entry.def.unmount?.(entry.container, entry.ctx);
    } catch (error) {
      console.error(`module ${entry.def.id}: unmount failed`, error);
    }
    try {
      const cleanup = await entry.cleanup;
      if (typeof cleanup === "function") cleanup();
    } catch {
      /* the failed mount was already reported */
    }
  }

  async function show(def, container, makeCtx) {
    const mine = ++generation;
    const previous = active;
    active = null;
    await dispose(previous);
    if (mine !== generation) return;
    container.replaceChildren();
    const controller = new AbortController();
    const ctx = Object.freeze({ ...makeCtx(controller.signal), signal: controller.signal });
    const entry = { def, container, ctx, controller, cleanup: null };
    entry.cleanup = Promise.resolve().then(() => def.mount(container, ctx));
    active = entry;
    try {
      await entry.cleanup;
    } catch (error) {
      if (mine === generation) {
        container.replaceChildren();
        onError?.(container, error, () => show(def, container, makeCtx));
      }
      console.error(`module ${def.id}: mount failed`, error);
      return;
    }
    if (mine !== generation) {
      // Another module was requested while this one was still mounting.
      await dispose(entry);
    }
  }

  return {
    show,
    async clear(container) {
      generation += 1;
      const previous = active;
      active = null;
      await dispose(previous);
      container?.replaceChildren();
    },
    get activeId() {
      return active?.def.id ?? null;
    },
  };
}
