//! CLI automation interface for `xmres`.

use std::io::{self, IsTerminal, Read, Write};
use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use tokio_util::sync::CancellationToken;
use xmres_app::{ExecuteOptions, WorkspaceService};
use xmres_core::{Environment, ExecutionResult, format_bytes, openapi};
use xmres_http_client::HttpClient;
use xmres_storage::history::HistoryStore;

#[derive(Debug, Parser)]
#[command(
    name = "xmres",
    version,
    about = "Fast, keyboard-first API engineering toolkit"
)]
struct Cli {
    #[arg(
        long,
        global = true,
        help = "Project root directory (defaults to current dir)"
    )]
    project: Option<PathBuf>,

    #[arg(long, global = true, help = "Disable colored output")]
    no_color: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Initialize a new .xmres project in the workspace
    Init {
        #[arg(long)]
        name: Option<String>,
    },
    /// Execute a saved request (e.g. `xmres request users.list`)
    Request {
        /// Request identifier (`id` or `collection.request_id`)
        target: String,
        #[arg(long)]
        env: Option<String>,
        #[arg(long, help = "Print cURL command instead of sending (secrets masked by default)")]
        curl: bool,
        #[arg(long, help = "Reveal resolved secret values when printing --curl")]
        show_secrets: bool,
        #[arg(long, help = "Output masked ExecutionResult as JSON")]
        json: bool,
    },
    /// Run assertion tests for a collection or all collections
    Test {
        /// Optional collection id; runs all collections if omitted
        collection: Option<String>,
        #[arg(long)]
        env: Option<String>,
        #[arg(long, help = "Output masked test results as JSON")]
        json: bool,
    },
    /// Import API specs
    Import {
        #[command(subcommand)]
        kind: ImportKind,
    },
    /// View or search masked request execution history
    History {
        #[arg(long)]
        search: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Manage local or keyring secrets
    Secret {
        #[command(subcommand)]
        action: SecretAction,
    },
    /// Manage project environments and variables
    Env {
        #[command(subcommand)]
        action: EnvAction,
    },
}

#[derive(Debug, Subcommand)]
enum ImportKind {
    /// Import an OpenAPI 3.0 YAML or JSON file into a collection
    Openapi {
        file: PathBuf,
        #[arg(long, default_value = "imported")]
        collection: String,
    },
}

#[derive(Debug, Subcommand)]
enum SecretAction {
    /// Store a secret value for an environment (reads from --stdin or hidden prompt if value omitted)
    Set {
        env: String,
        key: String,
        /// Optional inline value (prefer omitting or using --stdin to avoid shell history)
        value: Option<String>,
        #[arg(long, help = "Read secret value from stdin")]
        stdin: bool,
        #[arg(long, help = "Store in OS keyring instead of .xmres/.secrets.local")]
        keyring: bool,
    },
}

#[derive(Debug, Subcommand)]
enum EnvAction {
    /// List all environments in the project
    List {
        #[arg(long, help = "Output environments as JSON")]
        json: bool,
    },
    /// Show variables and secret references for an environment
    Show {
        name: String,
        #[arg(long, help = "Output environment as JSON")]
        json: bool,
    },
    /// Create a new environment
    Create { name: String },
    /// Rename an existing environment
    Rename { old_name: String, new_name: String },
    /// Delete an environment (cannot delete the last remaining environment)
    Delete { name: String },
    /// Set the project's default environment
    Default { name: String },
    /// Set a variable in an environment
    Set {
        env: String,
        key: String,
        value: String,
    },
    /// Remove a variable from an environment
    Unset { env: String, key: String },
}

pub async fn run() -> Result<i32> {
    let cli = Cli::parse();
    let root = match cli.project {
        Some(p) => p,
        None => std::env::current_dir()?,
    };
    let svc = WorkspaceService::new(&root);

    match cli.command {
        Commands::Init { name } => {
            let proj_name = name.unwrap_or_else(|| {
                root.file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("xmres-project")
                    .to_string()
            });
            let cfg = svc.store().init_project(&proj_name)?;
            println!(
                "Initialized xmres project `{}` at {}",
                cfg.name,
                svc.store().xmres_dir().display()
            );
            Ok(0)
        }
        Commands::Request {
            target,
            env,
            curl: as_curl,
            show_secrets,
            json,
        } => {
            let proj = svc.store().load_project()?;
            let req = svc.find_request(&target)?;
            let selected_env = env.as_deref().or(proj.default_environment.as_deref());
            let strict_env = env.is_some();

            if as_curl {
                let cmd = svc.to_curl(&req, selected_env, strict_env, show_secrets)?;
                println!("{cmd}");
                return Ok(0);
            }

            let client = HttpClient::new();
            let executed = svc
                .execute_request(
                    &client,
                    &req,
                    ExecuteOptions {
                        env_name: selected_env,
                        strict_env,
                        default_timeout_ms: proj.timeout_ms,
                        record_history: true,
                    },
                    CancellationToken::new(),
                )
                .await?;

            let masked = executed.masked();
            if json {
                println!("{}", serde_json::to_string_pretty(&masked)?);
            } else {
                print_execution_summary(&masked);
            }

            Ok(if executed.result.is_success() { 0 } else { 1 })
        }
        Commands::Test {
            collection,
            env,
            json,
        } => {
            let proj = svc.store().load_project()?;
            let selected_env = env.as_deref().or(proj.default_environment.as_deref());
            let strict_env = env.is_some();

            // Validate environment up front if explicitly passed.
            let _ = svc.build_variable_context(selected_env, strict_env)?;

            let cols = match collection {
                Some(id) => vec![svc.store().load_collection(&id)?],
                None => svc.store().list_collections()?,
            };

            let client = HttpClient::new();
            let mut results = Vec::new();
            let mut failed = 0usize;

            for col in cols {
                for req in col.requests {
                    let res = match svc
                        .execute_request(
                            &client,
                            &req,
                            ExecuteOptions {
                                env_name: selected_env,
                                strict_env,
                                default_timeout_ms: proj.timeout_ms,
                                record_history: true,
                            },
                            CancellationToken::new(),
                        )
                        .await
                    {
                        Ok(executed) => executed.masked(),
                        Err(err) => WorkspaceService::resolution_error_result(&req, &err),
                    };

                    if !res.is_success() {
                        failed += 1;
                    }
                    results.push(res);
                }
            }

            if json {
                println!("{}", serde_json::to_string_pretty(&results)?);
            } else {
                for r in &results {
                    print_execution_summary(r);
                }
                println!(
                    "\nSummary: {} total, {} passed, {} failed",
                    results.len(),
                    results.len() - failed,
                    failed
                );
            }

            Ok(if failed == 0 { 0 } else { 1 })
        }
        Commands::Import { kind } => match kind {
            ImportKind::Openapi { file, collection } => {
                if !svc.store().is_initialized() {
                    let name = root
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("xmres-project");
                    svc.store().init_project(name)?;
                }
                let raw = std::fs::read_to_string(&file)
                    .with_context(|| format!("failed reading {}", file.display()))?;
                let col = openapi::import_openapi(&raw, &collection)?;
                let count = col.requests.len();
                svc.store().save_collection(&col)?;
                println!("Imported {count} requests into collection `{}`", col.id);
                Ok(0)
            }
        },
        Commands::History { search, limit } => {
            let db_path = svc.store().history_db_path();
            let entries = tokio::task::spawn_blocking(move || {
                let history = HistoryStore::open(&db_path)?;
                match search {
                    Some(q) => history.search(&q, limit),
                    None => history.list_recent(limit),
                }
            })
            .await??;

            for e in entries {
                let status = e
                    .status
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| "ERR".to_string());
                println!(
                    "{} | {:<6} | {:>3} | {:>4}ms | {}",
                    e.timestamp.format("%Y-%m-%d %H:%M:%S"),
                    e.method,
                    status,
                    e.duration_ms,
                    e.resolved_url
                );
            }
            Ok(0)
        }
        Commands::Secret { action } => match action {
            SecretAction::Set {
                env,
                key,
                value,
                stdin,
                keyring,
            } => {
                let secret_value = read_secret_value(value, stdin, &key)?;
                if keyring {
                    svc.secrets().set_keyring(&env, &key, &secret_value)?;
                    println!("Stored secret `{key}` for env `{env}` in OS keyring");
                } else {
                    svc.secrets().set_local(&env, &key, &secret_value)?;
                    println!("Stored secret `{key}` for env `{env}` in .xmres/.secrets.local");
                }
                Ok(0)
            }
        },
        Commands::Env { action } => handle_env_command(&svc, action),
    }
}

fn read_secret_value(value: Option<String>, force_stdin: bool, key: &str) -> Result<String> {
    if !force_stdin
        && let Some(v) = value
    {
        return Ok(v);
    }

    if !force_stdin && io::stdin().is_terminal() {
        eprint!("Enter secret value for `{key}`: ");
        let _ = io::stderr().flush();
        let line = read_hidden_line()?;
        eprintln!();
        let trimmed = line.trim_end_matches(['\r', '\n']).to_string();
        if trimmed.is_empty() {
            anyhow::bail!("secret value cannot be empty");
        }
        return Ok(trimmed);
    }

    let mut buf = String::new();
    io::stdin().read_to_string(&mut buf)?;
    let trimmed = buf.trim_end_matches(['\r', '\n']).to_string();
    if trimmed.is_empty() {
        anyhow::bail!("secret value from stdin cannot be empty");
    }
    Ok(trimmed)
}

#[cfg(unix)]
fn read_hidden_line() -> Result<String> {
    let _ = std::process::Command::new("stty")
        .arg("-echo")
        .status();
    let mut line = String::new();
    let read_res = io::stdin().read_line(&mut line);
    let _ = std::process::Command::new("stty")
        .arg("echo")
        .status();
    read_res?;
    Ok(line)
}

#[cfg(not(unix))]
fn read_hidden_line() -> Result<String> {
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    Ok(line)
}

fn handle_env_command(svc: &WorkspaceService, action: EnvAction) -> Result<i32> {
    let store = svc.store();
    match action {
        EnvAction::List { json } => {
            let envs = store.list_environments()?;
            let default_env = store
                .load_project()
                .ok()
                .and_then(|p| p.default_environment);
            if json {
                let payload: Vec<serde_json::Value> = envs
                    .iter()
                    .map(|e| {
                        serde_json::json!({
                            "name": e.name,
                            "default": default_env.as_deref() == Some(e.name.as_str()),
                            "variables": e.variables.len(),
                            "secrets": e.secrets.len(),
                        })
                    })
                    .collect();
                println!("{}", serde_json::to_string_pretty(&payload)?);
            } else {
                for e in envs {
                    let mark = if default_env.as_deref() == Some(e.name.as_str()) {
                        " (default)"
                    } else {
                        ""
                    };
                    println!(
                        "{}{} — {} vars, {} secrets",
                        e.name,
                        mark,
                        e.variables.len(),
                        e.secrets.len()
                    );
                }
            }
            Ok(0)
        }
        EnvAction::Show { name, json } => {
            let env = store.load_environment(&name)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&env)?);
            } else {
                println!("Environment: {}", env.name);
                println!("Variables ({}):", env.variables.len());
                for (k, v) in &env.variables {
                    println!("  {k} = {v}");
                }
                println!("Secrets ({}):", env.secrets.len());
                for (k, sref) in &env.secrets {
                    println!("  {k} = •••• ({:?})", sref.source);
                }
            }
            Ok(0)
        }
        EnvAction::Create { name } => {
            let trimmed = name.trim();
            if store.load_environment(trimmed).is_ok() {
                anyhow::bail!("environment `{trimmed}` already exists");
            }
            let env = Environment {
                name: trimmed.to_string(),
                ..Default::default()
            };
            store.save_environment(&env)?;
            println!("Created environment `{}`", env.name);
            Ok(0)
        }
        EnvAction::Rename { old_name, new_name } => {
            let renamed = svc.rename_environment(&old_name, &new_name)?;
            println!("Renamed environment `{old_name}` -> `{}`", renamed.name);
            Ok(0)
        }
        EnvAction::Delete { name } => {
            svc.delete_environment(&name)?;
            println!("Deleted environment `{name}`");
            Ok(0)
        }
        EnvAction::Default { name } => {
            store.set_default_environment(&name)?;
            println!("Default environment set to `{name}`");
            Ok(0)
        }
        EnvAction::Set { env, key, value } => {
            let mut e = store.load_environment(&env)?;
            e.variables.insert(key.clone(), value);
            store.save_environment(&e)?;
            println!("Set `{key}` in environment `{env}`");
            Ok(0)
        }
        EnvAction::Unset { env, key } => {
            let mut e = store.load_environment(&env)?;
            if e.variables.remove(&key).is_none() {
                anyhow::bail!("variable `{key}` not found in environment `{env}`");
            }
            store.save_environment(&e)?;
            println!("Removed `{key}` from environment `{env}`");
            Ok(0)
        }
    }
}

fn print_execution_summary(res: &ExecutionResult) {
    match &res.response {
        Some(resp) => {
            let ttfb = resp
                .ttfb_ms
                .map(|t| format!(" (TTFB {t}ms)"))
                .unwrap_or_default();
            let trunc = if resp.truncated { " [truncated]" } else { "" };
            println!(
                "{} {} -> {} {} ({}ms{}, {}{})",
                res.method,
                res.resolved_url,
                resp.status,
                resp.status_text,
                res.duration_ms,
                ttfb,
                format_bytes(resp.size_bytes),
                trunc,
            );
        }
        None => {
            println!(
                "{} {} -> ERROR: {}",
                res.method,
                res.resolved_url,
                res.error.as_deref().unwrap_or("unknown error")
            );
        }
    }
    for a in &res.assertions {
        let mark = if a.passed { "✓ PASS" } else { "✗ FAIL" };
        println!("  [{mark}] {} ({})", a.expression, a.message);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cli_subcommands() {
        let cli =
            Cli::try_parse_from(["xmres", "test", "users", "--env", "staging", "--json"]).unwrap();
        assert!(matches!(
            cli.command,
            Commands::Test {
                collection: Some(_),
                env: Some(_),
                json: true
            }
        ));

        let req_cli = Cli::try_parse_from([
            "xmres",
            "request",
            "users.list",
            "--curl",
            "--show-secrets",
        ])
        .unwrap();
        assert!(matches!(
            req_cli.command,
            Commands::Request {
                curl: true,
                show_secrets: true,
                ..
            }
        ));

        let secret_cli =
            Cli::try_parse_from(["xmres", "secret", "set", "local", "api_key", "--stdin"])
                .unwrap();
        assert!(matches!(
            secret_cli.command,
            Commands::Secret {
                action: SecretAction::Set {
                    value: None,
                    stdin: true,
                    ..
                }
            }
        ));

        let env_cli =
            Cli::try_parse_from(["xmres", "env", "set", "local", "base_url", "http://x"]).unwrap();
        assert!(matches!(
            env_cli.command,
            Commands::Env {
                action: EnvAction::Set { .. }
            }
        ));
    }
}
