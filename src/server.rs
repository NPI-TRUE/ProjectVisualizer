//! `pviz serve`: HTTP + WebSocket server for the UI, with a file watcher on `.viz/` and on
//! the repo (live activity: which components the agent is touching).

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs};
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
use crate::ideas;
use crate::model::{ApprovalMode, Architecture, Layout};
use crate::project::{self, Loader, Snapshot};
use crate::runs;

pub struct ServeOptions {
    pub port: Option<u16>,
    pub open: bool,
    /// Interface to listen on (IP address or host name); 127.0.0.1 if missing.
    pub host: Option<String>,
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
    /// Metric files of the runs read so far (re-read incrementally).
    runs: Arc<Mutex<runs::Cache>>,
    port: u16,
    /// Address that reaches this server from the local machine (see `local_ip`).
    local: IpAddr,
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
        url_of(self.local, self.port)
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
    /// Address to reach the server from this machine (127.0.0.1 if missing, older versions).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    host: Option<IpAddr>,
}

/// The IP address to listen on, from `--host` (an address, `localhost` or a host name).
fn listen_ip(host: Option<&str>) -> Result<IpAddr> {
    let Some(host) = host.map(str::trim).filter(|h| !h.is_empty()) else {
        return Ok(IpAddr::V4(Ipv4Addr::LOCALHOST));
    };
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = bare.parse::<IpAddr>() {
        return Ok(ip);
    }
    (host, 0)
        .to_socket_addrs()
        .with_context(|| format!("cannot resolve host '{host}'"))?
        .next()
        .map(|a| a.ip())
        .ok_or_else(|| anyhow!("cannot resolve host '{host}'"))
}

/// The address that reaches a server listening on `ip` from this machine: the loopback of
/// the same family for the wildcard addresses (0.0.0.0, ::), `ip` itself otherwise.
fn local_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(v4) if v4.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(v6) if v6.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
        ip => ip,
    }
}

fn url_of(ip: IpAddr, port: u16) -> String {
    match ip {
        IpAddr::V4(v4) => format!("http://{v4}:{port}"),
        IpAddr::V6(v6) => format!("http://[{v6}]:{port}"),
    }
}

/// Returns the URL of an already running instance for this root, if any.
///
/// `.server.json` can be stale (e.g. the server was killed) and its port reused by the pviz
/// of another project: the instance listening there must confirm it serves this root.
pub fn running_instance(root: &Path) -> Option<String> {
    let text = std::fs::read_to_string(project::viz_file(root, project::SERVER_FILE)).ok()?;
    let info: ServerInfo = serde_json::from_str(&text).ok()?;
    let host = info.host.unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
    let served = served_root(SocketAddr::new(host, info.port))?;
    let same = |a: &Path, b: &Path| match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    };
    same(&served, root).then_some(info.url)
}

/// Asks the pviz listening on `addr` which project it serves (`GET /api/info`).
fn served_root(addr: SocketAddr) -> Option<PathBuf> {
    use std::io::{Read, Write};
    let timeout = Duration::from_millis(500);
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(300)).ok()?;
    stream.set_read_timeout(Some(timeout)).ok()?;
    stream.set_write_timeout(Some(timeout)).ok()?;
    stream
        .write_all(b"GET /api/info HTTP/1.0\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
        .ok()?;
    let mut response = Vec::new();
    stream.take(64 * 1024).read_to_end(&mut response).ok()?;
    let response = String::from_utf8(response).ok()?;
    let (head, body) = response.split_once("\r\n\r\n")?;
    if !head.starts_with("HTTP/1.1 200") && !head.starts_with("HTTP/1.0 200") {
        return None;
    }
    let info: InstanceInfo = serde_json::from_str(body).ok()?;
    Some(info.root)
}

/// Identity of a running server, returned by `GET /api/info`.
#[derive(Serialize, Deserialize)]
struct InstanceInfo {
    root: PathBuf,
    pid: u32,
}

pub async fn serve(root: PathBuf, opts: ServeOptions) -> Result<()> {
    if let Some(url) = running_instance(&root) {
        println!("pviz is already running for this project: {url}");
        if opts.open {
            let _ = webbrowser::open(&url);
        }
        return Ok(());
    }

    // Keep agent instructions and schemas in step with this pviz version.
    match crate::agents::sync(&root, false) {
        Ok(changed) => {
            for l in changed {
                println!("updated {l}");
            }
        }
        Err(e) => eprintln!("pviz: could not refresh the agent instructions: {e:#}"),
    }

    let ip = listen_ip(opts.host.as_deref())?;
    let listener = bind(ip, opts.port).await?;
    let port = listener.local_addr()?.port();
    let local = local_ip(ip);
    let url = url_of(local, port);

    let (tx, _) = broadcast::channel(64);
    let mut loader = Loader::new(root.clone());
    let snapshot = Arc::new(loader.load());
    let state: Shared = Arc::new(AppState {
        loader: Mutex::new(loader),
        snapshot: Mutex::new(snapshot),
        tx,
        own_writes: Mutex::new(HashMap::new()),
        activity: Mutex::new(VecDeque::new()),
        runs: Arc::new(Mutex::new(runs::Cache::default())),
        port,
        local,
    });

    write_server_file(&root, port, &url, local);
    spawn_watcher(state.clone(), root.clone())?;

    let app = Router::new()
        .route("/api/info", get(get_info))
        .route("/api/project", get(get_project))
        .route("/api/init", post(post_init))
        .route("/api/layout", put(put_layout))
        .route("/api/sketches", put(put_sketches))
        .route("/api/changesets/{id}/review", post(post_review))
        .route("/api/changesets/canvas", post(post_canvas_proposal))
        .route("/api/changesets/{id}/commit", get(get_commit_plan).post(post_commit))
        .route("/api/ideas", post(post_idea))
        .route("/api/ideas/{id}", put(put_idea).delete(delete_idea))
        .route("/api/ideas/{id}/architecture", put(put_idea_architecture))
        .route("/api/ideas/{id}/operations", post(post_idea_operations))
        .route("/api/ideas/{id}/layout", put(put_idea_layout))
        .route("/api/ideas/{id}/sketches", put(put_idea_sketches))
        .route("/api/ideas/{id}/action", post(post_idea_action))
        .route("/api/runs", get(get_runs))
        .route("/api/runs/{id}/metrics", get(get_run_metrics))
        .route("/api/file", get(get_file))
        .route("/api/symbols", get(get_symbols))
        .route("/api/open", post(post_open))
        .route("/api/ws", get(ws_handler))
        .fallback(static_handler)
        .with_state(state);

    println!("pviz · {}", root.display());
    println!("UI available at {url}  (Ctrl+C to stop)");
    if ip.is_unspecified() {
        println!("Listening on all interfaces: from other devices use http://<this machine's address>:{port}");
    }
    if !ip.is_loopback() {
        eprintln!(
            "warning: pviz is reachable from the network ({ip}). The API has no authentication: \
             anyone who can reach this address can read the repo's files, change .viz/, \
             commit and open files in your editor. Use it only on networks you trust."
        );
    }
    if opts.open {
        let _ = webbrowser::open(&url);
    }

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    remove_server_file(&root);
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

async fn bind(ip: IpAddr, port: Option<u16>) -> Result<tokio::net::TcpListener> {
    if let Some(port) = port {
        return tokio::net::TcpListener::bind((ip, port))
            .await
            .with_context(|| format!("{} is not available", SocketAddr::new(ip, port)));
    }
    for p in DEFAULT_PORT..DEFAULT_PORT + 20 {
        if let Ok(l) = tokio::net::TcpListener::bind((ip, p)).await {
            return Ok(l);
        }
    }
    tokio::net::TcpListener::bind((ip, 0))
        .await
        .with_context(|| format!("cannot listen on {ip}"))
}

fn write_server_file(root: &Path, port: u16, url: &str, host: IpAddr) {
    if !project::viz_dir(root).is_dir() {
        return;
    }
    let info = ServerInfo {
        pid: std::process::id(),
        port,
        url: url.to_string(),
        // Older pviz versions read only the port: leave the default out of the file.
        host: (host != IpAddr::V4(Ipv4Addr::LOCALHOST)).then_some(host),
    };
    if let Ok(json) = serde_json::to_vec_pretty(&info) {
        let _ = project::write_atomic(&project::viz_file(root, project::SERVER_FILE), &json);
    }
}

/// Removes `.server.json`, unless another instance has rewritten it in the meantime.
fn remove_server_file(root: &Path) {
    let path = project::viz_file(root, project::SERVER_FILE);
    let ours = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str::<ServerInfo>(&t).ok())
        .is_some_and(|i| i.pid == std::process::id());
    if ours {
        let _ = std::fs::remove_file(path);
    }
}

// ---------------------------------------------------------------------------
// watcher
// ---------------------------------------------------------------------------

fn spawn_watcher(state: Shared, root: PathBuf) -> Result<()> {
    let viz = project::viz_dir(&root);
    let changesets_dir = crate::changeset::dir(&root);
    let ideas_dir = ideas::dir(&root);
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
    // `.git/HEAD` changes when the branch is switched (e.g. by implement_idea).
    let git_dir = root.join(".git");
    if git_dir.is_dir() {
        let _ = debouncer.watcher().watch(&git_dir, RecursiveMode::NonRecursive);
    }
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
                write_server_file(&root, state.port, &state.url(), state.local);
            }

            let mut changed = BTreeSet::new();
            let mut repo_files: Vec<(PathBuf, String)> = Vec::new();
            for path in paths {
                if path == viz {
                    changed.insert("all");
                    continue;
                }
                // HEAD: branch switched; COMMIT_EDITMSG: a new commit (commit state of proposals).
                if path == git.join("HEAD") || path == git.join("COMMIT_EDITMSG") {
                    changed.insert("git");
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
                let in_ideas = path.starts_with(&ideas_dir)
                    && !path.to_string_lossy().ends_with(".pviz-tmp");
                let part = match path.file_name().and_then(|n| n.to_str()) {
                    _ if in_changesets => "changesets",
                    _ if in_ideas => "ideas",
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

async fn get_info(State(state): State<Shared>) -> Json<InstanceInfo> {
    Json(InstanceInfo {
        root: state.root(),
        pid: std::process::id(),
    })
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
    write_server_file(&root, state.port, &state.url(), state.local);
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
    let root = state.root();
    let mut cs = load_changeset(&root, &id)?;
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

fn load_changeset(root: &Path, id: &str) -> ApiResult<Changeset> {
    if !id.starts_with("cs-") || id.contains(['/', '\\', '.']) {
        return Err(bad_request("invalid id"));
    }
    changeset::load(root, id).map_err(|e| ApiError(StatusCode::NOT_FOUND, format!("{e:#}")))
}

/// Proposed message and files for committing a completed changeset.
async fn get_commit_plan(
    State(state): State<Shared>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> ApiResult<Json<changeset::CommitPlan>> {
    let root = state.root();
    let cs = load_changeset(&root, &id)?;
    let plan = tokio::task::spawn_blocking(move || changeset::commit_plan(&root, &cs))
        .await
        .map_err(|e| anyhow!(e))?
        .map_err(|e| bad_request(format!("{e:#}")))?;
    Ok(Json(plan))
}

#[derive(Deserialize)]
struct CommitRequest {
    message: String,
    files: Vec<String>,
}

/// Commits the selected files of a completed changeset (no push).
async fn post_commit(
    State(state): State<Shared>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(req): Json<CommitRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    let root = state.root();
    let cs = load_changeset(&root, &id)?;
    let sha = tokio::task::spawn_blocking(move || changeset::commit(&root, &cs, &req.message, &req.files))
        .await
        .map_err(|e| anyhow!(e))?
        .map_err(|e| bad_request(format!("{e:#}")))?;
    let snap = state.reload();
    state.broadcast(&["git"], &snap);
    Ok(Json(serde_json::json!({ "sha": sha })))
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
        idea: None,
        baseline: None,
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

// ---------------------------------------------------------------------------
// ideas
// ---------------------------------------------------------------------------

fn idea_track(state: &Shared) -> bool {
    state.snapshot.lock().unwrap().config.as_ref().is_some_and(|c| c.ideas.track)
}

fn find_idea(state: &Shared, id: &str) -> ApiResult<ideas::Idea> {
    ideas::find(&state.root(), id).map_err(|e| ApiError(StatusCode::NOT_FOUND, format!("{e:#}")))
}

/// Refuses edits of the fork of an idea being implemented or already integrated.
fn ensure_editable(state: &Shared, id: &str) -> ApiResult<()> {
    let snap = state.snapshot.lock().unwrap().clone();
    if let Some(v) = snap.ideas.iter().find(|i| i.meta.id == id)
        && v.state.locked()
    {
        return Err(bad_request(format!(
            "{id} is {}: its fork can no longer be edited (duplicate it to keep experimenting)",
            v.state.label()
        )));
    }
    Ok(())
}

fn ideas_changed(state: &Shared) -> Arc<Snapshot> {
    let snap = state.reload();
    state.broadcast(&["ideas"], &snap);
    snap
}

#[derive(Deserialize)]
struct NewIdeaRequest {
    title: String,
}

async fn post_idea(
    State(state): State<Shared>,
    Json(req): Json<NewIdeaRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    let root = state.root();
    if !project::viz_dir(&root).is_dir() {
        return Err(bad_request("pviz is not initialized"));
    }
    let idea = ideas::create(&root, &req.title, idea_track(&state), &|p, b| state.write_own(p, b))
        .map_err(|e| bad_request(format!("{e:#}")))?;
    ideas_changed(&state);
    Ok(Json(serde_json::json!({ "id": idea.meta.id })))
}

#[derive(Deserialize)]
struct IdeaUpdate {
    title: Option<String>,
    note: Option<String>,
}

async fn put_idea(
    State(state): State<Shared>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(req): Json<IdeaUpdate>,
) -> ApiResult<StatusCode> {
    let mut idea = find_idea(&state, &id)?;
    ideas::update_note(&mut idea, req.title, req.note, &|p, b| state.write_own(p, b))
        .map_err(|e| bad_request(format!("{e:#}")))?;
    ideas_changed(&state);
    Ok(StatusCode::NO_CONTENT)
}

async fn delete_idea(
    State(state): State<Shared>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> ApiResult<StatusCode> {
    let idea = find_idea(&state, &id)?;
    ideas::delete(&idea)?;
    ideas_changed(&state);
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct ForkRequest {
    /// The whole fork (from the panels)...
    architecture: Option<Architecture>,
    /// ...or its YAML text (from the YAML tab).
    yaml: Option<String>,
}

async fn put_idea_architecture(
    State(state): State<Shared>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(req): Json<ForkRequest>,
) -> ApiResult<StatusCode> {
    ensure_editable(&state, &id)?;
    let idea = find_idea(&state, &id)?;
    let arch = match (req.architecture, req.yaml) {
        (Some(a), _) => a,
        (None, Some(y)) => serde_yaml::from_str(&y).map_err(|e| bad_request(format!("invalid YAML: {e}")))?,
        (None, None) => return Err(bad_request("nothing to save")),
    };
    ideas::set_fork(&idea, &arch, &|p, b| state.write_own(p, b)).map_err(|e| bad_request(format!("{e:#}")))?;
    ideas_changed(&state);
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct OperationsRequest {
    operations: Vec<Operation>,
}

/// Applies operations to the fork (drawings converted on the canvas).
async fn post_idea_operations(
    State(state): State<Shared>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(req): Json<OperationsRequest>,
) -> ApiResult<StatusCode> {
    ensure_editable(&state, &id)?;
    let idea = find_idea(&state, &id)?;
    ideas::apply_to_fork(&idea, &req.operations, &|p, b| state.write_own(p, b))
        .map_err(|e| bad_request(format!("{e:#}")))?;
    ideas_changed(&state);
    Ok(StatusCode::NO_CONTENT)
}

async fn put_idea_layout(
    State(state): State<Shared>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(layout): Json<Layout>,
) -> ApiResult<StatusCode> {
    let idea = find_idea(&state, &id)?;
    let json = serde_json::to_vec_pretty(&layout).map_err(|e| anyhow!(e))?;
    state.write_own(&ideas::layout_path(&idea), &json)?;
    state.reload();
    Ok(StatusCode::NO_CONTENT)
}

async fn put_idea_sketches(
    State(state): State<Shared>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(sketches): Json<serde_json::Value>,
) -> ApiResult<StatusCode> {
    let idea = find_idea(&state, &id)?;
    let json = serde_json::to_vec_pretty(&sketches).map_err(|e| anyhow!(e))?;
    state.write_own(&ideas::sketches_path(&idea), &json)?;
    state.reload();
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum IdeaAction {
    Fork,
    DropFork,
    UpdateFromMain,
    Resolve,
    Duplicate,
    Promote,
    BackToDraft,
}

#[derive(Deserialize)]
struct IdeaActionRequest {
    action: IdeaAction,
    /// `resolve`: index of the conflict and whether to take main's version.
    index: Option<usize>,
    #[serde(default)]
    take_theirs: bool,
}

async fn post_idea_action(
    State(state): State<Shared>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(req): Json<IdeaActionRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    let root = state.root();
    let mut idea = find_idea(&state, &id)?;
    let w = |p: &Path, b: &[u8]| state.write_own(p, b);
    let bad = |e: anyhow::Error| bad_request(format!("{e:#}"));
    let result = match req.action {
        IdeaAction::Fork => {
            ideas::fork(&root, &idea, &w).map_err(bad)?;
            serde_json::json!({})
        }
        IdeaAction::DropFork => {
            ensure_editable(&state, &id)?;
            ideas::drop_fork(&idea).map_err(bad)?;
            serde_json::json!({})
        }
        IdeaAction::UpdateFromMain => {
            ensure_editable(&state, &id)?;
            let conflicts = ideas::update_from_main(&root, &idea, &w).map_err(bad)?;
            serde_json::json!({ "conflicts": conflicts.len() })
        }
        IdeaAction::Resolve => {
            ensure_editable(&state, &id)?;
            let index = req.index.ok_or_else(|| bad_request("missing index"))?;
            ideas::resolve(&idea, index, req.take_theirs, &w).map_err(bad)?;
            serde_json::json!({})
        }
        IdeaAction::Duplicate => {
            let copy = ideas::duplicate(&root, &idea, idea_track(&state), &w).map_err(bad)?;
            serde_json::json!({ "id": copy.meta.id })
        }
        IdeaAction::Promote => {
            let cs = ideas::promote(&root, &mut idea, &w).map_err(bad)?;
            let snap = state.reload();
            state.broadcast(&["ideas", "changesets"], &snap);
            return Ok(Json(serde_json::json!({ "changeset": cs.id })));
        }
        IdeaAction::BackToDraft => {
            ideas::back_to_draft(&mut idea, &w).map_err(bad)?;
            serde_json::json!({})
        }
    };
    ideas_changed(&state);
    Ok(Json(result))
}

#[derive(Deserialize)]
struct FileQuery {
    path: String,
}

// ---------------------------------------------------------------------------
// runs
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct RunsQuery {
    /// Only the runs linked to this component.
    component: Option<String>,
}

/// Runs of the configured sources with their summaries.
async fn get_runs(
    State(state): State<Shared>,
    Query(q): Query<RunsQuery>,
) -> ApiResult<Json<serde_json::Value>> {
    let snap = state.snapshot.lock().unwrap().clone();
    let cache = state.runs.clone();
    let root = state.root();
    let mut list = tokio::task::spawn_blocking(move || {
        runs::discover(&root, snap.config.as_ref(), &snap.view.architecture, &mut cache.lock().unwrap())
    })
    .await
    .map_err(|e| anyhow!(e))?;
    if let Some(c) = &q.component {
        list.runs.retain(|r| r.components.contains(c));
    }
    Ok(Json(serde_json::json!({ "runs": list.runs, "warnings": list.warnings })))
}

#[derive(Deserialize)]
struct MetricsQuery {
    /// Comma separated metric keys (default: all).
    keys: Option<String>,
    /// Maximum points per metric (default 2000).
    max_points: Option<usize>,
}

/// Metric history of a run, as columns, downsampled on the server.
async fn get_run_metrics(
    State(state): State<Shared>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Query(q): Query<MetricsQuery>,
) -> ApiResult<Json<serde_json::Value>> {
    let snap = state.snapshot.lock().unwrap().clone();
    let cache = state.runs.clone();
    let root = state.root();
    let keys: Vec<String> = q
        .keys
        .as_deref()
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(str::to_string)
        .collect();
    let max_points = q.max_points.unwrap_or(runs::DEFAULT_MAX_POINTS);
    let found = tokio::task::spawn_blocking(move || {
        let mut cache = cache.lock().unwrap();
        runs::series(&root, snap.config.as_ref(), &snap.view.architecture, &mut cache, &id)
            .map(|(run, series)| (run, runs::downsample(&series, &keys, max_points)))
    })
    .await
    .map_err(|e| anyhow!(e))?;
    let (run, series) = found.ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "run not found".into()))?;
    Ok(Json(serde_json::json!({ "run": run, "series": series })))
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
