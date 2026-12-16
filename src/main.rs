mod agents;
mod changeset;
mod mcp;
mod model;
mod project;
mod server;

use std::path::PathBuf;

use anyhow::Result;
use clap::{Args, Parser, Subcommand, ValueEnum};

use model::ApprovalMode;

/// pviz — visualizza e mantieni sincronizzata l'architettura di un progetto.
///
/// Senza sottocomandi avvia la UI per la repo corrente (come `pviz serve`).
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
    /// Avvia la UI per la repo corrente.
    Serve(ServeArgs),
    /// Crea la cartella `.viz/` nella repo corrente.
    Init(InitArgs),
    /// Registra pviz negli agent installati (una volta per computer): dopo basta dire
    /// all'agent "inizializza pviz" in qualsiasi repo.
    Setup {
        /// Agent da configurare (default: quelli trovati sul computer).
        #[arg(long, value_delimiter = ',')]
        agents: Vec<String>,
    },
    /// Server MCP su stdio, da far lanciare all'agent (Claude Code, Codex, Antigravity).
    Mcp {
        #[arg(long)]
        root: Option<PathBuf>,
    },
    /// Verifica la coerenza dello schema (errori, collegamenti rotti, proposte in corso).
    Check {
        /// Modalità hook di Claude Code: legge l'evento da stdin, esce con 2 se ci sono problemi.
        #[arg(long)]
        hook: bool,
        #[arg(long)]
        root: Option<PathBuf>,
    },
    /// Stampa (o scrive in una cartella) i JSON Schema dei file di `.viz/`.
    Schema {
        /// Cartella in cui scrivere gli schemi; se assente li stampa.
        #[arg(long)]
        out: Option<PathBuf>,
    },
}

#[derive(Args, Default)]
struct ServeArgs {
    /// Porta HTTP (default: la prima libera a partire da 4747).
    #[arg(long)]
    port: Option<u16>,
    /// Non aprire il browser.
    #[arg(long)]
    no_open: bool,
    /// Cartella del progetto (default: risale dalla cartella corrente).
    #[arg(long)]
    root: Option<PathBuf>,
}

#[derive(Args)]
struct InitArgs {
    /// Nome del progetto (default: nome della cartella).
    #[arg(long)]
    name: Option<String>,
    /// Agent da configurare, separati da virgola (claude-code, codex, antigravity).
    #[arg(long, value_delimiter = ',')]
    agents: Vec<String>,
    /// Modalità di approvazione delle proposte.
    #[arg(long, value_enum, default_value = "always")]
    approval: ApprovalArg,
    /// Cartella del progetto (default: radice git o cartella corrente).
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
            println!("pviz inizializzato in {}", root.display());
            if created.is_empty() {
                println!("  (i file di .viz/ esistevano già)");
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
                println!("\nIntegrazione agent ({}):", agents.join(", "));
                for l in lines {
                    println!("  · {l}");
                }
                println!("\nGli agent lanciano `pviz mcp`: assicurati che `pviz` sia nel PATH (cargo install --path .).");
            }
            println!("\nAvvia la UI con: pviz");
            Ok(())
        }
        Some(Cmd::Mcp { root }) => {
            let explicit = root.is_some();
            mcp::run(resolve_root(root)?, explicit)
        }
        Some(Cmd::Setup { agents: list }) => {
            let list = if list.is_empty() { agents::installed_agents() } else { list };
            if list.is_empty() {
                println!("Nessun agent trovato. Usa --agents claude-code,codex,antigravity");
                return Ok(());
            }
            println!("Configuro pviz per: {}", list.join(", "));
            for l in agents::setup_global(&list)? {
                println!("  · {l}");
            }
            if !std::env::var_os("PATH")
                .map(|p| std::env::split_paths(&p).any(|d| d.join("pviz").is_file()))
                .unwrap_or(false)
            {
                println!("\n! `pviz` non è nel PATH: installalo con `cargo install --path .`");
            }
            println!("\nOra, in qualsiasi repo, basta dire all'agent: \"inizializza pviz\".");
            Ok(())
        }
        Some(Cmd::Check { hook, root }) => {
            let root = resolve_root(root)?;
            if hook {
                // Claude Code Stop hook: avoid loops when the agent is already
                // continuing because of this hook.
                let mut input = String::new();
                let _ = std::io::Read::read_to_string(&mut std::io::stdin(), &mut input);
                let event: serde_json::Value = serde_json::from_str(&input).unwrap_or_default();
                if event["stop_hook_active"].as_bool() == Some(true) {
                    return Ok(());
                }
            }
            let (report, problems) = mcp::check_report(&root);
            if hook {
                if problems {
                    eprintln!("pviz: lo schema dell'architettura non è coerente. Correggi prima di terminare.\n{report}");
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
        },
    )
    .await
}
