//! Agent integration written by `pviz init --agents ...`: instructions, MCP config, hooks.
//!
//! Every file is updated idempotently: pviz only touches its own marked section / entry.

use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use serde_json::{Value, json};

use crate::project::write_atomic;

pub const AGENTS: &[&str] = &["claude-code", "codex", "antigravity"];

const START: &str = "<!-- pviz:start -->";
const END: &str = "<!-- pviz:end -->";

pub const INSTRUCTIONS: &str = r#"## pviz — architettura del progetto

Questo progetto usa **pviz**: `.viz/architecture.yaml` descrive l'architettura (componenti, file,
collegamenti) e l'utente la vede in tempo reale come diagramma. Lo schema deve restare sempre
allineato al codice. Usa gli strumenti del server MCP `pviz`.

1. All'inizio di un lavoro sulla struttura del progetto chiama `get_architecture`.
2. **Prima** di cambiare la struttura del codice (nuovi moduli o file, componenti rimossi o
   rinominati, nuovi flussi di dati, nuovi esperimenti) chiama `propose_changeset` con le
   operazioni sullo schema. Ogni nuovo componente deve elencare i suoi `files`.
3. Rispetta la modalità di approvazione indicata dal tool: con `always` chiama
   `wait_for_approval` e non scrivere codice finché la proposta non è approvata; se va in
   timeout fermati e chiedi all'utente di approvarla nella UI di pviz. Se viene rifiutata,
   leggi il commento dell'utente e non implementarla.
4. Quando inizi a implementare: `update_changeset(status: "in_progress")`.
   Quando hai finito: `complete_changeset`, poi `check_consistency` e correggi i problemi.
5. Se l'utente chiede di "implementare le proposte", usa `list_changesets`: quelle disegnate
   dall'utente sul canvas hanno origine `canvas` e stato `draft`; completale (id, file,
   collegamenti) con `update_changeset` e sottoponile con `status: "pending"`.
6. Leggibilità del diagramma: `label` dei componenti brevi (1–4 parole), `label` dei
   collegamenti brevissime (1–3 parole, es. "batches", "checkpoint") o assenti; dettagli,
   tipi e firme vanno nella `description` del componente, non nelle etichette. Preferisci una
   vista d'insieme (5–20 componenti, raggruppati con `groups`) a un elenco di ogni file.
   La posizione dei blocchi la calcola pviz: non scrivere `.viz/layout.json`.
7. Le modifiche che non cambiano la struttura (bug fix, refactoring interno a un file) non
   richiedono una proposta.

Se il server MCP `pviz` non è disponibile, aggiorna direttamente `.viz/architecture.yaml`
seguendo lo schema in `.viz/schemas/architecture.schema.json`."#;

/// Maps the MCP `clientInfo.name` to one of [`AGENTS`].
pub fn detect(client: &str) -> Option<&'static str> {
    let c = client.to_lowercase();
    if c.contains("claude") {
        Some("claude-code")
    } else if c.contains("codex") {
        Some("codex")
    } else if c.contains("antigravity") || c.contains("gemini") {
        Some("antigravity")
    } else {
        None
    }
}

/// Applies the integration for the given agents; returns human readable lines.
/// `project_mcp`: also write project-level MCP config (not needed when pviz is
/// registered globally with `pviz setup`).
pub fn integrate(root: &Path, agents: &[String], project_mcp: bool) -> Result<Vec<String>> {
    let mut out = Vec::new();
    if agents.is_empty() {
        return Ok(out);
    }
    for a in agents {
        if !AGENTS.contains(&a.as_str()) {
            out.push(format!("! agent sconosciuto '{a}' (supportati: {})", AGENTS.join(", ")));
        }
    }
    let has = |name: &str| agents.iter().any(|a| a == name);

    // Shared instructions: AGENTS.md is read by Codex (and by many other agents).
    upsert_section(&root.join("AGENTS.md"), INSTRUCTIONS)?;
    out.push("AGENTS.md: istruzioni pviz".into());

    if has("claude-code") {
        upsert_section(
            &root.join("CLAUDE.md"),
            "Istruzioni per pviz (architettura del progetto): @AGENTS.md",
        )?;
        out.push("CLAUDE.md: import di AGENTS.md".into());

        if project_mcp {
            merge_json(&root.join(".mcp.json"), |v| {
                v["mcpServers"]["pviz"] = json!({ "command": "pviz", "args": ["mcp"] });
            })?;
            out.push(".mcp.json: server MCP pviz (Claude Code chiederà di approvarlo)".into());
        }

        merge_json(&root.join(".claude/settings.json"), |v| {
            let stop = v["hooks"]["Stop"].as_array().cloned().unwrap_or_default();
            let present = stop.iter().any(|h| h.to_string().contains("pviz check"));
            if !present {
                let mut stop = stop;
                stop.push(json!({
                    "hooks": [{ "type": "command", "command": "pviz check --hook" }]
                }));
                v["hooks"]["Stop"] = Value::Array(stop);
            }
        })?;
        out.push(".claude/settings.json: hook Stop → pviz check (attivo dalla prossima sessione)".into());
    }

    if has("codex") && project_mcp {
        let path = root.join(".codex/config.toml");
        let current = fs::read_to_string(&path).unwrap_or_default();
        if !current.contains("[mcp_servers.pviz]") {
            let mut new = current;
            if !new.is_empty() && !new.ends_with('\n') {
                new.push('\n');
            }
            new.push_str("\n[mcp_servers.pviz]\ncommand = \"pviz\"\nargs = [\"mcp\"]\n");
            write_atomic(&path, new.as_bytes())?;
        }
        out.push(
            ".codex/config.toml: server MCP pviz (se la tua versione di Codex non legge la \
             config di progetto, copia la sezione in ~/.codex/config.toml)"
                .into(),
        );
    }

    // Antigravity reads AGENTS.md natively: no separate rules file needed.
    if has("antigravity") && project_mcp {
        // Its MCP configuration only exists at user level.
        let registered = home()
            .map(|h| antigravity_mcp_config(&h))
            .and_then(|p| fs::read_to_string(p).ok())
            .is_some_and(|t| t.contains("\"pviz\""));
        out.push(if registered {
            "Antigravity: legge AGENTS.md; server MCP pviz già registrato a livello utente".into()
        } else {
            "Antigravity: legge AGENTS.md; per il server MCP esegui una volta `pviz setup --agents antigravity`"
                .into()
        });
    }
    Ok(out)
}

/// Inserts or replaces the pviz section (between markers) of a markdown file.
fn upsert_section(path: &Path, body: &str) -> Result<()> {
    let section = format!("{START}\n{body}\n{END}");
    let current = fs::read_to_string(path).unwrap_or_default();
    let new = match (current.find(START), current.find(END)) {
        (Some(s), Some(e)) if e > s => {
            format!("{}{section}{}", &current[..s], &current[e + END.len()..])
        }
        _ if current.trim().is_empty() => format!("{section}\n"),
        _ => format!("{}\n\n{section}\n", current.trim_end()),
    };
    if new != current {
        write_atomic(path, new.as_bytes())?;
    }
    Ok(())
}

fn merge_json(path: &Path, f: impl FnOnce(&mut Value)) -> Result<()> {
    let mut v: Value = match fs::read_to_string(path) {
        Ok(t) if !t.trim().is_empty() => serde_json::from_str(&t)
            .with_context(|| format!("{} non è JSON valido: non lo modifico", path.display()))?,
        _ => json!({}),
    };
    f(&mut v);
    write_atomic(path, (serde_json::to_string_pretty(&v)? + "\n").as_bytes())
}

// ---------------------------------------------------------------------------
// global setup (`pviz setup`)
// ---------------------------------------------------------------------------

fn home() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME").map(std::path::PathBuf::from)
}

fn in_path(bin: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|d| d.join(bin).is_file()))
        .unwrap_or(false)
}

const LEGACY_ANTIGRAVITY_MCP: &str = ".gemini/antigravity/mcp_config.json";

/// MCP config of Antigravity: `~/.gemini/config/` is the current global customization
/// root; `~/.gemini/antigravity/` is the location used before the migration.
fn antigravity_mcp_config(home: &Path) -> std::path::PathBuf {
    let current = home.join(".gemini/config");
    let legacy = home.join(LEGACY_ANTIGRAVITY_MCP);
    if current.is_dir() || !legacy.is_file() {
        current.join("mcp_config.json")
    } else {
        legacy
    }
}

/// Agents that look installed on this machine.
pub fn installed_agents() -> Vec<String> {
    let home = home().unwrap_or_default();
    let mut out = Vec::new();
    if in_path("claude") {
        out.push("claude-code".to_string());
    }
    if in_path("codex") || home.join(".codex").is_dir() {
        out.push("codex".to_string());
    }
    if in_path("antigravity")
        || home.join(".gemini/config").is_dir()
        || home.join(".gemini/antigravity").is_dir()
    {
        out.push("antigravity".to_string());
    }
    out
}

/// Registers the pviz MCP server at user level, so `init_project` is available in every repo.
pub fn setup_global(agents: &[String]) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let home = home().context("HOME non impostata")?;
    for agent in agents {
        match agent.as_str() {
            "claude-code" => {
                let exists = std::process::Command::new("claude")
                    .args(["mcp", "get", "pviz"])
                    .output()
                    .map(|o| o.status.success())
                    .unwrap_or(false);
                if exists {
                    out.push("Claude Code: server MCP pviz già registrato".into());
                    continue;
                }
                let ok = std::process::Command::new("claude")
                    .args(["mcp", "add", "--scope", "user", "pviz", "--", "pviz", "mcp"])
                    .output()
                    .map(|o| o.status.success())
                    .unwrap_or(false);
                out.push(if ok {
                    "Claude Code: server MCP pviz registrato (scope user)".into()
                } else {
                    "Claude Code: registrazione fallita, esegui a mano: \
                     claude mcp add --scope user pviz -- pviz mcp"
                        .into()
                });
            }
            "codex" => {
                let path = home.join(".codex/config.toml");
                let current = fs::read_to_string(&path).unwrap_or_default();
                if current.contains("[mcp_servers.pviz]") {
                    out.push("Codex: server MCP pviz già presente in ~/.codex/config.toml".into());
                } else {
                    let mut new = current;
                    if !new.is_empty() && !new.ends_with('\n') {
                        new.push('\n');
                    }
                    new.push_str("\n[mcp_servers.pviz]\ncommand = \"pviz\"\nargs = [\"mcp\"]\n");
                    write_atomic(&path, new.as_bytes())?;
                    out.push("Codex: server MCP pviz aggiunto a ~/.codex/config.toml".into());
                }
            }
            "antigravity" => {
                let path = antigravity_mcp_config(&home);
                let present = fs::read_to_string(&path)
                    .ok()
                    .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                    .is_some_and(|v| !v["mcpServers"]["pviz"].is_null());
                if present {
                    out.push(format!("Antigravity: server MCP pviz già presente in {}", path.display()));
                } else {
                    merge_json(&path, |v| {
                        v["mcpServers"]["pviz"] = json!({ "command": "pviz", "args": ["mcp"] });
                    })?;
                    out.push(format!(
                        "Antigravity: server MCP pviz aggiunto a {} (riavvia Antigravity o ricarica \
                         i server MCP dalla UI)",
                        path.display()
                    ));
                }
                // Older pviz versions wrote to the pre-migration location: remove only our entry.
                let legacy = home.join(LEGACY_ANTIGRAVITY_MCP);
                if legacy != path && legacy.is_file() {
                    let had = fs::read_to_string(&legacy).is_ok_and(|t| t.contains("\"pviz\""));
                    if had {
                        merge_json(&legacy, |v| {
                            if let Some(m) = v["mcpServers"].as_object_mut() {
                                m.remove("pviz");
                            }
                        })?;
                        out.push(format!("Antigravity: rimossa la voce pviz da {}", legacy.display()));
                    }
                }
            }
            other => out.push(format!("! agent sconosciuto '{other}'")),
        }
    }
    Ok(out)
}
