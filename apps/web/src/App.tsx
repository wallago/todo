import { useCallback, useEffect, useState } from "react";
import { BottomBar, Drawer, GearButton } from "./components/Nav";
import { Pager } from "./components/Pager";
import {
  DoneDayPage,
  DuePage,
  HistoryPage,
  PinnedPage,
  TopicPage,
  TopicsPage,
} from "./components/Pages";
import { type Fields, parseTags, patchOf, TodoForm } from "./components/TodoForm";
import { TokenForm } from "./components/TokenForm";
import { updateDue } from "./notify";
import type { Entry } from "./replica";
import { TABS, tabOf, useRoute } from "./route";
import { type Store, useStore } from "./store";
import { isoDate, starredFirst } from "./todo";

/** How often the app syncs on its own while it's on screen. */
const AUTO_SYNC_MS = 30_000;

/** `offline · 3 to send`, or the last refused change. */
export function statusText(problem: string | null, pending: number, refused: string | null) {
  if (refused) return `refused: ${refused}`;
  return [problem, pending > 0 ? `${pending} to send` : null].filter(Boolean).join(" · ");
}

/** Syncs now, every 30 s while visible, on coming back online or on screen. */
function useAutoSync(store: Store) {
  useEffect(() => {
    const visible = () => document.visibilityState === "visible";
    const now = () => void store.syncNow();
    const onVisible = () => visible() && now();
    now();
    const timer = window.setInterval(onVisible, AUTO_SYNC_MS);
    window.addEventListener("online", now);
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      window.clearInterval(timer);
      window.removeEventListener("online", now);
      document.removeEventListener("visibilitychange", onVisible);
    };
  }, [store]);
}

/** The app: header, the page the URL names, and the add/edit form. */
export function App({ store }: { store: Store }) {
  const { replica, problem, refused, syncing, token, server, native, starred } = useStore(store);
  const topics = starredFirst(replica.topics, starred);
  const route = useRoute();
  // `null`: adding a todo; an entry: editing it; `undefined`: closed.
  const [editing, setEditing] = useState<Entry | null | undefined>(undefined);
  const [settings, setSettings] = useState(!token || (native && !server));
  const [drawer, setDrawer] = useState(false);
  useAutoSync(store);
  // Every sync and local change makes a new copy, so the notifications follow both.
  useEffect(() => void updateDue(replica.todos, isoDate()), [replica]);
  const tab = tabOf(route);

  const list = {
    todos: replica.todos,
    onToggle: (id: string, done: boolean) => store.update(id, { status: done ? "done" : "todo" }),
    onOpen: (entry: Entry) => setEditing(entry),
  };
  const save = (fields: Fields) => {
    if (editing) {
      const patch = patchOf(editing.todo, fields);
      if (Object.keys(patch).length > 0) store.update(editing.todo.id, patch);
    } else {
      store.add(
        {
          id: crypto.randomUUID(),
          text: fields.text.trim(),
          topic: fields.topic.trim().replace(/\.md$/, ""),
          priority: fields.priority,
          due: fields.due || null,
          tags: parseTags(fields.tags),
          pinned: fields.pinned,
          recur: fields.repeat ? { every: 1, unit: fields.repeat } : null,
        },
        fields.status,
      );
    }
    setEditing(undefined);
  };
  const closeDrawer = useCallback(() => setDrawer(false), []);
  const status = statusText(problem, replica.outbox.length, refused);

  return (
    <>
      <header>
        <GearButton onClick={() => setDrawer(true)} />
        <span className="title">{TABS[tab]?.label ?? "History"}</span>
        <output className={refused || problem === "token refused" ? "status error" : "status"}>
          {status}
        </output>
        <button
          type="button"
          className={syncing ? "icon spin" : "icon"}
          aria-label="Sync now"
          onClick={() => {
            store.dismissRefused();
            void store.syncNow();
          }}
        >
          ⟳
        </button>
      </header>
      {tab < 0 ? (
        <Pager
          key="single"
          active={0}
          pages={[
            route.page === "done" ? (
              <DoneDayPage key="done" day={route.day} {...list} />
            ) : (
              <HistoryPage key="history" todos={replica.todos} />
            ),
          ]}
          onSwipe={() => {}}
        />
      ) : (
        // A topic's page shows in the Topics pane, done today in the Due pane.
        <Pager
          key="tabs"
          active={tab}
          pages={[
            route.page === "done-today" ? (
              <DoneDayPage key="done-today" {...list} />
            ) : (
              <DuePage key="due" {...list} />
            ),
            <PinnedPage key="pinned" {...list} />,
            route.page === "topic" ? (
              <TopicPage key="topic" topic={route.topic} {...list} />
            ) : (
              <TopicsPage
                key="topics"
                topics={topics}
                todos={replica.todos}
                starred={starred}
                onStar={(topic) => store.toggleStar(topic)}
              />
            ),
          ]}
          onSwipe={(index) => {
            const next = TABS[index];
            if (next) window.location.hash = next.href;
          }}
        />
      )}
      <button
        type="button"
        className="add"
        aria-label="Add a todo"
        onClick={() => setEditing(null)}
      >
        +
      </button>
      <BottomBar active={tab} />
      {drawer && (
        <Drawer status={status} onSettings={() => setSettings(true)} onClose={closeDrawer} />
      )}
      {editing !== undefined && (
        <TodoForm
          entry={editing}
          topic={route.page === "topic" ? route.topic : ""}
          topics={topics}
          onSave={save}
          onDelete={() => {
            if (editing) store.remove(editing.todo.id);
            setEditing(undefined);
          }}
          onClose={() => setEditing(undefined)}
        />
      )}
      {settings && (
        <TokenForm
          server={server}
          token={token}
          native={native}
          pending={replica.outbox.length}
          onSave={(url, value) => {
            store.connect(url, value);
            setSettings(false);
          }}
          onReset={() => {
            store.reset();
            setSettings(false);
          }}
          onClose={() => setSettings(false)}
          onNotify={() => void updateDue(replica.todos, isoDate())}
        />
      )}
    </>
  );
}
