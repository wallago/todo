//! Owns the todo database: one SQLite file with topics and todos.
//!
//! A topic is a subject (a project, a trip...) named by one word, like
//! `todo`, with tags like `project`. Each todo sits in a subtopic of it,
//! `main` unless named, so `todo/ui` is a place. Deleting a todo only marks
//! it deleted (`deleted_at`), so offline clients can learn about it later.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, NaiveDate, SecondsFormat, TimeZone, Utc};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use serde::{Serialize, de::DeserializeOwned};
use todo_core::{
    Changes, Id, MAIN, Place, Recur, Status, Todo, TodoChange, TopicChange, TopicInfo,
};
use uuid::Uuid;

/// What can go wrong in the store.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The database refused or failed.
    #[error("database: {0}")]
    Db(#[from] rusqlite::Error),
    /// Reading a vault file failed (import only).
    #[error("{}: {source}", path.display())]
    Io {
        /// The file.
        path: PathBuf,
        /// What went wrong.
        source: io::Error,
    },
    /// No todo has this id.
    #[error("no todo with id `{}`", .0.0)]
    NotFound(Id),
    /// Another todo, maybe a deleted one, already has this id.
    #[error("id `{}` is already used", .0.0)]
    DuplicateId(Id),
    /// No live topic has this name.
    #[error("no topic named `{0}`")]
    NoTopic(String),
    /// A topic tag is empty, has a space or starts with `#`.
    #[error("bad topic tag `{0}`: no spaces, no leading #")]
    BadTag(String),
    /// The topic or subtopic name is not one plain word.
    #[error("`{0}` is not a topic: give one name like `todo`, or `todo/ui` with a subtopic")]
    BadTopic(String),
}

/// Shorthand for the store's results.
pub type Result<T> = std::result::Result<T, Error>;

/// Schema changes, in order. `PRAGMA user_version` counts those applied.
/// Only ever append: a deployed database already ran the old ones.
const MIGRATIONS: &[Migration] = &[
    Migration::Sql(
        r"
-- Sync: every insert or change takes the next number of one counter (see
-- the triggers), so a client asks for `version > cursor` without trusting
-- any clock.
CREATE TABLE sync_counter (
    id      INTEGER PRIMARY KEY CHECK (id = 1),
    version INTEGER NOT NULL
);
INSERT INTO sync_counter (id, version) VALUES (1, 0);

CREATE TABLE notes (
    id         TEXT PRIMARY KEY,
    name       TEXT NOT NULL UNIQUE,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    deleted_at TEXT,
    version    INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE todos (
    id         TEXT PRIMARY KEY,
    note_id    TEXT NOT NULL REFERENCES notes(id),
    text       TEXT NOT NULL,
    status     TEXT NOT NULL CHECK (status IN ('todo', 'in_progress', 'done', 'cancelled')),
    priority   TEXT NOT NULL CHECK (priority IN ('lowest', 'low', 'normal', 'medium', 'high', 'highest')),
    due        TEXT,
    done       TEXT,
    tags       TEXT NOT NULL DEFAULT '[]',
    pinned     INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0, 1)),
    recur      TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    deleted_at TEXT,
    version    INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX todos_note_id ON todos(note_id);
CREATE INDEX notes_version ON notes(version);
CREATE INDEX todos_version ON todos(version);

CREATE TRIGGER notes_version_insert AFTER INSERT ON notes BEGIN
    UPDATE sync_counter SET version = version + 1;
    UPDATE notes SET version = (SELECT version FROM sync_counter) WHERE id = NEW.id;
END;
CREATE TRIGGER notes_version_update AFTER UPDATE OF name, deleted_at ON notes BEGIN
    UPDATE sync_counter SET version = version + 1;
    UPDATE notes SET version = (SELECT version FROM sync_counter) WHERE id = NEW.id;
END;
CREATE TRIGGER todos_version_insert AFTER INSERT ON todos BEGIN
    UPDATE sync_counter SET version = version + 1;
    UPDATE todos SET version = (SELECT version FROM sync_counter) WHERE id = NEW.id;
END;
CREATE TRIGGER todos_version_update AFTER UPDATE OF
    note_id, text, status, priority, due, done, tags, pinned, recur, deleted_at ON todos
BEGIN
    UPDATE sync_counter SET version = version + 1;
    UPDATE todos SET version = (SELECT version FROM sync_counter) WHERE id = NEW.id;
END;
",
    ),
    Migration::Sql(
        r"
-- Notes are called topics now. Renaming keeps every reference, the triggers'
-- included; the indexes and triggers are then remade under the new names.
ALTER TABLE notes RENAME TO topics;
ALTER TABLE todos RENAME COLUMN note_id TO topic_id;

DROP INDEX todos_note_id;
DROP INDEX notes_version;
CREATE INDEX todos_topic_id ON todos(topic_id);
CREATE INDEX topics_version ON topics(version);

DROP TRIGGER notes_version_insert;
DROP TRIGGER notes_version_update;
DROP TRIGGER todos_version_update;
CREATE TRIGGER topics_version_insert AFTER INSERT ON topics BEGIN
    UPDATE sync_counter SET version = version + 1;
    UPDATE topics SET version = (SELECT version FROM sync_counter) WHERE id = NEW.id;
END;
CREATE TRIGGER topics_version_update AFTER UPDATE OF name, deleted_at ON topics BEGIN
    UPDATE sync_counter SET version = version + 1;
    UPDATE topics SET version = (SELECT version FROM sync_counter) WHERE id = NEW.id;
END;
CREATE TRIGGER todos_version_update AFTER UPDATE OF
    topic_id, text, status, priority, due, done, tags, pinned, recur, deleted_at ON todos
BEGIN
    UPDATE sync_counter SET version = version + 1;
    UPDATE todos SET version = (SELECT version FROM sync_counter) WHERE id = NEW.id;
END;
",
    ),
    Migration::Rust(split_paths),
];

/// One schema change.
enum Migration {
    /// Plain SQL.
    Sql(&'static str),
    /// SQL plus data work only Rust can do.
    Rust(fn(&Transaction<'_>) -> Result<()>),
}

/// Columns and triggers of migration 3, before [`split_paths`] moves the data.
const SUBTOPICS: &str = r"
-- Topics are one word with tags; the rest of the old path is the todo's
-- subtopic. `moved_to` remembers where an old path went (`todo/main`), so
-- clients not updated yet still find it.
ALTER TABLE topics ADD COLUMN tags TEXT NOT NULL DEFAULT '[]';
ALTER TABLE topics ADD COLUMN moved_to TEXT;
ALTER TABLE todos ADD COLUMN subtopic TEXT NOT NULL DEFAULT 'main';

DROP TRIGGER topics_version_update;
DROP TRIGGER todos_version_update;
CREATE TRIGGER topics_version_update AFTER UPDATE OF name, tags, deleted_at ON topics BEGIN
    UPDATE sync_counter SET version = version + 1;
    UPDATE topics SET version = (SELECT version FROM sync_counter) WHERE id = NEW.id;
END;
CREATE TRIGGER todos_version_update AFTER UPDATE OF
    topic_id, subtopic, text, status, priority, due, done, tags, pinned, recur, deleted_at ON todos
BEGIN
    UPDATE sync_counter SET version = version + 1;
    UPDATE todos SET version = (SELECT version FROM sync_counter) WHERE id = NEW.id;
END;
";
/// Columns read into a [`Todo`] by [`read_todo`]; columns 8 and 11 are its
/// topic's name and its subtopic (see [`read_place`]).
const TODO_COLUMNS: &str = "t.id, t.text, t.status, t.priority, t.due, t.done, t.tags, \
    t.created_at, n.name, t.pinned, t.recur, t.subtopic";

/// The todo database.
#[derive(Debug)]
pub struct Store {
    /// Open connection.
    conn: Connection,
}

impl Store {
    /// Opens the database file, creating it and its tables if missing.
    ///
    /// # Errors
    ///
    /// [`Error::Db`] if the file can't be opened or migrated.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
            fs::create_dir_all(dir).map_err(|source| Error::Io {
                path: dir.to_owned(),
                source,
            })?;
        }
        let conn = Connection::open(path)?;
        // WAL lets `todo-server import` write while the server reads.
        conn.pragma_update(None, "journal_mode", "WAL")?;
        Self::setup(conn)
    }

    /// A database in memory, for tests.
    ///
    /// # Errors
    ///
    /// As [`Store::open`].
    pub fn open_in_memory() -> Result<Self> {
        Self::setup(Connection::open_in_memory()?)
    }

    /// Settings and migrations shared by both `open`s.
    fn setup(mut conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        migrate(&mut conn)?;
        Ok(Self { conn })
    }

    /// Every todo with its place, topic by topic, in the order they were
    /// added. Only those of `filter` if given: a topic (`todo`, every
    /// subtopic) or a place (`todo/ui`).
    ///
    /// # Errors
    ///
    /// [`Error::Db`] if the query fails.
    pub fn todos_by_topic(&self, filter: Option<&str>) -> Result<Vec<(Place, Todo)>> {
        let sql = format!(
            "SELECT {TODO_COLUMNS} FROM todos t JOIN topics n ON n.id = t.topic_id
            WHERE t.deleted_at IS NULL AND (?1 IS NULL OR n.name = ?1)
                AND (?2 IS NULL OR t.subtopic = ?2)
            ORDER BY n.name, t.rowid"
        );
        let (topic, subtopic) = match filter {
            None => (None, None),
            // A bad name matches nothing.
            Some(filter) => match resolve(&self.conn, filter) {
                Ok(place) if filter.contains('/') => (Some(place.topic), Some(place.subtopic)),
                Ok(place) => (Some(place.topic), None),
                Err(_) => (Some(String::new()), None),
            },
        };
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(params![topic, subtopic], |row| {
            Ok((read_place(row)?, read_todo(row)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Every topic, todos or not, sorted, with its tags and the subtopics
    /// its todos use.
    ///
    /// # Errors
    ///
    /// [`Error::Db`] if the query fails.
    pub fn topics(&self) -> Result<Vec<TopicInfo>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT n.name, n.tags,
                (SELECT json_group_array(subtopic) FROM (
                    SELECT DISTINCT subtopic FROM todos
                    WHERE topic_id = n.id AND deleted_at IS NULL ORDER BY subtopic))
            FROM topics n WHERE n.deleted_at IS NULL ORDER BY n.name",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(TopicInfo {
                name: row.get(0)?,
                tags: json_column(row, 1)?,
                subtopics: json_column(row, 2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The todo with this id, unless deleted.
    ///
    /// # Errors
    ///
    /// [`Error::Db`] if the query fails.
    pub fn get(&self, id: &Id) -> Result<Option<Todo>> {
        get(&self.conn, id)
    }

    /// Adds a todo to `place` (`todo`, or `todo/ui` for a subtopic),
    /// creating the topic if it is missing. A todo without an id gets a new
    /// UUID. Returns it as saved.
    ///
    /// # Errors
    ///
    /// [`Error::BadTopic`] if `place` is not a topic name,
    /// [`Error::DuplicateId`] if its id is taken, [`Error::Db`] on failure.
    pub fn add_to(&mut self, place: &str, mut todo: Todo) -> Result<Todo> {
        let place = resolve(&self.conn, place)?;
        if todo.id.0.is_empty() {
            todo.id = Id(Uuid::now_v7().to_string());
        }
        let now = now();
        let tx = self.conn.transaction()?;
        if id_taken(&tx, &todo.id)? {
            return Err(Error::DuplicateId(todo.id));
        }
        let topic_id = ensure_topic(&tx, &place.topic, &now)?;
        insert(&tx, &topic_id, &place.subtopic, &todo, &now)?;
        let saved = get(&tx, &todo.id)?.ok_or_else(|| Error::NotFound(todo.id.clone()))?;
        tx.commit()?;
        Ok(saved)
    }

    /// Changes a todo. Its id can't change. Returns it as saved.
    ///
    /// Completing a recurring todo also adds the next one to its topic (see
    /// [`todo_core::Recur::follow_up`]); the done one stops recurring, so
    /// reopening and completing it again doesn't add a second copy.
    ///
    /// # Errors
    ///
    /// [`Error::NotFound`] if no todo has this id, [`Error::Db`] on failure.
    pub fn update(&mut self, id: &Id, change: impl FnOnce(&mut Todo)) -> Result<Todo> {
        let now = now();
        let tx = self.conn.transaction()?;
        let mut todo = get(&tx, id)?.ok_or_else(|| Error::NotFound(id.clone()))?;
        let before = todo.clone();
        change(&mut todo);
        todo.id = id.clone();
        let completed = before.status != Status::Done && todo.status == Status::Done;
        // Only taken on completion: any other edit keeps the recurrence.
        if let Some(recur) = todo.recur.take_if(|_| completed) {
            let today = todo.done.unwrap_or_else(|| Local::now().date_naive());
            let mut next = recur.follow_up(&todo, today);
            next.id = Id(Uuid::now_v7().to_string());
            let (topic_id, subtopic): (String, String) = tx.query_row(
                "SELECT topic_id, subtopic FROM todos WHERE id = ?1",
                [&id.0],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            insert(&tx, &topic_id, &subtopic, &next, &now)?;
        }
        if todo != before {
            tx.execute(
                "UPDATE todos SET text = ?2, status = ?3, priority = ?4, due = ?5,
                done = ?6, tags = ?7, pinned = ?8, recur = ?9, updated_at = ?10 WHERE id = ?1",
                params![
                    todo.id.0,
                    todo.text,
                    to_sql(todo.status),
                    to_sql(todo.priority),
                    todo.due,
                    todo.done,
                    tags_to_sql(&todo.tags),
                    todo.pinned,
                    recur_to_sql(todo.recur),
                    now,
                ],
            )?;
        }
        tx.commit()?;
        Ok(todo)
    }

    /// Moves a todo to `place`: a topic (`todo`, into its `main`) or a
    /// place (`todo/ui`). The topic is created if missing.
    ///
    /// # Errors
    ///
    /// [`Error::BadTopic`] if `place` is not a topic name,
    /// [`Error::NotFound`] if no todo has this id, [`Error::Db`] on failure.
    pub fn move_to(&mut self, id: &Id, place: &str) -> Result<Place> {
        let place = resolve(&self.conn, place)?;
        let now = now();
        let tx = self.conn.transaction()?;
        if get(&tx, id)?.is_none() {
            return Err(Error::NotFound(id.clone()));
        }
        let topic_id = ensure_topic(&tx, &place.topic, &now)?;
        tx.execute(
            "UPDATE todos SET topic_id = ?2, subtopic = ?3, updated_at = ?4
            WHERE id = ?1 AND (topic_id != ?2 OR subtopic != ?3)",
            params![id.0, topic_id, place.subtopic, now],
        )?;
        tx.commit()?;
        Ok(place)
    }

    /// Where a todo is, unless deleted.
    ///
    /// # Errors
    ///
    /// [`Error::Db`] if the query fails.
    pub fn place_of(&self, id: &Id) -> Result<Option<Place>> {
        Ok(self
            .conn
            .prepare_cached(
                "SELECT n.name, t.subtopic FROM todos t JOIN topics n ON n.id = t.topic_id
                WHERE t.id = ?1 AND t.deleted_at IS NULL",
            )?
            .query_row([&id.0], |row| {
                Ok(Place {
                    topic: row.get(0)?,
                    subtopic: row.get(1)?,
                })
            })
            .optional()?)
    }

    /// Changes a topic: replaces its tags if `tags` is given, and renames it
    /// to `rename` if given. Renaming onto a topic that exists merges the two:
    /// the todos keep their subtopics, and the tags are joined. The old name
    /// is marked deleted, so clients drop it; it is free to name a new topic.
    /// Returns the topic as saved.
    ///
    /// # Errors
    ///
    /// [`Error::NoTopic`] if no topic has this name, [`Error::BadTopic`] if
    /// `rename` is not a name, [`Error::BadTag`] for a bad tag,
    /// [`Error::Db`] on failure.
    pub fn update_topic(
        &mut self,
        name: &str,
        tags: Option<&[String]>,
        rename: Option<&str>,
    ) -> Result<TopicInfo> {
        if let Some(tag) = tags.unwrap_or_default().iter().find(|tag| !good_tag(tag)) {
            return Err(Error::BadTag(tag.clone()));
        }
        let name = name.trim();
        let rename = rename.map(str::trim).filter(|new| *new != name);
        if let Some(new) = rename.filter(|new| !plain(new)) {
            return Err(Error::BadTopic(new.to_owned()));
        }
        let now = now();
        let tx = self.conn.transaction()?;
        let mut id: String = tx
            .query_row(
                "SELECT id FROM topics WHERE name = ?1 AND deleted_at IS NULL",
                [name],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(|| Error::NoTopic(name.to_owned()))?;
        if let Some(new) = rename {
            let old_tags: String =
                tx.query_row("SELECT tags FROM topics WHERE id = ?1", [&id], |row| {
                    row.get(0)
                })?;
            let target = ensure_topic(&tx, new, &now)?;
            for tag in serde_json::from_str::<Vec<String>>(&old_tags).unwrap_or_default() {
                add_topic_tag(&tx, &target, &tag)?;
            }
            tx.execute(
                "UPDATE todos SET topic_id = ?2, updated_at = ?3 WHERE topic_id = ?1",
                params![id, target, now],
            )?;
            tx.execute(
                "UPDATE topics SET deleted_at = ?2, updated_at = ?2, moved_to = ?3 WHERE id = ?1",
                params![id, now, new],
            )?;
            id = target;
        }
        if let Some(tags) = tags {
            tx.execute(
                "UPDATE topics SET tags = ?2, updated_at = ?3 WHERE id = ?1 AND tags != ?2",
                params![id, tags_to_sql(tags), now],
            )?;
        }
        tx.commit()?;
        let saved_name = rename.unwrap_or(name);
        let saved = self
            .topics()?
            .into_iter()
            .find(|topic| topic.name == saved_name);
        saved.ok_or_else(|| Error::NoTopic(name.to_owned()))
    }

    /// Marks a todo deleted. Returns it.
    ///
    /// # Errors
    ///
    /// [`Error::NotFound`] if no todo has this id, [`Error::Db`] on failure.
    pub fn remove(&mut self, id: &Id) -> Result<Todo> {
        let tx = self.conn.transaction()?;
        let todo = get(&tx, id)?.ok_or_else(|| Error::NotFound(id.clone()))?;
        let now = now();
        tx.execute(
            "UPDATE todos SET deleted_at = ?2, updated_at = ?2 WHERE id = ?1",
            params![id.0, now],
        )?;
        tx.commit()?;
        Ok(todo)
    }

    /// Every topic and todo changed after `since` (a cursor from an earlier
    /// call, or 0 for everything), deleted ones included, and the cursor to
    /// send next time.
    ///
    /// # Errors
    ///
    /// [`Error::Db`] if a query fails.
    pub fn changes(&mut self, since: u64) -> Result<Changes> {
        let since = i64::try_from(since).unwrap_or(i64::MAX);
        // One read transaction: the cursor matches the rows exactly.
        let tx = self.conn.transaction()?;
        let cursor: i64 = tx.query_row("SELECT version FROM sync_counter", [], |row| row.get(0))?;
        let topics = tx
            .prepare_cached(
                "SELECT name, deleted_at IS NOT NULL, tags FROM topics
                WHERE version > ?1 ORDER BY name",
            )?
            .query_map([since], |row| {
                Ok(TopicChange {
                    name: row.get(0)?,
                    tags: json_column(row, 2)?,
                    deleted: row.get(1)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let sql = format!(
            "SELECT {TODO_COLUMNS}, t.deleted_at IS NOT NULL FROM todos t
            JOIN topics n ON n.id = t.topic_id
            WHERE t.version > ?1 ORDER BY t.version"
        );
        let todos = tx
            .prepare_cached(&sql)?
            .query_map([since], |row| {
                Ok(TodoChange {
                    topic: row.get(8)?,
                    subtopic: row.get(11)?,
                    deleted: row.get(12)?,
                    todo: read_todo(row)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        tx.commit()?;
        Ok(Changes {
            cursor: u64::try_from(cursor).unwrap_or(0),
            topics,
            todos,
        })
    }

    /// `true` if a todo with this id was deleted.
    ///
    /// # Errors
    ///
    /// [`Error::Db`] if the query fails.
    pub fn is_deleted(&self, id: &Id) -> Result<bool> {
        Ok(self
            .conn
            .prepare_cached("SELECT 1 FROM todos WHERE id = ?1 AND deleted_at IS NOT NULL")?
            .exists([&id.0])?)
    }

    /// Copies every todo of an Obsidian vault into the database, in one
    /// transaction. Never writes to the vault.
    ///
    /// Safe to run again: todos whose id is already in the database are
    /// skipped. A task without a `^id` gets one made from its note's path,
    /// line position and text, so it is skipped the next time too. Note
    /// paths become topics the way migration 3 moved the old ones.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] if the vault can't be read, [`Error::Db`] on failure.
    /// Nothing is imported then.
    pub fn import_vault(&mut self, root: &Path) -> Result<Imported> {
        let mut paths = Vec::new();
        find_notes(root, Path::new(""), &mut paths)?;
        paths.sort();
        let mut report = Imported::default();
        let now = now();
        let tx = self.conn.transaction()?;
        for path in paths {
            let full = root.join(&path);
            let src =
                fs::read_to_string(&full).map_err(|source| Error::Io { path: full, source })?;
            let topic = path
                .with_extension("")
                .components()
                .map(|part| part.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            let topic_id = ensure_topic(&tx, &topic, &now)?;
            report.topics += 1;
            for (n, mut todo) in todo_md::parse_note(&src).into_iter().enumerate() {
                if todo.id.0.is_empty() {
                    let seed = format!("{topic}\n{n}\n{}", todo.text);
                    todo.id = Id(Uuid::new_v5(&Uuid::NAMESPACE_OID, seed.as_bytes()).to_string());
                }
                if id_taken(&tx, &todo.id)? {
                    report.skipped += 1;
                } else {
                    insert(&tx, &topic_id, MAIN, &todo, &now)?;
                    report.added += 1;
                }
            }
        }
        split_paths(&tx)?;
        tx.commit()?;
        Ok(report)
    }
}

/// What [`Store::import_vault`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Imported {
    /// Topics read.
    pub topics: usize,
    /// Todos added.
    pub added: usize,
    /// Todos skipped because their id was already in the database.
    pub skipped: usize,
}

/// Runs the migrations this database hasn't run yet.
fn migrate(conn: &mut Connection) -> Result<()> {
    let done: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    let tx = conn.transaction()?;
    for (n, step) in (1_i64..).zip(MIGRATIONS).skip_while(|&(n, _)| n <= done) {
        match step {
            Migration::Sql(sql) => tx.execute_batch(sql)?,
            Migration::Rust(run) => run(&tx)?,
        }
        tx.pragma_update(None, "user_version", n)?;
    }
    tx.commit()?;
    Ok(())
}

/// The todo with this id, unless deleted.
fn get(conn: &Connection, id: &Id) -> Result<Option<Todo>> {
    let sql = format!(
        "SELECT {TODO_COLUMNS} FROM todos t JOIN topics n ON n.id = t.topic_id
        WHERE t.id = ?1 AND t.deleted_at IS NULL"
    );
    Ok(conn
        .prepare_cached(&sql)?
        .query_row([&id.0], read_todo)
        .optional()?)
}

/// `true` if any todo, deleted ones too, has this id.
fn id_taken(tx: &Transaction<'_>, id: &Id) -> Result<bool> {
    Ok(tx
        .prepare_cached("SELECT 1 FROM todos WHERE id = ?1")?
        .exists([&id.0])?)
}

/// The id of the topic with this name, created (or undeleted) if needed.
fn ensure_topic(tx: &Transaction<'_>, name: &str, now: &str) -> Result<String> {
    let found: Option<(String, Option<String>)> = tx
        .query_row(
            "SELECT id, deleted_at FROM topics WHERE name = ?1",
            [name],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    match found {
        Some((id, None)) => Ok(id),
        Some((id, Some(_))) => {
            tx.execute(
                "UPDATE topics SET deleted_at = NULL, moved_to = NULL, updated_at = ?2 WHERE id = ?1",
                params![id, now],
            )?;
            Ok(id)
        }
        None => {
            let id = Uuid::now_v7().to_string();
            tx.execute(
                "INSERT INTO topics (id, name, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)",
                params![id, name, now],
            )?;
            Ok(id)
        }
    }
}

/// Inserts a todo. Its created date, if any, becomes `created_at`.
fn insert(
    tx: &Transaction<'_>,
    topic_id: &str,
    subtopic: &str,
    todo: &Todo,
    now: &str,
) -> Result<()> {
    let created_at = todo.created.map_or_else(|| now.to_owned(), local_midnight);
    tx.execute(
        "INSERT INTO todos (id, topic_id, subtopic, text, status, priority, due, done, tags,
                            pinned, recur, created_at, updated_at)
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            todo.id.0,
            topic_id,
            subtopic,
            todo.text,
            to_sql(todo.status),
            to_sql(todo.priority),
            todo.due,
            todo.done,
            tags_to_sql(&todo.tags),
            todo.pinned,
            recur_to_sql(todo.recur),
            created_at,
            now,
        ],
    )?;
    Ok(())
}

/// Reads the place in [`TODO_COLUMNS`].
fn read_place(row: &Row<'_>) -> rusqlite::Result<Place> {
    Ok(Place {
        topic: row.get(8)?,
        subtopic: row.get(11)?,
    })
}

/// A JSON column, like a list of tags.
fn json_column<T: DeserializeOwned>(row: &Row<'_>, column: usize) -> rusqlite::Result<T> {
    let text: String = row.get(column)?;
    serde_json::from_str(&text).map_err(|e| bad_column(column, e))
}

/// Reads [`TODO_COLUMNS`] into a todo.
fn read_todo(row: &Row<'_>) -> rusqlite::Result<Todo> {
    let created_at: String = row.get(7)?;
    let tags: String = row.get(6)?;
    let recur: Option<String> = row.get(10)?;
    Ok(Todo {
        id: Id(row.get(0)?),
        text: row.get(1)?,
        status: from_sql(row, 2)?,
        priority: from_sql(row, 3)?,
        due: row.get(4)?,
        done: row.get(5)?,
        tags: serde_json::from_str(&tags).map_err(|e| bad_column(6, e))?,
        created: Some(
            DateTime::parse_from_rfc3339(&created_at)
                .map_err(|e| bad_column(7, e))?
                .with_timezone(&Local)
                .date_naive(),
        ),
        pinned: row.get(9)?,
        recur: recur
            .map(|recur| serde_json::from_str(&recur))
            .transpose()
            .map_err(|e| bad_column(10, e))?,
    })
}

/// A recurrence as JSON, like `{"every":2,"unit":"week"}`.
fn recur_to_sql(recur: Option<Recur>) -> Option<String> {
    recur.and_then(|recur| serde_json::to_string(&recur).ok())
}

/// A unit enum as its serde name, like `in_progress`.
fn to_sql(value: impl Serialize) -> String {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(name)) => name,
        _ => String::new(),
    }
}

/// Reverse of [`to_sql`].
fn from_sql<T: DeserializeOwned>(row: &Row<'_>, column: usize) -> rusqlite::Result<T> {
    let name: String = row.get(column)?;
    serde_json::from_value(serde_json::Value::String(name)).map_err(|e| bad_column(column, e))
}

/// Tags as a JSON list.
fn tags_to_sql(tags: &[String]) -> String {
    serde_json::to_string(tags).unwrap_or_else(|_| "[]".to_owned())
}

/// A column that holds something we can't read.
fn bad_column(
    column: usize,
    error: impl std::error::Error + Send + Sync + 'static,
) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(column, rusqlite::types::Type::Text, Box::new(error))
}

/// Now, as stored: RFC 3339 in UTC with milliseconds, so it sorts as text.
fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// Midnight of `date` in the server's time zone, as stored.
fn local_midnight(date: NaiveDate) -> String {
    let local = Local
        .from_local_datetime(&date.and_time(chrono::NaiveTime::MIN))
        .earliest()
        .map_or_else(
            || date.and_time(chrono::NaiveTime::MIN).and_utc(),
            |t| t.with_timezone(&Utc),
        );
    local.to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// The place `input` names: `todo`, `todo/ui`, or an old path like
/// `projects/todo/main` that migration 3 moved. A trailing `.md` is dropped,
/// so the old vault paths still work.
fn resolve(conn: &Connection, input: &str) -> Result<Place> {
    let name = input.trim();
    let name = name.strip_suffix(".md").unwrap_or(name);
    if name.contains('/') {
        let moved: Option<String> = conn
            .prepare_cached("SELECT moved_to FROM topics WHERE name = ?1 AND moved_to IS NOT NULL")?
            .query_row([name], |row| row.get(0))
            .optional()?;
        if let Some(moved) = moved {
            return Ok(Place::parse(&moved, None));
        }
    }
    let place = Place::parse(name, None);
    if [&place.topic, &place.subtopic]
        .into_iter()
        .all(|part| plain(part))
    {
        Ok(place)
    } else {
        Err(Error::BadTopic(input.to_owned()))
    }
}

/// `true` for a topic or subtopic name: not empty, no `/`, not starting
/// with `.`.
fn plain(part: &str) -> bool {
    !part.is_empty()
        && part.trim() == part
        && !part.starts_with('.')
        && !part.contains(['/', '\\', '\n', '\r'])
}

/// `true` for a topic tag: not empty, no space, no leading `#`.
fn good_tag(tag: &str) -> bool {
    !tag.is_empty() && !tag.starts_with('#') && !tag.contains(char::is_whitespace)
}

/// Migration 3, also run after a vault import: every topic named like a
/// path becomes one word plus a tag and a subtopic, and its todos move.
///
/// `tag/topic/sub` gives topic `topic`, tag `tag` (a plural loses its `s`),
/// subtopic `sub`. `tag/topic` gives topic `topic` in `main`, unless that
/// name is already a topic: then the first part is the topic and the second
/// the subtopic (`work/misc` next to `misc` becomes `work/misc`). The old
/// topic is marked deleted, with `moved_to` saying where it went.
fn split_paths(tx: &Transaction<'_>) -> Result<()> {
    let has_columns: bool = tx
        .prepare("SELECT 1 FROM pragma_table_info('topics') WHERE name = 'moved_to'")?
        .exists([])?;
    if !has_columns {
        tx.execute_batch(SUBTOPICS)?;
    }
    let now = now();
    let mut paths: Vec<(String, String)> = tx
        .prepare(
            "SELECT id, name FROM topics
            WHERE deleted_at IS NULL AND name LIKE '%/%'",
        )?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    // Longer paths first: their topics are taken before a two-part path
    // checks for a clash.
    paths.sort_by_key(|(_, name)| (std::cmp::Reverse(name.matches('/').count()), name.clone()));
    let mut taken: HashSet<String> = tx
        .prepare("SELECT name FROM topics WHERE deleted_at IS NULL AND name NOT LIKE '%/%'")?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for (old_id, name) in paths {
        let parts: Vec<&str> = name.split('/').collect();
        let (tag, place) = match parts.as_slice() {
            [tag, topic, sub @ ..] if !sub.is_empty() => (*tag, (*topic, sub.join("-"))),
            [first, second] if taken.contains(*second) => (*first, (*first, (*second).to_owned())),
            [tag, topic] => (*tag, (*topic, MAIN.to_owned())),
            _ => continue,
        };
        let tag = tag
            .strip_suffix('s')
            .filter(|_| tag.len() > 3 && !tag.ends_with("ss"))
            .unwrap_or(tag);
        let (topic, subtopic) = place;
        taken.insert(topic.to_owned());
        let topic_id = ensure_topic(tx, topic, &now)?;
        add_topic_tag(tx, &topic_id, tag)?;
        tx.execute(
            "UPDATE todos SET topic_id = ?2, subtopic = ?3, updated_at = ?4 WHERE topic_id = ?1",
            params![old_id, topic_id, subtopic, now],
        )?;
        tx.execute(
            "UPDATE topics SET deleted_at = ?2, updated_at = ?2, moved_to = ?3 WHERE id = ?1",
            params![old_id, now, format!("{topic}/{subtopic}")],
        )?;
    }
    Ok(())
}

/// Adds `tag` to a topic's tags, if it is missing.
fn add_topic_tag(tx: &Transaction<'_>, topic_id: &str, tag: &str) -> Result<()> {
    let tags: String =
        tx.query_row("SELECT tags FROM topics WHERE id = ?1", [topic_id], |row| {
            row.get(0)
        })?;
    let mut tags: Vec<String> = serde_json::from_str(&tags).unwrap_or_default();
    if !tags.iter().any(|t| t == tag) {
        tags.push(tag.to_owned());
        tx.execute(
            "UPDATE topics SET tags = ?2 WHERE id = ?1",
            params![topic_id, tags_to_sql(&tags)],
        )?;
    }
    Ok(())
}

/// Collects `.md` files under `root/dir` as paths relative to `root`.
/// Skips hidden entries (`.obsidian`, `.trash`) and symlinks.
fn find_notes(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    let full = root.join(dir);
    let io_err = |source| Error::Io {
        path: full.clone(),
        source,
    };
    for entry in fs::read_dir(&full).map_err(io_err)? {
        let entry = entry.map_err(io_err)?;
        let name = entry.file_name();
        if name.to_string_lossy().starts_with('.') {
            continue;
        }
        let path = dir.join(&name);
        let kind = entry.file_type().map_err(io_err)?;
        if kind.is_dir() {
            find_notes(root, &path, out)?;
        } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "md") {
            out.push(path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use todo_core::{Priority, Unit};

    use super::*;

    /// Shorthand for ids.
    fn id(s: &str) -> Id {
        Id(s.to_owned())
    }

    /// "Today" in these tests.
    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 10, 25).unwrap_or_default()
    }

    /// An empty store.
    fn store() -> Store {
        Store::open_in_memory().expect("store")
    }

    /// Every topic's name.
    fn names(store: &Store) -> Vec<String> {
        store
            .topics()
            .expect("topics")
            .into_iter()
            .map(|topic| topic.name)
            .collect()
    }

    /// A database that ran the first `n` migrations, with `sql` run after.
    fn at_version(n: usize, sql: &str) -> Result<Connection> {
        let conn = Connection::open_in_memory()?;
        for step in &MIGRATIONS[..n] {
            if let Migration::Sql(step) = step {
                conn.execute_batch(step)?;
            }
        }
        conn.pragma_update(None, "user_version", i64::try_from(n).unwrap_or_default())?;
        conn.execute_batch(sql)?;
        Ok(conn)
    }

    #[test]
    fn a_database_from_before_topics_keeps_its_notes() -> Result<()> {
        let conn = at_version(
            1,
            "INSERT INTO notes (id, name, created_at, updated_at) VALUES ('n', 'home', 'x', 'x');
            INSERT INTO todos (id, note_id, text, status, priority, created_at, updated_at)
            VALUES ('a', 'n', 'water plants', 'todo', 'normal', '2026-10-25T00:00:00Z', 'x');",
        )?;
        let mut store = Store::setup(conn)?;
        assert_eq!(names(&store), ["home"]);
        assert_eq!(store.todos_by_topic(Some("home"))?.len(), 1);
        let before = store.changes(0)?.cursor;
        store.add_to("home", Todo::new(id("b"), "repot", today()))?;
        assert_eq!(
            store.changes(before)?.todos.len(),
            1,
            "the sync counter still runs"
        );
        Ok(())
    }

    /// A temp vault holding `files` as (path, content).
    fn vault(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("temp dir");
        for (path, content) in files {
            let path = dir.path().join(path);
            fs::create_dir_all(path.parent().expect("has a parent")).expect("mkdir");
            fs::write(path, content).expect("write");
        }
        dir
    }

    #[test]
    fn add_gives_a_uuid_and_round_trips_every_field() -> Result<()> {
        let mut store = store();
        let mut todo = Todo::new(Id(String::new()), "buy milk", today());
        todo.priority = Priority::High;
        todo.due = NaiveDate::from_ymd_opt(2026, 10, 30);
        todo.tags = vec!["errand".into(), "dev/rust".into()];
        let saved = store.add_to("todo", todo.clone())?;
        assert!(Uuid::parse_str(&saved.id.0).is_ok(), "{}", saved.id.0);
        todo.id = saved.id.clone();
        assert_eq!(saved, todo);
        assert_eq!(store.get(&saved.id)?, Some(todo));
        assert_eq!(names(&store), ["todo"]);
        Ok(())
    }

    #[test]
    fn topics_are_created_on_first_todo_and_listed_in_order() -> Result<()> {
        let mut store = store();
        store.add_to("dev/ui", Todo::new(id("b"), "b", today()))?;
        store.add_to("a.md", Todo::new(id("a"), "a", today()))?;
        store.add_to("dev", Todo::new(id("c"), "c", today()))?;
        assert_eq!(
            store.topics()?,
            [
                TopicInfo {
                    name: "a".into(),
                    tags: vec![],
                    subtopics: vec![MAIN.into()],
                },
                TopicInfo {
                    name: "dev".into(),
                    tags: vec![],
                    subtopics: vec![MAIN.into(), "ui".into()],
                },
            ]
        );
        let listed: Vec<(String, String)> = store
            .todos_by_topic(None)?
            .into_iter()
            .map(|(place, todo)| (place.to_string(), todo.id.0))
            .collect();
        assert_eq!(
            listed,
            [
                ("a/main".into(), "a".into()),
                ("dev/ui".into(), "b".into()),
                ("dev/main".into(), "c".into()),
            ]
        );
        assert_eq!(store.todos_by_topic(Some("a.md"))?.len(), 1);
        assert_eq!(
            store.todos_by_topic(Some("dev"))?.len(),
            2,
            "every subtopic"
        );
        assert_eq!(store.todos_by_topic(Some("dev/ui"))?.len(), 1);
        assert_eq!(store.todos_by_topic(Some("x/y/z"))?.len(), 0);
        Ok(())
    }

    #[test]
    fn a_todo_moves_to_another_topic_or_subtopic() -> Result<()> {
        let mut store = store();
        store.add_to("todo", Todo::new(id("a"), "a", today()))?;
        let start = store.changes(0)?.cursor;
        assert_eq!(store.move_to(&id("a"), "todo/ui")?.to_string(), "todo/ui");
        assert_eq!(store.move_to(&id("a"), "house")?.to_string(), "house/main");
        assert_eq!(
            store.place_of(&id("a"))?.map(|p| p.to_string()),
            Some("house/main".into())
        );
        let moved = store.changes(start)?;
        assert_eq!(
            (
                moved.todos[0].topic.as_str(),
                moved.todos[0].subtopic.as_str()
            ),
            ("house", MAIN)
        );
        // Moving to where it is changes nothing.
        let cursor = moved.cursor;
        store.move_to(&id("a"), "house/main")?;
        assert_eq!(store.changes(cursor)?.todos, []);
        assert!(matches!(
            store.move_to(&id("zzz"), "house"),
            Err(Error::NotFound(_))
        ));
        assert!(matches!(
            store.move_to(&id("a"), "a/b/c"),
            Err(Error::BadTopic(_))
        ));
        Ok(())
    }

    #[test]
    fn a_topic_gets_tags_and_a_new_name() -> Result<()> {
        let mut store = store();
        store.add_to("todo/ui", Todo::new(id("a"), "a", today()))?;
        store.add_to("dev", Todo::new(id("b"), "b", today()))?;
        let tags = vec!["project".to_owned(), "perso".to_owned()];
        let saved = store.update_topic("todo", Some(&tags), None)?;
        assert_eq!(saved.tags, tags);
        let start = store.changes(0)?.cursor;

        // Renaming moves the todos and tells clients the old name is gone.
        let saved = store.update_topic("todo", None, Some("tasks"))?;
        assert_eq!(
            (saved.name.as_str(), saved.tags.clone()),
            ("tasks", tags.clone())
        );
        let changes = store.changes(start)?;
        assert!(changes.topics.iter().any(|t| t.name == "todo" && t.deleted));
        assert_eq!(changes.todos[0].topic, "tasks");
        assert_eq!(changes.todos[0].subtopic, "ui", "subtopics stay");
        store.add_to("tasks", Todo::new(id("c"), "c", today()))?;
        assert_eq!(names(&store), ["dev", "tasks"]);

        // Renaming onto a topic merges them.
        store.update_topic("tasks", None, Some("dev"))?;
        assert_eq!(names(&store), ["dev"]);
        assert_eq!(store.topics()?[0].tags, tags);
        assert_eq!(store.todos_by_topic(Some("dev"))?.len(), 3);
        // And the old name can come back as a topic of its own.
        store.add_to("tasks", Todo::new(id("d"), "d", today()))?;
        assert_eq!(names(&store), ["dev", "tasks"]);

        assert!(matches!(
            store.update_topic("nope", None, None),
            Err(Error::NoTopic(_))
        ));
        let bad = vec!["two words".to_owned()];
        assert!(matches!(
            store.update_topic("dev", Some(&bad), None),
            Err(Error::BadTag(_))
        ));
        assert!(matches!(
            store.update_topic("dev", None, Some("a/b")),
            Err(Error::BadTopic(_))
        ));
        Ok(())
    }

    #[test]
    fn path_topics_become_topics_with_tags_and_subtopics() -> Result<()> {
        let names = [
            "projects/todo/main",
            "projects/todo/tui",
            "work/4894_srw",
            "work/misc",
            "games/dofus/how_to_make_money",
            "dev/nix",
            "misc",
        ];
        let sql = names
            .iter()
            .enumerate()
            .map(|(n, name)| {
                format!(
                    "INSERT INTO topics (id, name, created_at, updated_at)
                    VALUES ('t{n}', '{name}', 'x', 'x');
                    INSERT INTO todos (id, topic_id, text, status, priority, created_at, updated_at)
                    VALUES ('a{n}', 't{n}', 'in {name}', 'todo', 'normal', '2026-10-25T00:00:00Z', 'x');"
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let mut store = Store::setup(at_version(2, &sql)?)?;
        let topics: Vec<(String, Vec<String>, Vec<String>)> = store
            .topics()?
            .into_iter()
            .map(|t| (t.name, t.tags, t.subtopics))
            .collect();
        let s = |v: &[&str]| v.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            topics,
            [
                ("4894_srw".into(), s(&["work"]), s(&["main"])),
                ("dofus".into(), s(&["game"]), s(&["how_to_make_money"])),
                ("misc".into(), s(&[]), s(&["main"])),
                ("nix".into(), s(&["dev"]), s(&["main"])),
                ("todo".into(), s(&["project"]), s(&["main", "tui"])),
                ("work".into(), s(&["work"]), s(&["misc"])),
            ]
        );
        let place = |store: &Store, id_: &str| {
            store
                .place_of(&id(id_))
                .ok()
                .flatten()
                .map(|p| p.to_string())
        };
        assert_eq!(place(&store, "a0"), Some("todo/main".into()));
        assert_eq!(place(&store, "a3"), Some("work/misc".into()));
        // An old path still finds its new place.
        store.add_to("projects/todo/tui", Todo::new(id("b"), "b", today()))?;
        assert_eq!(place(&store, "b"), Some("todo/tui".into()));
        assert_eq!(store.todos_by_topic(Some("projects/todo/main"))?.len(), 1);
        // Clients learn the old topics are gone and the todos moved.
        let changes = store.changes(0)?;
        assert!(
            changes
                .topics
                .iter()
                .any(|t| t.name == "projects/todo/main" && t.deleted)
        );
        assert!(
            changes
                .topics
                .iter()
                .any(|t| t.name == "todo" && t.tags == ["project"])
        );
        assert!(changes.todos.iter().all(|c| !c.topic.contains('/')));
        Ok(())
    }

    #[test]
    fn bad_topic_names_and_taken_ids_are_refused() -> Result<()> {
        let mut store = store();
        for topic in [
            "../out",
            "/tmp/out",
            ".obsidian/x",
            "a//b",
            "a/b/c",
            " ",
            "a/.b",
            "a\\b",
        ] {
            assert!(
                matches!(
                    store.add_to(topic, Todo::new(id("x"), "x", today())),
                    Err(Error::BadTopic(_))
                ),
                "{topic}"
            );
        }
        store.add_to("todo", Todo::new(id("a"), "a", today()))?;
        store.remove(&id("a"))?;
        // Even a deleted todo keeps its id.
        assert!(matches!(
            store.add_to("todo", Todo::new(id("a"), "again", today())),
            Err(Error::DuplicateId(_))
        ));
        Ok(())
    }

    #[test]
    fn update_changes_fields_but_not_the_id() -> Result<()> {
        let mut store = store();
        store.add_to("todo", Todo::new(id("a"), "a", today()))?;
        let saved = store.update(&id("a"), |t| {
            t.complete(today());
            t.id = id("other");
        })?;
        assert_eq!(saved.id, id("a"));
        assert_eq!(saved.status, Status::Done);
        assert_eq!(store.get(&id("a"))?, Some(saved));
        assert!(matches!(
            store.update(&id("zzz"), |_| {}),
            Err(Error::NotFound(_))
        ));
        Ok(())
    }

    #[test]
    fn pinned_and_recur_are_saved() -> Result<()> {
        let mut store = store();
        let mut todo = Todo::new(id("a"), "a", today());
        todo.pinned = true;
        todo.recur = Some(Recur {
            every: 2,
            unit: Unit::Month,
        });
        assert_eq!(store.add_to("todo", todo.clone())?, todo);
        let saved = store.update(&id("a"), |t| {
            t.pinned = false;
            t.recur = None;
        })?;
        assert_eq!((saved.pinned, saved.recur), (false, None));
        assert_eq!(store.get(&id("a"))?, Some(saved));
        Ok(())
    }

    #[test]
    fn editing_a_recurring_todo_keeps_it_recurring() -> Result<()> {
        let mut store = store();
        let todo = store.add_to("gym", Todo::new(id("g1"), "gym", today()))?;
        let weekly = Some(Recur {
            every: 1,
            unit: Unit::Week,
        });
        let saved = store.update(&todo.id, |t| t.recur = weekly)?;
        assert_eq!(saved.recur, weekly);
        let renamed = store.update(&todo.id, |t| "swim".clone_into(&mut t.text))?;
        assert_eq!(renamed.recur, weekly);
        assert_eq!(store.get(&todo.id)?.and_then(|t| t.recur), weekly);
        Ok(())
    }

    #[test]
    fn completing_a_recurring_todo_adds_the_next_one_once() -> Result<()> {
        let mut store = store();
        let mut todo = Todo::new(id("a"), "water plants", today());
        todo.due = NaiveDate::from_ymd_opt(2026, 10, 20);
        todo.recur = Some(Recur {
            every: 1,
            unit: Unit::Week,
        });
        store.add_to("home", todo)?;
        let done = store.update(&id("a"), |t| t.complete(today()))?;
        assert_eq!((done.status, done.recur), (Status::Done, None));
        // Completing again, or reopening and completing, adds nothing more.
        store.update(&id("a"), |t| t.complete(today()))?;
        store.update(&id("a"), Todo::reopen)?;
        store.update(&id("a"), |t| t.complete(today()))?;
        let todos = store.todos_by_topic(Some("home"))?;
        assert_eq!(todos.len(), 2);
        let next = &todos[1].1;
        assert_eq!(next.text, "water plants");
        assert_eq!(next.status, Status::Todo);
        assert_eq!(next.due, NaiveDate::from_ymd_opt(2026, 10, 27));
        assert!(next.recur.is_some());
        Ok(())
    }

    #[test]
    fn remove_hides_the_todo_but_keeps_the_row() -> Result<()> {
        let mut store = store();
        store.add_to("todo", Todo::new(id("a"), "a", today()))?;
        assert_eq!(store.remove(&id("a"))?.text, "a");
        assert_eq!(store.get(&id("a"))?, None);
        assert_eq!(store.todos_by_topic(None)?, Vec::new());
        assert!(matches!(store.remove(&id("a")), Err(Error::NotFound(_))));
        let rows: i64 = store.conn.query_row(
            "SELECT count(*) FROM todos WHERE deleted_at IS NOT NULL",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(rows, 1);
        Ok(())
    }

    #[test]
    fn changes_since_a_cursor() -> Result<()> {
        let mut store = store();
        store.add_to("todo", Todo::new(id("a"), "a", today()))?;
        store.add_to("b", Todo::new(id("b"), "b", today()))?;
        let all = store.changes(0)?;
        assert_eq!(all.topics.len(), 2);
        let ids: Vec<&str> = all.todos.iter().map(|c| c.todo.id.0.as_str()).collect();
        assert_eq!(ids, ["a", "b"]);
        assert_eq!(store.changes(all.cursor)?.todos, []);

        store.update(&id("a"), |t| t.text = "a2".into())?;
        store.remove(&id("b"))?;
        // A no-op change bumps nothing.
        store.update(&id("a"), |_| {})?;
        let next = store.changes(all.cursor)?;
        assert!(next.cursor > all.cursor);
        assert_eq!(next.topics, []);
        let changed: Vec<(&str, &str, bool)> = next
            .todos
            .iter()
            .map(|c| (c.todo.id.0.as_str(), c.todo.text.as_str(), c.deleted))
            .collect();
        assert_eq!(changed, [("a", "a2", false), ("b", "b", true)]);
        assert_eq!(next.todos[1].topic, "b");
        assert!(store.is_deleted(&id("b"))?);
        assert!(!store.is_deleted(&id("a"))?);
        assert_eq!(store.changes(next.cursor)?.todos, []);
        Ok(())
    }

    #[test]
    fn reopening_the_file_keeps_everything() -> Result<()> {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("state/todo.db");
        let todo = Store::open(&path)?.add_to("todo", Todo::new(id("a"), "a", today()))?;
        assert_eq!(Store::open(&path)?.get(&id("a"))?, Some(todo));
        Ok(())
    }

    #[test]
    fn import_copies_the_vault_once() -> Result<()> {
        let dir = vault(&[
            (
                "todo.md",
                "# Todo\n- [ ] a 📅 2026-10-30 #dev ^aaaaaa\n- [x] b ✅ 2026-10-20 ^bbbbbb\n",
            ),
            (
                "projects/dev.md",
                "- [/] c ⏫ ➕ 2026-10-01 ^cccccc\n- [ ] no id\n",
            ),
            ("empty.md", "Just text.\n"),
            (".obsidian/x.md", "- [ ] hidden ^hidden\n"),
        ]);
        let mut store = store();
        let first = store.import_vault(dir.path())?;
        assert_eq!(
            first,
            Imported {
                topics: 3,
                added: 4,
                skipped: 0
            }
        );
        assert_eq!(names(&store), ["dev", "empty", "todo"]);
        assert_eq!(store.topics()?[0].tags, ["project"]);
        let a = store.get(&id("aaaaaa"))?.expect("a");
        assert_eq!(a.due, NaiveDate::from_ymd_opt(2026, 10, 30));
        assert_eq!(a.tags, ["dev"]);
        let b = store.get(&id("bbbbbb"))?.expect("b");
        assert_eq!(b.done, NaiveDate::from_ymd_opt(2026, 10, 20));
        let c = store.get(&id("cccccc"))?.expect("c");
        assert_eq!(c.status, Status::InProgress);
        assert_eq!(c.created, NaiveDate::from_ymd_opt(2026, 10, 1));

        let again = store.import_vault(dir.path())?;
        assert_eq!(
            again,
            Imported {
                topics: 3,
                added: 0,
                skipped: 4
            }
        );
        assert_eq!(store.todos_by_topic(None)?.len(), 4);
        Ok(())
    }
}
