-- Schema of the bots tables as created by Scribe 2.0.1 (schema version 5): the statements that
-- version ran on every open. Used to test the migration of a database made by that release.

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


CREATE TABLE IF NOT EXISTS mcp_servers (
    id TEXT PRIMARY KEY,
    account TEXT NOT NULL,
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    kind TEXT NOT NULL CHECK (kind IN ('stdio', 'http')),
    command TEXT NOT NULL DEFAULT '',
    args TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(args)),
    cwd TEXT NOT NULL DEFAULT '',
    url TEXT NOT NULL DEFAULT '',
    env_plain TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(env_plain)),
    headers_plain TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(headers_plain)),
    net_ports TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(net_ports)),
    read_paths TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(read_paths)),
    connect_timeout_ms INTEGER NOT NULL DEFAULT 10000 CHECK (connect_timeout_ms > 0),
    call_timeout_ms INTEGER NOT NULL DEFAULT 30000 CHECK (call_timeout_ms > 0),
    max_output_bytes INTEGER NOT NULL DEFAULT 65536 CHECK (max_output_bytes > 0),
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    status TEXT NOT NULL DEFAULT 'unknown' CHECK (status IN ('unknown', 'connected', 'error')),
    status_detail TEXT NOT NULL DEFAULT '',
    tool_count INTEGER NOT NULL DEFAULT 0,
    last_test_at INTEGER,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE (account, name)
);
CREATE TABLE IF NOT EXISTS mcp_secrets (
    server_id TEXT NOT NULL REFERENCES mcp_servers (id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('env', 'header')),
    name TEXT NOT NULL CHECK (length(name) > 0),
    sealed TEXT NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (server_id, kind, name)
);
CREATE TABLE IF NOT EXISTS mcp_tools (
    server_id TEXT NOT NULL REFERENCES mcp_servers (id) ON DELETE CASCADE,
    name TEXT NOT NULL CHECK (length(name) > 0),
    description TEXT NOT NULL DEFAULT '',
    input_schema TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(input_schema)),
    read_only INTEGER NOT NULL DEFAULT 0 CHECK (read_only IN (0, 1)),
    enabled INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0, 1)),
    PRIMARY KEY (server_id, name)
);
CREATE TABLE IF NOT EXISTS mcp_grants (
    account TEXT NOT NULL,
    server_id TEXT NOT NULL REFERENCES mcp_servers (id) ON DELETE CASCADE,
    client TEXT NOT NULL DEFAULT 'bots' CHECK (length(client) > 0),
    space TEXT NOT NULL CHECK (length(trim(space)) > 0),
    tools TEXT CHECK (tools IS NULL OR json_valid(tools)),
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (server_id, client, space)
);
CREATE TABLE IF NOT EXISTS mcp_calls (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    account TEXT NOT NULL,
    server_id TEXT NOT NULL,
    server_name TEXT NOT NULL,
    client TEXT NOT NULL DEFAULT 'bots',
    space TEXT NOT NULL DEFAULT '',
    run_id INTEGER,
    tool TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('pending', 'running', 'ok', 'error', 'refused', 'declined')),
    widget TEXT NOT NULL DEFAULT '',
    args TEXT NOT NULL DEFAULT '{}',
    result TEXT NOT NULL DEFAULT '',
    duration_ms INTEGER,
    created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS mcp_calls_by_server ON mcp_calls (account, server_id, id);
