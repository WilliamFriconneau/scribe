// SPDX-License-Identifier: AGPL-3.0-only
use std::path::{Path, PathBuf};

use arcula_core::{StorageKind, Store};
use arcula_server::tpm::{self, SystemTpm, TpmPaths};
use clap::{Parser, Subcommand};
use tracing_subscriber::EnvFilter;

mod paths;

#[derive(Parser)]
#[command(name = "scribe", version, about = "Scribe — personal memory server")]
struct Cli {
    /// Database file. Defaults to the data directory of this OS.
    #[arg(long, global = true, env = "ARCULA_DB")]
    db: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Create the database and its schema.
    Init,
    /// Record that a backup of the data folder just succeeded (`status` shows it as
    /// `last_backup_at`). Call it from the backup job, after the copy is verified.
    BackupDone,
    /// Manage accounts.
    Account {
        #[command(subcommand)]
        cmd: AccountCmd,
    },
    /// Manage the read-only code copies of the code map.
    Code {
        #[command(subcommand)]
        cmd: CodeCmd,
    },
    /// Manage API keys.
    Key {
        #[command(subcommand)]
        cmd: KeyCmd,
    },
    /// Import voice keys (lv_) from an account-service database, hashes as they are.
    ImportVoiceKeys {
        /// Path of the source SQLite database (its voice_keys table).
        #[arg(long)]
        from: String,
        /// Owner written on the imported keys (the account that will manage them here).
        #[arg(long)]
        owner: String,
        /// Count what would be imported, change nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Run the HTTP server: site and /mcp.
    Serve {
        /// Address(es) to listen on, comma-separated.
        #[arg(long, env = "ARCULA_BIND", default_value = "127.0.0.1:8791")]
        bind: String,
        /// Mark this instance as reachable through a public route.
        #[arg(long, env = "ARCULA_PUBLIC")]
        public: bool,
    },
    /// Speak MCP over stdin/stdout for a local assistant.
    Mcp {
        /// Account used by this stdio session.
        #[arg(long, env = "ARCULA_ACCOUNT")]
        account: String,
    },
    /// Check the journal hash chain.
    Verify,
    /// Connect this machine to a Scribe instance.
    Login {
        url: String,
        /// API key; asked on the terminal when omitted.
        #[arg(long)]
        key: Option<String>,
    },
    /// Show the account bound to this machine.
    Whoami,
    /// List the memory spaces.
    Spaces,
    /// Search the memory.
    Recall { query: String },
    /// Read a note by id.
    Read {
        id: String,
        #[arg(long)]
        space: Option<String>,
    },
    /// Write a note.
    Remember {
        #[arg(long)]
        space: String,
        text: String,
        #[arg(long)]
        title: Option<String>,
    },
    /// Show the pinned todo of a space.
    Todo { space: String },
    /// Counts by type and sizes.
    Stats {
        #[arg(long)]
        space: Option<String>,
        #[arg(long)]
        json: bool,
        /// Include per-space detail.
        #[arg(long)]
        detail: bool,
    },
    /// Import a Scribe export (folder) into an account.
    Import {
        path: PathBuf,
        #[arg(long)]
        account: String,
    },
    /// Add what is new or changed in a source export (folder), by id, to an
    /// account memory: never replaces, never deletes (use with --db of the account).
    SyncImport {
        path: PathBuf,
        #[arg(long)]
        account: String,
        /// Report what would be appended without writing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Turn the open lines of a markdown to-do file into cards, in a dedicated
    /// vault (the file is never modified; `--dry-run` shows without writing).
    TodoImport {
        file: PathBuf,
        #[arg(long)]
        account: String,
        #[arg(long)]
        vault: String,
        /// Show the count and the titles without writing anything.
        #[arg(long)]
        dry_run: bool,
        /// Account database to open (default `<instance>/accounts/<account>/arcula.db`); use it to try on a copy.
        #[arg(long)]
        account_db: Option<std::path::PathBuf>,
    },
    /// Copy the active rows of one base into another (idempotent, key by columns,
    /// `--dry-run` first). Use with --db of the instance and --account (the account base is opened for you).
    BaseCopy {
        #[arg(long)]
        account: String,
        #[arg(long)]
        from: String,
        #[arg(long)]
        to: String,
        #[arg(long, default_value = "copie")]
        origin_app: String,
        /// Key columns, comma separated.
        #[arg(long, default_value = "date,source")]
        key: String,
        #[arg(long)]
        dry_run: bool,
        /// Account database to open (default `<instance>/accounts/<account>/arcula.db`); use it to simulate on a copy.
        #[arg(long)]
        account_db: Option<std::path::PathBuf>,
    },
    /// Migrate the health tables to one table per data type: merge the two signs journals into
    /// "Symptômes", carry the training log v1 to v2, optionally clean identity keys of the daily
    /// rows and retire the replaced tables (rows are never deleted). Idempotent: always run
    /// with --dry-run first. Use with --db of the instance and --account.
    HealthMigrate {
        #[arg(long)]
        account: String,
        /// Space of the health tables.
        #[arg(long)]
        space: String,
        /// Report the counts without writing anything (not even the backup).
        #[arg(long)]
        dry_run: bool,
        /// Folder of the dated exports of every touched table (required unless --dry-run).
        #[arg(long)]
        backup_dir: Option<std::path::PathBuf>,
        /// Remove date of birth, sex, skin type and blood type from the `extra` of the daily rows.
        #[arg(long)]
        scrub_identity: bool,
        /// Retire the rows of the replaced tables once carried. Reversible with --restore-old.
        #[arg(long)]
        retire_old: bool,
        /// Bring back the rows retired by --retire-old (instead of migrating).
        #[arg(long)]
        restore_old: bool,
        /// Account database to open (default `<instance>/accounts/<account>/arcula.db`); use it to simulate on a copy.
        #[arg(long)]
        account_db: Option<std::path::PathBuf>,
    },
    /// Bots of the per-space workspace.
    #[cfg(feature = "bots")]
    Bots {
        #[command(subcommand)]
        cmd: BotsCmd,
    },
    /// Compare the tasks of the log with the card tables of an account, field by field, and add to
    /// the log what it lacks: the import, the first time. From then on every card change is logged
    /// too. Differences are named, never their content.
    Reconcile {
        #[arg(long)]
        account: String,
        /// Only compare: write nothing, and fail when there is a difference.
        #[arg(long)]
        check: bool,
        /// Account database to open (default `<instance>/accounts/<account>/arcula.db`); use it to try on a copy.
        #[arg(long)]
        account_db: Option<std::path::PathBuf>,
    },
    /// Make a task of every old todo note of an account and retire the note: it leaves the memory
    /// view, its history stays. Pinned and aliased notes and those holding rules stay where they
    /// are. Running it again adds nothing. Prints counts only.
    TodoTasks {
        #[arg(long)]
        account: String,
        /// Only count: write nothing.
        #[arg(long, conflicts_with = "undo")]
        check: bool,
        /// The way back: restore the notes and remove the tasks not worked on since.
        #[arg(long)]
        undo: bool,
        /// Account database to open (default `<instance>/accounts/<account>/arcula.db`); use it to try on a copy.
        #[arg(long)]
        account_db: Option<std::path::PathBuf>,
    },
    /// Per-space counts of the account memory (active notes, pins, bases, active rows, files), as JSON.
    SpaceCounts {
        #[arg(long)]
        account: String,
    },
    /// Manage the temporary first-account installation window.
    Onboarding {
        #[command(subcommand)]
        cmd: OnboardingCmd,
    },
    /// Print the service definition for this OS (systemd, launchd, sc.exe).
    Service {
        #[command(subcommand)]
        cmd: ServiceCmd,
    },
    /// Automatic unlock at boot with the TPM 2.0 chip (Linux).
    Tpm {
        #[command(subcommand)]
        cmd: TpmCmd,
    },
    /// Rescue: open the encrypted database with its passphrase and serve it.
    Unlock {
        /// Address(es) to listen on, comma-separated.
        #[arg(long, env = "ARCULA_BIND", default_value = "127.0.0.1:8791")]
        bind: String,
        /// Mark this instance as reachable through a public route.
        #[arg(long, env = "ARCULA_PUBLIC")]
        public: bool,
    },
}

#[cfg(feature = "bots")]
#[derive(Subcommand)]
enum BotsCmd {
    /// Send one message to the bot of a folder and print what it did (answer, tools, errors) as
    /// JSON. Needs the provider environment of the server.
    Ask {
        /// Folder (space name).
        space: String,
        /// Message for the bot.
        text: String,
        #[arg(long)]
        account: String,
    },
    /// Give every existing folder its bot (default provider and settings) and print a report:
    /// bots created, laws and truths seen through the resolver, cards seen as tickets. Safe to
    /// re-run; it never touches a note, a card or the journal.
    Bootstrap {
        #[arg(long)]
        account: String,
        /// Report only, write nothing.
        #[arg(long)]
        dry_run: bool,
        /// Provider of the new bots (default: `ARCULA_BOTS_DEFAULT_PROVIDER`, then `demo`).
        #[arg(long)]
        provider: Option<String>,
        /// General folder (default: `ARCULA_BOTS_GENERAL_SPACE`, then `assistants`).
        #[arg(long)]
        general_space: Option<String>,
        /// Account database to open (default `<instance>/accounts/<account>/arcula.db`); use it on a copy.
        #[arg(long)]
        account_db: Option<std::path::PathBuf>,
    },
    /// Manage the harnesses (providers) of the account.
    Provider {
        #[command(subcommand)]
        cmd: ProviderCmd,
    },
    /// Bind a folder to a provider: its bot, and the folders below it that have no binding of
    /// their own, answer through it.
    Bind {
        /// Folder (space name).
        space: String,
        #[arg(long)]
        account: String,
        /// Provider id from `scribe bots provider list`, or `demo`. Without it, only the
        /// settings named by the other flags change.
        #[arg(long)]
        provider: Option<String>,
        /// Model (default: the default model of the provider).
        #[arg(long)]
        model: Option<String>,
        /// Effort or thinking level (default: the one of the provider).
        #[arg(long)]
        effort: Option<String>,
        /// Mode of the bot: `plan`, `exec`, `hybrid`, or `inherit-default` to go back to the
        /// default of its place in the tree (root and parent folders plan, leaves do both).
        #[arg(long)]
        mode: Option<String>,
        /// Permanent roles worn, comma separated (`developer,reviewer`), `none` to wear none
        /// here, or `inherit` to follow the nearest ancestor again.
        #[arg(long)]
        roles: Option<String>,
        /// Tool ceiling of a role folder, comma separated, or `none` to remove it.
        #[arg(long)]
        tool_ceiling: Option<String>,
        /// Account database to open (default `<instance>/accounts/<account>/arcula.db`).
        #[arg(long)]
        account_db: Option<std::path::PathBuf>,
    },
    /// Import the provider keys of a previous tool from its key store into the account store.
    /// Only keys of known model providers are read; other entries are counted, never named. Run it
    /// with the privileges that can read the store. Prints a report of names, never a value.
    ImportLegacyAccounts {
        #[arg(long)]
        account: String,
        /// The key store of the previous tool (default: `ARCULA_BOTS_LEGACY_VAULT`).
        #[arg(long)]
        vault: Option<std::path::PathBuf>,
        /// The providers home of the server (default: the one of the environment).
        #[arg(long)]
        providers_home: Option<std::path::PathBuf>,
        /// Report only, write nothing.
        #[arg(long)]
        dry_run: bool,
        /// Import only these entries (repeatable), for example `MISTRAL_API_KEY`.
        #[arg(long = "only")]
        only: Vec<String>,
    },
    /// Remove the binding of a folder (it then follows its nearest bound ancestor, or the demo).
    Unbind {
        space: String,
        #[arg(long)]
        account: String,
        #[arg(long)]
        account_db: Option<std::path::PathBuf>,
    },
    /// The autonomy engine: heartbeat, pause, resume, kill switch, one pass.
    Autonomy {
        #[command(subcommand)]
        cmd: arcula_server::bots::autonomy::cli::AutonomyCmd,
    },
    /// Goals told to the Veilleur.
    Goal {
        #[command(subcommand)]
        cmd: arcula_server::bots::autonomy::cli::GoalCmd,
    },
    /// Autonomous work per folder.
    Folder {
        #[command(subcommand)]
        cmd: arcula_server::bots::autonomy::cli::FolderCmd,
    },
    /// Pools of tokens and cost per folder, allocated by the parent.
    Budget {
        #[command(subcommand)]
        cmd: arcula_server::bots::autonomy::cli::BudgetCmd,
    },
    /// Disposable workers.
    Worker {
        #[command(subcommand)]
        cmd: arcula_server::bots::autonomy::cli::WorkerCmd,
    },
    /// The mode of the bot of a folder: plan, exec or hybrid.
    Mode {
        #[command(subcommand)]
        cmd: arcula_server::bots::autonomy::cli::ModeCmd,
    },
}

#[cfg(feature = "bots")]
#[derive(Subcommand)]
enum ProviderCmd {
    /// Register a harness. A credential is never given here: `--credential-ref` names a file or
    /// folder under ARCULA_BOTS_PROVIDERS_HOME.
    Add {
        #[arg(long)]
        account: String,
        #[arg(long)]
        id: String,
        /// `pi`, `claude`, `opencode`, `codex` or `demo`.
        #[arg(long)]
        kind: String,
        #[arg(long)]
        label: Option<String>,
        /// Absolute path of the program (default: looked up on PATH).
        #[arg(long)]
        executable: Option<String>,
        /// Credential location under the provider home, for example `pi-go`.
        #[arg(long)]
        credential_ref: Option<String>,
        #[arg(long)]
        default_model: Option<String>,
        #[arg(long)]
        effort: Option<String>,
        /// Spending cap of one session, in US dollars.
        #[arg(long)]
        budget_usd: Option<f64>,
        /// `warn`, `refuse_newer` or `pin`.
        #[arg(long)]
        version_policy: Option<String>,
        #[arg(long)]
        version_pin: Option<String>,
        /// Extra read-only locations (the install prefix of the program), repeatable.
        #[arg(long = "read-only")]
        read_only: Vec<String>,
        /// Register it switched off.
        #[arg(long)]
        disabled: bool,
        #[arg(long)]
        account_db: Option<std::path::PathBuf>,
    },
    /// List the harnesses and whether their credential file exists.
    List {
        #[arg(long)]
        account: String,
        #[arg(long)]
        account_db: Option<std::path::PathBuf>,
    },
    /// Start a throwaway session in the sandbox with one short prompt. This is a real model call.
    Test {
        #[arg(long)]
        account: String,
        id: String,
        #[arg(long)]
        prompt: Option<String>,
        #[arg(long)]
        account_db: Option<std::path::PathBuf>,
    },
    /// Delete a harness (refused while a folder is bound to it).
    Remove {
        #[arg(long)]
        account: String,
        id: String,
        #[arg(long)]
        account_db: Option<std::path::PathBuf>,
    },
}

#[derive(Subcommand)]
enum TpmCmd {
    /// Show TPM availability and enrollment state.
    Status {
        /// Print machine-readable JSON.
        #[arg(long)]
        json: bool,
    },
    /// Seal the database passphrase with the TPM (prompted on the terminal).
    Enroll,
    /// Revoke the enrollment; the passphrase still opens the database.
    Disable,
    /// Revoke then seal again, after a motherboard change.
    Reenroll,
}

#[derive(Subcommand)]
enum AccountCmd {
    /// Create an account.
    Create {
        id: String,
        #[arg(long)]
        email: Option<String>,
    },
    /// Allow, once, an existing account to be taken over by a Loculus account.
    AllowClaim { id: String },
    /// Grant (or remove with --remove) the instance administration rights.
    Admin {
        id: String,
        #[arg(long)]
        remove: bool,
    },
}

#[derive(Subcommand)]
enum OnboardingCmd {
    /// Allow the first account for a few minutes, even through a public route.
    Open {
        #[arg(long, default_value_t = 15)]
        minutes: i64,
    },
}

#[derive(Subcommand)]
enum ServiceCmd {
    /// Print the unit file for this OS on stdout.
    Print {
        #[arg(long, default_value = "127.0.0.1:8791")]
        bind: String,
    },
}

#[derive(Subcommand)]
enum CodeCmd {
    /// Print a filtered, read-only copy of the committed sources of a local git repository.
    Pack {
        repository: PathBuf,
        #[arg(long, default_value = "HEAD")]
        revision: String,
        #[arg(long)]
        name: String,
    },
    /// Read one revision of owner/name from the host and store its copy for one account.
    Fetch {
        account: String,
        repository: String,
        #[arg(long, default_value = "HEAD")]
        revision: String,
    },
    /// Store the copy read on standard input for one account (see the code map of the explorer).
    Add { account: String, name: String },
    /// List the copies of one account.
    List { account: String },
}

#[derive(Subcommand)]
enum KeyCmd {
    /// Create a key and print it once.
    Create {
        account: String,
        #[arg(long)]
        label: Option<String>,
        /// Comma-separated space grants: `space` (read + write), `space:deposit` (write without read), `space:read` (read only).
        #[arg(long)]
        spaces: Option<String>,
        /// `memory` (memory only), `admin` or `health` (deposit of `vitals_day`, `symptom` and `status_period` records only, requires --spaces). Default: `memory` with --spaces, `admin` otherwise.
        #[arg(long)]
        scope: Option<String>,
        /// Validity in days (no value: the key does not expire).
        #[arg(long)]
        expires_days: Option<u32>,
        /// The `health` key may also deposit workouts (kind `workout`). Refused without this option.
        #[arg(long)]
        workouts: bool,
    },
    /// Show the spaces of an existing key, add one or remove one. The key itself does not change.
    Spaces {
        account: String,
        /// Label of the key, or its identifier when several active keys share the label.
        key: String,
        /// Space to add: `space`, `space:read` or `space:deposit`.
        #[arg(long, conflicts_with = "remove")]
        add: Option<String>,
        /// Space to remove.
        #[arg(long)]
        remove: Option<String>,
    },
    /// Give an existing health key the right to deposit workouts. The key itself does not change.
    Workouts {
        account: String,
        /// Label of the key, or its identifier when several active keys share the label.
        key: String,
        /// Take the right back.
        #[arg(long)]
        remove: bool,
    },
}

fn main() -> Result<std::process::ExitCode, Box<dyn std::error::Error>> {
    // The confined helper of the thumbnails: before any thread or any option.
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    if first.as_ref().is_some_and(|first| first == arcula_server::derive::SANDBOX_ARG) {
        return Ok(arcula_server::derive::sandbox_main(args.collect()));
    }
    // The confined helper of the bots providers (#254).
    #[cfg(feature = "bots")]
    if first.as_ref().is_some_and(|first| first == arcula_server::bots::sandbox::HELPER_ARG) {
        return Ok(arcula_server::bots::sandbox::helper_main(args.collect()));
    }
    // The scoped memory of a provider session and its relay (#263).
    #[cfg(feature = "bots")]
    {
        use arcula_server::bots::stdio_memory::{memory_stdio_main, relay_main, MEMORY_RELAY_ARG, MEMORY_STDIO_ARG};
        if first.as_ref().is_some_and(|first| first == MEMORY_STDIO_ARG) {
            return Ok(memory_stdio_main(args.collect()));
        }
        if first.as_ref().is_some_and(|first| first == MEMORY_RELAY_ARG) {
            return Ok(relay_main(args.collect()));
        }
    }
    let cli = Cli::parse();
    run(cli)?;
    Ok(std::process::ExitCode::SUCCESS)
}

#[tokio::main]
async fn run(cli: Cli) -> Result<(), Box<dyn std::error::Error>> {
    if let Command::Code { cmd: CodeCmd::Pack { repository, revision, name } } = &cli.command {
        let copy = arcula_server::codemap::pack(repository, revision, name)?;
        eprintln!("{} files, left out: {:?}", copy.files.len(), copy.skipped);
        serde_json::to_writer(std::io::stdout().lock(), &copy)?;
        return Ok(());
    }
    let path = match cli.db.clone() {
        Some(path) => path,
        None => paths::default_database(matches!(
            cli.command,
            Command::Account { .. }
                | Command::Code { .. }
                | Command::Key { .. }
                | Command::Mcp { .. }
                | Command::Onboarding { .. }
        ))?,
    };
    arcula_server::refuse_account_database(&path)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    match cli.command {
        Command::Init => {
            Store::open(&path)?;
            println!("database ready: {}", path.display());
        }
        Command::BackupDone => {
            // Never create a database here: a wrong path must fail, not look backed up.
            if !path.is_file() {
                return Err(format!("no database at {}", path.display()).into());
            }
            Store::open(&path)?.set_setting("last_backup_at", &arcula_core::now().to_string())?;
            println!("backup recorded");
        }
        Command::Account { cmd } => {
            let store = Store::open(&path)?;
            match cmd {
                AccountCmd::Create { id, email } => {
                    store.create_account(&id, email.as_deref())?;
                    println!("account created: {id}");
                }
                AccountCmd::AllowClaim { id } => {
                    if !store.account_exists(&id)? {
                        return Err(format!("unknown account: {id}").into());
                    }
                    store.set_setting(&format!("loculus_claim_ok:{id}"), "ok")?;
                    println!("takeover of {id} allowed once");
                }
                AccountCmd::Admin { id, remove } => {
                    if !store.account_exists(&id)? {
                        return Err(format!("unknown account: {id}").into());
                    }
                    store.set_admin(&id, !remove)?;
                    println!("{id}: administrator = {}", !remove);
                }
            }
        }
        Command::ImportVoiceKeys { from, owner, dry_run } => {
        let store = Store::open(&path)?;
        let source = rusqlite::Connection::open(&from)
            .map_err(|e| format!("base source illisible ({from}) : {e}"))?;
        let mut statement = source
            .prepare(
                "SELECT name, key_hash, created, expires, revoked, last_used FROM voice_keys",
            )
            .map_err(|e| format!("table voice_keys introuvable : {e}"))?;
        let rows = statement
            .query_map([], |row| {
                Ok(arcula_core::store::VoiceKeyImport {
                    owner: owner.clone(),
                    name: row.get::<_, Option<String>>(0)?.unwrap_or_else(|| "cle vocale".into()),
                    key_hash: row.get::<_, String>(1)?,
                    created_at: row.get::<_, i64>(2)?,
                    expires_at: row.get::<_, Option<i64>>(3)?,
                    revoked_at: row.get::<_, Option<i64>>(4)?,
                    last_used_at: row.get::<_, Option<i64>>(5)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("reading the keys: {e}"))?;
        let now = arcula_core::now();
        let active = rows
            .iter()
            .filter(|r| r.revoked_at.is_none() && r.expires_at.map_or(true, |e| e > now))
            .count();
        let revoked = rows.iter().filter(|r| r.revoked_at.is_some()).count();
        let expired = rows
            .iter()
            .filter(|r| r.revoked_at.is_none() && r.expires_at.map_or(false, |e| e <= now))
            .count();
        println!("source: {} keys ({} active, {} revoked, {} expired)", rows.len(), active, revoked, expired);
        if dry_run {
            println!("dry run: nothing is written");
            return Ok(());
        }
        let (imported, skipped) = store.voice_keys_import(&rows)?;
        let list = store.voice_keys_list(&owner)?;
        let active_after = list
            .iter()
            .filter(|k| k.revoked_at.is_none() && k.expires_at.map_or(true, |e| e > now))
            .count();
        println!(
            "target: {} imported, {} skipped (already present); {} keys in total for this owner, {} active",
            imported, skipped, list.len(), active_after
        );
    }
    Command::Code { cmd } => {
            let data = path.parent().ok_or("the database has no folder")?;
            match cmd {
                CodeCmd::Pack { .. } => {}
                CodeCmd::Fetch { account, repository, revision } => {
                    let name = arcula_server::repo::name_of(&repository).ok_or("repository: owner/name expected")?;
                    let fetched = arcula_server::repo::fetch(data, &repository, &revision)?;
                    let copy = arcula_server::codemap::pack(fetched.path(), "FETCH_HEAD", name)?;
                    let copy = arcula_server::codemap::add(data, &account, name, copy)?;
                    println!("{name}: {} files at {}, left out: {:?}", copy.files.len(), copy.revision, copy.skipped);
                }
                CodeCmd::Add { account, name } => {
                    // Raw text takes more room once escaped: twice the source limit is plenty.
                    let input = std::io::Read::take(std::io::stdin().lock(), 160 * 1024 * 1024);
                    let copy = arcula_server::codemap::add(data, &account, &name, serde_json::from_reader(input)?)?;
                    println!("{name}: {} files at {}, left out: {:?}", copy.files.len(), copy.revision, copy.skipped);
                }
                CodeCmd::List { account } => {
                    for name in arcula_server::codemap::copies(data, &account) {
                        println!("{name}");
                    }
                }
            }
        }
    Command::Key { cmd } => {
            let mut store = Store::open(&path)?;
            match cmd {
                KeyCmd::Spaces { account, key, add, remove } => {
                    use arcula_server::key_spaces::Change;
                    let change = match (add.as_deref(), remove.as_deref()) {
                        (Some(space), _) => Change::Add(space),
                        (None, Some(space)) => Change::Remove(space),
                        (None, None) => Change::Show,
                    };
                    let spaces = arcula_server::key_spaces::change(&mut store, &path, &account, &key, change)?;
                    println!("{key}: {}", spaces.as_deref().unwrap_or("all spaces"));
                }
                KeyCmd::Create { account, label, spaces, scope, expires_days, workouts } => {
                    let spaces = match spaces.as_deref() {
                        Some(list) => arcula_core::normalize_space_grants(list)?,
                        None => None,
                    };
                    let scope = match scope.as_deref() {
                        Some("memory") => "memory",
                        Some("admin") => "admin",
                        Some("health") => {
                            if spaces.is_none() {
                                return Err("the health scope requires --spaces (one space with write access)".into());
                            }
                            "health"
                        }
                        Some(other) => {
                            return Err(format!("unknown scope: {other} (memory, admin or health)").into())
                        }
                        None if spaces.is_some() => "memory",
                        None => "admin",
                    };
                    if workouts && scope != "health" {
                        return Err("--workouts exige --scope health".into());
                    }
                    let expires_at =
                        expires_days.map(|days| arcula_core::now() + i64::from(days) * 86400);
                    let (key, key_id) = store.create_key_full(
                        &account,
                        label.as_deref().unwrap_or("key"),
                        scope,
                        expires_at,
                        spaces.as_deref(),
                    )?;
                    if workouts {
                        store.set_key_workouts(&account, &key_id, true)?;
                    }
                    println!("{key}");
                }
                KeyCmd::Workouts { account, key, remove } => {
                    let found: Vec<_> = store
                        .list_keys(&account)?
                        .into_iter()
                        .filter(|info| info.revoked_at.is_none() && (info.name == key || info.key_id == key))
                        .collect();
                    let info = match found.as_slice() {
                        [info] => info,
                        [] => return Err(format!("no active key \"{key}\"").into()),
                        several => {
                            let ids: Vec<&str> = several.iter().map(|info| info.key_id.as_str()).collect();
                            return Err(format!("several keys \"{key}\", give the identifier: {}", ids.join(", ")).into());
                        }
                    };
                    if !store.set_key_workouts(&account, &info.key_id, !remove)? {
                        return Err(format!("the key \"{}\" does not have the health scope", info.name).into());
                    }
                    println!("{}: workouts {}", info.name, if remove { "refused" } else { "accepted" });
                }
            }
        }
        Command::Serve { bind, public } => {
            let store = open_database(&path)?;
            serve(store, bind, public, path.clone()).await?;
        }
        Command::Mcp { account } => {
            let store = Store::open(&path)?;
            if !store.account_exists(&account)? {
                return Err(format!("unknown account: {account}").into());
            }
            arcula_server::stdio::run(store, &account, path.clone())?;
        }
        Command::Login { url, key } => {
            arcula_server::cli::login(&url, key)?;
        }
        Command::Whoami => {
            let (url, key) = arcula_server::cli::require()?;
            let result = arcula_server::cli::call(&url, &key, "whoami", serde_json::json!({}))?;
            println!("{}", arcula_server::cli::text_of(&result));
        }
        Command::Spaces => {
            let (url, key) = arcula_server::cli::require()?;
            let result =
                arcula_server::cli::call(&url, &key, "spaces_list", serde_json::json!({}))?;
            arcula_server::cli::print_json(&result);
        }
        Command::Recall { query } => {
            let (url, key) = arcula_server::cli::require()?;
            let result = arcula_server::cli::call(
                &url,
                &key,
                "memory_search",
                serde_json::json!({ "query": query }),
            )?;
            arcula_server::cli::print_json(&result);
        }
        Command::Read { id, space } => {
            let (url, key) = arcula_server::cli::require()?;
            let space = match space {
                Some(space) => space,
                None => {
                    let found = arcula_server::cli::call(
                        &url,
                        &key,
                        "memory_search",
                        serde_json::json!({ "query": id }),
                    )?;
                    let text = arcula_server::cli::text_of(&found);
                    let value: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
                    value
                        .pointer("/hits/0/space")
                        .and_then(|value| value.as_str())
                        .unwrap_or("inbox")
                        .to_string()
                }
            };
            let result = arcula_server::cli::call(
                &url,
                &key,
                "memory_read",
                serde_json::json!({ "space": space, "note_id": id }),
            )?;
            arcula_server::cli::print_json(&result);
        }
        Command::Remember { space, text, title } => {
            let (url, key) = arcula_server::cli::require()?;
            let title = title.unwrap_or_else(|| {
                text.lines().next().unwrap_or("Note").chars().take(80).collect()
            });
            let result = arcula_server::cli::call(
                &url,
                &key,
                "memory_write",
                serde_json::json!({ "space": space, "title": title, "body": text }),
            )?;
            arcula_server::cli::print_json(&result);
        }
        Command::Stats { space, json, detail } => {
            let (url, key) = arcula_server::cli::require()?;
            let result = arcula_server::cli::call(
                &url,
                &key,
                "stats",
                serde_json::json!({ "space": space, "detail": detail }),
            )?;
            if json {
                arcula_server::cli::print_json(&result);
            } else {
                let text = arcula_server::cli::text_of(&result);
                let value: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
                println!(
                    "{}: {} notes, {} todo, {} instructions, {} states, {} dreams, {} health, {} bases ({} rows), {} dashboards, {} bytes",
                    value.get("scope").and_then(|v| v.as_str()).unwrap_or("memory"),
                    value.get("notes").and_then(|v| v.as_u64()).unwrap_or(0),
                    value.get("todo").and_then(|v| v.as_u64()).unwrap_or(0),
                    value.get("instructions").and_then(|v| v.as_u64()).unwrap_or(0),
                    value.get("etat").and_then(|v| v.as_u64()).unwrap_or(0),
                    value.get("reve").and_then(|v| v.as_u64()).unwrap_or(0),
                    value.get("sante").and_then(|v| v.as_u64()).unwrap_or(0),
                    value.get("bases").and_then(|v| v.as_u64()).unwrap_or(0),
                    value.get("base_rows").and_then(|v| v.as_u64()).unwrap_or(0),
                    value.get("dashboards").and_then(|v| v.as_u64()).unwrap_or(0),
                    value.get("text_bytes").and_then(|v| v.as_u64()).unwrap_or(0),
                );
            }
        }
        Command::Todo { space } => {
            let (url, key) = arcula_server::cli::require()?;
            let result = arcula_server::cli::call(
                &url,
                &key,
                "memory_search",
                serde_json::json!({ "query": "todo", "space": space }),
            )?;
            arcula_server::cli::print_json(&result);
        }
        Command::Import { path: export, account } => {
            let progress = std::sync::Arc::new(std::sync::Mutex::new(
                arcula_server::import::ImportProgress::default(),
            ));
            arcula_server::import::run(export, path.clone(), account, progress.clone());
            let state = progress.lock().unwrap();
            match &state.error {
                Some(error) => eprintln!("import failed: {error}"),
                None => println!(
                    "imported {} notes, {} bases, {} dashboards in {} spaces",
                    state.notes, state.bases, state.dashboards, state.spaces_done
                ),
            }
        }
        Command::SyncImport { path: export, account, dry_run } => {
            let mut store = Store::open(&path).map_err(|e| format!("unreadable database: {e}"))?;
            let blobs = path.parent().map(|dir| dir.join("blobs"));
            let mut last = None;
            for attempt in 0..4 {
                match arcula_server::import::sync_incremental_with(&mut store, &export, &account, dry_run, blobs.as_deref()) {
                    Ok(report) => {
                        last = Some(Ok(report));
                        break;
                    }
                    Err(error) if attempt < 3 && error.contains("locked") => {
                        std::thread::sleep(std::time::Duration::from_secs(2));
                    }
                    Err(error) => {
                        last = Some(Err(error));
                        break;
                    }
                }
            }
            match last {
                Some(Ok(report)) => println!("{}", serde_json::to_string_pretty(&report)?),
                Some(Err(error)) => {
                    eprintln!("sync-import failed: {error}");
                    std::process::exit(1);
                }
                None => std::process::exit(1),
            }
        }
        Command::TodoImport { file, account, vault, dry_run, account_db } => {
            let markdown = std::fs::read_to_string(&file).map_err(|e| format!("fichier illisible : {e}"))?;
            let source = file.display().to_string();
            let lines = arcula_server::todo_import::open_lines(&markdown);
            let titles: Vec<String> = if dry_run {
                println!("{} open lines, nothing written (--dry-run)", lines.len());
                lines.iter().map(|line| line.text.clone()).collect()
            } else {
                // Like `base-copy`: the instance database with `--db`, the account one opened here.
                let account_dir = path.parent().unwrap_or_else(|| std::path::Path::new(".")).join("accounts").join(&account);
                if arcula_server::keyring::Keyring::path(&account_dir).exists() {
                    return Err("encrypted account: command-line import is not supported".into());
                }
                let target = account_db.unwrap_or_else(|| account_dir.join("arcula.db"));
                if !target.exists() {
                    return Err(format!("base du compte introuvable : {}", target.display()).into());
                }
                let mut store = Store::open(&target).map_err(|e| format!("unreadable database: {e}"))?;
                let written = arcula_server::todo_import::write(
                    &mut store,
                    &account,
                    &vault,
                    &source,
                    &lines,
                    arcula_core::now(),
                )?;
                println!("{} cards in the vault \"{}\"", written.titles.len(), written.vault);
                written.titles
            };
            for title in &titles {
                println!("- {title}");
            }
        }
        Command::BaseCopy { account, from, to, origin_app, key, dry_run, account_db } => {
            if account.is_empty() || account == "." || account == ".." || account.contains(['/', '\\', '\0']) {
                return Err("compte invalide".into());
            }
            let account_dir = path.parent().unwrap_or_else(|| std::path::Path::new(".")).join("accounts").join(&account);
            if arcula_server::keyring::Keyring::path(&account_dir).exists() {
                return Err("encrypted account: command-line copy is not supported".into());
            }
            let target = account_db.unwrap_or_else(|| account_dir.join("arcula.db"));
            if !target.exists() {
                return Err(format!("base du compte introuvable : {}", target.display()).into());
            }
            let mut store = Store::open(&target).map_err(|e| format!("unreadable database: {e}"))?;
            let options = arcula_server::base_copy::CopyOptions {
                account: &account,
                from: &from,
                to: &to,
                origin_app: &origin_app,
                key: key.split(',').map(|k| k.trim().to_owned()).filter(|k| !k.is_empty()).collect(),
                dry_run,
            };
            match arcula_server::base_copy::copy_rows(&mut store, &options) {
                Ok(report) => println!("{}", serde_json::to_string_pretty(&report)?),
                Err(error) => {
                    eprintln!("base-copy failed: {error}");
                    std::process::exit(1);
                }
            }
        }
        Command::HealthMigrate { account, space, dry_run, backup_dir, scrub_identity, retire_old, restore_old, account_db } => {
            if account.is_empty() || account == "." || account == ".." || account.contains(['/', '\\', '\0']) {
                return Err("compte invalide".into());
            }
            let account_dir = path.parent().unwrap_or_else(|| std::path::Path::new(".")).join("accounts").join(&account);
            if arcula_server::keyring::Keyring::path(&account_dir).exists() {
                return Err("encrypted account: command-line migration is not supported".into());
            }
            let target = account_db.unwrap_or_else(|| account_dir.join("arcula.db"));
            if !target.exists() {
                return Err(format!("base du compte introuvable : {}", target.display()).into());
            }
            let mut store = Store::open(&target).map_err(|e| format!("unreadable database: {e}"))?;
            let blobs = account_dir.join("blobs");
            let options = arcula_server::health::migrate::Options {
                account: &account,
                space: &space,
                backup_dir: backup_dir.as_deref(),
                dry_run,
                scrub_identity,
                retire_old,
                restore_old,
                blobs_dir: Some(blobs.as_path()),
            };
            match arcula_server::health::migrate::migrate(&mut store, &options) {
                Ok(report) => println!("{}", serde_json::to_string_pretty(&report)?),
                Err(error) => {
                    eprintln!("health-migrate failed: {error}");
                    std::process::exit(1);
                }
            }
        }
        #[cfg(feature = "bots")]
        Command::Bots { cmd: BotsCmd::Bootstrap { account, dry_run, provider, general_space, account_db } } => {
            if account.is_empty() || account == "." || account == ".." || account.contains(['/', '\\', '\0']) {
                return Err("invalid account".into());
            }
            let account_dir = path.parent().unwrap_or_else(|| std::path::Path::new(".")).join("accounts").join(&account);
            if arcula_server::keyring::Keyring::path(&account_dir).exists() {
                return Err("encrypted account: command-line bootstrap is not supported".into());
            }
            let target = account_db.unwrap_or_else(|| account_dir.join("arcula.db"));
            if !target.exists() {
                return Err(format!("account database not found: {}", target.display()).into());
            }
            let config = arcula_server::bots::BotsConfig::from_env();
            let provider = provider.unwrap_or(config.default_provider);
            let general = general_space.unwrap_or(config.general_space);
            let store = Store::open(&target).map_err(|e| format!("unreadable database: {e}"))?;
            let state = store.state()?;
            let report = store.bots_bootstrap(&state, &account, &provider, Some(&general), dry_run, arcula_core::now())?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        #[cfg(feature = "bots")]
        Command::Bots { cmd: BotsCmd::Autonomy { cmd } } => {
            std::process::exit(arcula_server::bots::autonomy::cli::run_autonomy(&path, cmd)?);
        }
        #[cfg(feature = "bots")]
        Command::Bots { cmd: BotsCmd::Goal { cmd } } => {
            std::process::exit(arcula_server::bots::autonomy::cli::run_goal(&path, cmd)?);
        }
        #[cfg(feature = "bots")]
        Command::Bots { cmd: BotsCmd::Folder { cmd } } => {
            std::process::exit(arcula_server::bots::autonomy::cli::run_folder(&path, cmd)?);
        }
        #[cfg(feature = "bots")]
        Command::Bots { cmd: BotsCmd::Budget { cmd } } => {
            std::process::exit(arcula_server::bots::autonomy::cli::run_budget(&path, cmd)?);
        }
        #[cfg(feature = "bots")]
        Command::Bots { cmd: BotsCmd::Worker { cmd } } => {
            std::process::exit(arcula_server::bots::autonomy::cli::run_worker(&path, cmd)?);
        }
        #[cfg(feature = "bots")]
        Command::Bots { cmd: BotsCmd::Mode { cmd } } => {
            std::process::exit(arcula_server::bots::autonomy::cli::run_mode(&path, cmd)?);
        }
        #[cfg(feature = "bots")]
        Command::Bots { cmd } => {
            run_bots_admin(&path, cmd).await?;
        }
        Command::SpaceCounts { account } => {
            let store = Store::open(&path).map_err(|e| format!("unreadable database: {e}"))?;
            let state = store.state()?;
            let mut out: std::collections::BTreeMap<String, serde_json::Value> = Default::default();
            for ((owner, space), _) in state.spaces.iter() {
                if owner != &account {
                    continue;
                }
                let notes: Vec<_> = state
                    .notes
                    .values()
                    .filter(|n| n.account == account && &n.space == space)
                    .filter(|n| matches!(n.status, arcula_core::NoteStatus::Active | arcula_core::NoteStatus::Confirmed))
                    .collect();
                let bases: Vec<_> = state
                    .live_bases(&account)
                    .filter(|b| &b.space == space)
                    .collect();
                let rows: usize = bases.iter().map(|b| b.rows.len()).sum();
                let files = state
                    .files
                    .values()
                    .filter(|f| f.account == account && &f.space == space && f.status == arcula_core::FileStatus::Active)
                    .count();
                out.insert(
                    space.clone(),
                    serde_json::json!({
                        "notes": notes.len(),
                        "pins": notes.iter().filter(|n| n.pinned).count(),
                        "bases": bases.len(),
                        "rows": rows,
                        "files": files,
                    }),
                );
            }
            println!("{}", serde_json::to_string_pretty(&out)?);
        }
        Command::Onboarding { cmd } => match cmd {
            OnboardingCmd::Open { minutes } => {
                let store = Store::open(&path)?;
                let expires_at = store.open_onboarding_window(minutes)?;
                let deadline = chrono::DateTime::from_timestamp(expires_at, 0)
                    .map(|at| at.with_timezone(&chrono::Local))
                    .map(|at| at.format("%H:%M").to_string())
                    .unwrap_or_else(|| expires_at.to_string());
                tracing::info!(expires_at, "onboarding window opened");
                println!("window open until {deadline}");
            }
        },
        Command::Service { cmd } => match cmd {
            ServiceCmd::Print { bind } => {
                let bin = std::env::current_exe()?;
                let data = path
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(arcula_server::paths::data_dir);
                print!("{}", arcula_server::service::render(&bin, &data, &bind));
            }
        },
        Command::Tpm { cmd } => {
            let data = path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(arcula_server::paths::data_dir);
            let tpm_paths = TpmPaths::from_env(&data);
            let tpm = SystemTpm;
            match cmd {
                TpmCmd::Status { json } => {
                    let status = tpm::status(&tpm, &tpm_paths);
                    if json {
                        println!("{}", serde_json::to_string_pretty(&status)?);
                    } else {
                        print_tpm_status(&status);
                    }
                }
                TpmCmd::Enroll => {
                    require_encrypted(&path)?;
                    let passphrase = arcula_server::cli::read_new_passphrase()?;
                    verify_passphrase(&path, &passphrase)?;
                    tpm::enroll(&tpm, &tpm_paths, &passphrase)?;
                    println!("Automatic unlock enabled: the database unlocks by itself at startup.");
                }
                TpmCmd::Disable => {
                    tpm::disable(&tpm_paths)?;
                    println!("Automatic unlock disabled: the database stays encrypted and unlocks with the passphrase.");
                }
                TpmCmd::Reenroll => {
                    require_encrypted(&path)?;
                    let passphrase = arcula_server::cli::read_new_passphrase()?;
                    verify_passphrase(&path, &passphrase)?;
                    tpm::reenroll(&tpm, &tpm_paths, &passphrase)?;
                    println!("New TPM enrollment recorded.");
                }
            }
        }
        Command::Unlock { bind, public } => {
            if !path.exists() {
                return Err(format!("Base introuvable : {}", path.display()).into());
            }
            match Store::detect_storage(&path)? {
                StorageKind::SqlCipher => {}
                StorageKind::Sqlite => {
                    return Err("This database is not encrypted: nothing to unlock.".into())
                }
            }
            let passphrase = arcula_server::cli::read_passphrase("Phrase de passe : ")?;
            let store = Store::open_with_key(&path, &passphrase)
                .map_err(|_| "Wrong passphrase or unreadable database.")?;
            println!("Database unlocked.");
            serve(store, bind, public, path.clone()).await?;
        }
        Command::Reconcile { account, check, account_db } => {
            let mut store = open_account_store(&path, &account, account_db)?;
            let report = store.reconcile_tasks(&account, !check)?;
            for difference in &report.differences {
                let side = if difference.log_only { "log only" } else { "differs" };
                println!("{side}  {}  {}", difference.task, difference.what.join(", "));
            }
            println!(
                "{} tasks, {} comments, {} difference(s), {} event(s) appended",
                report.tasks,
                report.comments,
                report.differences.len(),
                report.appended
            );
            #[cfg_attr(not(feature = "bots"), allow(unused_mut))]
            let mut differs = !report.differences.is_empty();
            #[cfg(feature = "bots")]
            {
                let report = store.reconcile_exchanges(&account, !check)?;
                for difference in &report.differences {
                    let side = if difference.log_only { "log only" } else { "differs" };
                    let (kind, row) = (difference.exchange.name(), difference.row);
                    println!("{side}  {kind} {row}  {}", difference.what.join(", "));
                }
                println!(
                    "{} messages, {} runs, {} decisions, {} erased, {} difference(s), {} event(s) appended",
                    report.messages,
                    report.runs,
                    report.decisions,
                    report.erased,
                    report.differences.len(),
                    report.appended
                );
                differs |= !report.differences.is_empty();
            }
            if check && differs {
                return Err("the log and the tables differ".into());
            }
        }
        Command::TodoTasks { account, check, undo, account_db } => {
            let mut store = open_account_store(&path, &account, account_db)?;
            if undo {
                let report = store.undo_todo_conversion(&account)?;
                println!(
                    "{} note(s) restored, {} left as they are, {} task(s) removed, {} worked on and kept",
                    report.restored, report.left_notes, report.removed, report.kept_tasks
                );
            } else {
                let report = store.convert_todo_notes(&account, !check)?;
                println!("{} live todo note(s)", report.notes);
                println!(
                    "kept as notes: {} pinned, {} aliased, {} holding rules, {} in a retired folder, {} already with a task",
                    report.kept_pinned,
                    report.kept_aliased,
                    report.kept_rules,
                    report.kept_retired_folder,
                    report.kept_with_task
                );
                println!(
                    "{} to convert ({} longer than a task holds), {} converted",
                    report.selected, report.shortened, report.converted
                );
            }
        }
        Command::Verify => {
            let store = Store::open(&path)?;
            let checked = store.verify_chain()?;
            println!("{checked} events, chain ok");
        }
    }
    Ok(())
}

async fn serve(
    store: Store,
    bind: String,
    public: bool,
    path: PathBuf,
) -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();
    let mut addresses: Vec<String> = bind
        .split(',')
        .map(|item| item.trim().to_string())
        .filter(|item| !item.is_empty())
        .collect();
    if addresses.is_empty() {
        addresses.push("127.0.0.1:8791".to_string());
    }
    #[cfg(feature = "bots")]
    {
        let bots = arcula_server::bots::BotsConfig::from_env();
        tracing::info!(enabled = bots.enabled, "bots module compiled in");
        // The local single-user mode refuses to start on anything but loopback.
        match arcula_server::bots::Runtime::from_env() {
            Ok(runtime) => {
                if let Err(reason) = runtime.check_bind(&addresses, public) {
                    return Err(reason.into());
                }
            }
            Err(reason) => return Err(reason.into()),
        }
    }
    let app = arcula_server::app_at(store, public, path);
    // At boot, a TPM-sealed passphrase also unlocks any account memory whose
    // keyring accepts it. Without a TPM the site keeps asking for the
    // passphrase, exactly as before.
    if let Ok(passphrase) = arcula_server::tpm::unseal_passphrase(&SystemTpm, &app.tpm_paths) {
        let accounts = app
            .store
            .lock()
            .ok()
            .and_then(|store| store.accounts().ok())
            .unwrap_or_default();
        for account in accounts {
            let dir = app.accounts_dir.join(&account);
            if let Some(keyring) = arcula_server::keyring::Keyring::load(&dir) {
                if let Some(key) = keyring.unwrap_with(passphrase.trim()) {
                    if let Ok(mut keys) = app.unlock_keys.lock() {
                        keys.insert(account, key);
                    }
                }
            }
        }
    }
    arcula_server::watchdog::spawn_runtime_tick();
    arcula_server::voice::spawn_worker(app.clone());
    let flusher = app.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(30));
        loop {
            interval.tick().await;
            let app = flusher.clone();
            let _ = tokio::task::spawn_blocking(move || {
                if let Some(store) = app.store.lock_for(std::time::Duration::from_secs(5)) {
                    let _ = store.flush_key_uses();
                }
            })
            .await;
        }
    });
    let ticker = app.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(60));
        loop {
            interval.tick().await;
            // Both wait for the store: keep them off the async workers.
            let worker = ticker.clone();
            let _ = tokio::task::spawn_blocking(move || {
                arcula_server::markdown::tick(&worker);
                worker.janitor_tick();
            })
            .await;
        }
    });
    let mut handles = Vec::new();
    for address in &addresses {
        let listener = tokio::net::TcpListener::bind(address).await?;
        println!("Scribe listening on http://{address}");
        let router = arcula_server::router_with_app(app.clone());
        handles.push(tokio::spawn(async move {
            axum::serve(
                listener,
                router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
            )
            .await
        }));
    }
    if arcula_server::watchdog::start(app.store.clone()) {
        println!("systemd watchdog armed");
    }
    arcula_server::watchdog::ready();
    for handle in handles {
        handle.await??;
    }
    Ok(())
}

/// Open the database at boot. Plain SQLite opens directly. SQLCipher first
/// looks for the passphrase unsealed by systemd (`LoadCredentialEncrypted=`),
/// then tries the TPM itself; otherwise it reports the rescue command.
fn open_database(path: &Path) -> Result<Store, Box<dyn std::error::Error>> {
    if !path.exists() {
        return Ok(Store::open(path)?);
    }
    match Store::detect_storage(path)? {
        StorageKind::Sqlite => Ok(Store::open(path)?),
        StorageKind::SqlCipher => {
            if let Some(directory) = std::env::var_os("CREDENTIALS_DIRECTORY") {
                let file = PathBuf::from(directory).join(tpm::CREDENTIAL_NAME);
                if let Ok(passphrase) = std::fs::read_to_string(&file) {
                    return Ok(Store::open_with_key(path, passphrase.trim_end_matches('\n'))?);
                }
            }
            let data = path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(arcula_server::paths::data_dir);
            let tpm_paths = TpmPaths::from_env(&data);
            match tpm::unseal_passphrase(&SystemTpm, &tpm_paths) {
                Ok(passphrase) => Ok(Store::open_with_key(path, &passphrase)?),
                Err(_) => Err(
                    "Encrypted database locked. Run `scribe unlock` to enter the passphrase."
                        .into(),
                ),
            }
        }
    }
}

fn require_encrypted(path: &Path) -> Result<(), String> {
    if Store::is_encrypted(path) {
        Ok(())
    } else {
        Err("The database is not encrypted: enable SQLCipher encrypted storage first."
            .to_string())
    }
}

fn verify_passphrase(path: &Path, passphrase: &str) -> Result<(), String> {
    Store::open_with_key(path, passphrase)
        .map(|_| ())
        .map_err(|_| "Wrong passphrase or unreadable database.".to_string())
}

fn print_tpm_status(status: &tpm::Status) {
    if status.available {
        println!("TPM 2.0: available");
    } else {
        println!("TPM 2.0: unavailable");
        if let Some(reason) = &status.reason {
            println!("Reason: {reason}");
        }
    }
    if status.enrolled {
        println!("Enrollment: active, unlocks by itself at startup");
    } else {
        println!("Enrollment: inactive, locked after each restart");
    }
    println!("Credential : {}", status.credential_path);
    if let Some(at) = status.enrolled_at {
        let when = chrono::DateTime::from_timestamp(at, 0)
            .map(|at| at.with_timezone(&chrono::Local))
            .map(|at| at.format("%Y-%m-%d %H:%M").to_string())
            .unwrap_or_else(|| at.to_string());
        println!("Enrolled on: {when}");
    }
    if let Some(error) = &status.last_error {
        println!("Last unsealing error: {error}");
    }
}

/// Open the database of an account for a command (never an encrypted one).
fn open_account_store(path: &Path, account: &str, account_db: Option<PathBuf>) -> Result<Store, Box<dyn std::error::Error>> {
    if account.is_empty() || account == "." || account == ".." || account.contains(['/', '\\', '\0']) {
        return Err("invalid account".into());
    }
    let account_dir = path.parent().unwrap_or_else(|| Path::new(".")).join("accounts").join(account);
    if arcula_server::keyring::Keyring::path(&account_dir).exists() {
        return Err("encrypted account: command-line management is not supported".into());
    }
    let target = account_db.unwrap_or_else(|| account_dir.join("arcula.db"));
    if !target.exists() {
        return Err(format!("account database not found: {}", target.display()).into());
    }
    Ok(Store::open(&target).map_err(|e| format!("unreadable database: {e}"))?)
}

#[cfg(feature = "bots")]
async fn run_bots_admin(path: &Path, cmd: BotsCmd) -> Result<(), Box<dyn std::error::Error>> {
    use arcula_server::bots::admin;
    use arcula_server::bots::provider_config::ProvidersConfig;
    let config = ProvidersConfig::from_env();
    let now = arcula_core::now();
    let print = |value: serde_json::Value| -> Result<(), Box<dyn std::error::Error>> {
        println!("{}", serde_json::to_string_pretty(&value)?);
        Ok(())
    };
    match cmd {
        BotsCmd::Bootstrap { .. } => unreachable!("handled by its own arm"),
        BotsCmd::Ask { space, text, account } => {
            let general = arcula_server::bots::BotsConfig::from_env().general_space;
            let app = arcula_server::app_at(arcula_core::Store::open(path)?, false, path.to_path_buf());
            print(arcula_server::bots::ask::ask(app, config, &general, &account, &space, &text).await?)?;
        }
        BotsCmd::Autonomy { .. } | BotsCmd::Goal { .. } | BotsCmd::Folder { .. } | BotsCmd::Budget { .. } | BotsCmd::Worker { .. } | BotsCmd::Mode { .. } => {
            unreachable!("handled by their own arms")
        }
        BotsCmd::Provider { cmd } => match cmd {
            ProviderCmd::Add {
                account, id, kind, label, executable, credential_ref, default_model, effort, budget_usd,
                version_policy, version_pin, read_only, disabled, account_db,
            } => {
                let store = open_account_store(path, &account, account_db)?;
                let mut body = serde_json::json!({ "id": id, "kind": kind, "label": label.unwrap_or_else(|| id.clone()) });
                let map = body.as_object_mut().expect("object");
                for (key, value) in [
                    ("executable", executable),
                    ("credential_ref", credential_ref),
                    ("default_model", default_model),
                    ("effort", effort),
                    ("version_policy", version_policy),
                    ("version_pin", version_pin),
                ] {
                    if let Some(value) = value {
                        map.insert(key.into(), value.into());
                    }
                }
                if let Some(budget) = budget_usd {
                    map.insert("budget_usd".into(), budget.into());
                }
                if disabled {
                    map.insert("enabled".into(), false.into());
                }
                if !read_only.is_empty() {
                    map.insert("options".into(), serde_json::json!({ "read_only": read_only }));
                }
                print(admin::provider_add(&store, &account, &body, &config, now)?)?;
            }
            ProviderCmd::List { account, account_db } => {
                let store = open_account_store(path, &account, account_db)?;
                print(admin::provider_list(&store, &account, &config)?)?;
            }
            ProviderCmd::Test { account, id, prompt, account_db } => {
                let store = open_account_store(path, &account, account_db)?;
                let outcome = admin::provider_test(&store, &account, &id, &config, prompt.as_deref()).await?;
                let ok = outcome.get("ok").and_then(serde_json::Value::as_bool).unwrap_or(false);
                print(outcome)?;
                if !ok {
                    std::process::exit(1);
                }
            }
            ProviderCmd::Remove { account, id, account_db } => {
                let store = open_account_store(path, &account, account_db)?;
                admin::provider_remove(&store, &account, &id)?;
                println!("provider {id} removed");
            }
        },
        BotsCmd::Bind { space, account, provider, model, effort, mode, roles, tool_ceiling, account_db } => {
            let store = open_account_store(path, &account, account_db)?;
            let mut shown = serde_json::json!({ "space": space });
            if let Some(provider) = &provider {
                shown = admin::bind(&store, &account, &space, provider, model.as_deref(), effort.as_deref(), now)?;
            } else if model.is_some() || effort.is_some() {
                return Err("--model and --effort need --provider".into());
            }
            if let Some(mode) = &mode {
                shown["mode"] = admin::set_mode(&store, &account, &space, mode, now)?;
            }
            if let Some(roles) = &roles {
                shown["roles"] = admin::set_roles(&store, &account, &space, roles, now)?;
            }
            if let Some(ceiling) = &tool_ceiling {
                shown["tool_ceiling"] = admin::set_tool_ceiling(&store, &account, &space, ceiling, now)?;
            }
            print(shown)?;
        }
        BotsCmd::ImportLegacyAccounts { account, vault, providers_home, dry_run, only } => {
            use arcula_server::bots::harness::{accounts, legacy};
            if account.is_empty() || account == "." || account == ".." || account.contains(['/', '\\', '\0']) {
                return Err("invalid account".into());
            }
            let vault = vault.or_else(|| std::env::var_os(legacy::ENV_VAULT).map(PathBuf::from)).ok_or("no key store given (use --vault)")?;
            let home = providers_home.or(config.home.clone()).ok_or("no providers home")?;
            let store = accounts::Store::new(home.clone());
            let report = legacy::run(&store, &accounts::scope_of(&account), &vault, &only, dry_run, now).map_err(|e| e.to_string())?;
            if !dry_run {
                // Run by a privileged user: hand the new files to the owner of the providers home.
                use std::os::unix::fs::MetadataExt;
                if let Ok(meta) = std::fs::metadata(&home) {
                    let (uid, gid) = (meta.uid(), meta.gid());
                    let mut stack = vec![home.join("accounts")];
                    while let Some(dir) = stack.pop() {
                        let _ = std::os::unix::fs::chown(&dir, Some(uid), Some(gid));
                        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                            let p = entry.path();
                            if p.is_dir() { stack.push(p) } else { let _ = std::os::unix::fs::chown(&p, Some(uid), Some(gid)); }
                        }
                    }
                    let file = home.join(legacy::REPORT_FILE);
                    if let Ok(bytes) = serde_json::to_vec_pretty(&report) {
                        let _ = arcula_server::bots::harness::files::write_private(&file, &bytes);
                        let _ = std::os::unix::fs::chown(&file, Some(uid), Some(gid));
                    }
                }
            }
            print(serde_json::to_value(&report)?)?;
            eprintln!("Subscription sign-ins (Claude, Codex) are not copied: sign in once through the guided login.");
        }
        BotsCmd::Unbind { space, account, account_db } => {
            let store = open_account_store(path, &account, account_db)?;
            print(admin::unbind(&store, &account, &space, now)?)?;
        }
    }
    Ok(())
}
