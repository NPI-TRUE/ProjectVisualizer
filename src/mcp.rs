//! `pviz mcp`: Model Context Protocol server over stdio (newline-delimited JSON-RPC 2.0).
//!
//! Launched by the agent (Claude Code, Codex, Antigravity...). It works directly on the
//! files in `.viz/`: the UI server notices the changes through its file watcher.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::changeset::{self, Changeset, Operation, Origin, Status};
use crate::model::{ApprovalMode, Config};
use crate::project::{self, Level, Loader};
use crate::runs;

const PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

const INSTRUCTIONS: &str = "pviz shows the user the project architecture live \
(.viz/architecture.yaml). If the user asks to initialize pviz, call init_project and follow the \
instructions it returns. In repos where pviz is not initialized, ignore these tools (do not \
initialize it on your own initiative). Where it is initialized: before creating, deleting or \
renaming files, or adding modules, scripts, experiments, entry points or data flows, propose the \
change with propose_changeset (even when an existing glob already covers the new file) and \
respect the approval mode: with `always`, edit no file before it is approved. When you are \
done, call complete_changeset and then check_consistency. A reference like `pviz:<id>` in the \
user's message (copied from the pviz UI) names a component of the architecture: read it with \
get_component.";

const NOT_INITIALIZED: &str = "pviz is not initialized in this repo: ignore the pviz tools, \
unless the user explicitly asks to initialize it (in that case use init_project).";

/// Id of the `roots/list` request sent to the client.
const ROOTS_REQUEST_ID: &str = "pviz-roots";

struct Server {
    root: PathBuf,
    /// `--root` was given: MCP roots from the client are ignored.
    explicit_root: bool,
    client: String,
    client_supports_roots: bool,
}

pub fn run(root: PathBuf, explicit_root: bool) -> Result<()> {
    maybe_autostart_ui(&root);
    sync_quietly(&root);

    let mut server = Server {
        root,
        explicit_root,
        client: "agent".to_string(),
        client_supports_roots: false,
    };
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();

    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                write_msg(
                    &mut stdout,
                    &json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": e.to_string()}}),
                )?;
                continue;
            }
        };
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");

        // Response to our `roots/list` request: the workspace folder of the agent.
        if method.is_empty() {
            if msg.get("id").and_then(Value::as_str) == Some(ROOTS_REQUEST_ID) {
                server.apply_roots(&msg["result"]);
            }
            continue;
        }

        // Notifications (no id) need no answer.
        let Some(id) = msg.get("id").cloned() else {
            let wants_roots = matches!(method, "notifications/initialized" | "notifications/roots/list_changed");
            if wants_roots && server.client_supports_roots && !server.explicit_root {
                write_msg(
                    &mut stdout,
                    &json!({"jsonrpc": "2.0", "id": ROOTS_REQUEST_ID, "method": "roots/list"}),
                )?;
            }
            continue;
        };
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        let response = match server.handle(method, params) {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err(RpcError(code, message)) => {
                json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
            }
        };
        write_msg(&mut stdout, &response)?;
    }
    Ok(())
}

/// Refreshes the instructions and schemas of an initialized project to this pviz version.
/// stdout is the protocol channel: problems go to stderr, which agents log.
fn sync_quietly(root: &std::path::Path) {
    if let Err(e) = crate::agents::sync(root, false) {
        eprintln!("pviz: could not refresh the agent instructions: {e:#}");
    }
}

fn write_msg(out: &mut impl Write, msg: &Value) -> Result<()> {
    writeln!(out, "{msg}")?;
    out.flush()?;
    Ok(())
}

struct RpcError(i64, String);

impl Server {
    fn handle(&mut self, method: &str, params: Value) -> Result<Value, RpcError> {
        match method {
            "initialize" => {
                if let Some(name) = params.pointer("/clientInfo/name").and_then(Value::as_str) {
                    self.client = name.to_string();
                }
                self.client_supports_roots = params.pointer("/capabilities/roots").is_some();
                let requested = params
                    .get("protocolVersion")
                    .and_then(Value::as_str)
                    .unwrap_or(PROTOCOL_VERSIONS[0]);
                let version = if PROTOCOL_VERSIONS.contains(&requested) {
                    requested
                } else {
                    PROTOCOL_VERSIONS[0]
                };
                Ok(json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": { "name": "pviz", "version": env!("CARGO_PKG_VERSION") },
                    "instructions": INSTRUCTIONS,
                }))
            }
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": tools() })),
            "tools/call" => {
                let name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or(json!({}));
                let (text, is_error) = match self.call(name, args) {
                    Ok(text) => (text, false),
                    Err(e) => (format!("{e:#}"), true),
                };
                Ok(json!({ "content": [{ "type": "text", "text": text }], "isError": is_error }))
            }
            _ => Err(RpcError(-32601, format!("unknown method: {method}"))),
        }
    }

    /// Uses the first `file://` root sent by the client as project folder.
    fn apply_roots(&mut self, result: &Value) {
        let uri = result["roots"]
            .as_array()
            .and_then(|r| r.first())
            .and_then(|r| r["uri"].as_str());
        if let Some(path) = uri.and_then(|u| u.strip_prefix("file://")) {
            let path = PathBuf::from(percent_decode(path));
            if path.is_dir() {
                let root = project::find_root(&path);
                if root != self.root {
                    sync_quietly(&root);
                }
                self.root = root;
            }
        }
    }

    fn call(&mut self, name: &str, args: Value) -> Result<String> {
        match name {
            "init_project" => return self.init_project(parse(args)?),
            "set_architecture" => return self.set_architecture(parse(args)?),
            _ => {}
        }
        if !project::viz_dir(&self.root).is_dir() {
            return Ok(NOT_INITIALIZED.to_string());
        }
        match name {
            "get_architecture" => self.get_architecture(),
            "get_component" => self.get_component(parse(args)?),
            "find_components_for_file" => self.find_components_for_file(parse(args)?),
            "propose_changeset" => self.propose(parse(args)?),
            "list_changesets" => self.list(parse(args)?),
            "get_changeset" => {
                let a: IdArgs = parse(args)?;
                let mut cs = changeset::load(&self.root, &a.id)?;
                // The raw drawing is for the UI: the operations and the note describe it.
                let sketch = cs.sketch.take();
                let mut out = serde_yaml::to_string(&cs)?;
                if let Some(n) = sketch.as_ref().and_then(|s| s.as_array()).map(Vec::len) {
                    out.push_str(&format!(
                        "# drawn by the user on the canvas ({n} elements, omitted): the operations \
                         above were derived from the drawing. Refine them (ids, kinds, files, \
                         edges) with update_changeset, then submit with status: \"pending\".\n"
                    ));
                }
                Ok(out)
            }
            "update_changeset" => self.update(parse(args)?),
            "wait_for_approval" => self.wait(parse(args)?),
            "complete_changeset" => {
                let a: IdArgs = parse(args)?;
                let current = changeset::load(&self.root, &a.id)?;
                if self.approval() == ApprovalMode::Always
                    && matches!(current.status, Status::Pending | Status::Draft)
                {
                    bail!(
                        "{} has not been approved by the user yet: it cannot be completed. \
                         Use wait_for_approval.",
                        a.id
                    );
                }
                let cs = changeset::complete(&self.root, &a.id)?;
                Ok(format!(
                    "{} completed and applied to architecture.yaml. Now run check_consistency.",
                    cs.id
                ))
            }
            "check_consistency" => Ok(check_report(&self.root).0),
            "list_ideas" => self.list_ideas(),
            "get_idea" => self.get_idea(parse(args)?),
            "implement_idea" => self.implement_idea(parse(args)?),
            "create_idea" => self.create_idea(parse(args)?),
            "update_idea" => self.update_idea(parse(args)?),
            "list_runs" => self.list_runs(parse(args)?),
            "get_run_summary" => self.get_run_summary(parse(args)?),
            _ => bail!("unknown tool: {name}"),
        }
    }

    fn config(&self) -> Option<Config> {
        let text = std::fs::read_to_string(project::viz_file(&self.root, project::CONFIG_FILE)).ok()?;
        serde_yaml::from_str(&text).ok()
    }

    fn approval(&self) -> ApprovalMode {
        self.config().map(|c| c.approval).unwrap_or_default()
    }

    fn init_project(&mut self, a: InitArgs) -> Result<String> {
        if let Some(p) = a.path {
            let p = PathBuf::from(p);
            let p = if p.is_absolute() { p } else { self.root.join(p) };
            self.root = p.canonicalize().map_err(|e| anyhow!("invalid folder {}: {e}", p.display()))?;
        }
        let root = self.root.clone();
        let initialized = project::viz_dir(&root).is_dir();
        if !initialized {
            let home = std::env::var_os("HOME").map(PathBuf::from);
            let is_repo = root.join(".git").exists();
            if !is_repo || Some(&root) == home.as_ref() || root.parent().is_none() {
                bail!(
                    "{} does not look like a project root (no .git). Ask the user which folder to \
                     initialize pviz in and call init_project again with `path`.",
                    root.display()
                );
            }
            project::init(
                &root,
                &project::InitOptions {
                    name: None,
                    agents: Vec::new(),
                    approval: ApprovalMode::Always,
                },
            )?;
        }

        // Instructions and hooks for the agent calling us (and any other requested).
        let mut agents: Vec<String> = a.agents.unwrap_or_default();
        if let Some(me) = crate::agents::detect(&self.client)
            && !agents.iter().any(|x| x == me) {
                agents.push(me.to_string());
            }
        let mut configured = project::configured_agents(&root);
        for ag in &agents {
            if !configured.contains(ag) {
                configured.push(ag.clone());
            }
        }
        project::set_configured_agents(&root, &configured)?;
        // The MCP server is evidently already configured (we are it): no project MCP config.
        let integration = crate::agents::integrate(&root, &agents, false)?;

        let url = start_ui(&root);
        let empty = changeset::load_architecture(&root)
            .map(|a| a.components.is_empty())
            .unwrap_or(true);

        let mut out = if initialized {
            format!("pviz was already initialized in {}.\n", root.display())
        } else {
            format!("pviz initialized in {}.\n", root.display())
        };
        for l in integration {
            out.push_str(&format!("- {l}\n"));
        }
        match &url {
            Some((u, true)) => out.push_str(&format!("UI: {u} (just opened in the user's browser)\n")),
            Some((u, false)) => out.push_str(&format!("UI: {u} (already running)\n")),
            None => out.push_str("UI: the user can start it with the `pviz` command in the repo.\n"),
        }
        if empty {
            out.push_str(POPULATE_GUIDE);
        } else {
            out.push_str(
                "\nThe architecture is already described: do not rewrite it. Summarize its state for the \
                 user (get_architecture) and from now on follow the pviz rules (propose_changeset \
                 before structural changes).",
            );
        }
        Ok(out)
    }

    fn set_architecture(&self, a: SetArchitectureArgs) -> Result<String> {
        if !project::viz_dir(&self.root).is_dir() {
            bail!("pviz is not initialized: call init_project first");
        }
        let current = changeset::load_architecture(&self.root).unwrap_or_default();
        if !current.components.is_empty() {
            bail!(
                "the architecture already exists: set_architecture is only for the first draft. \
                 Use propose_changeset to change it."
            );
        }
        // Validate references before writing.
        let ids: std::collections::HashSet<&str> =
            a.architecture.components.iter().map(|c| c.id.as_str()).collect();
        if ids.len() != a.architecture.components.len() {
            bail!("duplicate component ids");
        }
        let mut errors = Vec::new();
        for e in &a.architecture.edges {
            for end in [&e.from, &e.to] {
                if !ids.contains(end.as_str()) {
                    errors.push(format!("edge {} → {}: '{end}' does not exist", e.from, e.to));
                }
            }
        }
        if !errors.is_empty() {
            bail!("invalid architecture:\n- {}", errors.join("\n- "));
        }
        changeset::write_architecture(&self.root, &a.architecture)?;
        let (report, problems) = check_report(&self.root);
        Ok(format!(
            "Architecture written ({} components, {} edges): the user already sees it in the UI.\n{}{}",
            a.architecture.components.len(),
            a.architecture.edges.len(),
            report,
            if problems {
                "\nFix the problems with propose_changeset (or, if they are just wrong paths, \
                 tell the user)."
            } else {
                ""
            }
        ))
    }

    fn get_architecture(&self) -> Result<String> {
        let arch = std::fs::read_to_string(project::viz_file(&self.root, project::ARCHITECTURE_FILE))?;
        let (all, _) = changeset::load_all(&self.root);
        let open: Vec<&Changeset> = all.iter().filter(|c| c.status.is_open()).collect();
        let mut out = format!(
            "Approval mode: {}\n\n# .viz/architecture.yaml (implemented state)\n{arch}\n",
            approval_label(self.approval())
        );
        if open.is_empty() {
            out.push_str("\nNo open proposals.\n");
        } else {
            out.push_str("\n# Open proposals\n");
            for cs in open {
                out.push_str(&summary(cs));
            }
        }
        Ok(out)
    }

    fn get_component(&self, a: IdArgs) -> Result<String> {
        let snap = Loader::new(self.root.clone()).load();
        let c = snap
            .view
            .architecture
            .components
            .iter()
            .find(|c| c.id == a.id)
            .ok_or_else(|| anyhow!("component '{}' not found", a.id))?;
        let mut out = serde_yaml::to_string(c)?;
        if let Some(files) = snap.files.get(&c.id) {
            out.push_str("\n# resolved files\n");
            for f in files {
                if f.matches.is_empty() {
                    out.push_str(&format!("- {} (no files: broken link)\n", f.pattern));
                }
                for m in &f.matches {
                    match (&f.symbol, &f.location) {
                        (Some(s), Some(l)) if &l.path == m => {
                            out.push_str(&format!("- {m} :: {s} (lines {}-{})\n", l.line, l.end_line))
                        }
                        (Some(s), None) => out.push_str(&format!("- {m} :: {s} (symbol not found)\n")),
                        _ => out.push_str(&format!("- {m}\n")),
                    }
                }
            }
        }
        let edges = &snap.view.architecture.edges;
        for e in edges.iter().filter(|e| e.from == c.id || e.to == c.id) {
            out.push_str(&format!("edge: {} → {}\n", e.from, e.to));
        }
        if let Some(m) = snap.view.components.get(&c.id) {
            out.push_str(&format!(
                "\nAffected by proposal {} ({:?}, {})\n",
                m.changeset,
                m.state,
                m.status.label()
            ));
        }
        Ok(out)
    }

    fn list_runs(&self, a: ListRunsArgs) -> Result<String> {
        let snap = Loader::new(self.root.clone()).load();
        let list = runs::discover(
            &self.root,
            snap.config.as_ref(),
            &snap.view.architecture,
            &mut runs::Cache::default(),
        );
        let mut out = String::new();
        for w in &list.warnings {
            out.push_str(&format!("warning: {w}\n"));
        }
        let selected: Vec<_> = list
            .runs
            .iter()
            .filter(|r| a.component.as_ref().is_none_or(|c| r.components.contains(c)))
            .collect();
        if selected.is_empty() {
            out.push_str(if snap.config.as_ref().is_some_and(|c| !c.runs.is_empty()) {
                "No runs found."
            } else {
                "No run sources: add them to `runs` in .viz/config.yaml \
                 (e.g. `- { format: pviz-jsonl, path: runs/ }`)."
            });
            return Ok(out);
        }
        for r in selected {
            out.push_str(&format!("- {}", r.id));
            if let Some(n) = &r.name {
                out.push_str(&format!(" ({n})"));
            }
            out.push_str(&format!(
                " [{}] {} steps",
                r.status.as_deref().unwrap_or("unknown status"),
                r.rows
            ));
            if let Some(s) = r.last_step {
                out.push_str(&format!(", last step {s}"));
            }
            if !r.components.is_empty() {
                out.push_str(&format!(", components: {}", r.components.join(", ")));
            }
            if !r.last.is_empty() {
                let last: Vec<String> = r.last.iter().take(12).map(|(k, v)| format!("{k}={v:.6}")).collect();
                out.push_str(&format!("\n  last: {}", last.join(", ")));
                if r.last.len() > 12 {
                    out.push_str(&format!(" (+{} more)", r.last.len() - 12));
                }
            }
            out.push('\n');
        }
        Ok(out)
    }

    fn get_run_summary(&self, a: IdArgs) -> Result<String> {
        let snap = Loader::new(self.root.clone()).load();
        let (run, series) = runs::series(
            &self.root,
            snap.config.as_ref(),
            &snap.view.architecture,
            &mut runs::Cache::default(),
            &a.id,
        )
        .ok_or_else(|| anyhow!("run '{}' not found (see list_runs)", a.id))?;
        let stats = runs::stats(&series);
        let out = json!({ "run": run, "metrics": stats });
        Ok(serde_yaml::to_string(&out)?)
    }

    fn find_components_for_file(&self, a: PathArgs) -> Result<String> {
        let snap = Loader::new(self.root.clone()).load();
        let path = a.path.trim_start_matches("./");
        let hits: Vec<&String> = snap
            .files
            .iter()
            .filter(|(_, files)| files.iter().any(|f| f.matches.iter().any(|m| m == path)))
            .map(|(id, _)| id)
            .collect();
        Ok(if hits.is_empty() {
            let orphan = if snap.orphans.iter().any(|o| o == path) {
                " It is reported as an orphan file."
            } else {
                ""
            };
            format!(
                "No component contains '{path}'.{orphan} If the file is part of the architecture, \
                 add it to the `files` of a component (with a proposal); otherwise add it to \
                 `check.ignore` in .viz/config.yaml."
            )
        } else {
            format!("'{path}' belongs to: {}", hits.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "))
        })
    }

    fn propose(&self, a: ProposeArgs) -> Result<String> {
        if a.operations.is_empty() {
            bail!("the proposal contains no operations");
        }
        let arch = changeset::load_architecture(&self.root)?;
        if let Err(errors) = changeset::apply(&arch, &a.operations, "check") {
            bail!(
                "proposal not valid against architecture.yaml:\n- {}",
                errors.join("\n- ")
            );
        }
        let mode = self.approval();
        let cs = Changeset {
            id: changeset::next_id(&self.root),
            title: a.title,
            note: a.note,
            origin: Origin::Chat,
            author: Some(self.client.clone()),
            status: if mode == ApprovalMode::Never {
                Status::Approved
            } else {
                Status::Pending
            },
            created: Some(changeset::now()),
            updated: None,
            review: None,
            operations: a.operations,
            sketch: None,
            idea: None,
            baseline: None,
        };
        changeset::save(&self.root, &cs)?;
        let next = match mode {
            ApprovalMode::Always => format!(
                "The user must approve it in the pviz UI before you write code. \
                 Call wait_for_approval(id: \"{}\").",
                cs.id
            ),
            ApprovalMode::Optional => format!(
                "You can proceed right away: update_changeset(id: \"{}\", status: \"in_progress\"), \
                 implement, then complete_changeset.",
                cs.id
            ),
            ApprovalMode::Never => format!(
                "Approved automatically: update_changeset(id: \"{}\", status: \"in_progress\"), \
                 implement, then complete_changeset.",
                cs.id
            ),
        };
        Ok(format!("Created proposal {} ({}). {next}", cs.id, cs.status.label()))
    }

    fn list(&self, a: ListArgs) -> Result<String> {
        let (all, _) = changeset::load_all(&self.root);
        let filtered: Vec<&Changeset> = all
            .iter()
            .filter(|c| match &a.status {
                Some(s) => c.status.label() == s,
                None => c.status.is_open(),
            })
            .collect();
        if filtered.is_empty() {
            return Ok("No proposals.".into());
        }
        Ok(filtered.iter().map(|c| summary(c)).collect())
    }

    fn update(&self, a: UpdateArgs) -> Result<String> {
        let mut cs = changeset::load(&self.root, &a.id)?;
        let mode = self.approval();
        let mut notes = Vec::new();

        if let Some(t) = a.title {
            cs.title = t;
        }
        if let Some(n) = a.note {
            cs.note = Some(n);
        }
        if let Some(ops) = a.operations {
            let arch = changeset::load_architecture(&self.root)?;
            if let Err(errors) = changeset::apply(&arch, &ops, "check") {
                bail!("invalid operations:\n- {}", errors.join("\n- "));
            }
            cs.operations = ops;
            if mode == ApprovalMode::Always && matches!(cs.status, Status::Approved | Status::InProgress) {
                cs.status = Status::Pending;
                cs.review = None;
                notes.push("the operations changed: the user must approve it again".to_string());
            }
        }
        if let Some(target) = a.status {
            let from = cs.status;
            let allowed = match target {
                Status::Pending => matches!(from, Status::Draft | Status::Rejected | Status::Pending),
                Status::InProgress => {
                    from == Status::Approved
                        || from == Status::InProgress
                        || (mode != ApprovalMode::Always && matches!(from, Status::Pending | Status::Draft))
                }
                Status::Approved => mode != ApprovalMode::Always && from.is_open(),
                Status::Draft => from == Status::Draft,
                Status::Done => bail!("use complete_changeset to complete it"),
                Status::Rejected => bail!("only the user can reject a proposal (from the UI)"),
            };
            if !allowed {
                bail!(
                    "transition {} → {} not allowed (approval mode: {}){}",
                    from.label(),
                    target.label(),
                    approval_label(mode),
                    if target == Status::InProgress && mode == ApprovalMode::Always {
                        ". Wait for approval with wait_for_approval"
                    } else {
                        ""
                    }
                );
            }
            if target == Status::InProgress && from != Status::InProgress {
                changeset::record_baseline(&self.root, &mut cs);
            }
            cs.status = target;
        }
        cs.updated = Some(changeset::now());
        changeset::save(&self.root, &cs)?;
        let mut out = format!("{} updated: {}", cs.id, cs.status.label());
        for n in notes {
            out.push_str(&format!("\nNote: {n}"));
        }
        Ok(out)
    }

    fn wait(&self, a: WaitArgs) -> Result<String> {
        let timeout = Duration::from_secs(a.timeout_seconds.unwrap_or(300).clamp(5, 1800));
        let start = Instant::now();
        loop {
            let cs = changeset::load(&self.root, &a.id)?;
            if !matches!(cs.status, Status::Pending | Status::Draft) {
                let note = cs
                    .review
                    .as_ref()
                    .and_then(|r| r.note.clone())
                    .map(|n| format!("\nUser's note: {n}"))
                    .unwrap_or_default();
                let next = match cs.status {
                    Status::Approved => "Go ahead: update_changeset(status: \"in_progress\"), implement, then complete_changeset.",
                    Status::Rejected => "Do not implement it. Ask the user how to proceed (or propose a different version).",
                    _ => "",
                };
                return Ok(format!("{} is {}.{note}\n{next}", cs.id, cs.status.label()));
            }
            if start.elapsed() >= timeout {
                return Ok(format!(
                    "{} is still awaiting approval after {}s. Stop and ask the user to approve \
                     (or reject) it in the pviz UI, then call wait_for_approval again.",
                    cs.id,
                    timeout.as_secs()
                ));
            }
            std::thread::sleep(Duration::from_millis(800));
        }
    }
}

impl Server {
    fn list_ideas(&self) -> Result<String> {
        let snap = Loader::new(self.root.clone()).load();
        if snap.ideas.is_empty() {
            return Ok("No ideas. The user writes them in the Ideas panel of the pviz UI \
                       (or asks you to sketch one with create_idea)."
                .into());
        }
        let mut out = String::new();
        for i in &snap.ideas {
            let fork = match &i.fork {
                Some(f) => format!(", fork with {} change(s)", f.changes.len()),
                None => String::new(),
            };
            out.push_str(&format!("- {} [{}] {}{fork}\n", i.meta.id, i.state.label(), i.meta.title));
        }
        Ok(out)
    }

    fn get_idea(&self, a: IdArgs) -> Result<String> {
        let snap = Loader::new(self.root.clone()).load();
        let idea = crate::ideas::find(&self.root, &a.id)?;
        let view = snap
            .ideas
            .iter()
            .find(|i| i.meta.id == idea.meta.id)
            .ok_or_else(|| anyhow!("idea '{}' not found", a.id))?;
        let mut out = format!(
            "# {} — {}\nstate: {}\n",
            view.meta.id,
            view.meta.title,
            view.state.label()
        );
        if let Some(b) = &view.meta.branch {
            out.push_str(&format!("branch: {b} (from {})\n", view.meta.base_branch.as_deref().unwrap_or("?")));
        }
        if let Some(c) = &view.meta.changeset {
            out.push_str(&format!("changeset: {c}\n"));
        }
        out.push_str(&format!(
            "\n## Note\n{}\n",
            if view.note.trim().is_empty() { "(empty)" } else { view.note.trim() }
        ));
        match &view.fork {
            None => out.push_str(
                "\n## Fork\nNo fork: derive the operations from the note.\n",
            ),
            Some(f) => {
                out.push_str("\n## Fork\n");
                if !f.conflicts.is_empty() {
                    out.push_str(&format!(
                        "{} unresolved conflict(s) with main: the user must resolve them in the UI.\n",
                        f.conflicts.len()
                    ));
                }
                match crate::ideas::pending_operations(&self.root, &idea) {
                    Ok(ops) if ops.is_empty() => out.push_str("The fork does not change the current architecture.\n"),
                    Ok(ops) => {
                        out.push_str("Operations on the current architecture (fork merged on top of main):\n");
                        for op in &ops {
                            out.push_str(&format!("    {}\n", changeset::describe(op)));
                        }
                        out.push_str(&format!("\n```yaml\n{}```\n", serde_yaml::to_string(&ops)?));
                    }
                    Err(e) => out.push_str(&format!("Cannot compute the operations: {e:#}\n")),
                }
            }
        }
        if view.state == crate::ideas::State::Draft || view.state == crate::ideas::State::Abandoned {
            out.push_str("\nTo implement it (only when the user asks): implement_idea.\n");
        }
        Ok(out)
    }

    fn create_idea(&self, a: CreateIdeaArgs) -> Result<String> {
        let track = self.config().is_some_and(|c| c.ideas.track);
        let w = |p: &Path, b: &[u8]| project::write_atomic(p, b);
        let author = if self.client.is_empty() { "agent" } else { self.client.as_str() };
        let idea = crate::ideas::create_for_agent(
            &self.root,
            &a.title,
            a.note.as_deref().unwrap_or(""),
            &a.operations,
            author,
            track,
            &w,
        )?;
        let mut out = format!("Created {} \"{}\" (draft).\n", idea.meta.id, idea.meta.title);
        out.push_str(&describe_fork(&self.root, &idea));
        out.push_str(&idea_next_steps(&self.root, idea.has_fork()));
        Ok(out)
    }

    fn update_idea(&self, a: UpdateIdeaArgs) -> Result<String> {
        let mut idea = crate::ideas::find(&self.root, &a.id)?;
        if !a.operations.is_empty() {
            let snap = Loader::new(self.root.clone()).load();
            if let Some(v) = snap.ideas.iter().find(|i| i.meta.id == idea.meta.id)
                && v.state.locked()
            {
                bail!(
                    "{} is {}: its fork can no longer be changed. Create a new idea instead.",
                    idea.meta.id,
                    v.state.label()
                );
            }
        }
        if a.title.is_none() && a.note.is_none() && a.operations.is_empty() {
            bail!("nothing to change: pass title, note or operations");
        }
        let w = |p: &Path, b: &[u8]| project::write_atomic(p, b);
        crate::ideas::refine(&self.root, &mut idea, a.title, a.note, &a.operations, &w)?;
        let mut out = format!("Updated {} \"{}\".\n", idea.meta.id, idea.meta.title);
        out.push_str(&describe_fork(&self.root, &idea));
        Ok(out)
    }

    fn implement_idea(&self, a: IdArgs) -> Result<String> {
        let mut idea = crate::ideas::find(&self.root, &a.id)?;
        let w = |p: &Path, b: &[u8]| project::write_atomic(p, b);
        let r = crate::ideas::implement(&self.root, &mut idea, &self.client, &w)?;
        let ops = if r.changeset.operations.is_empty() {
            "It has no operations (the idea has no fork, or the fork does not change anything): \
             derive them from the note and set them with update_changeset."
                .to_string()
        } else {
            let mut s = String::from("Operations derived from the fork:\n");
            for op in &r.changeset.operations {
                s.push_str(&format!("    {}\n", changeset::describe(op)));
            }
            s
        };
        let next = match self.approval() {
            ApprovalMode::Always => "submit it with update_changeset(status: \"pending\") and wait_for_approval; \
                 after the approval: update_changeset(status: \"in_progress\")",
            _ => "move it to in_progress with update_changeset(status: \"in_progress\")",
        };
        Ok(format!(
            "Switched to the new branch '{branch}' (from '{base}'). Created {cs} (draft, origin idea).\n\
             {ops}\n\
             Note of the idea:\n{note}\n\n\
             Next steps:\n\
             1. Refine {cs} with update_changeset: ids, kinds and above all the `files` of new \
                components (the user drew the fork by hand: files are usually missing).\n\
             2. Then {next}.\n\
             3. Implement the change on this branch, then complete_changeset and check_consistency.\n\
             4. Commit on '{branch}'. Do not merge into '{base}' unless the user asks.",
            branch = r.branch,
            base = r.base_branch,
            cs = r.changeset.id,
            note = if idea.note.trim().is_empty() { "(empty)" } else { idea.note.trim() },
        ))
    }
}

/// The changes of an idea's fork with respect to main, for the agent.
fn describe_fork(root: &Path, idea: &crate::ideas::Idea) -> String {
    if !idea.has_fork() {
        return "No fork: the idea is only a note.\n".into();
    }
    match crate::ideas::pending_operations(root, idea) {
        Ok(ops) if ops.is_empty() => "Fork: same as the current architecture.\n".into(),
        Ok(ops) => {
            let mut s = format!("Fork: {} change(s) to the current architecture:\n", ops.len());
            for op in &ops {
                s.push_str(&format!("    {}\n", changeset::describe(op)));
            }
            s
        }
        Err(e) => format!("Fork: cannot compute its changes ({e:#}).\n"),
    }
}

fn idea_next_steps(root: &Path, has_fork: bool) -> String {
    let ui = crate::server::running_instance(root)
        .map(|url| format!(" ({url})"))
        .unwrap_or_default();
    let canvas = if has_fork {
        "; \"Open on canvas\" shows the fork with the changes highlighted"
    } else {
        ""
    };
    format!(
        "\nThe user sees it in the Ideas panel of the pviz UI{ui}{canvas}. The real architecture \
         and the code are untouched. Tell the user the idea id; refine it with update_idea if they \
         ask for changes. Do not implement it unless the user asks (then implement_idea).\n"
    )
}

const POPULATE_GUIDE: &str = "
The architecture is empty. Now describe it:
1. Explore the repo: folder structure, entrypoints, main modules, configuration,
   training/evaluation scripts, data. Ignore generated files, dependencies, caches.
2. Build an overview: 5–20 components (snake_case id, readable label, kind such as
   module/dataset/model/experiment/service/config, one-line description). Use groups for the
   major areas. Every component lists its `files` (paths or globs, relative to the root); use
   {path, symbol} when a component is a single function/class inside a larger file.
3. Add `edges` for the main flows (data, calls, checkpoints). Labels must be very short
   (1–3 words, e.g. \"batches\", \"checkpoint\") or absent: no function signatures, types or
   lists, which make the diagram unreadable (put them in the description). Keep component
   labels short too (1–4 words). pviz computes the layout.
4. Write it with set_architecture (only once: later changes go through propose_changeset),
   then call check_consistency and fix wrong paths.
5. Summarize for the user what you represented and what you left out.
";

/// Starts the UI in the background (with the browser) if not running.
/// Returns its URL and whether it was started now.
fn start_ui(root: &Path) -> Option<(String, bool)> {
    if let Some(url) = crate::server::running_instance(root) {
        return Some((url, false));
    }
    let exe = std::env::current_exe().ok()?;
    let mut cmd = std::process::Command::new(exe);
    cmd.args(["serve", "--root"])
        .arg(root)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd.spawn().ok()?;
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(150));
        if let Some(url) = crate::server::running_instance(root) {
            return Some((url, true));
        }
    }
    None
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len()
            && let Ok(b) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(b);
                i += 3;
                continue;
            }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn summary(cs: &Changeset) -> String {
    let mut out = format!(
        "- {} [{}] {}{}\n",
        cs.id,
        cs.status.label(),
        cs.title,
        match cs.origin {
            Origin::Canvas => " (drawn by the user)".to_string(),
            Origin::Idea => format!(" (from the user's idea {})", cs.idea.as_deref().unwrap_or("?")),
            Origin::Chat => String::new(),
        }
    );
    if let Some(n) = &cs.note {
        out.push_str(&format!("    note: {n}\n"));
    }
    if let Some(r) = cs.review.as_ref().and_then(|r| r.note.as_ref()) {
        out.push_str(&format!("    user comment: {r}\n"));
    }
    for op in &cs.operations {
        out.push_str(&format!("    {}\n", changeset::describe(op)));
    }
    out
}

fn approval_label(mode: ApprovalMode) -> &'static str {
    match mode {
        ApprovalMode::Always => "always (the user must approve)",
        ApprovalMode::Optional => "optional (you may proceed without waiting)",
        ApprovalMode::Never => "never (proposals are approved automatically)",
    }
}

/// Consistency report: (text, has_problems). Used by the MCP tool and by `pviz check`.
pub fn check_report(root: &Path) -> (String, bool) {
    let snap = Loader::new(root.to_path_buf()).load();
    if !snap.initialized {
        return ("pviz is not initialized in this repo.".into(), false);
    }
    if snap.diagnostics.is_empty() {
        return ("No problems: the schema is consistent.".into(), false);
    }
    let mut out = String::from("Problems found:\n");
    for d in &snap.diagnostics {
        let level = if d.level == Level::Error { "error" } else { "warning" };
        out.push_str(&format!("- [{level}] {}: {}\n", d.source, d.message));
    }
    (out, true)
}

/// Checks a single file (e.g. just edited by the agent). Returns the problem, if any:
/// the file belongs to no component, or it is a `.viz/` file with errors.
pub fn check_file(root: &Path, file: &Path) -> Option<String> {
    let rel = relative_to_root(root, file)?;
    let snap = Loader::new(root.to_path_buf()).load();
    if !snap.initialized {
        return None;
    }
    if rel.starts_with(".viz/") {
        let errors: Vec<String> = snap
            .diagnostics
            .iter()
            .filter(|d| d.level == Level::Error)
            .map(|d| format!("- {}: {}", d.source, d.message))
            .collect();
        return (!errors.is_empty()).then(|| format!("errors in .viz/ after editing {rel}:\n{}", errors.join("\n")));
    }
    snap.orphans.contains(&rel).then(|| {
        format!(
            "'{rel}' belongs to no component of .viz/architecture.yaml. If it is part of the \
             architecture, add it to the `files` of a component with propose_changeset (or to the \
             proposal you are implementing with update_changeset); otherwise add it to \
             `check.ignore` in .viz/config.yaml."
        )
    })
}

/// Path relative to the root with `/` separators, or `None` if outside of it.
fn relative_to_root(root: &Path, file: &Path) -> Option<String> {
    let root = root.canonicalize().ok()?;
    let abs = if file.is_absolute() { file.to_path_buf() } else { std::env::current_dir().ok()?.join(file) };
    // The file may have been deleted: canonicalize its folder instead.
    let abs = abs.canonicalize().ok().or_else(|| {
        let parent = abs.parent()?.canonicalize().ok()?;
        Some(parent.join(abs.file_name()?))
    })?;
    let rel = abs.strip_prefix(&root).ok()?;
    Some(rel.to_string_lossy().replace('\\', "/"))
}

/// Starts `pviz serve --no-open` in the background if `ui.autostart` is set.
fn maybe_autostart_ui(root: &Path) {
    let autostart = std::fs::read_to_string(project::viz_file(root, project::CONFIG_FILE))
        .ok()
        .and_then(|t| serde_yaml::from_str::<Config>(&t).ok())
        .is_some_and(|c| c.ui.autostart);
    if !autostart || crate::server::running_instance(root).is_some() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let mut cmd = std::process::Command::new(exe);
    cmd.args(["serve", "--no-open", "--root"])
        .arg(root)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0); // survive the agent's process group
    }
    let _ = cmd.spawn();
}

// ---------------------------------------------------------------------------
// tool definitions
// ---------------------------------------------------------------------------

fn parse<T: serde::de::DeserializeOwned>(args: Value) -> Result<T> {
    serde_json::from_value(args).map_err(|e| anyhow!("invalid arguments: {e}"))
}

#[derive(Deserialize, JsonSchema)]
struct Empty {}

#[derive(Deserialize, JsonSchema)]
struct InitArgs {
    /// Project folder, only if different from the current repository (absolute or relative).
    #[serde(default)]
    path: Option<String>,
    /// Extra agents to configure besides the calling one (claude-code, codex, antigravity).
    #[serde(default)]
    agents: Option<Vec<String>>,
}

#[derive(Deserialize, JsonSchema)]
struct SetArchitectureArgs {
    /// Full architecture: components (with files), edges, groups.
    architecture: crate::model::Architecture,
}

#[derive(Deserialize, JsonSchema)]
struct IdArgs {
    /// Id of the component, changeset or idea (e.g. `trainer`, `cs-0003`, `idea-0002`).
    id: String,
}

#[derive(Deserialize, JsonSchema)]
struct CreateIdeaArgs {
    /// Short title of the idea.
    title: String,
    /// Markdown note: the reasoning, the alternatives, the open questions.
    #[serde(default)]
    note: Option<String>,
    /// Changes to sketch on a fork of the current architecture (same operations as
    /// propose_changeset; `files` may be omitted). Without them the idea is only a note.
    #[serde(default)]
    operations: Vec<Operation>,
}

#[derive(Deserialize, JsonSchema)]
struct UpdateIdeaArgs {
    /// Id of the idea (e.g. `idea-0002`).
    id: String,
    #[serde(default)]
    title: Option<String>,
    /// Replaces the whole note: read it with get_idea first and keep the user's text.
    #[serde(default)]
    note: Option<String>,
    /// Applied on top of the idea's fork (created from main if missing).
    #[serde(default)]
    operations: Vec<Operation>,
}

#[derive(Deserialize, JsonSchema)]
struct ListRunsArgs {
    /// Only the runs linked to this component.
    #[serde(default)]
    component: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct PathArgs {
    /// File path relative to the repository root.
    path: String,
}

#[derive(Deserialize, JsonSchema)]
struct ProposeArgs {
    /// Short title of the change.
    title: String,
    /// What the user asked / why. Shown in the UI.
    #[serde(default)]
    note: Option<String>,
    /// Modifications of the architecture. Every new component must list its `files`.
    operations: Vec<Operation>,
}

#[derive(Deserialize, JsonSchema)]
struct ListArgs {
    /// Filter by status (draft, pending, approved, in_progress, done, rejected).
    /// Default: only open changesets.
    #[serde(default)]
    status: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct UpdateArgs {
    id: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    note: Option<String>,
    /// Replaces all operations.
    #[serde(default)]
    operations: Option<Vec<Operation>>,
    /// New status: pending (submit a draft), in_progress (start implementing), approved
    /// (only if approval mode is not `always`).
    #[serde(default)]
    status: Option<Status>,
}

#[derive(Deserialize, JsonSchema)]
struct WaitArgs {
    id: String,
    /// Maximum wait in seconds (default 300).
    #[serde(default)]
    timeout_seconds: Option<u64>,
}

fn schema<T: JsonSchema>() -> Value {
    let mut v = serde_json::to_value(schemars::schema_for!(T)).unwrap_or(json!({}));
    if let Some(obj) = v.as_object_mut() {
        obj.remove("$schema");
        obj.remove("title");
        obj.entry("properties").or_insert(json!({}));
    }
    v
}

fn tool(name: &str, description: &str, input: Value) -> Value {
    json!({ "name": name, "description": description, "inputSchema": input })
}

fn tools() -> Vec<Value> {
    vec![
        tool(
            "init_project",
            "Initializes pviz in the current repo if it is not already (creates .viz/, agent instructions, opens the UI) and returns the next steps. Use it ONLY when the user asks for it (e.g. \"initialize pviz\").",
            schema::<InitArgs>(),
        ),
        tool(
            "set_architecture",
            "Writes the first version of the architecture (only while it is still empty, right after init_project). Use propose_changeset for later changes.",
            schema::<SetArchitectureArgs>(),
        ),
        tool(
            "get_architecture",
            "Implemented architecture (.viz/architecture.yaml), open proposals and approval mode. Call it at the start of your work.",
            schema::<Empty>(),
        ),
        tool(
            "get_component",
            "Details of a component: fields, resolved files, edges, proposals that affect it. A `pviz:<id>` reference pasted by the user is the id of a component.",
            schema::<IdArgs>(),
        ),
        tool(
            "find_components_for_file",
            "Which components a file belongs to.",
            schema::<PathArgs>(),
        ),
        tool(
            "propose_changeset",
            "Proposes a structural change (new/removed/modified components, edges, groups). Call it BEFORE creating or editing files for any new file, module, script, experiment, CLI flag or feature, even when an existing glob already covers the new file (then use modify_component on the description). The user sees it in the diagram right away.",
            schema::<ProposeArgs>(),
        ),
        tool(
            "list_changesets",
            "Lists proposals (default: open ones, including those drawn by the user on the canvas).",
            schema::<ListArgs>(),
        ),
        tool("get_changeset", "Full content of a proposal.", schema::<IdArgs>()),
        tool(
            "update_changeset",
            "Changes title/note/operations or the status of a proposal (pending, in_progress, approved if allowed).",
            schema::<UpdateArgs>(),
        ),
        tool(
            "wait_for_approval",
            "Waits for the user to approve or reject the proposal in the UI (with a timeout).",
            schema::<WaitArgs>(),
        ),
        tool(
            "complete_changeset",
            "Call it after implementing the proposal: applies it to architecture.yaml and marks it as done.",
            schema::<IdArgs>(),
        ),
        tool(
            "list_ideas",
            "The user's ideas (notes and forks of the architecture written in the pviz UI), with their state.",
            schema::<Empty>(),
        ),
        tool(
            "get_idea",
            "An idea: the user's note, and the operations its fork implies on the current architecture.",
            schema::<IdArgs>(),
        ),
        tool(
            "create_idea",
            "Sketches an idea when the user asks to explore or compare an alternative WITHOUT changing the code: a note and, with operations, a fork of the architecture the user sees on the canvas with the changes highlighted. Does not touch architecture.yaml, the code or the changesets.",
            schema::<CreateIdeaArgs>(),
        ),
        tool(
            "update_idea",
            "Refines an idea: new title or note, more operations applied on its fork. Not allowed on the fork of an idea being implemented.",
            schema::<UpdateIdeaArgs>(),
        ),
        tool(
            "implement_idea",
            "Starts implementing an idea when the user asks (e.g. \"implement idea X\"): checks the working tree is clean, creates and switches to the branch idea/<slug>, creates a draft changeset (origin idea) with the fork's operations. Then follow the instructions it returns.",
            schema::<IdArgs>(),
        ),
        tool(
            "list_runs",
            "Experiment runs (from the sources in config.runs): status, steps, last value of every metric, linked components.",
            schema::<ListRunsArgs>(),
        ),
        tool(
            "get_run_summary",
            "One run: metadata, config, and per metric count, last, min and max (with their steps).",
            schema::<IdArgs>(),
        ),
        tool(
            "check_consistency",
            "Checks the schema: errors, links to missing files or symbols, orphan source files (in no component), proposals left in progress. Call it before finishing.",
            schema::<Empty>(),
        ),
    ]
}
