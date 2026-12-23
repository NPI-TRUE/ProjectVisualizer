mod agents;
mod changeset;
mod ideas;
mod mcp;
mod model;
mod project;
mod runs;
mod sandbox;
mod server;
mod symbols;

use std::path::PathBuf;

use anyhow::Result;
use clap::{Args, Parser, Subcommand, ValueEnum};

use model::ApprovalMode;

/// pviz — visualize a project's architecture and keep it in sync with the code.
///
/// Without a subcommand it starts the UI for the current repo (like `pviz serve`).
#[derive(Parser)]
#[command(name = "pviz", version, args_conflicts_with_subcommands = true)]
struct Cli {
    #[command(subcommand)]
    command: Option<Cmd>,

    #[command(flatten)]
    serve: ServeArgs,
}

#[derive(Subcommand)]
enum Cmd {
    /// Start the UI for the current repo.
    Serve(ServeArgs),
    /// Create the `.viz/` folder in the current repo.
    Init(InitArgs),
    /// Refresh what pviz generated in this repo (agent instructions in AGENTS.md / CLAUDE.md,
    /// Claude Code hooks, .viz/schemas/) after installing a new pviz version.
    Update {
        #[arg(long)]
        root: Option<PathBuf>,
    },
    /// Register pviz with the installed agents (once per machine): afterwards just tell
    /// the agent "initialize pviz" in any repo. If Docker Sandboxes (`sbx`) is installed, it
    /// also creates the kit used by `pviz sandbox`.
    Setup {
        /// Agents to configure (default: the ones found on this machine).
        #[arg(long, value_delimiter = ',')]
        agents: Vec<String>,
    },
    /// Open Claude Code in this project's Docker sandbox (`sbx`), with pviz already configured.
    /// The sandbox is created the first time and reopened afterwards.
    #[command(visible_alias = "sx")]
    Sandbox {
        #[arg(long)]
        root: Option<PathBuf>,
    },
    /// MCP server over stdio, launched by the agent (Claude Code, Codex, Antigravity).
    Mcp {
        #[arg(long)]
        root: Option<PathBuf>,
    },
    /// Check the schema's consistency (errors, broken links, orphan files, proposals in progress).
    Check {
        /// Claude Code hook mode: reads the event from stdin, exits with 2 on problems.
        /// `PostToolUse` events check only the edited file, `Stop` events the whole project.
        #[arg(long)]
        hook: bool,
        /// Check only this file: does it belong to a component?
        #[arg(long)]
        file: Option<PathBuf>,
        #[arg(long)]
        root: Option<PathBuf>,
    },
    /// Print (or write to a folder) the JSON Schemas of the `.viz/` files.
    Schema {
        /// Folder to write the schemas to; prints them if omitted.
        #[arg(long)]
        out: Option<PathBuf>,
    },
}

#[derive(Args, Default)]
struct ServeArgs {
    /// HTTP port (default: the first free one from 4747).
    #[arg(long)]
    port: Option<u16>,
    /// Do not open the browser.
    #[arg(long)]
    no_open: bool,
    /// Interface to listen on: an IP address (e.g. 0.0.0.0 for all, or this machine's LAN
    /// address) or a host name. Default 127.0.0.1: only this machine. Opening it to the
    /// network lets other devices (phones, tablets) use the UI; the API has no authentication.
    #[arg(long)]
    host: Option<String>,
    /// Project folder (default: searched upwards from the current folder).
    #[arg(long)]
    root: Option<PathBuf>,
}

#[derive(Args)]
struct InitArgs {
    /// Project name (default: folder name).
    #[arg(long)]
    name: Option<String>,
    /// Agents to configure, comma separated (claude-code, codex, antigravity).
    #[arg(long, value_delimiter = ',')]
    agents: Vec<String>,
    /// Approval mode for proposals.
    #[arg(long, value_enum, default_value = "always")]
    approval: ApprovalArg,
    /// Project folder (default: git root or current folder).
    #[arg(long)]
    root: Option<PathBuf>,
}

#[derive(Clone, Copy, ValueEnum)]
enum ApprovalArg {
    Always,
    Optional,
    Never,
}

impl From<ApprovalArg> for ApprovalMode {
    fn from(a: ApprovalArg) -> Self {
        match a {
            ApprovalArg::Always => ApprovalMode::Always,
            ApprovalArg::Optional => ApprovalMode::Optional,
            ApprovalArg::Never => ApprovalMode::Never,
        }
    }
}

/// JSON Schemas of the `.viz/` files, as (file name, content).
pub fn schemas() -> Vec<(&'static str, String)> {
    let pretty = |s: schemars::Schema| serde_json::to_string_pretty(&s).unwrap() + "\n";
    vec![
        (
            "config.schema.json",
            pretty(schemars::schema_for!(model::Config)),
        ),
        (
            "architecture.schema.json",
            pretty(schemars::schema_for!(model::Architecture)),
        ),
        (
            "layout.schema.json",
            pretty(schemars::schema_for!(model::Layout)),
        ),
        (
            "changeset.schema.json",
            pretty(schemars::schema_for!(changeset::Changeset)),
        ),
    ]
}

fn resolve_root(explicit: Option<PathBuf>) -> Result<PathBuf> {
    Ok(match explicit {
        Some(p) => p.canonicalize()?,
        None => project::find_root(&std::env::current_dir()?),
    })
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("PVIZ_LOG")
                .unwrap_or_else(|_| "pviz=info".into()),
        )
        .without_time()
        .with_target(false)
        .init();

    let cli = Cli::parse();
    match cli.command {
        None => run_serve(cli.serve).await,
        Some(Cmd::Serve(args)) => run_serve(args).await,
        Some(Cmd::Init(args)) => {
            let root = resolve_root(args.root)?;
            let created = project::init(
                &root,
                &project::InitOptions {
                    name: args.name,
                    agents: args.agents.clone(),
                    approval: args.approval.into(),
                },
            )?;
            println!("pviz initialized in {}", root.display());
            if created.is_empty() {
                println!("  (the .viz/ files already existed)");
            }
            for f in created {
                println!("  + {f}");
            }
            let agents = if args.agents.is_empty() {
                project::configured_agents(&root)
            } else {
                project::set_configured_agents(&root, &args.agents)?;
                args.agents
            };
            let lines = agents::integrate(&root, &agents, true)?;
            if !lines.is_empty() {
                println!("\nAgent integration ({}):", agents.join(", "));
                for l in lines {
                    println!("  · {l}");
                }
                println!("\nAgents launch `pviz mcp`: make sure `pviz` is in your PATH (cargo install --path .).");
            }
            println!("\nStart the UI with: pviz");
            Ok(())
        }
        Some(Cmd::Update { root }) => {
            let root = resolve_root(root)?;
            if !project::viz_dir(&root).is_dir() {
                anyhow::bail!("pviz is not initialized in {}: run `pviz init` first", root.display());
            }
            let changed = agents::sync(&root, true)?;
            if changed.is_empty() {
                println!("pviz files in {} are already up to date.", root.display());
            } else {
                println!("Updated in {}:", root.display());
                for l in changed {
                    println!("  · {l}");
                }
            }
            Ok(())
        }
        Some(Cmd::Mcp { root }) => {
            let explicit = root.is_some();
            mcp::run(resolve_root(root)?, explicit)
        }
        Some(Cmd::Sandbox { root }) => sandbox::run(&resolve_root(root)?),
        Some(Cmd::Setup { agents: list }) => {
            if sandbox::available() {
                match sandbox::write_kit() {
                    Ok(dir) => println!(
                        "Docker Sandboxes: kit written to {} (open a project with `pviz sandbox`)",
                        dir.display()
                    ),
                    Err(e) => println!("! Docker Sandboxes: kit not created: {e:#}"),
                }
            }
            let list = if list.is_empty() { agents::installed_agents() } else { list };
            if list.is_empty() {
                println!("No agents found. Use --agents claude-code,codex,antigravity");
                return Ok(());
            }
            println!("Configuring pviz for: {}", list.join(", "));
            for l in agents::setup_global(&list)? {
                println!("  · {l}");
            }
            if !std::env::var_os("PATH")
                .map(|p| std::env::split_paths(&p).any(|d| d.join("pviz").is_file()))
                .unwrap_or(false)
            {
                println!("\n! `pviz` is not in your PATH: install it with `cargo install --path .`");
            }
            println!("\nNow, in any repo, just tell the agent: \"initialize pviz\".");
            Ok(())
        }
        Some(Cmd::Check { hook, file, root }) => {
            let root = resolve_root(root)?;
            let mut file = file;
            if hook {
                let mut input = String::new();
                let _ = std::io::Read::read_to_string(&mut std::io::stdin(), &mut input);
                let event: serde_json::Value = serde_json::from_str(&input).unwrap_or_default();
                // Stop hook: avoid loops when the agent is already continuing because of it.
                if event["stop_hook_active"].as_bool() == Some(true) {
                    return Ok(());
                }
                // PostToolUse on Edit/Write: check only the edited file.
                let edited = event["tool_input"]["file_path"]
                    .as_str()
                    .or_else(|| event["tool_input"]["notebook_path"].as_str());
                if let Some(p) = edited {
                    file = Some(PathBuf::from(p));
                } else if event["hook_event_name"].as_str() == Some("PostToolUse") {
                    return Ok(());
                }
            }
            if let Some(file) = file {
                if let Some(problem) = mcp::check_file(&root, &file) {
                    if hook {
                        eprintln!("pviz: {problem}");
                        std::process::exit(2);
                    }
                    println!("{problem}");
                    std::process::exit(1);
                }
                if !hook {
                    println!("No problems with {}.", file.display());
                }
                return Ok(());
            }
            let (report, problems) = mcp::check_report(&root);
            if hook {
                if problems {
                    eprintln!("pviz: the architecture schema is not consistent. Fix it before finishing.\n{report}");
                    std::process::exit(2);
                }
            } else {
                println!("{report}");
                if problems {
                    std::process::exit(1);
                }
            }
            Ok(())
        }
        Some(Cmd::Schema { out }) => {
            match out {
                Some(dir) => {
                    std::fs::create_dir_all(&dir)?;
                    for (name, schema) in schemas() {
                        std::fs::write(dir.join(name), schema)?;
                        println!("{}", dir.join(name).display());
                    }
                }
                None => {
                    for (name, schema) in schemas() {
                        println!("// {name}\n{schema}");
                    }
                }
            }
            Ok(())
        }
    }
}

async fn run_serve(args: ServeArgs) -> Result<()> {
    let root = resolve_root(args.root)?;
    server::serve(
        root,
        server::ServeOptions {
            port: args.port,
            open: !args.no_open,
            host: args.host,
        },
    )
    .await
}
