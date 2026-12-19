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

pub const INSTRUCTIONS: &str = r#"## pviz — project architecture

This project uses **pviz**: `.viz/architecture.yaml` describes the architecture (components, files,
edges) and the user sees it live as a diagram. The schema must always stay in sync with the
code. Use the tools of the `pviz` MCP server.

1. At the start of any work on the project structure, call `get_architecture`.
2. **Before** changing the structure of the code (new modules or files, removed or renamed
   components, new data flows, new experiments) call `propose_changeset` with the operations
   on the schema. Every new component must list its `files`.
3. Respect the approval mode reported by the tool: with `always`, call `wait_for_approval` and
   do not write code until the proposal is approved; if it times out, stop and ask the user to
   approve it in the pviz UI. If it is rejected, read the user's comment and do not implement it.
4. When you start implementing: `update_changeset(status: "in_progress")`.
   When you are done: `complete_changeset`, then `check_consistency`, and fix any problems.
   Every source file must belong to a component: new files go in the `files` of the
   proposal; files outside the architecture (tests, scripts...) go in `check.ignore` of
   `.viz/config.yaml`. `check_consistency` reports orphan files.
5. If the user asks you to "implement the proposals", use `list_changesets`: the ones drawn by
   the user on the canvas have origin `canvas` and status `draft`; complete them (ids, files,
   edges) with `update_changeset` and submit them with `status: "pending"`.
6. Ideas are notes and forks of the architecture, shown in the Ideas panel of the pviz UI.
   If the user asks you to explore, sketch or compare an alternative without changing the
   code, write it with `create_idea` (note + operations on a fork) and refine it with
   `update_idea`. If the user asks you to "implement the idea X", call `implement_idea`
   (`list_ideas` / `get_idea` read them): it creates a branch and a draft proposal; follow the
   steps it returns.
7. Diagram readability: short component `label`s (1–4 words), very short edge `label`s
   (1–3 words, e.g. "batches", "checkpoint") or none; details, types and signatures belong in
   the component's `description`, not in labels. Prefer an overview (5–20 components, grouped
   with `groups`) over a list of every file. pviz computes the position of the boxes: do not
   write `.viz/layout.json`.
8. Changes that do not alter the structure (bug fixes, refactoring inside a file) do not need
   a proposal.
9. A reference like `pviz:<id>` in the user's message (copied with "Copy ref" in the pviz UI)
   names a component: read it with `get_component` (id `<id>`) before answering.

If the `pviz` MCP server is not available, update `.viz/architecture.yaml` directly, following
the schema in `.viz/schemas/architecture.schema.json`."#;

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
            out.push(format!("! unknown agent '{a}' (supported: {})", AGENTS.join(", ")));
        }
    }
    let has = |name: &str| agents.iter().any(|a| a == name);

    // Shared instructions: AGENTS.md is read by Codex (and by many other agents).
    upsert_section(&root.join("AGENTS.md"), INSTRUCTIONS)?;
    out.push("AGENTS.md: pviz instructions".into());

    if has("claude-code") {
        upsert_section(
            &root.join("CLAUDE.md"),
            "pviz instructions (project architecture): @AGENTS.md",
        )?;
        out.push("CLAUDE.md: imports AGENTS.md".into());

        if project_mcp {
            merge_json(&root.join(".mcp.json"), |v| {
                v["mcpServers"]["pviz"] = json!({ "command": "pviz", "args": ["mcp"] });
            })?;
            out.push(".mcp.json: pviz MCP server (Claude Code will ask you to approve it)".into());
        }

        merge_json(&root.join(".claude/settings.json"), |v| {
            // Stop: the whole schema must be consistent before finishing.
            add_hook(v, "Stop", None);
            // PostToolUse: flags a file that belongs to no component right after writing it.
            add_hook(v, "PostToolUse", Some("Edit|MultiEdit|Write|NotebookEdit"));
        })?;
        out.push(
            ".claude/settings.json: Stop and PostToolUse hooks → pviz check (active from the next session)"
                .into(),
        );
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
            ".codex/config.toml: pviz MCP server (if your Codex version does not read the \
             project config, copy the section into ~/.codex/config.toml)"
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
            "Antigravity: reads AGENTS.md; pviz MCP server already registered at user level".into()
        } else {
            "Antigravity: reads AGENTS.md; for the MCP server run `pviz setup --agents antigravity` once"
                .into()
        });
    }
    Ok(out)
}

/// Adds `pviz check --hook` to a Claude Code hook event, unless already there.
fn add_hook(settings: &mut Value, event: &str, matcher: Option<&str>) {
    let mut list = settings["hooks"][event].as_array().cloned().unwrap_or_default();
    if list.iter().any(|h| h.to_string().contains("pviz check")) {
        return;
    }
    let mut entry = json!({ "hooks": [{ "type": "command", "command": "pviz check --hook" }] });
    if let Some(m) = matcher {
        entry["matcher"] = json!(m);
    }
    list.push(entry);
    settings["hooks"][event] = Value::Array(list);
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
            .with_context(|| format!("{} is not valid JSON: leaving it untouched", path.display()))?,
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
    let home = home().context("HOME is not set")?;
    for agent in agents {
        match agent.as_str() {
            "claude-code" => {
                let exists = std::process::Command::new("claude")
                    .args(["mcp", "get", "pviz"])
                    .output()
                    .map(|o| o.status.success())
                    .unwrap_or(false);
                if exists {
                    out.push("Claude Code: pviz MCP server already registered".into());
                    continue;
                }
                let ok = std::process::Command::new("claude")
                    .args(["mcp", "add", "--scope", "user", "pviz", "--", "pviz", "mcp"])
                    .output()
                    .map(|o| o.status.success())
                    .unwrap_or(false);
                out.push(if ok {
                    "Claude Code: pviz MCP server registered (user scope)".into()
                } else {
                    "Claude Code: registration failed, run it manually: \
                     claude mcp add --scope user pviz -- pviz mcp"
                        .into()
                });
            }
            "codex" => {
                let path = home.join(".codex/config.toml");
                let current = fs::read_to_string(&path).unwrap_or_default();
                if current.contains("[mcp_servers.pviz]") {
                    out.push("Codex: pviz MCP server already in ~/.codex/config.toml".into());
                } else {
                    let mut new = current;
                    if !new.is_empty() && !new.ends_with('\n') {
                        new.push('\n');
                    }
                    new.push_str("\n[mcp_servers.pviz]\ncommand = \"pviz\"\nargs = [\"mcp\"]\n");
                    write_atomic(&path, new.as_bytes())?;
                    out.push("Codex: pviz MCP server added to ~/.codex/config.toml".into());
                }
            }
            "antigravity" => {
                let path = antigravity_mcp_config(&home);
                let present = fs::read_to_string(&path)
                    .ok()
                    .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                    .is_some_and(|v| !v["mcpServers"]["pviz"].is_null());
                if present {
                    out.push(format!("Antigravity: pviz MCP server already in {}", path.display()));
                } else {
                    merge_json(&path, |v| {
                        v["mcpServers"]["pviz"] = json!({ "command": "pviz", "args": ["mcp"] });
                    })?;
                    out.push(format!(
                        "Antigravity: pviz MCP server added to {} (restart Antigravity or reload \
                         the MCP servers from its UI)",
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
                        out.push(format!("Antigravity: removed the pviz entry from {}", legacy.display()));
                    }
                }
            }
            other => out.push(format!("! unknown agent '{other}'")),
        }
    }
    Ok(out)
}
