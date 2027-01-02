//! Shared CLI helpers for `mentisdb` setup, wizard, and memory subcommands.
//!
//! The daemon binary delegates subcommand parsing plus wizard/setup behavior to
//! this module so the command logic stays directly testable.

mod args;
mod catalog;
mod cert;
mod client;
pub mod key;
pub mod migrate;
mod prompt;
pub mod remote;
mod setup;
mod wizard;

use crate::auth::{BearerTokenScope, BearerTokenStore};
use crate::backup::{
    create_backup, list_backup_contents, restore_backup_with_report, BackupOptions, RestoreOptions,
    RestoreOutcome,
};
use crate::operator::DataDirLock;
use crate::paths::default_mentisdb_dir;

pub use args::{
    add_help_text, backup_help_text, bearer_token_help_text, cert_help_text, help_text, parse_args,
    restore_help_text, setup_help_text, wizard_help_text, AddCommand, BackupCommand,
    BearerTokenCommand, CertCommand, CliCommand, RestoreCommand, SetupCommand, WizardCommand,
};
pub use catalog::{commands as remote_commands, GROUP_SUMMARIES as REMOTE_GROUP_SUMMARIES};
pub use cert::{
    build_extra_sans, resolve_paths, run_cert, update_env_file, CERT_FILENAME, KEY_FILENAME,
    MENTISDB_TLS_CERT_ENV, MENTISDB_TLS_KEY_ENV,
};
pub use prompt::{boxed_apply_summary, boxed_skip_notice, boxed_text_prompt, boxed_yn_prompt};
pub use setup::{parse_node_major, render_setup_plan};

use std::ffi::OsString;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Whether `word` names a CLI subcommand or command group the `mentisdb`
/// binary should hand to [`run_with_io`] instead of treating it as a daemon flag.
///
/// # Examples
///
/// ```
/// use mentisdb::cli::is_subcommand;
///
/// assert!(is_subcommand("backup"));
/// assert!(is_subcommand("thought"));
/// assert!(!is_subcommand("--headless"));
/// ```
#[must_use]
pub fn is_subcommand(word: &str) -> bool {
    matches!(
        word,
        "setup"
            | "wizard"
            | "add"
            | "backup"
            | "restore"
            | "bearertoken"
            | "cert"
            | "key"
            | "migrate"
    ) || remote::is_group(&catalog::commands(), word)
}

/// Run the embedded CLI with caller-provided streams.
pub fn run_with_io<I, T>(
    args: I,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> ExitCode
where
    I: IntoIterator<Item = T>,
    T: Into<OsString>,
{
    let argv: Vec<OsString> = args.into_iter().map(Into::into).collect();
    let is_daemon_command = argv
        .get(1)
        .is_some_and(|word| remote::is_group(&catalog::commands(), &word.to_string_lossy()));
    match parse_args(argv) {
        Ok(CliCommand::Help) => {
            let _ = write!(out, "{}", args::help_text());
            ExitCode::SUCCESS
        }
        Ok(CliCommand::SetupHelp) => {
            let _ = write!(out, "{}", setup_help_text());
            ExitCode::SUCCESS
        }
        Ok(CliCommand::WizardHelp) => {
            let _ = write!(out, "{}", wizard_help_text());
            ExitCode::SUCCESS
        }
        Ok(CliCommand::AddHelp) => {
            let _ = write!(out, "{}", add_help_text());
            ExitCode::SUCCESS
        }
        Ok(CliCommand::KeyHelp) => {
            let _ = write!(out, "{}", key::KEY_HELP);
            ExitCode::SUCCESS
        }
        Ok(CliCommand::MigrateHelp) => {
            let _ = write!(out, "{}", migrate::MIGRATE_HELP);
            ExitCode::SUCCESS
        }
        Ok(CliCommand::Migrate(command)) => {
            match migrate::run_migrate(&command, resolve_mentisdb_dir, out) {
                Ok(true) => ExitCode::SUCCESS,
                Ok(false) => ExitCode::from(1),
                Err(error) => {
                    let _ = writeln!(err, "migrate failed: {error}");
                    ExitCode::from(1)
                }
            }
        }
        Ok(CliCommand::Key(command)) => match key::run_key(&command, out) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                let _ = writeln!(err, "key failed: {error}");
                ExitCode::from(1)
            }
        },
        Ok(CliCommand::RemoteHelp(text)) => {
            let _ = write!(out, "{text}");
            ExitCode::SUCCESS
        }
        Ok(CliCommand::BackupHelp) => {
            let _ = write!(out, "{}", backup_help_text());
            ExitCode::SUCCESS
        }
        Ok(CliCommand::RestoreHelp) => {
            let _ = write!(out, "{}", restore_help_text());
            ExitCode::SUCCESS
        }
        Ok(CliCommand::BearerTokenHelp) => {
            let _ = write!(out, "{}", bearer_token_help_text());
            ExitCode::SUCCESS
        }
        Ok(CliCommand::CertHelp) => {
            let _ = write!(out, "{}", cert_help_text());
            ExitCode::SUCCESS
        }
        Ok(CliCommand::Setup(command)) => match setup::run_setup(&command, input, out) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                let _ = writeln!(err, "setup failed: {error}");
                ExitCode::from(1)
            }
        },
        Ok(CliCommand::Wizard(command)) => match wizard::run_wizard(&command, input, out) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                let _ = writeln!(err, "wizard failed: {error}");
                ExitCode::from(1)
            }
        },
        Ok(CliCommand::Add(command)) => match run_add(&command, out, err) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                let _ = writeln!(err, "add failed: {error}");
                ExitCode::from(1)
            }
        },
        Ok(CliCommand::Remote(invocation)) => match client::run(&invocation, input, out) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                let _ = writeln!(err, "{} failed: {error}", invocation.command);
                ExitCode::from(1)
            }
        },
        Ok(CliCommand::Backup(command)) => match run_backup(&command, out, err) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                let _ = writeln!(err, "backup failed: {error}");
                ExitCode::from(1)
            }
        },
        Ok(CliCommand::Restore(command)) => match run_restore(&command, input, out, err) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                let _ = writeln!(err, "restore failed: {error}");
                ExitCode::from(1)
            }
        },
        Ok(CliCommand::BearerToken(command)) => match run_bearer_token(&command, out, err) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                let _ = writeln!(err, "bearertoken failed: {error}");
                ExitCode::from(1)
            }
        },
        Ok(CliCommand::Cert(command)) => match cert::run_cert(&command, out, err) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                let _ = writeln!(err, "cert failed: {error}");
                ExitCode::from(1)
            }
        },
        Err(message) => {
            let _ = writeln!(err, "{message}");
            // Daemon commands name their own `--help`; the full overview is noise there.
            if !is_daemon_command {
                let _ = writeln!(err);
                let _ = write!(err, "{}", args::help_text());
            }
            ExitCode::from(2)
        }
    }
}

fn run_bearer_token(
    cmd: &BearerTokenCommand,
    out: &mut dyn Write,
    _err: &mut dyn Write,
) -> Result<(), String> {
    match cmd {
        BearerTokenCommand::Create { alias, scope, dir } => {
            let store = BearerTokenStore::new(resolve_mentisdb_dir(dir));
            let created = store
                .create(alias, scope.clone())
                .map_err(|error| error.to_string())?;
            writeln!(out, "alias: {}", created.record.alias).map_err(|e| e.to_string())?;
            writeln!(out, "scope: {}", created.record.scope).map_err(|e| e.to_string())?;
            writeln!(out, "token: {}", created.token).map_err(|e| e.to_string())?;
            writeln!(out, "export MENTISDB_MCP_TOKEN=\"{}\"", created.token)
                .map_err(|e| e.to_string())?;
            Ok(())
        }
        BearerTokenCommand::List { scope_filter, dir } => {
            let store = BearerTokenStore::new(resolve_mentisdb_dir(dir));
            let records = store
                .list()
                .map_err(|error| error.to_string())?
                .into_iter()
                .filter(|record| scope_matches_filter(&record.scope, scope_filter))
                .collect::<Vec<_>>();
            if records.is_empty() {
                writeln!(out, "No bearer tokens.").map_err(|e| e.to_string())?;
                return Ok(());
            }
            let rows = records
                .iter()
                .map(|record| {
                    let status = if record.is_active() {
                        "active"
                    } else {
                        "revoked"
                    };
                    (
                        record.alias.clone(),
                        status.to_string(),
                        record.scope.to_string(),
                        record.created_at.to_rfc3339(),
                        record
                            .last_used_at
                            .map(|ts| ts.to_rfc3339())
                            .unwrap_or_else(|| "-".to_string()),
                    )
                })
                .collect::<Vec<_>>();
            let alias_width = table_width("alias", rows.iter().map(|row| row.0.as_str()));
            let status_width = table_width("status", rows.iter().map(|row| row.1.as_str()));
            let scope_width = table_width("scope", rows.iter().map(|row| row.2.as_str()));
            let created_width = table_width("created_at", rows.iter().map(|row| row.3.as_str()));
            let last_used_width =
                table_width("last_used_at", rows.iter().map(|row| row.4.as_str()));

            writeln!(
                out,
                "{:<alias_width$} {:<status_width$} {:<scope_width$} {:<created_width$} {:<last_used_width$}",
                "alias", "status", "scope", "created_at", "last_used_at"
            )
            .map_err(|e| e.to_string())?;
            for (alias, status, scope, created_at, last_used_at) in rows {
                writeln!(
                    out,
                    "{:<alias_width$} {:<status_width$} {:<scope_width$} {:<created_width$} {:<last_used_width$}",
                    alias,
                    status,
                    scope,
                    created_at,
                    last_used_at
                )
                .map_err(|e| e.to_string())?;
            }
            Ok(())
        }
        BearerTokenCommand::Revoke { alias, dir } => {
            let store = BearerTokenStore::new(resolve_mentisdb_dir(dir));
            let record = store.revoke(alias).map_err(|error| error.to_string())?;
            writeln!(out, "revoked bearer token: {}", record.alias).map_err(|e| e.to_string())
        }
        BearerTokenCommand::Remove { alias, dir } => {
            let store = BearerTokenStore::new(resolve_mentisdb_dir(dir));
            let record = store.delete(alias).map_err(|error| error.to_string())?;
            writeln!(out, "deleted bearer token: {}", record.alias).map_err(|e| e.to_string())
        }
    }
}

fn table_width<'a>(header: &str, values: impl Iterator<Item = &'a str>) -> usize {
    values.map(str::len).max().unwrap_or(0).max(header.len())
}

fn scope_matches_filter(scope: &BearerTokenScope, filter: &Option<BearerTokenScope>) -> bool {
    match filter {
        None => true,
        Some(BearerTokenScope::Global) => matches!(scope, BearerTokenScope::Global),
        Some(filter) => filter
            .chain_keys()
            .unwrap_or_default()
            .iter()
            .chain(filter.read_only_chain_keys())
            .all(|chain_key| scope.allows_read(chain_key)),
    }
}

fn resolve_mentisdb_dir(dir: &Option<String>) -> PathBuf {
    dir.as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(default_mentisdb_dir)
}

/// Build the JSON body for the `add` subcommand.
///
/// `thought_type` is required by the REST API and is always emitted: it
/// defaults to `fact-learned` when `--type` is omitted, matching the documented
/// CLI behavior. An explicit `--type` is validated locally against
/// [`crate::ThoughtType`], so a typo fails with the list of valid types instead
/// of an opaque server-side rejection. Content is checked the same way, with
/// [`crate::ThoughtInput::check_content`].
pub fn build_add_body(cmd: &AddCommand) -> Result<serde_json::Value, String> {
    crate::ThoughtInput::check_content(&cmd.content).map_err(|error| error.to_string())?;
    let thought_type = match cmd.thought_type.as_deref() {
        Some(raw) => raw
            .parse::<crate::ThoughtType>()
            .map_err(|error| error.to_string())?
            .as_str(),
        None => crate::ThoughtType::FactLearned.as_str(),
    };

    let mut body = serde_json::Map::new();
    body.insert(
        "content".to_string(),
        serde_json::Value::String(cmd.content.clone()),
    );
    body.insert(
        "thought_type".to_string(),
        serde_json::Value::String(thought_type.to_string()),
    );
    if let Some(ref scope) = cmd.scope {
        body.insert(
            "scope".to_string(),
            serde_json::Value::String(scope.clone()),
        );
    }
    if !cmd.tags.is_empty() {
        body.insert(
            "tags".to_string(),
            serde_json::Value::Array(
                cmd.tags
                    .iter()
                    .map(|tag| serde_json::Value::String(tag.clone()))
                    .collect(),
            ),
        );
    }
    if let Some(ref agent_id) = cmd.agent_id {
        body.insert(
            "agent_id".to_string(),
            serde_json::Value::String(agent_id.clone()),
        );
    }
    if let Some(ref chain_key) = cmd.chain_key {
        body.insert(
            "chain_key".to_string(),
            serde_json::Value::String(chain_key.clone()),
        );
    }
    Ok(serde_json::Value::Object(body))
}

fn run_add(cmd: &AddCommand, out: &mut dyn Write, _err: &mut dyn Write) -> Result<(), String> {
    let body = build_add_body(cmd)?;
    let url = format!("{}/v1/thoughts", cmd.url.trim_end_matches('/'));
    let response = ureq::post(&url)
        .send_json(body)
        .map_err(|e| format!("POST {url}: {e}"))?;
    let json: serde_json::Value = response
        .into_body()
        .read_json()
        .map_err(|e| format!("parse response: {e}"))?;
    let _ = writeln!(
        out,
        "{}",
        serde_json::to_string_pretty(&json).unwrap_or_default()
    );
    Ok(())
}

fn run_backup(
    cmd: &BackupCommand,
    out: &mut dyn Write,
    _err: &mut dyn Write,
) -> Result<(), String> {
    let source_dir = cmd
        .source_dir
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(default_mentisdb_dir);

    if !source_dir.exists() {
        return Err(format!(
            "source directory does not exist: {}",
            source_dir.display()
        ));
    }

    // Ask the daemon that owns the directory to write what it still holds.
    match flush_owner(&source_dir) {
        Ok(true) => {
            let _ = writeln!(out, "Daemon detected — chains flushed.");
        }
        Ok(false) => {
            let _ = writeln!(out, "Daemon not running — capturing files as-is.");
        }
        Err(reason) if cmd.flush => {
            return Err(format!(
                "{reason}; --flush requires a flush, so no archive was written"
            ));
        }
        Err(reason) => {
            let _ = writeln!(
                out,
                "Warning: {reason}. Recent thoughts may be missing from this backup."
            );
        }
    }

    // Named here, once: a generated name holds the time.
    let output = cmd
        .output_path
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(crate::backup::generate_backup_filename()));

    let options = BackupOptions {
        source_dir,
        output_path: Some(output.clone()),
        flush_before_backup: cmd.flush,
        include_tls: cmd.include_tls,
    };

    let manifest = create_backup(&options).map_err(|e| format!("create_backup: {e}"))?;

    writeln!(out, "Backup created: {}", output.display()).map_err(|e| e.to_string())?;
    writeln!(
        out,
        "  {} files, {} bytes total, {} chains",
        manifest.files.len(),
        manifest.total_uncompressed_bytes,
        manifest.chain_count
    )
    .map_err(|e| e.to_string())?;
    writeln!(out, "  mentisdb version: {}", manifest.mentisdb_version)
        .map_err(|e| e.to_string())?;
    writeln!(out, "  {}", crate::backup::OPERATOR_KEY_BACKUP_REMINDER)
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn run_restore(
    cmd: &RestoreCommand,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
    _err: &mut dyn Write,
) -> Result<(), String> {
    let archive_path = PathBuf::from(&cmd.archive_path);
    if !archive_path.exists() {
        return Err(format!(
            "backup archive not found: {}",
            archive_path.display()
        ));
    }

    let target_dir = cmd
        .target_dir
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(default_mentisdb_dir);

    let files = list_backup_contents(archive_path.clone())
        .map_err(|e| format!("list_backup_contents: {e}"))?;

    let required_count = files.iter().filter(|f| f.required).count();
    let optional_count = files.len() - required_count;

    writeln!(out, "Restore archive: {}", archive_path.display()).map_err(|e| e.to_string())?;
    writeln!(
        out,
        "  {} files ({} required, {} optional)",
        files.len(),
        required_count,
        optional_count
    )
    .map_err(|e| e.to_string())?;
    writeln!(out, "  Target directory: {}", target_dir.display()).map_err(|e| e.to_string())?;

    if cmd.overwrite {
        writeln!(out, "  Mode: overwrite existing files").map_err(|e| e.to_string())?;
    } else {
        writeln!(out, "  Mode: preserve existing files (idempotent)").map_err(|e| e.to_string())?;
    }
    writeln!(out).map_err(|e| e.to_string())?;

    // Restoring writes chain files: never while a daemon owns the directory.
    // Said before asking anything; the claim itself waits for the answer,
    // because it changes files.
    if DataDirLock::is_held(&target_dir).map_err(|e| e.to_string())? {
        return Err(DataDirLock::in_use(&target_dir).to_string());
    }

    // Interactive prompt if there are conflicting files and --overwrite not passed.
    // A confirmed answer enables chain-scoped overwrite. The restore engine
    // still preserves and merges the local registry instead of replacing the
    // whole target instance.
    let mut overwrite = cmd.overwrite;
    if !overwrite && !cmd.yes {
        let existing: Vec<&str> = files
            .iter()
            .filter(|f| target_dir.join(&f.relative_path).exists())
            .map(|f| f.relative_path.as_str())
            .collect();

        if !existing.is_empty() {
            let conflict_list = existing.join("\n  ");
            let question = format!(
                "The following files already exist in the target directory:\n\n  {}\n\nAllow chain-scoped overwrite where a safe merge is not possible?",
                conflict_list
            );
            let answer =
                boxed_yn_prompt(out, &question, false, input).map_err(|e| e.to_string())?;
            if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
                let _ = writeln!(out, "Restore cancelled — no files were modified.");
                return Ok(());
            }
            overwrite = true;
        }
    }

    let _lock = DataDirLock::claim(&target_dir).map_err(|e| e.to_string())?;
    let report = restore_backup_with_report(
        archive_path,
        target_dir.clone(),
        RestoreOptions { overwrite },
    )
    .map_err(|e| format!("restore_backup: {e}"))?;

    writeln!(out, "Chains:").map_err(|e| e.to_string())?;
    for chain in &report.chains {
        writeln!(out, "  {}: {}", chain.chain_key, chain.outcome).map_err(|e| e.to_string())?;
    }
    let failed = report
        .chains
        .iter()
        .filter(|chain| matches!(chain.outcome, RestoreOutcome::NotRestored(_)))
        .count();
    if failed > 0 {
        return Err(format!(
            "restore incomplete: {failed} chain(s) were not restored, listed above"
        ));
    }

    writeln!(out, "Restore complete.").map_err(|e| e.to_string())?;
    writeln!(out, "{}", crate::backup::OPERATOR_KEY_BACKUP_REMINDER).map_err(|e| e.to_string())?;
    Ok(())
}

/// Environment variable holding the bearer token the CLI sends to a running
/// daemon (needed when `MENTISDB_BEARER_TOKEN_ACCESS=true`).
pub const BEARER_TOKEN_ENV: &str = "MENTISDB_BEARER_TOKEN";

/// Build the `Authorization` header value for daemon requests.
///
/// Returns `None` for a missing or blank token, otherwise `Bearer <token>`
/// with surrounding whitespace trimmed.
pub fn bearer_authorization_header(token: Option<&str>) -> Option<String> {
    token
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .map(|token| format!("Bearer {token}"))
}

/// Ask the process that holds `data_dir` to flush its chains.
///
/// `Ok(false)` when no process holds it, and then nothing is sent. The bearer
/// token goes only to the address that the holder itself published there.
///
/// # Errors
///
/// Why the holder's latest thoughts may not be on disk.
fn flush_owner(data_dir: &Path) -> Result<bool, String> {
    match DataDirLock::is_held(data_dir) {
        Ok(false) => return Ok(false),
        Ok(true) => {}
        Err(error) => {
            return Err(format!(
                "cannot tell whether a daemon is using {}: {error}",
                data_dir.display()
            ))
        }
    }
    let Some(url) = DataDirLock::published_rest_url(data_dir) else {
        return Err(format!(
            "{} is in use by a process that published no REST address on this machine, so nothing was flushed",
            data_dir.display()
        ));
    };
    // No redirects and no proxy: the request carries the bearer token.
    let mut request = ureq::post(format!("{url}/v1/admin/flush"))
        .config()
        .max_redirects(0)
        .proxy(None)
        .http_status_as_error(false)
        .build();
    let token = std::env::var(BEARER_TOKEN_ENV).ok();
    if let Some(value) = bearer_authorization_header(token.as_deref()) {
        request = request.header("Authorization", value);
    }
    let mut response = request
        .send_empty()
        .map_err(|error| format!("could not reach the daemon at {url}: {error}"))?;
    let status = response.status().as_u16();
    if status == 200 {
        return Ok(true);
    }
    let body = response.body_mut().read_to_string().unwrap_or_default();
    let failed_chains = serde_json::from_str::<serde_json::Value>(&body)
        .ok()
        .and_then(|body| {
            let chains = body.get("failed_chains")?.as_array()?;
            let names: Vec<&str> = chains.iter().filter_map(|chain| chain.as_str()).collect();
            Some(names.join(", "))
        });
    Err(match (failed_chains, status) {
        (Some(chains), _) => format!("the daemon could not flush these chains: {chains}"),
        (None, 401 | 403) => format!(
            "the daemon refused the flush (HTTP {status}); set {BEARER_TOKEN_ENV} to a global token"
        ),
        (None, _) => format!("the daemon did not flush (HTTP {status})"),
    })
}
