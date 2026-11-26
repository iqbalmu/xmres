//! CLI automation interface for `xmres`.

use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use tokio_util::sync::CancellationToken;
use xmres_core::testing::evaluate_assertions;
use xmres_core::{Environment, ExecutionResult, RequestSpec, VariableContext, curl, openapi};
use xmres_http_client::HttpClient;
use xmres_secrets::{CompositeSecretStore, SecretStore};
use xmres_storage::{ProjectStore, history::HistoryStore};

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
        #[arg(long, help = "Print cURL command instead of sending")]
        curl: bool,
        #[arg(long, help = "Output ExecutionResult as JSON")]
        json: bool,
    },
    /// Run assertion tests for a collection or all collections
    Test {
        /// Optional collection id; runs all collections if omitted
        collection: Option<String>,
        #[arg(long)]
        env: Option<String>,
        #[arg(long, help = "Output test results as JSON")]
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
    /// Store a secret value for an environment
    Set {
        env: String,
        key: String,
        value: String,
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
    let store = ProjectStore::new(&root);

    match cli.command {
        Commands::Init { name } => {
            let proj_name = name.unwrap_or_else(|| {
                root.file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("xmres-project")
                    .to_string()
            });
            let cfg = store.init_project(&proj_name)?;
            println!(
                "Initialized xmres project `{}` at {}",
                cfg.name,
                store.xmres_dir().display()
            );
            Ok(0)
        }
        Commands::Request {
            target,
            env,
            curl: as_curl,
            json,
        } => {
            let proj = store.load_project()?;
            let req = find_request(&store, &target)?;
            let (ctx, secrets) = build_variable_context(
                &store,
                env.as_deref().or(proj.default_environment.as_deref()),
            )?;
            let resolved = ctx.resolve_request(&req)?;

            if as_curl {
                println!("{}", curl::to_curl(&resolved));
                return Ok(0);
            }

            let client = HttpClient::new();
            let mut result = client
                .execute(&resolved, proj.timeout_ms, CancellationToken::new())
                .await;
            result.assertions = evaluate_assertions(&req.tests, result.response.as_ref());

            if let Ok(history) = HistoryStore::open(&store.history_db_path()) {
                let s_refs: Vec<&str> = secrets.iter().map(String::as_str).collect();
                let _ = history.record(&result, &s_refs);
            }

            if json {
                println!("{}", serde_json::to_string_pretty(&result)?);
            } else {
                print_execution_summary(&result);
            }

            Ok(if result.is_success() { 0 } else { 1 })
        }
        Commands::Test {
            collection,
            env,
            json,
        } => {
            let proj = store.load_project()?;
            let (ctx, secrets) = build_variable_context(
                &store,
                env.as_deref().or(proj.default_environment.as_deref()),
            )?;
            let cols = match collection {
                Some(id) => vec![store.load_collection(&id)?],
                None => store.list_collections()?,
            };

            let client = HttpClient::new();
            let history = HistoryStore::open(&store.history_db_path()).ok();
            let s_refs: Vec<&str> = secrets.iter().map(String::as_str).collect();

            let mut results = Vec::new();
            let mut failed = 0usize;

            for col in cols {
                for req in col.requests {
                    let resolved = ctx.resolve_request(&req)?;
                    let mut res = client
                        .execute(&resolved, proj.timeout_ms, CancellationToken::new())
                        .await;
                    res.assertions = evaluate_assertions(&req.tests, res.response.as_ref());
                    if let Some(h) = &history {
                        let _ = h.record(&res, &s_refs);
                    }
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
                if !store.is_initialized() {
                    let name = root
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("xmres-project");
                    store.init_project(name)?;
                }
                let raw = std::fs::read_to_string(&file)
                    .with_context(|| format!("failed reading {}", file.display()))?;
                let col = openapi::import_openapi(&raw, &collection)?;
                let count = col.requests.len();
                store.save_collection(&col)?;
                println!("Imported {count} requests into collection `{}`", col.id);
                Ok(0)
            }
        },
        Commands::History { search, limit } => {
            let history = HistoryStore::open(&store.history_db_path())?;
            let entries = match search {
                Some(q) => history.search(&q, limit)?,
                None => history.list_recent(limit)?,
            };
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
                keyring,
            } => {
                let secret_store = CompositeSecretStore::new(store.xmres_dir());
                if keyring {
                    secret_store.set_keyring(&env, &key, &value)?;
                    println!("Stored secret `{key}` for env `{env}` in OS keyring");
                } else {
                    secret_store.set_local(&env, &key, &value)?;
                    println!("Stored secret `{key}` for env `{env}` in .xmres/.secrets.local");
                }
                Ok(0)
            }
        },
        Commands::Env { action } => handle_env_command(&store, action),
    }
}

fn handle_env_command(store: &ProjectStore, action: EnvAction) -> Result<i32> {
    let secret_store = CompositeSecretStore::new(store.xmres_dir());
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
            let renamed = store.rename_environment(&old_name, &new_name)?;
            secret_store.rename_env(&old_name, &renamed.name)?;
            println!("Renamed environment `{old_name}` -> `{}`", renamed.name);
            Ok(0)
        }
        EnvAction::Delete { name } => {
            store.delete_environment(&name)?;
            secret_store.delete_env(&name)?;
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

fn find_request(store: &ProjectStore, target: &str) -> Result<RequestSpec> {
    let cols = store.list_collections()?;
    for col in cols {
        for req in col.requests {
            if req.id == target || format!("{}.{}", col.id, req.id) == target {
                return Ok(req);
            }
        }
    }
    anyhow::bail!("request `{target}` not found in any collection")
}

fn build_variable_context(
    store: &ProjectStore,
    env_name: Option<&str>,
) -> Result<(VariableContext, Vec<String>)> {
    let mut ctx = VariableContext::new();
    let mut resolved_secrets = Vec::new();
    let secret_store = CompositeSecretStore::new(store.xmres_dir());

    if let Some(name) = env_name
        && let Ok(env) = store.load_environment(name)
    {
        ctx.extend(env.variables);
        for (k, sref) in &env.secrets {
            if let Ok(Some(val)) = secret_store.resolve(&env.name, k, sref) {
                resolved_secrets.push(val.clone());
                ctx.insert(k.clone(), val);
            }
        }
    }

    Ok((ctx, resolved_secrets))
}

fn print_execution_summary(res: &ExecutionResult) {
    match &res.response {
        Some(resp) => {
            println!(
                "{} {} -> {} {} ({}ms, {}B)",
                res.method,
                res.resolved_url,
                resp.status,
                resp.status_text,
                res.duration_ms,
                resp.size_bytes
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
        let tag = if a.passed { "PASS" } else { "FAIL" };
        println!("  [{tag}] {} ({})", a.expression, a.message);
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

        let env_cli = Cli::try_parse_from(["xmres", "env", "set", "local", "base_url", "http://x"]).unwrap();
        assert!(matches!(
            env_cli.command,
            Commands::Env {
                action: EnvAction::Set { .. }
            }
        ));
    }
}
