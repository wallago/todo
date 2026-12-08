// The number on the app's icon, on Android: its launcher counts an app's
// notifications, so each open todo due today or late gets one quiet
// notification, removed once it isn't due. Only in the Tauri app, where
// tauri-plugin-notification posts them; a browser gets none.

import type { Entry } from "./replica";
import { isClosed } from "./todo";

/** Open todos due on or before `today` (`YYYY-MM-DD`). */
export function dueTodos(todos: readonly Entry[], today: string): Entry[] {
  return todos.filter((e) => !isClosed(e.todo) && e.todo.due && e.todo.due <= today);
}

/** The notification's second line: `late · 2026-11-12 · work/misc`. */
export function bodyOf(entry: Entry, today: string): string {
  const when = entry.todo.due === today ? "today" : `late · ${entry.todo.due}`;
  return `${when} · ${entry.topic}`;
}

/** A todo's notification id: Android wants a positive 32-bit number. */
export function idOf(todoId: string): number {
  let h = 0x811c9dc5;
  for (let at = 0; at < todoId.length; at++) {
    h = Math.imul(h ^ todoId.charCodeAt(at), 0x01000193);
  }
  return h & 0x7fffffff;
}

/** What this needs of the plugin's API, `window.__TAURI__.notification`. */
export interface Notifier {
  isPermissionGranted(): Promise<boolean>;
  sendNotification(options: { id: number; title: string; body: string; silent: boolean }): void;
  removeActive(notifications: { id: number }[]): Promise<void>;
}

/** The plugin's API in the Tauri app (`withGlobalTauri`), else nothing. */
export function notifier(): Notifier | undefined {
  const tauri = (window as { __TAURI__?: { notification?: Notifier } }).__TAURI__;
  return tauri?.notification;
}

/** What was posted, by notification id: `title\nbody`. */
export type Shown = Record<string, string>;

/**
 * Posts a notification per due todo whose text changed since `shown`, and
 * removes those no longer due. Returns what is shown now. Does nothing
 * without the plugin or permission. Never throws.
 */
export async function showDue(
  todos: readonly Entry[],
  today: string,
  shown: Shown,
  api: Notifier | undefined = notifier(),
): Promise<Shown> {
  if (!api) return shown;
  try {
    if (!(await api.isPermissionGranted())) return shown;
    const now: Shown = {};
    for (const entry of dueTodos(todos, today)) {
      const id = idOf(entry.todo.id);
      const title = entry.todo.text;
      const body = bodyOf(entry, today);
      now[id] = `${title}\n${body}`;
      if (shown[id] !== now[id]) api.sendNotification({ id, title, body, silent: true });
    }
    const gone = Object.keys(shown).filter((id) => !(id in now));
    if (gone.length > 0) await api.removeActive(gone.map((id) => ({ id: Number(id) })));
    return now;
  } catch {
    // Notifications turned off: the icon shows no count.
    return shown;
  }
}

/** Where `Shown` is kept between runs. */
const KEY = "todo.notified";

/** The last update, so two never interleave. */
let last: Promise<void> = Promise.resolve();

/** Brings the notifications in line with `todos`, after any update still running. */
export function updateDue(todos: readonly Entry[], today: string): Promise<void> {
  const api = notifier();
  if (!api) return last;
  last = last.then(async () => {
    let shown: Shown = {};
    try {
      shown = JSON.parse(localStorage.getItem(KEY) ?? "{}") as Shown;
    } catch {
      // Unreadable: post them all again.
    }
    const now = await showDue(todos, today, shown, api);
    try {
      localStorage.setItem(KEY, JSON.stringify(now));
    } catch {
      // Not saved: the next update posts them again.
    }
  });
  return last;
}
