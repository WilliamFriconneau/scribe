// SPDX-License-Identifier: AGPL-3.0-only
//! Tables of the bots module, versioned on their own.
//!
//! They live in the account database, next to the cards, and the journal ignores
//! them. A space has no table of its own (spaces are a projection of the journal),
//! so a bot is keyed by `(account, space)` like a card board, and the link to a
//! live space is checked by the code that creates the bot, not by a foreign key.
//!
//! Every row of a bot points at its bot with a foreign key that restricts
//! deletion: a bot with history is retired (`retired_at`), never deleted.
//!
//! [`migrate_up`] is idempotent. [`migrate_down`] is its inverse and destroys
//! all bot data; the rest of the database is left untouched.

use rusqlite::{params, Connection, OptionalExtension};

use crate::error::Result;

/// Version written by [`migrate_up`].
/// Version 6 is the autonomy engine (tables only); version 7 adds the settings columns of the organisation;
/// version 8 adds the start and due dates of tickets.
pub const SCHEMA_VERSION: i64 = 8;

const UP: &str = r#"
CREATE TABLE IF NOT EXISTS bots_schema_version (version INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS bots (
    account TEXT NOT NULL,
    space TEXT NOT NULL CHECK (length(trim(space)) > 0),
    instructions TEXT NOT NULL DEFAULT '',
    inherits INTEGER NOT NULL DEFAULT 1 CHECK (inherits IN (0, 1)),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    retired_at INTEGER,
    PRIMARY KEY (account, space)
);
CREATE TABLE IF NOT EXISTS bot_runs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    account TEXT NOT NULL,
    space TEXT NOT NULL,
    parent_run_id INTEGER REFERENCES bot_runs (id) ON DELETE RESTRICT,
    state TEXT NOT NULL DEFAULT 'queued'
        CHECK (state IN ('queued', 'running', 'succeeded', 'failed', 'cancelled')),
    provider TEXT NOT NULL CHECK (length(provider) > 0),
    model TEXT,
    input_tokens INTEGER CHECK (input_tokens IS NULL OR input_tokens >= 0),
    output_tokens INTEGER CHECK (output_tokens IS NULL OR output_tokens >= 0),
    error TEXT,
    created_at INTEGER NOT NULL,
    started_at INTEGER,
    finished_at INTEGER,
    CHECK (finished_at IS NULL OR started_at IS NULL OR finished_at >= started_at),
    FOREIGN KEY (account, space) REFERENCES bots (account, space) ON DELETE RESTRICT
);
CREATE INDEX IF NOT EXISTS bot_runs_by_bot ON bot_runs (account, space, id);
CREATE TABLE IF NOT EXISTS bot_messages (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    account TEXT NOT NULL,
    space TEXT NOT NULL,
    run_id INTEGER REFERENCES bot_runs (id) ON DELETE RESTRICT,
    role TEXT NOT NULL CHECK (role IN ('user', 'assistant', 'system', 'tool')),
    content TEXT NOT NULL,
    events TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(events)),
    created_at INTEGER NOT NULL,
    FOREIGN KEY (account, space) REFERENCES bots (account, space) ON DELETE RESTRICT
);
CREATE INDEX IF NOT EXISTS bot_messages_by_bot ON bot_messages (account, space, id);
CREATE TABLE IF NOT EXISTS bot_settings (
    account TEXT NOT NULL,
    space TEXT NOT NULL,
    provider TEXT CHECK (provider IS NULL OR length(provider) > 0),
    model TEXT,
    effort TEXT,
    mode TEXT CHECK (mode IS NULL OR mode IN ('plan', 'exec', 'hybrid')),
    roles TEXT CHECK (roles IS NULL OR json_valid(roles)),
    tool_ceiling TEXT CHECK (tool_ceiling IS NULL OR json_valid(tool_ceiling)),
    context_tokens INTEGER CHECK (context_tokens IS NULL OR context_tokens > 0),
    budget_tokens INTEGER CHECK (budget_tokens IS NULL OR budget_tokens >= 0),
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (account, space),
    FOREIGN KEY (account, space) REFERENCES bots (account, space) ON DELETE RESTRICT
);
CREATE TABLE IF NOT EXISTS bot_audit (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    account TEXT NOT NULL,
    space TEXT NOT NULL,
    run_id INTEGER REFERENCES bot_runs (id) ON DELETE RESTRICT,
    kind TEXT NOT NULL CHECK (length(kind) > 0),
    subject TEXT NOT NULL DEFAULT '',
    detail TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(detail)),
    created_at INTEGER NOT NULL,
    FOREIGN KEY (account, space) REFERENCES bots (account, space) ON DELETE RESTRICT
);
CREATE INDEX IF NOT EXISTS bot_audit_by_bot ON bot_audit (account, space, id);
-- A settling widget action is recorded once: the unique index makes a replay fail atomically.
CREATE UNIQUE INDEX IF NOT EXISTS bot_audit_widget_settled
    ON bot_audit (account, space, subject) WHERE kind = 'widget_settled';
-- Native tickets (#216) are the cards, seen through the bots module. This table only adds what a
-- card has no column for: the version of optimistic concurrency, the hold that tells `waiting` and
-- `needs_you` apart from a plain card, the open question, the parent ticket and the tickets waited
-- on. A card with no row here is a ticket at version 0 (see `tickets.rs`); the `cards` table is
-- untouched, so the card views and the previous version of the server keep working.
CREATE TABLE IF NOT EXISTS ticket_meta (
    card_id TEXT PRIMARY KEY,
    account TEXT NOT NULL,
    version INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1),
    hold TEXT CHECK (hold IS NULL OR hold IN ('waiting', 'needs_you')),
    question TEXT,
    parent_id TEXT,
    waits_on TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(waits_on)),
    start_date TEXT CHECK (start_date IS NULL OR length(start_date) = 10),
    due_date TEXT CHECK (due_date IS NULL OR length(due_date) = 10),
    created_by TEXT
);
CREATE INDEX IF NOT EXISTS ticket_meta_by_parent ON ticket_meta (account, parent_id);
-- Provider registry (#264). One row per configured agent program of an account. `credential_ref`
-- is a path relative to a provider home owned by the server user; it is never a secret value.
CREATE TABLE IF NOT EXISTS bot_providers (
    account TEXT NOT NULL,
    id TEXT NOT NULL CHECK (length(id) BETWEEN 1 AND 40),
    kind TEXT NOT NULL CHECK (length(kind) > 0),
    label TEXT NOT NULL DEFAULT '',
    executable TEXT,
    version_policy TEXT NOT NULL DEFAULT 'warn' CHECK (length(version_policy) > 0),
    version_pin TEXT,
    credential_ref TEXT CHECK (credential_ref IS NULL OR length(credential_ref) <= 200),
    default_model TEXT,
    effort TEXT,
    budget_usd REAL CHECK (budget_usd IS NULL OR budget_usd >= 0),
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    options TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(options)),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (account, id)
);
CREATE VIRTUAL TABLE IF NOT EXISTS bot_messages_fts USING fts5(
    content,
    content = 'bot_messages',
    content_rowid = 'id',
    tokenize = 'unicode61 remove_diacritics 2'
);
CREATE TRIGGER IF NOT EXISTS bot_messages_fts_insert AFTER INSERT ON bot_messages BEGIN
    INSERT INTO bot_messages_fts (rowid, content) VALUES (new.id, new.content);
END;
CREATE TRIGGER IF NOT EXISTS bot_messages_fts_delete AFTER DELETE ON bot_messages BEGIN
    INSERT INTO bot_messages_fts (bot_messages_fts, rowid, content)
        VALUES ('delete', old.id, old.content);
END;
CREATE TRIGGER IF NOT EXISTS bot_messages_fts_update AFTER UPDATE OF content ON bot_messages BEGIN
    INSERT INTO bot_messages_fts (bot_messages_fts, rowid, content)
        VALUES ('delete', old.id, old.content);
    INSERT INTO bot_messages_fts (rowid, content) VALUES (new.id, new.content);
END;
"#;

const DOWN: &str = r#"
DROP TRIGGER IF EXISTS bot_messages_fts_update;
DROP TRIGGER IF EXISTS bot_messages_fts_delete;
DROP TRIGGER IF EXISTS bot_messages_fts_insert;
DROP TABLE IF EXISTS bot_messages_fts;
DROP TABLE IF EXISTS bot_providers;
DROP TABLE IF EXISTS ticket_meta;
DROP TABLE IF EXISTS bot_audit;
DROP TABLE IF EXISTS bot_settings;
DROP TABLE IF EXISTS bot_messages;
DROP TABLE IF EXISTS bot_runs;
DROP TABLE IF EXISTS bots;
DROP TABLE IF EXISTS bots_schema_version;
"#;

/// Create the bot tables, or leave them as they are. Safe to call on every open.
pub fn migrate_up(conn: &Connection) -> Result<()> {
    // Already installed: no write lock, so a normal open stays a read.
    if version(conn)? == Some(SCHEMA_VERSION) {
        return Ok(());
    }
    conn.execute_batch("BEGIN IMMEDIATE")?;
    let outcome = (|| -> Result<()> {
        conn.execute_batch(UP)?;
        conn.execute_batch(super::mcp::UP)?;
        conn.execute_batch(super::autonomy::UP)?;
        // One function per version: each step is additive and idempotent.
        migrate_v7_settings_columns(conn)?;
        migrate_v8_ticket_dates(conn)?;
        let version: Option<i64> = conn
            .query_row("SELECT version FROM bots_schema_version LIMIT 1", [], |row| row.get(0))
            .optional()?;
        match version {
            None => {
                conn.execute(
                    "INSERT INTO bots_schema_version (version) VALUES (?1)",
                    params![SCHEMA_VERSION],
                )?;
            }
            // Versions 2 to 6 only add tables (`bot_audit`, `ticket_meta`, the MCP registry, `bot_providers`, the autonomy engine), created above.
            Some(found) if found < SCHEMA_VERSION => {
                conn.execute("UPDATE bots_schema_version SET version = ?1", params![SCHEMA_VERSION])?;
            }
            Some(_) => {}
        }
        Ok(())
    })();
    finish(conn, outcome)
}

/// Version 7 adds three columns to `bot_settings`:
///
/// - `mode`: the explicit mode of the bot (`plan`, `exec`, `hybrid`; unset means the default of
///   its place in the tree).
/// - `roles`: JSON array of the permanent roles worn by the folder (unset: inherited from the
///   nearest ancestor that sets it; an empty array: none).
/// - `tool_ceiling`: JSON array of the tools a bot of a role folder may be granted at most.
///
/// All three are nullable with no default, so existing rows keep their meaning and a binary of
/// version 5 or 6 can still read and write the table. Additive and idempotent.
const V7_COLUMNS: [(&str, &str); 3] = [
    ("mode", "mode TEXT CHECK (mode IS NULL OR mode IN ('plan', 'exec', 'hybrid'))"),
    ("roles", "roles TEXT CHECK (roles IS NULL OR json_valid(roles))"),
    ("tool_ceiling", "tool_ceiling TEXT CHECK (tool_ceiling IS NULL OR json_valid(tool_ceiling))"),
];

fn has_column(conn: &Connection, table: &str, column: &str) -> Result<bool> {
    let present: i64 =
        conn.query_row("SELECT count(*) FROM pragma_table_info(?1) WHERE name = ?2", params![table, column], |row| row.get(0))?;
    Ok(present > 0)
}

fn migrate_v7_settings_columns(conn: &Connection) -> Result<()> {
    for (name, ddl) in V7_COLUMNS {
        if !has_column(conn, "bot_settings", name)? {
            conn.execute_batch(&format!("ALTER TABLE bot_settings ADD COLUMN {ddl}"))?;
        }
    }
    Ok(())
}

/// Version 8 adds two nullable columns to `ticket_meta`: the optional period of a ticket
/// (`start_date`, `due_date`, each `YYYY-MM-DD`). Existing rows keep NULL and a binary of version 7
/// still reads and writes the table. Additive and idempotent.
const V8_COLUMNS: [(&str, &str); 2] = [
    ("start_date", "start_date TEXT CHECK (start_date IS NULL OR length(start_date) = 10)"),
    ("due_date", "due_date TEXT CHECK (due_date IS NULL OR length(due_date) = 10)"),
];

fn migrate_v8_ticket_dates(conn: &Connection) -> Result<()> {
    for (name, ddl) in V8_COLUMNS {
        if !has_column(conn, "ticket_meta", name)? {
            conn.execute_batch(&format!("ALTER TABLE ticket_meta ADD COLUMN {ddl}"))?;
        }
    }
    Ok(())
}

/// Undo version 7 only: drops the three columns it added and sets the version back to 6. The data
/// of the other columns and tables is untouched. Idempotent.
pub fn migrate_down_v7(conn: &Connection) -> Result<()> {
    conn.execute_batch("BEGIN IMMEDIATE")?;
    let outcome = (|| -> Result<()> {
        for (name, _) in V7_COLUMNS {
            if has_column(conn, "bot_settings", name)? {
                conn.execute_batch(&format!("ALTER TABLE bot_settings DROP COLUMN {name}"))?;
            }
        }
        if version(conn)? == Some(7) {
            conn.execute("UPDATE bots_schema_version SET version = 6", [])?;
        }
        Ok(())
    })();
    finish(conn, outcome)
}

/// Remove every bot table, trigger and index. Destroys all bot data and nothing else.
pub fn migrate_down(conn: &Connection) -> Result<()> {
    conn.execute_batch("BEGIN IMMEDIATE")?;
    let outcome = conn
        .execute_batch(super::autonomy::DOWN)
        .and_then(|()| conn.execute_batch(super::mcp::DOWN))
        .and_then(|()| conn.execute_batch(DOWN))
        .map_err(Into::into);
    finish(conn, outcome)
}

/// Version of the bot tables, or `None` when they are not installed.
pub fn version(conn: &Connection) -> Result<Option<i64>> {
    let present: i64 = conn.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'bots_schema_version'",
        [],
        |row| row.get(0),
    )?;
    if present == 0 {
        return Ok(None);
    }
    Ok(conn
        .query_row("SELECT version FROM bots_schema_version LIMIT 1", [], |row| row.get(0))
        .optional()?)
}

fn finish(conn: &Connection, outcome: Result<()>) -> Result<()> {
    match outcome {
        Ok(()) => conn.execute_batch("COMMIT").map_err(Into::into),
        Err(error) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::ErrorCode;

    fn db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migrate_up(&conn).unwrap();
        conn
    }

    fn bot(conn: &Connection, space: &str) {
        conn.execute(
            "INSERT INTO bots (account, space, created_at, updated_at) VALUES ('a', ?1, 1, 1)",
            params![space],
        )
        .unwrap();
    }

    fn constraint(result: rusqlite::Result<usize>) -> bool {
        matches!(
            result,
            Err(rusqlite::Error::SqliteFailure(error, _)) if error.code == ErrorCode::ConstraintViolation
        )
    }

    fn tables(conn: &Connection) -> Vec<String> {
        let mut statement = conn
            .prepare("SELECT name FROM sqlite_master WHERE name NOT LIKE 'sqlite_%' ORDER BY name")
            .unwrap();
        let rows = statement.query_map([], |row| row.get::<_, String>(0)).unwrap();
        rows.map(|row| row.unwrap()).collect()
    }

    /// The version-5 shape of the table, as a database at the previous version has it.
    const V5_SETTINGS: &str = "CREATE TABLE bot_settings (account TEXT NOT NULL, space TEXT NOT NULL, provider TEXT CHECK (provider IS NULL OR length(provider) > 0),
        model TEXT, effort TEXT, context_tokens INTEGER, budget_tokens INTEGER, updated_at INTEGER NOT NULL, PRIMARY KEY (account, space));";

    #[test]
    fn version_seven_adds_the_columns_to_a_database_at_the_previous_version_and_keeps_its_rows() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE bots_schema_version (version INTEGER NOT NULL); INSERT INTO bots_schema_version VALUES (5);").unwrap();
        conn.execute_batch(V5_SETTINGS).unwrap();
        conn.execute_batch(
            "INSERT INTO bot_settings VALUES ('a', 's1', 'pi-go', 'm1', 'low', 100, 200, 11);
             INSERT INTO bot_settings VALUES ('a', 's2', NULL, NULL, NULL, NULL, NULL, 12);",
        )
        .unwrap();
        migrate_up(&conn).unwrap();
        assert_eq!(version(&conn).unwrap(), Some(SCHEMA_VERSION));
        for column in ["mode", "roles", "tool_ceiling"] {
            assert!(has_column(&conn, "bot_settings", column).unwrap(), "{column}");
        }
        // The rows are intact and the new columns are unset (NULL).
        let rows: Vec<(String, Option<String>, Option<String>, Option<i64>, i64, Option<String>, Option<String>, Option<String>)> = conn
            .prepare("SELECT space, provider, model, context_tokens, updated_at, mode, roles, tool_ceiling FROM bot_settings ORDER BY space")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(rows[0], ("s1".into(), Some("pi-go".into()), Some("m1".into()), Some(100), 11, None, None, None));
        assert_eq!(rows[1], ("s2".into(), None, None, None, 12, None, None, None));
        // The previous binary still reads and writes the table with its own statements.
        conn.execute("INSERT INTO bot_settings (account, space, provider, updated_at) VALUES ('a', 's3', 'demo', 13)", []).unwrap();
        conn.execute("UPDATE bot_settings SET provider = NULL, model = NULL, effort = NULL WHERE space = 's1'", []).unwrap();
        let old: i64 = conn.query_row("SELECT count(*) FROM (SELECT space, provider, model, effort, context_tokens, budget_tokens, updated_at FROM bot_settings)", [], |r| r.get(0)).unwrap();
        assert_eq!(old, 3);
        // A second run changes nothing, and a binary of version 5 opening it only re-runs its own
        // idempotent statements, whatever version number it finds.
        migrate_up(&conn).unwrap();
        conn.execute_batch(UP).unwrap();
        assert_eq!(version(&conn).unwrap(), Some(SCHEMA_VERSION));
        // New values are checked.
        conn.execute("UPDATE bot_settings SET mode = 'plan', roles = '[\"dev\"]' WHERE space = 's2'", []).unwrap();
        assert!(constraint(conn.execute("UPDATE bot_settings SET mode = 'boss'", [])));
        assert!(constraint(conn.execute("UPDATE bot_settings SET roles = 'not json'", [])));
    }

    #[test]
    fn rolling_back_version_seven_removes_only_its_columns() {
        let conn = db();
        // The rollback of version 7 is the one of a database that stopped at version 7.
        conn.execute("UPDATE bots_schema_version SET version = 7", []).unwrap();
        conn.execute("INSERT INTO bots (account, space, created_at, updated_at) VALUES ('a', 's', 1, 1)", []).unwrap();
        conn.execute("INSERT INTO bot_settings (account, space, provider, mode, roles, updated_at) VALUES ('a', 's', 'pi-go', 'plan', '[\"dev\"]', 2)", []).unwrap();
        migrate_down_v7(&conn).unwrap();
        for column in ["mode", "roles", "tool_ceiling"] {
            assert!(!has_column(&conn, "bot_settings", column).unwrap(), "{column}");
        }
        assert_eq!(version(&conn).unwrap(), Some(6));
        let kept: (String, i64) = conn.query_row("SELECT provider, updated_at FROM bot_settings WHERE space = 's'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(kept, ("pi-go".to_string(), 2));
        migrate_down_v7(&conn).unwrap();
        // Going up again restores the columns (unset).
        migrate_up(&conn).unwrap();
        assert!(has_column(&conn, "bot_settings", "mode").unwrap());
        assert_eq!(version(&conn).unwrap(), Some(SCHEMA_VERSION));
    }

    #[test]
    fn up_is_idempotent_and_versioned() {
        let conn = db();
        let before = tables(&conn);
        migrate_up(&conn).unwrap();
        assert_eq!(tables(&conn), before);
        assert_eq!(version(&conn).unwrap(), Some(SCHEMA_VERSION));
        let rows: i64 = conn
            .query_row("SELECT count(*) FROM bots_schema_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(rows, 1);
    }

    #[test]
    fn down_removes_everything_and_is_idempotent() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE cards (id TEXT PRIMARY KEY);").unwrap();
        let untouched = tables(&conn);
        migrate_up(&conn).unwrap();
        assert!(tables(&conn).len() > untouched.len());
        migrate_down(&conn).unwrap();
        assert_eq!(tables(&conn), untouched);
        assert_eq!(version(&conn).unwrap(), None);
        migrate_down(&conn).unwrap();
        migrate_up(&conn).unwrap();
        assert_eq!(version(&conn).unwrap(), Some(SCHEMA_VERSION));
    }

    #[test]
    fn a_bot_is_unique_per_account_and_space() {
        let conn = db();
        bot(&conn, "work");
        assert!(constraint(conn.execute(
            "INSERT INTO bots (account, space, created_at, updated_at) VALUES ('a', 'work', 2, 2)",
            [],
        )));
        // The same space name in another account is another bot.
        conn.execute(
            "INSERT INTO bots (account, space, created_at, updated_at) VALUES ('b', 'work', 2, 2)",
            [],
        )
        .unwrap();
        assert!(constraint(conn.execute(
            "INSERT INTO bots (account, space, created_at, updated_at) VALUES ('a', '  ', 2, 2)",
            [],
        )));
        assert!(constraint(conn.execute(
            "INSERT INTO bots (account, space, inherits, created_at, updated_at) VALUES ('a', 'x', 2, 2, 2)",
            [],
        )));
    }

    #[test]
    fn rows_need_a_bot_and_keep_it() {
        let conn = db();
        let message = "INSERT INTO bot_messages (account, space, role, content, created_at)
                       VALUES ('a', 'work', 'user', 'hello', 1)";
        assert!(constraint(conn.execute(message, [])));
        bot(&conn, "work");
        conn.execute(message, []).unwrap();
        assert!(constraint(conn.execute("DELETE FROM bots WHERE space = 'work'", [])));
        assert!(constraint(conn.execute(
            "INSERT INTO bot_settings (account, space, updated_at) VALUES ('a', 'ghost', 1)",
            [],
        )));
    }

    #[test]
    fn message_values_are_checked() {
        let conn = db();
        bot(&conn, "work");
        let insert = |role: &str, events: &str| {
            conn.execute(
                "INSERT INTO bot_messages (account, space, role, content, events, created_at)
                 VALUES ('a', 'work', ?1, 'text', ?2, 1)",
                params![role, events],
            )
        };
        insert("user", "[]").unwrap();
        insert("tool", r#"[{"kind":"call"}]"#).unwrap();
        assert!(constraint(insert("robot", "[]")));
        assert!(constraint(insert("user", "not json")));
    }

    #[test]
    fn runs_are_checked_and_chained() {
        let conn = db();
        bot(&conn, "work");
        let run = |state: &str, provider: &str, started: Option<i64>, finished: Option<i64>| {
            conn.execute(
                "INSERT INTO bot_runs (account, space, state, provider, created_at, started_at, finished_at)
                 VALUES ('a', 'work', ?1, ?2, 1, ?3, ?4)",
                params![state, provider, started, finished],
            )
        };
        run("queued", "demo", None, None).unwrap();
        run("succeeded", "demo", Some(5), Some(5)).unwrap();
        assert!(constraint(run("paused", "demo", None, None)));
        assert!(constraint(run("queued", "", None, None)));
        assert!(constraint(run("failed", "demo", Some(9), Some(8))));
        assert!(constraint(conn.execute(
            "INSERT INTO bot_runs (account, space, parent_run_id, provider, created_at)
             VALUES ('a', 'work', 999, 'demo', 1)",
            [],
        )));
        assert!(constraint(conn.execute(
            "INSERT INTO bot_runs (account, space, provider, input_tokens, created_at)
             VALUES ('a', 'work', 'demo', -1, 1)",
            [],
        )));
        // A run with children cannot be deleted.
        conn.execute(
            "INSERT INTO bot_runs (account, space, parent_run_id, provider, created_at)
             VALUES ('a', 'work', 1, 'demo', 1)",
            [],
        )
        .unwrap();
        assert!(constraint(conn.execute("DELETE FROM bot_runs WHERE id = 1", [])));
    }

    #[test]
    fn settings_are_checked_and_one_per_bot() {
        let conn = db();
        bot(&conn, "work");
        let set = |provider: Option<&str>, context: Option<i64>, budget: Option<i64>| {
            conn.execute(
                "INSERT OR REPLACE INTO bot_settings
                    (account, space, provider, context_tokens, budget_tokens, updated_at)
                 VALUES ('a', 'work', ?1, ?2, ?3, 1)",
                params![provider, context, budget],
            )
        };
        set(None, None, None).unwrap();
        set(Some("demo"), Some(8000), Some(0)).unwrap();
        assert!(constraint(set(Some(""), None, None)));
        assert!(constraint(set(None, Some(0), None)));
        assert!(constraint(set(None, None, Some(-1))));
        let rows: i64 = conn
            .query_row("SELECT count(*) FROM bot_settings", [], |row| row.get(0))
            .unwrap();
        assert_eq!(rows, 1);
    }

    fn search(conn: &Connection, query: &str) -> Vec<String> {
        let mut statement = conn
            .prepare(
                "SELECT m.content FROM bot_messages_fts f JOIN bot_messages m ON m.id = f.rowid
                 WHERE bot_messages_fts MATCH ?1 AND m.account = 'a' AND m.space = 'work'
                 ORDER BY m.id",
            )
            .unwrap();
        let rows = statement.query_map([query], |row| row.get::<_, String>(0)).unwrap();
        rows.map(|row| row.unwrap()).collect()
    }

    #[test]
    fn the_index_follows_inserts_updates_and_deletes() {
        let conn = db();
        bot(&conn, "work");
        let add = |content: &str| {
            conn.execute(
                "INSERT INTO bot_messages (account, space, role, content, created_at)
                 VALUES ('a', 'work', 'user', ?1, 1)",
                params![content],
            )
            .unwrap();
        };
        add("The deployment finished late");
        add("Réunion préparée pour demain");
        assert_eq!(search(&conn, "deployment"), ["The deployment finished late"]);
        // Accents do not matter on either side.
        assert_eq!(search(&conn, "reunion").len(), 1);
        assert_eq!(search(&conn, "préparée").len(), 1);
        conn.execute(
            "UPDATE bot_messages SET content = 'Rollback done' WHERE id = 1",
            [],
        )
        .unwrap();
        assert!(search(&conn, "deployment").is_empty());
        assert_eq!(search(&conn, "rollback"), ["Rollback done"]);
        conn.execute("DELETE FROM bot_messages WHERE id = 1", []).unwrap();
        assert!(search(&conn, "rollback").is_empty());
        let check = conn.execute_batch(
            "INSERT INTO bot_messages_fts (bot_messages_fts) VALUES ('integrity-check');",
        );
        assert!(check.is_ok());
    }
}
