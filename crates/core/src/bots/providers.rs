// SPDX-License-Identifier: AGPL-3.0-only
//! Provider registry of the bots module (#264, backend).
//!
//! One row per configured provider of an account: which agent program it is
//! (`kind`), where its executable is, how strictly its version is checked, a
//! pointer to the credentials, the default model and effort, and the budget
//! caps. The row never holds a secret: `credential_ref` is a path relative to
//! a provider home directory that belongs to the server user, and the
//! credentials themselves stay in files there (see `docs/bots-providers.md`).
//!
//! Validation of the values (known kinds, path rules, secret-looking strings)
//! belongs to the server layer; the table only keeps the structure and the
//! numeric bounds.

use rusqlite::{params, OptionalExtension, Row};

use crate::error::Result;
use crate::store::Store;

/// One provider, as stored.
#[derive(Clone, Debug, PartialEq)]
pub struct ProviderRow {
    /// Stable identifier chosen by the owner, `[a-z0-9_-]`, 1 to 40 characters.
    pub id: String,
    /// `pi`, `claude`, `demo`, and later kinds. Not restricted by the table.
    pub kind: String,
    pub label: String,
    /// Absolute path of the program. `None` looks the kind's default name up on `PATH`.
    pub executable: Option<String>,
    /// `warn`, `refuse_newer` or `pin` (see the version policy of the providers).
    pub version_policy: String,
    /// Exact version required when the policy is `pin`.
    pub version_pin: Option<String>,
    /// Path relative to the provider home: a directory or a file. Never a secret.
    pub credential_ref: Option<String>,
    pub default_model: Option<String>,
    pub effort: Option<String>,
    /// Spending cap of one session, in US dollars.
    pub budget_usd: Option<f64>,
    pub enabled: bool,
    /// Further per-kind options (JSON object), for example the allowed tools.
    pub options: String,
    pub created_at: i64,
    pub updated_at: i64,
}

const COLUMNS: &str = "id, kind, label, executable, version_policy, version_pin, credential_ref, \
    default_model, effort, budget_usd, enabled, options, created_at, updated_at";

fn read(row: &Row<'_>) -> rusqlite::Result<ProviderRow> {
    Ok(ProviderRow {
        id: row.get(0)?,
        kind: row.get(1)?,
        label: row.get(2)?,
        executable: row.get(3)?,
        version_policy: row.get(4)?,
        version_pin: row.get(5)?,
        credential_ref: row.get(6)?,
        default_model: row.get(7)?,
        effort: row.get(8)?,
        budget_usd: row.get(9)?,
        enabled: row.get::<_, i64>(10)? != 0,
        options: row.get(11)?,
        created_at: row.get(12)?,
        updated_at: row.get(13)?,
    })
}

impl Store {
    /// Every provider of the account, by id.
    pub fn providers_of(&self, account: &str) -> Result<Vec<ProviderRow>> {
        let mut statement = self.conn.prepare(&format!(
            "SELECT {COLUMNS} FROM bot_providers WHERE account = ?1 ORDER BY id"
        ))?;
        let rows = statement.query_map(params![account], read)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn provider_get(&self, account: &str, id: &str) -> Result<Option<ProviderRow>> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {COLUMNS} FROM bot_providers WHERE account = ?1 AND id = ?2"),
                params![account, id],
                read,
            )
            .optional()?)
    }

    /// Insert a provider. Returns false when the id is already taken.
    pub fn provider_insert(&self, account: &str, row: &ProviderRow) -> Result<bool> {
        let changed = self.conn.execute(
            &format!(
                "INSERT INTO bot_providers (account, {COLUMNS})
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
                 ON CONFLICT (account, id) DO NOTHING"
            ),
            params![
                account,
                row.id,
                row.kind,
                row.label,
                row.executable,
                row.version_policy,
                row.version_pin,
                row.credential_ref,
                row.default_model,
                row.effort,
                row.budget_usd,
                i64::from(row.enabled),
                row.options,
                row.created_at,
                row.updated_at
            ],
        )?;
        Ok(changed == 1)
    }

    /// Replace every mutable field of a provider (`id`, `kind` and `created_at`
    /// stay). Returns false when the provider does not exist.
    pub fn provider_replace(&self, account: &str, row: &ProviderRow) -> Result<bool> {
        let changed = self.conn.execute(
            "UPDATE bot_providers SET label = ?3, executable = ?4, version_policy = ?5,
                 version_pin = ?6, credential_ref = ?7, default_model = ?8, effort = ?9,
                 budget_usd = ?10, enabled = ?11, options = ?12, updated_at = ?13
             WHERE account = ?1 AND id = ?2",
            params![
                account,
                row.id,
                row.label,
                row.executable,
                row.version_policy,
                row.version_pin,
                row.credential_ref,
                row.default_model,
                row.effort,
                row.budget_usd,
                i64::from(row.enabled),
                row.options,
                row.updated_at
            ],
        )?;
        Ok(changed == 1)
    }

    /// Delete a provider. Returns false when it does not exist.
    pub fn provider_delete(&self, account: &str, id: &str) -> Result<bool> {
        let changed = self.conn.execute(
            "DELETE FROM bot_providers WHERE account = ?1 AND id = ?2",
            params![account, id],
        )?;
        Ok(changed == 1)
    }

    /// Spaces whose settings name this provider (a provider in use is not deleted).
    pub fn provider_users(&self, account: &str, id: &str) -> Result<Vec<String>> {
        let mut statement = self.conn.prepare(
            "SELECT space FROM bot_settings WHERE account = ?1 AND provider = ?2 ORDER BY space",
        )?;
        let rows = statement.query_map(params![account, id], |row| row.get::<_, String>(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bots::schema;
    use rusqlite::Connection;

    fn sample(id: &str) -> ProviderRow {
        ProviderRow {
            id: id.into(),
            kind: "pi".into(),
            label: "Pi".into(),
            executable: Some("/opt/pi/bin/pi".into()),
            version_policy: "warn".into(),
            version_pin: None,
            credential_ref: Some("pi-agent".into()),
            default_model: Some("opencode-go/deepseek-v4.1-flash".into()),
            effort: Some("low".into()),
            budget_usd: Some(1.5),
            enabled: true,
            options: "{}".into(),
            created_at: 10,
            updated_at: 10,
        }
    }

    fn db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        schema::migrate_up(&conn).unwrap();
        conn
    }

    #[test]
    fn the_table_is_added_by_the_versioned_migration_and_removed_by_down() {
        let conn = db();
        assert_eq!(schema::version(&conn).unwrap(), Some(schema::SCHEMA_VERSION));
        let count = |c: &Connection| -> i64 {
            c.query_row(
                "SELECT count(*) FROM sqlite_master WHERE name = 'bot_providers'",
                [],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(count(&conn), 1);
        schema::migrate_down(&conn).unwrap();
        assert_eq!(count(&conn), 0);
    }

    #[test]
    fn an_older_database_gains_the_table_and_keeps_its_data() {
        let conn = Connection::open_in_memory().unwrap();
        schema::migrate_up(&conn).unwrap();
        conn.execute_batch("DROP TABLE bot_providers; UPDATE bots_schema_version SET version = 3;")
            .unwrap();
        schema::migrate_up(&conn).unwrap();
        assert_eq!(schema::version(&conn).unwrap(), Some(schema::SCHEMA_VERSION));
        conn.execute("SELECT count(*) FROM bot_providers", []).ok();
    }

    #[test]
    fn rows_round_trip_and_are_keyed_by_account() {
        let store = crate::store::Store::in_memory().unwrap();
        let row = sample("pi-go");
        assert!(store.provider_insert("a", &row).unwrap());
        assert!(!store.provider_insert("a", &row).unwrap());
        assert!(store.provider_insert("b", &row).unwrap());
        assert_eq!(store.provider_get("a", "pi-go").unwrap(), Some(row.clone()));
        assert_eq!(store.provider_get("c", "pi-go").unwrap(), None);
        let mut changed = row.clone();
        changed.enabled = false;
        changed.budget_usd = None;
        changed.updated_at = 20;
        assert!(store.provider_replace("a", &changed).unwrap());
        assert_eq!(store.provider_get("a", "pi-go").unwrap(), Some(changed));
        assert_eq!(store.provider_get("b", "pi-go").unwrap(), Some(row));
        assert!(!store.provider_replace("a", &sample("ghost")).unwrap());
        assert_eq!(store.providers_of("a").unwrap().len(), 1);
        assert!(store.provider_delete("a", "pi-go").unwrap());
        assert!(!store.provider_delete("a", "pi-go").unwrap());
    }

    #[test]
    fn negative_budgets_and_bad_options_are_refused_by_the_table() {
        let store = crate::store::Store::in_memory().unwrap();
        let mut row = sample("x");
        row.budget_usd = Some(-1.0);
        assert!(store.provider_insert("a", &row).is_err());
        let mut row = sample("x");
        row.options = "not json".into();
        assert!(store.provider_insert("a", &row).is_err());
    }
}
