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

const PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

const INSTRUCTIONS: &str = "pviz mostra all'utente, in tempo reale, l'architettura del progetto \
(.viz/architecture.yaml). Prima di cambiare la struttura del codice proponi la modifica con \
propose_changeset; rispetta la modalità di approvazione; quando hai finito chiama \
complete_changeset e poi check_consistency.";

struct Server {
    root: PathBuf,
    client: String,
}

pub fn run(root: PathBuf) -> Result<()> {
    maybe_autostart_ui(&root);

    let mut server = Server {
        root,
        client: "agent".to_string(),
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
        // Notifications (no id) need no answer.
        let Some(id) = msg.get("id").cloned() else {
            continue;
        };
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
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
            _ => Err(RpcError(-32601, format!("metodo sconosciuto: {method}"))),
        }
    }

    fn call(&self, name: &str, args: Value) -> Result<String> {
        if !project::viz_dir(&self.root).is_dir() {
            bail!(
                "pviz non è inizializzato in {}: esegui `pviz init` (o chiedi all'utente di farlo)",
                self.root.display()
            );
        }
        match name {
            "get_architecture" => self.get_architecture(),
            "get_component" => self.get_component(parse(args)?),
            "find_components_for_file" => self.find_components_for_file(parse(args)?),
            "propose_changeset" => self.propose(parse(args)?),
            "list_changesets" => self.list(parse(args)?),
            "get_changeset" => {
                let a: IdArgs = parse(args)?;
                Ok(serde_yaml::to_string(&changeset::load(&self.root, &a.id)?)?)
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
                        "{} non è ancora approvato dall'utente: non può essere completato. \
                         Usa wait_for_approval.",
                        a.id
                    );
                }
                let cs = changeset::complete(&self.root, &a.id)?;
                Ok(format!(
                    "{} completato e applicato ad architecture.yaml. Ora esegui check_consistency.",
                    cs.id
                ))
            }
            "check_consistency" => Ok(check_report(&self.root).0),
            _ => bail!("tool sconosciuto: {name}"),
        }
    }

    fn config(&self) -> Option<Config> {
        let text = std::fs::read_to_string(project::viz_file(&self.root, project::CONFIG_FILE)).ok()?;
        serde_yaml::from_str(&text).ok()
    }

    fn approval(&self) -> ApprovalMode {
        self.config().map(|c| c.approval).unwrap_or_default()
    }

    fn get_architecture(&self) -> Result<String> {
        let arch = std::fs::read_to_string(project::viz_file(&self.root, project::ARCHITECTURE_FILE))?;
        let (all, _) = changeset::load_all(&self.root);
        let open: Vec<&Changeset> = all.iter().filter(|c| c.status.is_open()).collect();
        let mut out = format!(
            "Modalità di approvazione: {}\n\n# .viz/architecture.yaml (stato implementato)\n{arch}\n",
            approval_label(self.approval())
        );
        if open.is_empty() {
            out.push_str("\nNessuna proposta aperta.\n");
        } else {
            out.push_str("\n# Proposte aperte\n");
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
            .ok_or_else(|| anyhow!("componente '{}' non trovato", a.id))?;
        let mut out = serde_yaml::to_string(c)?;
        if let Some(files) = snap.files.get(&c.id) {
            out.push_str("\n# file risolti\n");
            for f in files {
                if f.matches.is_empty() {
                    out.push_str(&format!("- {} (nessun file: collegamento rotto)\n", f.pattern));
                }
                for m in &f.matches {
                    out.push_str(&format!("- {m}\n"));
                }
            }
        }
        let edges = &snap.view.architecture.edges;
        for e in edges.iter().filter(|e| e.from == c.id || e.to == c.id) {
            out.push_str(&format!("edge: {} → {}\n", e.from, e.to));
        }
        if let Some(m) = snap.view.components.get(&c.id) {
            out.push_str(&format!(
                "\nInteressato dalla proposta {} ({:?}, {})\n",
                m.changeset,
                m.state,
                m.status.label()
            ));
        }
        Ok(out)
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
            format!(
                "Nessun componente contiene '{path}'. Se il file fa parte dell'architettura, \
                 aggiungilo ai `files` di un componente (con una proposta)."
            )
        } else {
            format!("'{path}' appartiene a: {}", hits.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "))
        })
    }

    fn propose(&self, a: ProposeArgs) -> Result<String> {
        if a.operations.is_empty() {
            bail!("la proposta non contiene operazioni");
        }
        let arch = changeset::load_architecture(&self.root)?;
        if let Err(errors) = changeset::apply(&arch, &a.operations, "check") {
            bail!(
                "proposta non valida rispetto ad architecture.yaml:\n- {}",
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
        };
        changeset::save(&self.root, &cs)?;
        let next = match mode {
            ApprovalMode::Always => format!(
                "L'utente deve approvarla nella UI di pviz prima che tu scriva codice. \
                 Chiama wait_for_approval(id: \"{}\").",
                cs.id
            ),
            ApprovalMode::Optional => format!(
                "Puoi procedere subito: update_changeset(id: \"{}\", status: \"in_progress\"), \
                 implementa, poi complete_changeset.",
                cs.id
            ),
            ApprovalMode::Never => format!(
                "Approvata automaticamente: update_changeset(id: \"{}\", status: \"in_progress\"), \
                 implementa, poi complete_changeset.",
                cs.id
            ),
        };
        Ok(format!("Creata la proposta {} ({}). {next}", cs.id, cs.status.label()))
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
            return Ok("Nessuna proposta.".into());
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
                bail!("operazioni non valide:\n- {}", errors.join("\n- "));
            }
            cs.operations = ops;
            if mode == ApprovalMode::Always && matches!(cs.status, Status::Approved | Status::InProgress) {
                cs.status = Status::Pending;
                cs.review = None;
                notes.push("le operazioni sono cambiate: serve una nuova approvazione dell'utente".to_string());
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
                Status::Done => bail!("per completare usa complete_changeset"),
                Status::Rejected => bail!("solo l'utente può rifiutare una proposta (dalla UI)"),
            };
            if !allowed {
                bail!(
                    "transizione {} → {} non permessa (modalità di approvazione: {}){}",
                    from.label(),
                    target.label(),
                    approval_label(mode),
                    if target == Status::InProgress && mode == ApprovalMode::Always {
                        ". Attendi l'approvazione con wait_for_approval"
                    } else {
                        ""
                    }
                );
            }
            cs.status = target;
        }
        cs.updated = Some(changeset::now());
        changeset::save(&self.root, &cs)?;
        let mut out = format!("{} aggiornato: {}", cs.id, cs.status.label());
        for n in notes {
            out.push_str(&format!("\nNota: {n}"));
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
                    .map(|n| format!("\nNota dell'utente: {n}"))
                    .unwrap_or_default();
                let next = match cs.status {
                    Status::Approved => "Procedi: update_changeset(status: \"in_progress\"), implementa, poi complete_changeset.",
                    Status::Rejected => "Non implementarla. Chiedi all'utente come procedere (o proponi una versione diversa).",
                    _ => "",
                };
                return Ok(format!("{} è {}.{note}\n{next}", cs.id, cs.status.label()));
            }
            if start.elapsed() >= timeout {
                return Ok(format!(
                    "{} è ancora in attesa di approvazione dopo {}s. Fermati e chiedi all'utente di \
                     approvarla (o rifiutarla) nella UI di pviz, poi richiama wait_for_approval.",
                    cs.id,
                    timeout.as_secs()
                ));
            }
            std::thread::sleep(Duration::from_millis(800));
        }
    }
}

fn summary(cs: &Changeset) -> String {
    let mut out = format!(
        "- {} [{}] {}{}\n",
        cs.id,
        cs.status.label(),
        cs.title,
        if cs.origin == Origin::Canvas { " (disegnata dall'utente)" } else { "" }
    );
    if let Some(n) = &cs.note {
        out.push_str(&format!("    nota: {n}\n"));
    }
    if let Some(r) = cs.review.as_ref().and_then(|r| r.note.as_ref()) {
        out.push_str(&format!("    commento utente: {r}\n"));
    }
    for op in &cs.operations {
        out.push_str(&format!("    {}\n", changeset::describe(op)));
    }
    out
}

fn approval_label(mode: ApprovalMode) -> &'static str {
    match mode {
        ApprovalMode::Always => "always (serve l'approvazione dell'utente)",
        ApprovalMode::Optional => "optional (puoi procedere senza attendere)",
        ApprovalMode::Never => "never (le proposte sono approvate automaticamente)",
    }
}

/// Consistency report: (text, has_problems). Used by the MCP tool and by `pviz check`.
pub fn check_report(root: &Path) -> (String, bool) {
    let snap = Loader::new(root.to_path_buf()).load();
    if !snap.initialized {
        return ("pviz non è inizializzato in questa repo.".into(), false);
    }
    if snap.diagnostics.is_empty() {
        return ("Nessun problema: lo schema è coerente.".into(), false);
    }
    let mut out = String::from("Problemi trovati:\n");
    for d in &snap.diagnostics {
        let level = if d.level == Level::Error { "errore" } else { "avviso" };
        out.push_str(&format!("- [{level}] {}: {}\n", d.source, d.message));
    }
    (out, true)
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
    serde_json::from_value(args).map_err(|e| anyhow!("argomenti non validi: {e}"))
}

#[derive(Deserialize, JsonSchema)]
struct Empty {}

#[derive(Deserialize, JsonSchema)]
struct IdArgs {
    /// Id of the component or changeset (e.g. `trainer`, `cs-0003`).
    id: String,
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
            "get_architecture",
            "Architettura implementata (.viz/architecture.yaml), proposte aperte e modalità di approvazione. Chiamalo all'inizio del lavoro.",
            schema::<Empty>(),
        ),
        tool(
            "get_component",
            "Dettagli di un componente: campi, file risolti, collegamenti, proposte che lo riguardano.",
            schema::<IdArgs>(),
        ),
        tool(
            "find_components_for_file",
            "A quali componenti appartiene un file.",
            schema::<PathArgs>(),
        ),
        tool(
            "propose_changeset",
            "Propone una modifica strutturale (nuovi/rimossi/modificati componenti, collegamenti, gruppi). Va fatto PRIMA di scrivere il codice: l'utente la vede subito nel diagramma.",
            schema::<ProposeArgs>(),
        ),
        tool(
            "list_changesets",
            "Elenca le proposte (default: quelle aperte, incluse quelle disegnate dall'utente sul canvas).",
            schema::<ListArgs>(),
        ),
        tool("get_changeset", "Contenuto completo di una proposta.", schema::<IdArgs>()),
        tool(
            "update_changeset",
            "Modifica titolo/nota/operazioni o lo stato di una proposta (pending, in_progress, approved se consentito).",
            schema::<UpdateArgs>(),
        ),
        tool(
            "wait_for_approval",
            "Attende che l'utente approvi o rifiuti la proposta nella UI (con timeout).",
            schema::<WaitArgs>(),
        ),
        tool(
            "complete_changeset",
            "Da chiamare dopo aver implementato la proposta: la applica ad architecture.yaml e la segna come done.",
            schema::<IdArgs>(),
        ),
        tool(
            "check_consistency",
            "Verifica lo schema: errori, collegamenti a file inesistenti, proposte rimaste in corso. Chiamalo prima di terminare.",
            schema::<Empty>(),
        ),
    ]
}
