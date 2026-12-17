//! `pviz serve`: HTTP + WebSocket server for the UI, with a file watcher on `.viz/` and on
//! the repo (live activity: which components the agent is touching).

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::{StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use futures_util::{SinkExt, StreamExt};
use notify_debouncer_mini::notify::RecursiveMode;
use notify_debouncer_mini::{DebounceEventResult, DebouncedEventBatch, new_debouncer};
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, mpsc};

use crate::changeset::{self, Changeset, Decision, Operation, Origin, Review, Status};
use crate::model::{ApprovalMode, Layout};
use crate::project::{self, Loader, Snapshot};

pub struct ServeOptions {
    pub port: Option<u16>,
    pub open: bool,
}

const DEFAULT_PORT: u16 = 4747;

struct AppState {
    loader: Mutex<Loader>,
    snapshot: Mutex<Arc<Snapshot>>,
    tx: broadcast::Sender<String>,
    /// Hash of the content pviz itself last wrote to each file, to ignore our own
    /// writes in the watcher (otherwise every layout save would bounce back to the UI).
    own_writes: Mutex<HashMap<PathBuf, u64>>,
    /// Recent file changes in the repo, sent to clients when they connect.
    activity: Mutex<VecDeque<Activity>>,
    port: u16,
}

/// A file of the repo changed on disk (by an agent, the editor, git...).
#[derive(Debug, Clone, Serialize)]
struct Activity {
    path: String,
    kind: ActivityKind,
    /// Components (including proposed ones) the file belongs to.
    components: Vec<String>,
    /// RFC 3339.
    at: String,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
enum ActivityKind {
    Created,
    Modified,
    Deleted,
}

const ACTIVITY_HISTORY: usize = 200;

type Shared = Arc<AppState>;

impl AppState {
    fn root(&self) -> PathBuf {
        self.loader.lock().unwrap().root().to_path_buf()
    }

    fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    fn reload(&self) -> Arc<Snapshot> {
        let snap = Arc::new(self.loader.lock().unwrap().load());
        *self.snapshot.lock().unwrap() = snap.clone();
        snap
    }

    fn broadcast(&self, changed: &[&str], snap: &Snapshot) {
        let msg = serde_json::json!({ "type": "project", "changed": changed, "project": snap });
        let _ = self.tx.send(msg.to_string());
    }

    fn write_own(&self, path: &Path, content: &[u8]) -> Result<()> {
        project::write_atomic(path, content)?;
        self.own_writes
            .lock()
            .unwrap()
            .insert(path.to_path_buf(), hash_bytes(content));
        Ok(())
    }
}

fn hash_bytes(b: &[u8]) -> u64 {
    let mut h = DefaultHasher::new();
    b.hash(&mut h);
    h.finish()
}

#[derive(Serialize, Deserialize)]
struct ServerInfo {
    pid: u32,
    port: u16,
    url: String,
}

/// Returns the URL of an already running instance for this root, if any.
pub fn running_instance(root: &Path) -> Option<String> {
    let text = std::fs::read_to_string(project::viz_file(root, project::SERVER_FILE)).ok()?;
    let info: ServerInfo = serde_json::from_str(&text).ok()?;
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, info.port));
    TcpStream::connect_timeout(&addr, Duration::from_millis(300)).ok()?;
    Some(info.url)
}

pub async fn serve(root: PathBuf, opts: ServeOptions) -> Result<()> {
    if let Some(url) = running_instance(&root) {
        println!("pviz is already running for this project: {url}");
        if opts.open {
            let _ = webbrowser::open(&url);
        }
        return Ok(());
    }

    let listener = bind(opts.port).await?;
    let port = listener.local_addr()?.port();
    let url = format!("http://127.0.0.1:{port}");

    let (tx, _) = broadcast::channel(64);
    let mut loader = Loader::new(root.clone());
    let snapshot = Arc::new(loader.load());
    let state: Shared = Arc::new(AppState {
        loader: Mutex::new(loader),
        snapshot: Mutex::new(snapshot),
        tx,
        own_writes: Mutex::new(HashMap::new()),
        activity: Mutex::new(VecDeque::new()),
        port,
    });

    write_server_file(&root, port, &url);
    spawn_watcher(state.clone(), root.clone())?;

    let app = Router::new()
        .route("/api/project", get(get_project))
        .route("/api/init", post(post_init))
        .route("/api/layout", put(put_layout))
        .route("/api/sketches", put(put_sketches))
        .route("/api/changesets/{id}/review", post(post_review))
        .route("/api/changesets/canvas", post(post_canvas_proposal))
        .route("/api/file", get(get_file))
        .route("/api/symbols", get(get_symbols))
        .route("/api/open", post(post_open))
        .route("/api/ws", get(ws_handler))
        .fallback(static_handler)
        .with_state(state);

    println!("pviz · {}", root.display());
    println!("UI available at {url}  (Ctrl+C to stop)");
    if opts.open {
        let _ = webbrowser::open(&url);
    }

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    let _ = std::fs::remove_file(project::viz_file(&root, project::SERVER_FILE));
    println!("\npviz stopped.");
    Ok(())
}

/// Ctrl+C, or SIGTERM on Unix (e.g. `kill`), so `.server.json` is always cleaned up.
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = term => {},
    }
}

async fn bind(port: Option<u16>) -> Result<tokio::net::TcpListener> {
    if let Some(port) = port {
        return tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port))
            .await
            .with_context(|| format!("port {port} is not available"));
    }
    for p in DEFAULT_PORT..DEFAULT_PORT + 20 {
        if let Ok(l) = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, p)).await {
            return Ok(l);
        }
    }
    Ok(tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?)
}

fn write_server_file(root: &Path, port: u16, url: &str) {
    if !project::viz_dir(root).is_dir() {
        return;
    }
    let info = ServerInfo {
        pid: std::process::id(),
        port,
        url: url.to_string(),
    };
    if let Ok(json) = serde_json::to_vec_pretty(&info) {
        let _ = project::write_atomic(&project::viz_file(root, project::SERVER_FILE), &json);
    }
}

// ---------------------------------------------------------------------------
// watcher
// ---------------------------------------------------------------------------

fn spawn_watcher(state: Shared, root: PathBuf) -> Result<()> {
    let viz = project::viz_dir(&root);
    let changesets_dir = crate::changeset::dir(&root);
    let (ev_tx, mut ev_rx) = mpsc::unbounded_channel::<Vec<PathBuf>>();
    let viz_for_rescan = viz.clone();
    let mut debouncer = new_debouncer(
        Duration::from_millis(150),
        move |res: DebounceEventResult| match res {
            Ok(DebouncedEventBatch::Events(events)) => {
                let _ = ev_tx.send(events.into_iter().map(|e| e.path).collect());
            }
            // Missed events: reload everything.
            Ok(DebouncedEventBatch::Rescan) => {
                let _ = ev_tx.send(vec![viz_for_rescan.clone()]);
            }
            Ok(_) => {}
            Err(e) => tracing::warn!("file watcher error: {e}"),
        },
    )?;

    // Every folder of the repo not ignored by git is watched non recursively (watching the
    // root recursively would also cover target/, node_modules/...). The root itself is
    // among them, so the creation of `.viz/` is noticed too.
    let mut watched: HashSet<PathBuf> = HashSet::new();
    watch_repo_dirs(&mut debouncer, &root, &mut watched);
    let mut viz_watched = false;
    if viz.is_dir() {
        debouncer.watcher().watch(&viz, RecursiveMode::Recursive)?;
        viz_watched = true;
    }

    tokio::spawn(async move {
        // Paths that turned out to be ignored by git: no reload for them anymore.
        let mut ignored: HashSet<String> = HashSet::new();
        let git = root.join(".git");
        while let Some(paths) = ev_rx.recv().await {
            if !viz_watched && viz.is_dir() {
                if debouncer.watcher().watch(&viz, RecursiveMode::Recursive).is_ok() {
                    viz_watched = true;
                }
                write_server_file(&root, state.port, &state.url());
            }

            let mut changed = BTreeSet::new();
            let mut repo_files: Vec<(PathBuf, String)> = Vec::new();
            for path in paths {
                if path == viz {
                    changed.insert("all");
                    continue;
                }
                if !path.starts_with(&viz) {
                    if path.starts_with(&git) || path == root {
                        continue;
                    }
                    if let Ok(rel) = path.strip_prefix(&root) {
                        let rel = rel.to_string_lossy().replace('\\', "/");
                        if !rel.ends_with(".pviz-tmp") && !ignored.contains(&rel) {
                            repo_files.push((path.clone(), rel));
                        }
                    }
                    continue;
                }
                let in_changesets = path.parent() == Some(changesets_dir.as_path())
                    && path.extension().and_then(|e| e.to_str()) == Some("yaml");
                let part = match path.file_name().and_then(|n| n.to_str()) {
                    _ if in_changesets => "changesets",
                    Some(project::CONFIG_FILE) => "config",
                    Some(project::ARCHITECTURE_FILE) => "architecture",
                    Some(project::LAYOUT_FILE) => "layout",
                    Some(project::SKETCHES_FILE) => "sketches",
                    _ => continue,
                };
                if is_own_write(&state, &path) {
                    continue;
                }
                changed.insert(part);
            }

            // Repo files: new folders get watched; created / deleted files and files linked
            // by symbol change the snapshot (orphans, broken links, symbol lines).
            let before = state.snapshot.lock().unwrap().clone();
            let mut events = Vec::new();
            let mut new_dirs = Vec::new();
            for (path, rel) in repo_files {
                if path.is_dir() {
                    if !watched.contains(&path) {
                        new_dirs.push((path, rel));
                    }
                    continue;
                }
                let kind = match (path.exists(), before.index.contains(&rel)) {
                    (true, true) => ActivityKind::Modified,
                    (true, false) => ActivityKind::Created,
                    (false, true) => ActivityKind::Deleted,
                    (false, false) => continue,
                };
                if !matches!(kind, ActivityKind::Modified) || before.symbol_files.contains(&rel) {
                    changed.insert("files");
                }
                events.push((rel, kind));
            }
            if !new_dirs.is_empty() {
                watch_repo_dirs(&mut debouncer, &root, &mut watched);
                for (path, rel) in new_dirs {
                    if watched.contains(&path) {
                        changed.insert("files");
                    } else {
                        ignored.insert(rel); // e.g. target/: ignored by git
                    }
                }
            }

            let snap = if changed.is_empty() {
                before.clone()
            } else {
                state.reload()
            };

            let now = changeset::now();
            let activity: Vec<Activity> = events
                .into_iter()
                .filter_map(|(rel, kind)| {
                    let (components, known) = match kind {
                        ActivityKind::Deleted => (before.components_of(&rel), true),
                        _ => (snap.components_of(&rel), snap.index.contains(&rel)),
                    };
                    if !known {
                        ignored.insert(rel);
                        return None;
                    }
                    Some(Activity { path: rel, kind, components, at: now.clone() })
                })
                .collect();

            if !changed.is_empty() {
                let changed: Vec<&str> = if changed.contains("all") {
                    vec!["all"]
                } else {
                    changed.into_iter().collect()
                };
                tracing::info!("changed: {}", changed.join(", "));
                state.broadcast(&changed, &snap);
            }
            if !activity.is_empty() {
                {
                    let mut log = state.activity.lock().unwrap();
                    for a in &activity {
                        log.push_back(a.clone());
                    }
                    while log.len() > ACTIVITY_HISTORY {
                        log.pop_front();
                    }
                }
                let msg = serde_json::json!({ "type": "activity", "events": activity, "history": false });
                let _ = state.tx.send(msg.to_string());
            }
        }
    });
    Ok(())
}

/// Adds a non-recursive watch on every repo folder not watched yet.
fn watch_repo_dirs<W: notify_debouncer_mini::notify::Watcher>(
    debouncer: &mut notify_debouncer_mini::Debouncer<W>,
    root: &Path,
    watched: &mut HashSet<PathBuf>,
) {
    let mut dirs = project::index_dirs(root);
    if !dirs.iter().any(|d| d == root) {
        dirs.push(root.to_path_buf());
    }
    for dir in dirs {
        if !watched.contains(&dir)
            && debouncer.watcher().watch(&dir, RecursiveMode::NonRecursive).is_ok()
        {
            watched.insert(dir);
        }
    }
}

fn is_own_write(state: &Shared, path: &Path) -> bool {
    let Ok(content) = std::fs::read(path) else {
        return false;
    };
    state.own_writes.lock().unwrap().get(path) == Some(&hash_bytes(&content))
}

// ---------------------------------------------------------------------------
// handlers
// ---------------------------------------------------------------------------

type ApiResult<T> = std::result::Result<T, ApiError>;

struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(serde_json::json!({ "error": self.1 }))).into_response()
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> Self {
        ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}"))
    }
}

fn bad_request(msg: impl Into<String>) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, msg.into())
}

async fn get_project(State(state): State<Shared>) -> Json<Arc<Snapshot>> {
    Json(state.snapshot.lock().unwrap().clone())
}

async fn post_init(State(state): State<Shared>) -> ApiResult<Json<Arc<Snapshot>>> {
    let root = state.root();
    project::init(
        &root,
        &project::InitOptions {
            name: None,
            agents: Vec::new(),
            approval: ApprovalMode::Always,
        },
    )?;
    write_server_file(&root, state.port, &state.url());
    let snap = state.reload();
    state.broadcast(&["all"], &snap);
    Ok(Json(snap))
}

async fn put_layout(
    State(state): State<Shared>,
    Json(layout): Json<Layout>,
) -> ApiResult<StatusCode> {
    let root = state.root();
    let json = serde_json::to_vec_pretty(&layout).map_err(|e| anyhow!(e))?;
    state.write_own(&project::viz_file(&root, project::LAYOUT_FILE), &json)?;
    state.reload();
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct ReviewRequest {
    decision: Decision,
    note: Option<String>,
}

/// Approve or reject a proposal from the UI.
async fn post_review(
    State(state): State<Shared>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(req): Json<ReviewRequest>,
) -> ApiResult<Json<Arc<Snapshot>>> {
    if !id.starts_with("cs-") || id.contains(['/', '\\', '.']) {
        return Err(bad_request("invalid id"));
    }
    let root = state.root();
    let mut cs = changeset::load(&root, &id).map_err(|e| ApiError(StatusCode::NOT_FOUND, format!("{e:#}")))?;
    if !matches!(cs.status, Status::Pending | Status::Draft) {
        return Err(bad_request(format!("{id} is {}: it is not awaiting approval", cs.status.label())));
    }
    cs.status = match req.decision {
        Decision::Approve => Status::Approved,
        Decision::Reject => Status::Rejected,
    };
    cs.review = Some(Review {
        decision: req.decision,
        note: req.note.filter(|n| !n.trim().is_empty()),
        at: Some(changeset::now()),
    });
    cs.updated = cs.review.as_ref().and_then(|r| r.at.clone());
    let yaml = serde_yaml::to_string(&cs).map_err(|e| anyhow!(e))?;
    state.write_own(&changeset::path(&root, &id), yaml.as_bytes())?;
    let snap = state.reload();
    state.broadcast(&["changesets"], &snap);
    Ok(Json(snap))
}

#[derive(Deserialize)]
struct CanvasProposalRequest {
    title: String,
    note: Option<String>,
    operations: Vec<Operation>,
    /// The selected Excalidraw elements, stored as they are.
    elements: serde_json::Value,
}

/// Creates a `draft` changeset from elements drawn on the canvas. The agent refines it
/// (ids, kinds, files) and submits it for approval.
async fn post_canvas_proposal(
    State(state): State<Shared>,
    Json(req): Json<CanvasProposalRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    let root = state.root();
    if !project::viz_dir(&root).is_dir() {
        return Err(bad_request("pviz is not initialized"));
    }
    let title = req.title.trim();
    if title.is_empty() {
        return Err(bad_request("the proposal needs a title"));
    }
    if req.operations.is_empty() {
        return Err(bad_request(
            "nothing to propose: draw boxes with a text inside, or arrows between boxes",
        ));
    }
    // Checked against the diagram as shown (with the open proposals), since the drawing
    // may connect to components that are only proposed.
    let view = state.snapshot.lock().unwrap().view.architecture.clone();
    if let Err(errors) = changeset::apply(&view, &req.operations, "check") {
        return Err(bad_request(format!("invalid proposal: {}", errors.join("; "))));
    }
    let cs = Changeset {
        id: changeset::next_id(&root),
        title: title.to_string(),
        note: req.note.filter(|n| !n.trim().is_empty()),
        origin: Origin::Canvas,
        author: Some("user".into()),
        status: Status::Draft,
        created: Some(changeset::now()),
        updated: None,
        review: None,
        operations: req.operations,
        sketch: Some(req.elements),
    };
    let yaml = serde_yaml::to_string(&cs).map_err(|e| anyhow!(e))?;
    state.write_own(&changeset::path(&root, &cs.id), yaml.as_bytes())?;
    let snap = state.reload();
    state.broadcast(&["changesets"], &snap);
    Ok(Json(serde_json::json!({ "id": cs.id })))
}

async fn put_sketches(
    State(state): State<Shared>,
    Json(sketches): Json<serde_json::Value>,
) -> ApiResult<StatusCode> {
    let root = state.root();
    let json = serde_json::to_vec_pretty(&sketches).map_err(|e| anyhow!(e))?;
    state.write_own(&project::viz_file(&root, project::SKETCHES_FILE), &json)?;
    state.reload();
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct FileQuery {
    path: String,
}

/// Resolves a path relative to the project root, refusing anything outside of it.
fn safe_path(root: &Path, rel: &str) -> ApiResult<PathBuf> {
    let root = root
        .canonicalize()
        .map_err(|e| anyhow!("invalid root: {e}"))?;
    let abs = root
        .join(rel)
        .canonicalize()
        .map_err(|_| ApiError(StatusCode::NOT_FOUND, format!("file not found: {rel}")))?;
    if !abs.starts_with(&root) {
        return Err(bad_request("path outside the project"));
    }
    Ok(abs)
}

const MAX_PREVIEW_BYTES: u64 = 1024 * 1024;

async fn get_file(
    State(state): State<Shared>,
    Query(q): Query<FileQuery>,
) -> ApiResult<Json<serde_json::Value>> {
    let abs = safe_path(&state.root(), &q.path)?;
    let meta = std::fs::metadata(&abs).map_err(|e| anyhow!(e))?;
    if meta.is_dir() {
        return Err(bad_request("it is a folder"));
    }
    if meta.len() > MAX_PREVIEW_BYTES {
        return Ok(Json(serde_json::json!({
            "path": q.path, "content": null, "size": meta.len(),
            "note": "file too large to preview"
        })));
    }
    let bytes = std::fs::read(&abs).map_err(|e| anyhow!(e))?;
    if bytes.contains(&0) {
        return Ok(Json(serde_json::json!({
            "path": q.path, "content": null, "size": meta.len(),
            "note": "binary file"
        })));
    }
    Ok(Json(serde_json::json!({
        "path": q.path,
        "content": String::from_utf8_lossy(&bytes),
        "size": meta.len(),
    })))
}

/// Outline of a source file (functions, classes...), `symbols: null` if not supported.
async fn get_symbols(
    State(state): State<Shared>,
    Query(q): Query<FileQuery>,
) -> ApiResult<Json<serde_json::Value>> {
    let abs = safe_path(&state.root(), &q.path)?;
    let symbols = tokio::task::spawn_blocking(move || crate::symbols::outline(&abs))
        .await
        .map_err(|e| anyhow!(e))?;
    Ok(Json(serde_json::json!({ "path": q.path, "symbols": symbols })))
}

#[derive(Deserialize)]
struct OpenRequest {
    path: String,
    line: Option<u32>,
}

async fn post_open(
    State(state): State<Shared>,
    Json(req): Json<OpenRequest>,
) -> ApiResult<StatusCode> {
    let root = state.root();
    let abs = safe_path(&root, &req.path)?;
    let configured = state
        .snapshot
        .lock()
        .unwrap()
        .config
        .as_ref()
        .and_then(|c| c.ui.editor.clone());
    open_in_editor(configured, &abs, req.line.unwrap_or(1))?;
    Ok(StatusCode::NO_CONTENT)
}

fn in_path(bin: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|dir| dir.join(bin).is_file()))
        .unwrap_or(false)
}

fn open_in_editor(configured: Option<String>, path: &Path, line: u32) -> Result<()> {
    let template = configured
        .or_else(|| std::env::var("PVIZ_EDITOR").ok())
        .or_else(|| in_path("code").then(|| "code -g {path}:{line}".to_string()));

    let mut cmd = match template {
        Some(t) => {
            let path = path.display().to_string();
            let mut parts = t.split_whitespace().map(|p| {
                p.replace("{path}", &path)
                    .replace("{line}", &line.to_string())
            });
            let bin = parts.next().ok_or_else(|| anyhow!("empty editor command"))?;
            let mut c = Command::new(bin);
            c.args(parts);
            c
        }
        None => {
            let opener = if cfg!(target_os = "macos") {
                "open"
            } else {
                "xdg-open"
            };
            let mut c = Command::new(opener);
            c.arg(path);
            c
        }
    };
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("cannot start the editor")?;
    Ok(())
}

async fn ws_handler(ws: WebSocketUpgrade, State(state): State<Shared>) -> Response {
    ws.on_upgrade(move |socket| ws_session(socket, state))
}

async fn ws_session(socket: WebSocket, state: Shared) {
    let (mut sink, mut stream) = socket.split();
    let mut rx = state.tx.subscribe();

    let snap = state.snapshot.lock().unwrap().clone();
    let hello = serde_json::json!({ "type": "project", "changed": ["all"], "project": snap });
    if sink.send(Message::Text(hello.to_string().into())).await.is_err() {
        return;
    }
    let history: Vec<Activity> = state.activity.lock().unwrap().iter().cloned().collect();
    if !history.is_empty() {
        let msg = serde_json::json!({ "type": "activity", "events": history, "history": true });
        if sink.send(Message::Text(msg.to_string().into())).await.is_err() {
            return;
        }
    }

    loop {
        tokio::select! {
            msg = rx.recv() => match msg {
                Ok(text) => {
                    if sink.send(Message::Text(text.into())).await.is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    let snap = state.snapshot.lock().unwrap().clone();
                    let full = serde_json::json!({ "type": "project", "changed": ["all"], "project": snap });
                    if sink.send(Message::Text(full.to_string().into())).await.is_err() {
                        break;
                    }
                }
                Err(_) => break,
            },
            incoming = stream.next() => match incoming {
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                _ => {}
            },
        }
    }
}

// ---------------------------------------------------------------------------
// static frontend
// ---------------------------------------------------------------------------

#[derive(rust_embed::RustEmbed)]
#[folder = "$CARGO_MANIFEST_DIR/frontend/dist"]
struct Assets;

async fn static_handler(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    match Assets::get(path).or_else(|| Assets::get("index.html")) {
        Some(file) => {
            let served = if Assets::get(path).is_some() {
                path
            } else {
                "index.html"
            };
            let mime = mime_guess::from_path(served).first_or_octet_stream();
            ([(header::CONTENT_TYPE, mime.as_ref().to_string())], file.data).into_response()
        }
        None => (
            StatusCode::NOT_FOUND,
            "Frontend not built: run `npm run build` in frontend/ and rebuild pviz.",
        )
            .into_response(),
    }
}
