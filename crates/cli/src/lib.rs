//! CLI automation interface for `xmres`.

use std::collections::BTreeMap;
use std::io::{self, IsTerminal, Read, Write};
use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use tokio_util::sync::CancellationToken;
use xmres_app::{ExecuteOptions, WorkspaceService};
use xmres_core::{
    Collection, Environment, ExecutionResult, StepOutcome, WorkflowRunResult, curl_import,
    format_bytes, openapi,
};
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
        #[arg(long = "var", value_name = "KEY=VALUE", help = "Runtime variable override")]
        vars: Vec<String>,
        #[arg(
            long,
            help = "Print cURL command instead of sending (secrets masked by default)"
        )]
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
        #[arg(long = "var", value_name = "KEY=VALUE", help = "Runtime variable override")]
        vars: Vec<String>,
        #[arg(long, help = "Output masked test results as JSON")]
        json: bool,
    },
    /// Execute a sequential workflow defined under .xmres/workflows/<id>.yaml
    Run {
        /// Workflow identifier (filename without .yaml)
        workflow: String,
        #[arg(long)]
        env: Option<String>,
        #[arg(long = "var", value_name = "KEY=VALUE", help = "Runtime variable override")]
        vars: Vec<String>,
        #[arg(long, help = "Output masked WorkflowRunResult as JSON")]
        json: bool,
    },
    /// List project workflows
    Workflow {
        #[command(subcommand)]
        action: WorkflowAction,
    },
    /// Import API specs or cURL commands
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
enum WorkflowAction {
    /// List all workflows in `.xmres/workflows/`
    List {
        #[arg(long, help = "Output workflows as JSON")]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
enum ImportKind {
    /// Import an OpenAPI 3.0 or 3.1 YAML/JSON file into a collection
    Openapi {
        file: PathBuf,
        #[arg(long, default_value = "imported")]
        collection: String,
    },
    /// Import a cURL command (inline string, `@file`, or `-` / `--stdin`) into a collection
    Curl {
        /// cURL command string, `@path/to/cmd.sh`, or `-` to read from stdin
        command: Option<String>,
        #[arg(long, default_value = "imported")]
        collection: String,
        #[arg(long, help = "Custom request name")]
        name: Option<String>,
        #[arg(long, help = "Read cURL command from stdin")]
        stdin: bool,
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
            vars,
            curl: as_curl,
            show_secrets,
            json,
        } => {
            let proj = svc.store().load_project()?;
            let req = svc.find_request(&target)?;
            let selected_env = env.as_deref().or(proj.default_environment.as_deref());
            let strict_env = env.is_some();
            let extra_vars = parse_var_overrides(&vars)?;

            if as_curl {
                let cmd = svc.to_curl(&req, selected_env, strict_env, show_secrets, &extra_vars)?;
                println!("{cmd}");
                return Ok(0);
            }

            let client = HttpClient::from_options(&proj.http).map_err(|e| anyhow::anyhow!(e))?;
            let executed = svc
                .execute_request(
                    &client,
                    &req,
                    ExecuteOptions {
                        env_name: selected_env,
                        strict_env,
                        default_timeout_ms: proj.timeout_ms,
                        record_history: true,
                        extra_vars,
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
            vars,
            json,
        } => {
            let proj = svc.store().load_project()?;
            let selected_env = env.as_deref().or(proj.default_environment.as_deref());
            let strict_env = env.is_some();
            let extra_vars = parse_var_overrides(&vars)?;

            // Validate environment up front if explicitly passed.
            let _ = svc.build_variable_context(selected_env, strict_env)?;

            let cols = match collection {
                Some(id) => vec![svc.store().load_collection(&id)?],
                None => svc.store().list_collections()?,
            };

            let client = HttpClient::from_options(&proj.http).map_err(|e| anyhow::anyhow!(e))?;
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
                                extra_vars: extra_vars.clone(),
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
        Commands::Run {
            workflow,
            env,
            vars,
            json,
        } => {
            let proj = svc.store().load_project()?;
            let wf = svc.store().load_workflow(&workflow)?;
            let selected_env = env.as_deref().or(proj.default_environment.as_deref());
            let strict_env = env.is_some();
            let extra_vars = parse_var_overrides(&vars)?;
            let client = HttpClient::from_options(&proj.http).map_err(|e| anyhow::anyhow!(e))?;

            let run_res = svc
                .run_workflow(
                    &client,
                    &wf,
                    ExecuteOptions {
                        env_name: selected_env,
                        strict_env,
                        default_timeout_ms: proj.timeout_ms,
                        record_history: true,
                        extra_vars,
                    },
                    CancellationToken::new(),
                )
                .await?;

            if json {
                println!("{}", serde_json::to_string_pretty(&run_res)?);
            } else {
                print_workflow_summary(&run_res);
            }

            Ok(if run_res.is_success() { 0 } else { 1 })
        }
        Commands::Workflow { action } => match action {
            WorkflowAction::List { json } => {
                let workflows = svc.store().list_workflows()?;
                if json {
                    println!("{}", serde_json::to_string_pretty(&workflows)?);
                } else if workflows.is_empty() {
                    println!("No workflows found in .xmres/workflows/");
                } else {
                    for wf in workflows {
                        println!("{} — {} ({} steps)", wf.id, wf.name, wf.steps.len());
                    }
                }
                Ok(0)
            }
        },
        Commands::Import { kind } => match kind {
            ImportKind::Openapi { file, collection } => {
                ensure_project_initialized(&svc, &root)?;
                let raw = std::fs::read_to_string(&file)
                    .with_context(|| format!("failed reading {}", file.display()))?;
                let col = openapi::import_openapi(&raw, &collection)?;
                let count = col.requests.len();
                svc.store().save_collection(&col)?;
                println!("Imported {count} requests into collection `{}`", col.id);
                Ok(0)
            }
            ImportKind::Curl {
                command,
                collection,
                name,
                stdin,
            } => {
                ensure_project_initialized(&svc, &root)?;
                let raw = read_curl_source(command, stdin)?;
                let mut req = curl_import::import_curl(&raw)?;
                if let Some(custom_name) = name {
                    req.name = custom_name;
                }
                let mut col = match svc.store().load_collection(&collection) {
                    Ok(existing) => existing,
                    Err(_) => Collection {
                        id: collection.clone(),
                        name: collection.clone(),
                        description: None,
                        requests: Vec::new(),
                    },
                };
                // Deduplicate ID if already present in target collection
                let base_id = req.id.clone();
                let mut n = 2usize;
                while col.requests.iter().any(|r| r.id == req.id) {
                    req.id = format!("{base_id}-{n}");
                    n += 1;
                }
                let req_id = req.id.clone();
                let req_name = req.name.clone();
                col.requests.push(req);
                svc.store().save_collection(&col)?;
                println!(
                    "Imported `{req_name}` (`{req_id}`) into collection `{}`",
                    col.id
                );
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

fn ensure_project_initialized(svc: &WorkspaceService, root: &std::path::Path) -> Result<()> {
    if !svc.store().is_initialized() {
        let name = root
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("xmres-project");
        svc.store().init_project(name)?;
    }
    Ok(())
}

fn parse_var_overrides(vars: &[String]) -> Result<BTreeMap<String, String>> {
    let mut map = BTreeMap::new();
    for item in vars {
        let Some((k, v)) = item.split_once('=') else {
            anyhow::bail!("invalid --var `{item}` (expected KEY=VALUE)");
        };
        let key = k.trim();
        if key.is_empty() {
            anyhow::bail!("empty variable key in `--var {item}`");
        }
        map.insert(key.to_string(), v.to_string());
    }
    Ok(map)
}

fn read_curl_source(command: Option<String>, force_stdin: bool) -> Result<String> {
    if !force_stdin
        && let Some(arg) = command
        && arg != "-"
    {
        if let Some(path) = arg.strip_prefix('@') {
            return std::fs::read_to_string(path)
                .with_context(|| format!("failed reading cURL file `{path}`"));
        }
        return Ok(arg);
    }

    let mut buf = String::new();
    io::stdin().read_to_string(&mut buf)?;
    if buf.trim().is_empty() {
        anyhow::bail!("empty cURL command on stdin");
    }
    Ok(buf)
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
    let _ = std::process::Command::new("stty").arg("-echo").status();
    let mut line = String::new();
    let read_res = io::stdin().read_line(&mut line);
    let _ = std::process::Command::new("stty").arg("echo").status();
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

fn print_workflow_summary(run: &WorkflowRunResult) {
    println!("Workflow: {} (`{}`)", run.workflow_name, run.workflow_id);
    for step in &run.steps {
        let badge = match step.outcome {
            StepOutcome::Passed => "✓ PASS",
            StepOutcome::Failed => "✗ FAIL",
            StepOutcome::Skipped => "↷ SKIP",
        };
        println!("  [{badge}] {} ({})", step.step_name, step.request_target);
        if let Some(reason) = &step.skip_reason {
            println!("         Reason: {reason}");
        }
        if let Some(exec) = &step.execution {
            print!("         ");
            print_execution_summary(exec);
        }
        if !step.extracted.is_empty() {
            let keys: Vec<&str> = step.extracted.keys().map(String::as_str).collect();
            println!("         Extracted: {}", keys.join(", "));
        }
    }
    println!(
        "\nWorkflow Summary: {} passed, {} failed, {} skipped ({}ms)",
        run.passed, run.failed, run.skipped, run.duration_ms
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cli_subcommands() {
        let cli = Cli::try_parse_from([
            "xmres",
            "test",
            "users",
            "--env",
            "staging",
            "--var",
            "limit=10",
            "--json",
        ])
        .unwrap();
        assert!(matches!(
            cli.command,
            Commands::Test {
                collection: Some(_),
                env: Some(_),
                json: true,
                ..
            }
        ));

        let run_cli = Cli::try_parse_from([
            "xmres",
            "run",
            "auth-flow",
            "--env",
            "local",
            "--var",
            "email=a@b.com",
        ])
        .unwrap();
        assert!(matches!(run_cli.command, Commands::Run { .. }));

        let curl_cli = Cli::try_parse_from([
            "xmres",
            "import",
            "curl",
            "curl https://example.com",
            "--collection",
            "demo",
        ])
        .unwrap();
        assert!(matches!(
            curl_cli.command,
            Commands::Import {
                kind: ImportKind::Curl { .. }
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
    }
}
