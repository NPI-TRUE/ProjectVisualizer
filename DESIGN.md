# ProjectVisualizer (`pviz`) — Design

> Status: phases 0–3 implemented (see §7). Last updated: 2026-12-17

## 1. Goal

A local tool, independent of the project and of the agent, that shows a project's
**architecture** live as an Excalidraw-style diagram, together with the **results of the
experiments**, and keeps schema and code in sync.

Principles:

1. **The schema comes before the code.** A change (described in chat or drawn on the canvas)
   first appears in the schema as a *proposal*, then gets implemented.
2. **Project-agnostic.** No assumptions about language, framework or type of experiment
   (GRPO is just the first use case).
3. **Agent-agnostic.** Works with Claude Code, Codex, Antigravity (and any agent that supports
   MCP). Agent-specific integrations are only an optional reinforcement.
4. **Files are the source of truth.** All state lives in `.viz/` inside the repo; it is plain
   text, versionable with git and readable/editable by agents and humans.

## 2. Overall architecture

```
┌──────────────────────────── pviz (single Rust binary) ─────────────────────────────┐
│                                                                                    │
│  pviz serve ──► HTTP (axum) ── embedded frontend (React + Excalidraw)              │
│       │         WebSocket ───► pushes updates to the browser                       │
│       │                                                                            │
│       └──► file watcher (notify) on .viz/, source files, run folders               │
│                                                                                    │
│  pviz mcp   ──► MCP server (stdio) launched by the agent                           │
│  pviz check ──► checks schema ↔ code consistency (CLI, usable from hooks/CI)       │
│  pviz init  ──► creates .viz/ and configures the chosen agents                     │
└────────────────────────────────────────────────────────────────────────────────────┘
                 ▲                                     ▲
                 │ reads/writes                        │ reads/writes
                 ▼                                     ▼
            .viz/*.yaml  ◄──────── source of truth ────────►  agent (via MCP)
```

- `pviz mcp` and `pviz serve` **do not talk to each other directly**: both read/write the files
  in `.viz/` (atomic writes: temporary file + rename). The server's watcher detects the changes
  and updates the UI. This avoids IPC and works even when the UI is not open.
- **One instance per repo**: `pviz serve` is launched in the repo root, picks a free port and
  writes it to `.viz/.server.json` (ignored by git), so that `pviz` and the agent know at which
  URL the UI lives. More repos = more independent instances.
- The frontend is built and embedded in the binary (`rust-embed`): a single executable to install.
- Optional desktop packaging in the future with **Tauri**, without rewriting the frontend.

### Stack

| Part | Technology |
|---|---|
| Backend / CLI | Rust, `axum`, `tokio`, `notify`, `serde_yaml`, `clap`, `rust-embed` |
| Code analysis (symbols) | `tree-sitter` (to resolve `symbol` → lines) |
| Frontend | React + TypeScript + Vite |
| Canvas | `@excalidraw/excalidraw` (MIT) |
| Automatic layout | `elkjs` |
| Charts | `uPlot` (fast with many thousands of points) |

## 3. Files in `.viz/`

```
.viz/
├── config.yaml          # project settings
├── architecture.yaml    # current (implemented) state of the architecture
├── changesets/          # change proposals (pending, approved, done...)
│   ├── cs-0001.yaml
│   └── cs-0002.yaml
├── layout.json          # positions of nodes moved by hand (managed by the UI)
└── sketches.excalidraw  # user's free drawings / notes (not semantic)
```

### 3.1 `config.yaml`

```yaml
project: grpo-experiments
approval: always          # always | optional | never
agents: [claude-code, codex, antigravity]

check:
  ignore:                 # files that must not belong to any component
    - "**/__pycache__/**"
    - "*.lock"
    - ".viz/**"
    - "runs/**"

runs:
  - path: runs/           # folder of the runs
    format: pviz-jsonl    # pviz-jsonl | csv | tensorboard (adapters)
```

- `approval: always` — every changeset must be approved in the UI before it is implemented.
- `approval: optional` — the agent may proceed right away; the proposal stays visible and reviewable.
- `approval: never` — the agent updates schema and code directly (tracking only).

### 3.2 `architecture.yaml`

```yaml
components:
  - id: data_augmentation
    label: Data Augmentation
    kind: module              # free-form: module | dataset | model | experiment | service | ...
    group: data_pipeline      # optional, for visual grouping
    description: Flip, crop and color jitter on the training images
    files:
      - src/data/augment.py
      - src/data/transforms/*.py
      - path: src/train.py
        symbol: build_dataloader
    origin: cs-0003           # changeset that introduced it (traceability)

  - id: grpo_baseline
    label: GRPO baseline
    kind: experiment
    files: [experiments/grpo_baseline.py, configs/grpo_baseline.yaml]
    runs: "runs/grpo_baseline-*"   # links the runs of this experiment
    metrics: [reward/mean, kl, loss, completion_length]

edges:
  - from: data_augmentation
    to: grpo_baseline
    label: train_loader

groups:
  - id: data_pipeline
    label: Data pipeline
```

- `kind` is a free-form string: the visual style per kind is configurable, no type is hard-coded.
- `files` accepts paths, globs, or `{path, symbol}`. Symbols are preferred over line numbers
  (which change); the position is resolved on the fly with tree-sitter.

### 3.3 Changesets (`changesets/cs-NNNN.yaml`)

`architecture.yaml` contains only the **implemented** state. Changes go through a changeset:

```yaml
id: cs-0004
title: Add a separate reward model
origin: chat              # chat | canvas
author: claude-code       # or "user"
status: pending           # draft | pending | approved | in_progress | done | rejected
created: 2026-12-16T18:30:00Z
note: >
  The user wants to separate the reward computation from the training loop.
operations:
  - op: add_component
    component:
      id: reward_model
      label: Reward Model
      kind: model
      files: [src/reward/model.py]
  - op: add_edge
    edge: { from: reward_model, to: grpo_baseline, label: rewards }
  - op: modify_component
    id: grpo_baseline
    set: { description: "Uses the external reward model" }
  - op: remove_edge
    edge: { from: old_reward_fn, to: grpo_baseline }
```

Lifecycle:

```
draft ──► pending ──► approved ──► in_progress ──► done  (merged into architecture.yaml)
              └──────► rejected
```

- With `approval: optional|never` it jumps from `pending` straight to `in_progress`.
- At `done`, the operations are applied to `architecture.yaml`; the changeset stays as history.

### 3.4 `layout.json` and `sketches.excalidraw`

- The automatic layout (ELK) places the nodes. If the user moves a node, its position is saved
  in `layout.json` and kept: ELK only places new nodes.
- `sketches.excalidraw` contains the user's free drawings and notes, overlaid on the diagram.

## 4. Visualization

The semantic diagram is converted into Excalidraw elements (rectangles + bound arrows,
hand-drawn style). Each element carries `customData.pviz` to link it to the model.

Visual diff of open changesets:

| State | Rendering |
|---|---|
| Implemented | solid stroke, normal color |
| Added (proposed) | 🟢 green, dashed |
| Modified (proposed) | 🟠 orange, highlighted border |
| Removed (proposed) | 🔴 red, faded |
| Being implemented | solid stroke / badge |
| Live activity | box lights up when the agent edits one of its files |

### Interface

- **Homepage** in Excalidraw style (`WelcomeScreen` component), for the current repo:
  project name, pending proposals, latest runs, consistency warnings, help/shortcuts.
  If `.viz/` does not exist: an "Initialize project" button.
- **Canvas** in the middle, Excalidraw toolbar on top.
- **Left menu**: projects, export, settings (approval mode, agents).
- **Right sidebar** (when clicking a box): description, linked files (preview + "open in
  editor"), recent commits on those files, charts of the linked runs, changesets touching it.
- **Pending changes panel**: list of changesets with *approve / reject / comment*.
- **Consistency warnings**: orphan files, broken links (badge at the bottom).
- **Experiments view**: metric comparison across selected runs.

### Proposals from the canvas

1. The user draws (boxes, arrows, text) with the Excalidraw tools.
2. Selects the elements → "Create proposal" + a text note.
3. The backend creates a `draft` changeset with `origin: canvas`: boxes with text →
   `add_component`, bound arrows → `add_edge`, plus the note and the original elements.
4. When the user asks the agent to "implement the proposals", the agent reads them via MCP,
   refines them (ids, kinds, files) and moves them forward in the lifecycle.

## 5. Agent integration

### 5.1 Universal layer (all agents)

**MCP server** (`pviz mcp`, stdio). Tools:

| Tool | Purpose |
|---|---|
| `get_architecture` | current schema + open changesets |
| `get_component(id)` | details, files, linked runs |
| `find_components_for_file(path)` | which box a file belongs to |
| `propose_changeset(title, note, operations)` | creates a `pending` changeset |
| `list_changesets(status?)` / `get_changeset(id)` | read proposals (including those from the canvas) |
| `update_changeset(id, operations?, status?)` | refine or advance a proposal |
| `wait_for_approval(id, timeout)` | blocks until the user approves/rejects (with timeout) |
| `complete_changeset(id)` | `done` + merge into `architecture.yaml` |
| `check_consistency()` | orphan files, broken links (files and symbols), changesets left `in_progress` |
| `list_runs(component?)` / `get_run_summary(id)` | experiment results |

If `wait_for_approval` times out, the agent stops and asks the user to approve in the UI.

**Instruction files**: `pviz init` adds a section (between markers, so it can be updated without
touching the rest) to `AGENTS.md`, read by Codex and Antigravity. For Claude Code, `CLAUDE.md`
imports `@AGENTS.md`. Content: "propose the changeset before changing the code; declare the
files of every component; run `check_consistency` at the end".

**`pviz check`**: a CLI that exits with an error when there are inconsistencies. Usable by any
agent, from pre-commit or from CI.

**Server watcher**: sees file changes regardless of which agent makes them → live activity and
consistency warnings always up to date in the UI.

### 5.2 Agent-specific reinforcements (optional)

- **Claude Code**: hooks in `.claude/settings.json`
  - `PostToolUse` on `Edit|Write` → `pviz check --file <path>` (flags orphan files right away)
  - `Stop` → `pviz check` (prevents finishing the work with an inconsistent schema)
- **Codex / Antigravity**: MCP configuration generated by `pviz init`/`pviz setup`; reinforced
  through instructions + `pviz check` (and equivalent hooks if/when available).

`pviz init --agents claude-code,codex,antigravity` generates all of the above for the chosen agents.

## 6. Experiment results

Independent of the type of experiment: a simple native format + adapters.

**Native format `pviz-jsonl`**:

```
runs/<run_id>/
├── meta.json        # { "experiment": "grpo_baseline", "started": "...", "config": {...}, "status": "running" }
└── metrics.jsonl    # one line per step: {"step": 120, "ts": 1734370000, "reward/mean": 0.42, "kl": 0.013}
```

- Easy to write from any language (append a JSON line); optionally a small Python helper.
- The watcher streams the new lines → live charts during training.

**W&B adapter (priority)** — two modes, configurable in `config.yaml`:

1. **Local** (`format: wandb-local`): reads the `wandb/run-*/` folder that W&B always writes on
   the machine where training runs (even in online mode).
   - `files/config.yaml`, `files/wandb-summary.json`, `files/wandb-metadata.json` → config and final metrics
   - `run-<id>.wandb` (binary log of protobuf records) → full metric history, streamed while the
     file grows → live charts
2. **Remote** (`format: wandb-api`): queries the W&B API (entity/project + API key from the
   `WANDB_API_KEY` environment variable). Needed when training runs on another machine (e.g. a
   GPU cluster) and the `wandb/` folder is not available locally. Periodic polling for running
   runs.

```yaml
runs:
  - format: wandb-local
    path: wandb/
  - format: wandb-api
    entity: my-team
    project: grpo
    poll_seconds: 30
```

Runs are linked to components through `runs:` (glob on the W&B name/group/tag) or the
`config.pviz_experiment` field if set in `wandb.init(config=...)`.

**Other adapters** (later phases): CSV, TensorBoard, MLflow.

## 7. Phases

| Phase | Content |
|---|---|
| ✅ **0 — Foundations** | repo structure, `.viz/` formats (with JSON Schema), `pviz init` |
| ✅ **1 — Viewer** | `pviz serve`, watcher + WebSocket, Excalidraw + ELK rendering, `layout.json`, sidebar with files and "open in editor", homepage |
| ✅ **2 — Agent loop** | `pviz mcp`, changesets + visual diff, approval panel, `approval` modes, generation of instructions/MCP config/hooks |
| ✅ **3 — Consistency and canvas** | orphan files, live activity, proposals from the canvas, symbols via tree-sitter |
| **4 — Experiments** | W&B adapter (local + API), live charts, run comparison, `pviz-jsonl` |
| **5 — Extras** | architecture timeline from git, CSV/TensorBoard adapters, Tauri packaging |

## 8. Decisions taken

- MCP server implemented by hand (JSON-RPC 2.0 over stdio, protocols 2024-11-05 → 2025-06-18),
  with no external dependencies. Writes go through the files: the UI sees them via the watcher.
- In `always` mode the agent can neither move a proposal to `in_progress` nor complete it
  before approval; only the user (from the UI) can approve or reject.
- **Initialization from the agent**: `pviz setup` registers the MCP server at user level; in
  each repo the user says "initialize pviz" and the agent calls `init_project` (idempotent,
  refuses folders that are not git repos) and then `set_architecture` (only if the architecture
  is empty). In repos that are not initialized, the tools reply that they should be ignored.
  The project root is, in order: `--root`, the MCP *roots* sent by the client, the current folder.
- `pviz check` checks errors, broken links (files and symbols), orphan files and proposals left
  `in_progress`. `--hook` reads the Claude Code event: `PostToolUse` checks only the edited file
  (exit 2 if it is an orphan), `Stop` the whole project.
- **Orphan files**: only *source* files (by extension) not ignored by git must belong to a
  component; docs/configs/data only if listed in `check.include`; `check.ignore` excludes
  (gitignore-like patterns). Files of components in open proposals are not orphans. Above 10
  orphans, warnings are grouped by folder.
- **Live activity**: the server watches every folder not ignored by git non-recursively (a
  recursive watch on the root would include `target/`, `node_modules/`...), adding new folders
  as they appear. Changes are sent as `activity` WebSocket messages (with a backlog for new
  clients); the snapshot is reloaded only when files are created/deleted or a file linked by
  symbol changes.
- **Symbols**: tree-sitter grammars for Rust, Python, JS/TS(X) and Go, compiled into the
  binary. A symbol is `name`, `Parent.name` or `Parent::name`; a symbol not found in a
  supported file is a broken link.
- **Canvas proposals**: the conversion of the drawing into operations happens in the frontend
  (which knows Excalidraw bindings); the server validates them against the diagram as shown
  (including open proposals) and stores a `draft` changeset with the original elements in
  `sketch` (omitted from `get_changeset` for the agent).
- **Edge routing**: ELK's orthogonal routes are used as long as they are valid. Edges with an
  end moved by hand (or whose ELK route crosses a moved box) are routed by `routing.ts`: A* on
  a sparse grid around the boxes, with costs for length, bends, running along edges already
  drawn and reusing a port; ports are spread along the box sides.
- **Collapsible groups**: a collapsed group (`collapsed` in `layout.json`, UI state like the
  positions) is laid out as a single node; edges are redirected to it, internal ones dropped and
  parallel ones merged. Selecting a hidden component (from a panel or a proposal) expands it.
- **Readability**: agents are asked for short labels (details go in `description`) and an
  overview of 5–20 components; the layout reserves room for edge labels, picks the orientation
  that fits the window, and `ui.spacing` scales all distances.
- **Language**: everything (UI, messages, agent prompts, docs) is in English.

- Name of the tool and the command: **`pviz`**.
- **One instance per repo** (no central multi-project server).
- Priority logger: **Weights & Biases**.
- Visual style: **Excalidraw** (hand-drawn).
- Supported agents: Claude Code, Codex, Antigravity (via MCP + `AGENTS.md`).
- Configurable approval: `always | optional | never`.

- Training runs on a **cluster**, results are downloaded locally → start with the
  **`wandb-local`** adapter (reads the downloaded runs); the **`wandb-api`** adapter comes
  later, to monitor runs still in progress on the cluster live.

## 9. Open questions

- How are results downloaded from the cluster (rsync of the `wandb/` folder, `wandb` CLI, CSV
  export from the website)? This determines the exact format the local adapter must read.
