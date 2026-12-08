import { expect, test, vi } from "vitest";
import { dueTodos, idOf, type Notifier, showDue } from "./notify";
import type { Entry } from "./replica";
import type { Todo } from "./todo";

const TODAY = "2026-11-19";

function entry(due: string | null, status: Todo["status"] = "todo", text = "t"): Entry {
  return {
    topic: "main",
    todo: { id: crypto.randomUUID(), text, status, priority: "normal", created: "2026-11-01", due },
  };
}

/** A fake plugin API, allowed to notify unless `granted` is false. */
function api(granted = true) {
  return {
    isPermissionGranted: vi.fn(async () => granted),
    sendNotification: vi.fn(),
    removeActive: vi.fn(async () => {}),
  } satisfies Notifier;
}

test("open todos due today or late", () => {
  const todos = [
    entry("2026-11-18"),
    entry(TODAY),
    entry(TODAY, "in_progress"),
    entry("2026-11-20"),
    entry(null),
    entry(TODAY, "done"),
    entry("2026-11-10", "cancelled"),
  ];
  expect(dueTodos(todos, TODAY)).toHaveLength(3);
});

test("a todo's id is a stable positive 32-bit number", () => {
  const id = idOf("8f0c6c1e-6a4e-4b8e-9d2f-0c1b2a3d4e5f");
  expect(id).toBe(idOf("8f0c6c1e-6a4e-4b8e-9d2f-0c1b2a3d4e5f"));
  expect(id).toBeGreaterThanOrEqual(0);
  expect(id).toBeLessThan(2 ** 31);
});

test("posts one quiet notification per due todo", async () => {
  const late = entry("2026-11-12", "todo", "pay rent");
  const fake = api();
  const shown = await showDue([late, entry("2026-11-30")], TODAY, {}, fake);
  expect(fake.sendNotification).toHaveBeenCalledExactlyOnceWith({
    id: idOf(late.todo.id),
    title: "pay rent",
    body: "late · 2026-11-12 · main",
    silent: true,
  });
  expect(Object.keys(shown)).toEqual([String(idOf(late.todo.id))]);
});

test("leaves an unchanged one alone and removes one no longer due", async () => {
  const kept = entry(TODAY, "todo", "call");
  const done = entry(TODAY, "done", "shop");
  const fake = api();
  const before = await showDue(
    [kept, { ...done, todo: { ...done.todo, status: "todo" } }],
    TODAY,
    {},
    api(),
  );
  await showDue([kept, done], TODAY, before, fake);
  expect(fake.sendNotification).not.toHaveBeenCalled();
  expect(fake.removeActive).toHaveBeenCalledWith([{ id: idOf(done.todo.id) }]);
});

test("does nothing without permission or outside the app", async () => {
  const fake = api(false);
  expect(await showDue([entry(TODAY)], TODAY, {}, fake)).toEqual({});
  expect(fake.sendNotification).not.toHaveBeenCalled();
  expect(await showDue([entry(TODAY)], TODAY, {}, undefined)).toEqual({});
});
