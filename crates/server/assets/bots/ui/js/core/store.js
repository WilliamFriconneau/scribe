// SPDX-License-Identifier: AGPL-3.0-only
// Small persisted preferences. Storage can be blocked (private mode, policy): the
// store then keeps values in memory for the page and never throws.

const PREFIX = "scribe.ui.";

export function createStore(storage) {
  const memory = new Map();
  const backend = () => {
    try {
      return storage ?? globalThis.localStorage ?? null;
    } catch {
      return null;
    }
  };
  return {
    get(key, fallback = null) {
      try {
        const value = backend()?.getItem(PREFIX + key);
        if (value !== null && value !== undefined) return value;
      } catch {
        /* blocked: fall through to memory */
      }
      return memory.has(key) ? memory.get(key) : fallback;
    },
    set(key, value) {
      memory.set(key, String(value));
      try {
        backend()?.setItem(PREFIX + key, String(value));
      } catch {
        /* kept in memory for this page */
      }
    },
    remove(key) {
      memory.delete(key);
      try {
        backend()?.removeItem(PREFIX + key);
      } catch {
        /* nothing to do */
      }
    },
    getJson(key, fallback) {
      const raw = this.get(key, null);
      if (raw === null) return fallback;
      try {
        return JSON.parse(raw);
      } catch {
        return fallback;
      }
    },
    setJson(key, value) {
      this.set(key, JSON.stringify(value));
    },
  };
}

export const store = createStore();
