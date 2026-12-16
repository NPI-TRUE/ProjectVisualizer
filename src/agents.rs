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
6. Le modifiche che non cambiano la struttura (bug fix, refactoring interno a un file) non
   richiedono una proposta.

Se il server MCP `pviz` non è disponibile, aggiorna direttamente `.viz/architecture.yaml`
seguendo lo schema in `.viz/schemas/architecture.schema.json`."#;

/// Applies the integration for the given agents; returns human readable lines.
pub fn integrate(root: &Path, agents: &[String]) -> Result<Vec<String>> {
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

        merge_json(&root.join(".mcp.json"), |v| {
            v["mcpServers"]["pviz"] = json!({ "command": "pviz", "args": ["mcp"] });
        })?;
        out.push(".mcp.json: server MCP pviz (Claude Code chiederà di approvarlo)".into());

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
        out.push(".claude/settings.json: hook Stop → pviz check".into());
    }

    if has("codex") {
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

    if has("antigravity") {
        let path = root.join(".agent/rules/pviz.md");
        write_atomic(&path, format!("{INSTRUCTIONS}\n").as_bytes())?;
        out.push(".agent/rules/pviz.md: regole pviz per Antigravity".into());
        // Antigravity's MCP config is global: pass the root explicitly.
        let snippet = json!({ "pviz": { "command": "pviz", "args": ["mcp", "--root", root.display().to_string()] } });
        out.push(format!(
            "Antigravity: aggiungi il server MCP dalla UI (Manage MCP servers → View raw config), \
             dentro \"mcpServers\": {}",
            &snippet.to_string()[1..snippet.to_string().len() - 1]
        ));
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
