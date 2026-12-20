# ProjectVisualizer (`pviz`) — Design

> Status: phases 0–4 implemented (phase 4 without direct editing on the canvas, see §8); phase 5 in progress (`pviz-jsonl` runs and charts in the component panel). Last updated: 2026-12-18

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
  URL the UI lives; the instance confirms it with `GET /api/info` (its root), so a stale file
  whose port was reused by another repo's instance is ignored. More repos = more independent
  instances.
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
├── sketches.excalidraw  # user's free drawings / notes (not semantic)
└── ideas/               # user's notes and experimental forks of the architecture (§7, ignored by git)
    └── idea-0001-split-reward/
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
origin: chat              # chat | canvas | idea
idea: idea-0003           # only with origin: idea (§7)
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
- **Left sidebar — Ideas** (§7.3): list of the ideas and the open idea's note.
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
| `list_ideas()` / `get_idea(id)` | the user's ideas: note, fork, the operations it implies and its conflicts with main (§7.4) |
| `create_idea(title, note, operations?)` / `update_idea(id, ...)` | the agent sketches or refines an idea on request: note + fork with the operations applied (§7.4) |
| `implement_idea(id)` | creates the changeset of an idea and returns the branch to work on (§7.4) |
| `list_runs(component?)` / `get_run_summary(id)` | experiment results |

If `wait_for_approval` times out, the agent stops and asks the user to approve in the UI.

**Instruction files**: `pviz init` adds a section (between markers, so it can be updated without
touching the rest) to `AGENTS.md`, read by Codex and Antigravity. For Claude Code, `CLAUDE.md`
imports `@AGENTS.md`. Content: "propose the changeset before changing the code; declare the
files of every component; run `check_consistency` at the end". The trigger for a proposal is a
mechanical gate (creating / deleting / renaming files, new modules, scripts, experiments, entry
points, flags or data flows, even under an existing glob), not the agent's reading of
"structural". The section and `.viz/schemas/` are refreshed to the installed pviz version when
`pviz` / `pviz mcp` start, and on demand with `pviz update`.

**Commit of a completed proposal**: when a changeset goes `in_progress`, pviz stores in it a
`baseline` (files that already have uncommitted changes, with the git hash of their content).
In the UI, a `done` changeset whose `cs-NNNN.yaml` is untracked or modified is "ready to commit";
the commit dialog pre-selects the changed files except those still identical to the baseline,
and the server commits only the selected paths (`git add -A -- <files>`, `git commit -- <files>`,
no push). The commit state is derived from git (a committed `cs-NNNN.yaml`), so committing by hand
works the same; commits made from the dialog are also recorded in the git dir
(`.git/pviz/commits.json`, never committed), so a commit that leaves out the `.viz/` files (e.g. a
repo that does not version `.viz/`) still moves the proposal to the history.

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

### 6.1 Implementation (`src/runs.rs`, `RunsSection.tsx`)

- **Reading**: every metrics file is read incrementally (byte offset of the last complete line,
  kept in a cache in the server): a growing run costs only its new lines, a partial last line
  is left for later, a truncated file is read again from the start. Same-step lines are merged,
  nested objects flattened to `a/b`, `NaN`/`Infinity` become gaps.
- **Columnar series** `{ step, ts, metrics: { key: [value | null] } }`: the shape uPlot wants,
  no conversion in the browser. Metrics are not part of the project snapshot (they can be
  large): `GET /api/runs?component=` (summaries) and `GET /api/runs/{id}/metrics?keys=&max_points=`.
- **Downsampling on the server**: per metric, the rows are split in `max_points / 2` buckets
  and the min and max of each are kept (plus first and last), so spikes survive.
- **Linking**: `experiment` in `meta.json` = component id, or the component's `runs` glob
  matches the run id or its folder (relative to the root). Computed against the diagram as
  shown (with open proposals).
- **Charts**: one uPlot chart per metric, runs overlaid (x = step, joined with `uPlot.join`),
  shared crosshair. At most 8 runs at once, colors from a fixed categorical palette (validated
  for color vision deficiencies in light and dark); a run keeps its color while it is shown.

## 7. Ideas

A space to think about architecture changes *before* deciding what to do: a free note and,
optionally, a **fork** of the current architecture that the user edits by hand without touching
the real one. When an idea is convincing, the user tells the agent "implement idea X" and the
agent implements it in a dedicated branch.

| | Proposal (changeset) | Idea |
|---|---|---|
| Purpose | a precise change to implement | reasoning, experimenting, comparing alternatives |
| Content | a list of `operations` | a markdown note + optionally a full copy of the architecture |
| Written mostly by | the agent | the user (or the agent on request, `create_idea`) |
| Lifecycle | draft → pending → approved → done | draft → implementing (branch) → integrated / abandoned |

**A fork stores the final state, not operations.** The user edits freely, without thinking in
terms of add/remove; the operations are computed only when the idea is implemented, as the
difference between the state at the time of the fork (`base.yaml`) and the fork.

### 7.1 Files (`.viz/ideas/`)

```
.viz/ideas/
└── idea-0003-split-reward/      # idea-NNNN-<slug of the title at creation>
    ├── note.md                  # front matter + free markdown text
    ├── architecture.yaml        # the fork (same schema as .viz/architecture.yaml), optional
    ├── base.yaml                # main architecture when forked (or last updated from main)
    ├── layout.json              # positions / collapsed groups in the fork (copied from main at fork time)
    ├── sketches.excalidraw      # free drawings made while the fork is open
    └── conflicts.yaml           # conflicts of the last "Update from main" still to review
```

```markdown
---
id: idea-0003
title: Split the reward computation
created: 2026-12-17T10:00:00Z
updated: 2026-12-17T11:20:00Z
derived_from: idea-0001      # set by "Duplicate"
branch: idea/split-reward    # set by implement_idea
base_branch: master          # the branch it was created from
base_commit: 3f2c…           # commit the branch started from (tells "merged" from "no commits yet")
changeset: cs-0012           # set by implement_idea / "Promote to proposal"
---
The reward is computed inside the trainer: moving it to its own module would let us
swap reward models without touching the training loop. Open question: ...
```

- **Ignored by git by default**: the first idea creates `.viz/ideas/.gitignore` containing `*`,
  so the folder ignores itself without touching the repo's `.gitignore` (which would otherwise
  be a pending change, blocking `implement_idea`). Ideas are a personal notebook and must stay the same when switching branch:
  if they were tracked, the idea branch would show the committed (possibly stale) version of the
  ideas and the implementation state would end up committed in the wrong branch. The history of
  the change is still versioned, through the changeset (which lives in the branch).
  `ideas: { track: true }` in `config.yaml` skips that `.gitignore` (e.g. to share ideas in a
  team). Caveat for the guide: `git clean -x` deletes untracked ideas.
- The id never changes; renaming the idea only changes `title`, not the folder.

### 7.2 Lifecycle

Only `branch`, `base_branch` and `changeset` are stored; the state is **derived**, so there is
nothing to keep in sync by hand:

| State | Condition |
|---|---|
| **draft** | no `changeset` |
| **integrated** | the changeset is `done` in the current working tree and that is not the idea branch (the branch was merged, even with a squash), or the branch has commits after `base_commit` and is an ancestor of `base_branch` |
| **implementing** | `changeset` set, not integrated, and `branch` exists (or no branch: "Promote to proposal"); also `done` on the idea branch itself (implemented, waiting to be merged) |
| **abandoned** | `branch` set but deleted without being merged, or the changeset is `rejected` |

- While an idea is implementing, its fork is read-only (the note stays editable).
  "Back to draft" (on an abandoned idea) clears `branch` and `changeset`.

### 7.3 UI

**Left sidebar.** A "💡 Ideas" chip at the top left, next to Excalidraw's ☰ menu, symmetric to
"Proposals" at the top right (badge: number of ideas being implemented). The panel starts below
the top bar, so the ☰ menu stays reachable. The right side is unchanged: the ideas panel and the
component panel can be open at the same time (note on the left, details on the right, diagram in
the middle).

- **List**: "New idea" button; ideas grouped as *Drafts*, *Implementing*, *History*
  (integrated / abandoned, collapsed); ideas derived from another one are nested under it.
- **Open idea** ("← All ideas"): editable title, markdown note with edit / preview toggle
  (autosaved with a debounce), state with links to the branch and the changeset, and the actions:
  - **Fork current architecture** (if it has no fork) / **Open on canvas**
  - **Update from main** (only when main changed since the fork, §7.5)
  - **Duplicate** — copies note and fork, sets `derived_from`, state back to draft
  - **Promote to proposal** — creates a `draft` changeset from the idea on the current branch,
    without a branch and without the agent
  - **Copy agent prompt** — `Implement the pviz idea idea-0003 (Split the reward computation).`
  - **Delete**
- The panel can be collapsed to a narrow strip (idea title + button to reopen it).
- **Excalidraw's properties island** (colors, stroke, font: on the left when an element is
  selected or a drawing tool is active) is shifted right by the width of the panel while the
  panel is open (a `pviz-ideas-open` class on the root), so both stay visible while drawing.

**Fork mode.** "Open on canvas" shows the fork instead of the main architecture:

- A banner at the top: *"Editing idea: Split the reward computation — changes don't touch the
  main architecture · Back to main"*.
- The fork is drawn with the diff overlay of §4 for the **user's changes** (`base.yaml` → fork):
  green added, orange modified, faded red removed. The open changesets of main are not shown.
- Positions and collapsed groups come from the idea's `layout.json`; free drawings go to the
  idea's `sketches.excalidraw`.
- **Editing**, in steps:
  1. *v1*: in fork mode the component and group panels on the right become editable (label,
     kind, group, description, files, delete; add / remove edges; add / rename / delete groups).
     Boxes and arrows drawn on the canvas are converted right away with the same logic as the
     canvas proposals (`draftFromSelection`) and applied to the fork; the drawing is consumed.
     The idea panel also has a **YAML** tab to edit the fork directly (validated before saving,
     errors shown inline).
  2. *v2*: direct editing on the canvas (rename with a double click, delete a box or an edge).
- Component ids are not editable (new components get a slug id, as on the canvas): renaming
  means changing the label.

### 7.4 Agent

New MCP tools (§5.1):

- `list_ideas()` — id, title, state, whether it has a fork.
- `get_idea(id)` — note, state, and, if it has a fork, the **operations** (`diff(base, fork)`)
  and the **conflicts** with main (§7.5).
- `implement_idea(id)`:
  1. refuses if the working tree has uncommitted changes (`git status --porcelain`; the ideas
     are ignored by git, so they do not count), if there are conflicts with main, or if the idea
     is already implementing;
  2. creates the branch `idea/<slug>` from the current branch and switches to it (pviz runs git
     itself, so the behavior does not depend on the agent); refuses if the branch already exists;
  3. creates a `draft` changeset with `origin: idea`, `idea: <id>`, the idea's title, the note
     and the operations (none if the idea has no fork: the agent derives them from the note);
  4. writes `branch`, `base_branch` and `changeset` into `note.md`;
  5. returns branch, changeset, note and operations, with the instructions: refine the
     changeset (ids, kinds, **files**), submit it (`update_changeset` → `pending`, then the
     usual approval), implement, `complete_changeset`, commit on the branch; do not merge into
     `base_branch` unless the user asks.
- `create_idea(title, note?, operations?)` — when the user asks the agent to explore or compare
  an alternative *without changing the code*. Creates the idea with the note and, with
  operations (same format as `propose_changeset`, `files` optional), forks main and applies
  them: the user sees it in the Ideas panel and on the canvas in fork mode, with the diff. The
  operations are validated before anything is written, so an invalid request leaves no idea
  behind. `author` in the front matter records the agent (shown as "by claude-code").
- `update_idea(id, title?, note?, operations?)` — refines it: `note` replaces the note (the
  agent reads it first and keeps the user's text), operations are applied on top of the fork
  (forked first if needed), never rewriting it, so the user's manual edits stay. Refused on
  the fork of an idea being implemented or integrated.
- The pviz section of `AGENTS.md` adds: "when the user asks to explore an alternative, use
  `create_idea` / `update_idea`; when they ask to implement an idea, call `implement_idea`".

Since the agent works in the same working tree, the UI follows the implementation live without
changes: the watcher sees `architecture.yaml` and the changeset change, the touched boxes glow.
The UI shows the current branch in the header and highlights the idea it belongs to.

**Diff → operations.** Components by `id`: added → `add_component`, removed →
`remove_component`, changed → `modify_component` with only the changed fields. Edges by
`(from, to)`: added / removed; a changed label = remove + add. Groups by `id`: added / removed;
a renamed group uses the `modify_group` operation (`{ id, set: { label } }`). In
`modify_component` and `modify_group` an empty string removes an optional field (e.g. a
component taken out of its group: `set: { group: "" }`).

### 7.5 When main changes

`base.yaml` is the main architecture as it was when the fork was made. If
`architecture.yaml` changes afterwards, the idea is **behind**: the banner and the panel say
*"Main changed since the fork (N changes) · Update from main"*.

- The operations are always `diff(base, fork)` applied to the *current* main, never
  `diff(main, fork)` (which would revert whatever main changed in the meantime).
- **Update from main** is a three-way merge per element (component, edge, group): changed only
  in main → taken; changed only in the fork → kept; changed in both, differently → **conflict**:
  the fork's version is kept and the element is listed in the panel to be checked ("Keep mine" /
  "Take main's"). At the end `base.yaml` = current main.
- `get_idea` reports the conflicts and `implement_idea` refuses until they are resolved.

### 7.6 Relationship with canvas proposals

Both stay: proposals from the canvas are the quick path for a small change on the main
architecture; ideas are for exploring. They share the drawing → operations conversion
(`CanvasProposal.tsx`), and "Promote to proposal" turns an idea into the same kind of `draft`
changeset. Whether canvas proposals are still needed will be re-evaluated after using ideas.

## 8. Phases

| Phase | Content |
|---|---|
| ✅ **0 — Foundations** | repo structure, `.viz/` formats (with JSON Schema), `pviz init` |
| ✅ **1 — Viewer** | `pviz serve`, watcher + WebSocket, Excalidraw + ELK rendering, `layout.json`, sidebar with files and "open in editor", homepage |
| ✅ **2 — Agent loop** | `pviz mcp`, changesets + visual diff, approval panel, `approval` modes, generation of instructions/MCP config/hooks |
| ✅ **3 — Consistency and canvas** | orphan files, live activity, proposals from the canvas, symbols via tree-sitter |
| ✅ **4 — Ideas** | `.viz/ideas/`, left ideas panel with markdown notes, fork mode with diff and editable panels, YAML tab, update from main (3-way merge), `list_ideas`/`get_idea`/`implement_idea` with a branch per idea, promote to proposal. Later: direct editing on the canvas |
| **5 — Experiments** | ✅ `pviz-jsonl`, charts in the component panel, `list_runs`/`get_run_summary`. Next: live charts (watcher on the run folders + incremental WebSocket messages), run comparison view, W&B adapter (local + API) |
| **6 — Extras** | architecture timeline from git, CSV/TensorBoard adapters, Tauri packaging |

## 9. Decisions taken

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
- **Focus**: the box under the pointer (or whose panel is open) dims what is not connected to
  it, applied to the scene (opacity, stroke width) without a new layout. Above 12 edges
  (`ui.edge_labels: auto`) edge labels are shown only in focus and get no room in the layout;
  hidden labels are taken off their arrows, since Excalidraw cuts the line under a label even
  when it is transparent.
- **Language**: everything (UI, messages, agent prompts, docs) is in English.
- **Ideas, implementation notes**: every edit of a fork (panels, drawings) is sent as
  operations and applied by the server to the fork file, so concurrent edits never overwrite
  each other; the YAML tab replaces the whole fork (validated first). The three-way merge works
  per element and, for elements present on all sides, per field; edges are a set (no conflicts),
  dangling edges are dropped. `.git/HEAD` is watched so the UI follows branch switches.
- **Ideas** (§7): the agent implements an idea in a branch of the **same working tree**
  (one pviz instance per folder: the UI follows the work live), refusing a dirty tree; a git
  worktree may become an option (`ideas.worktree: true`) once the UI has a branch view.
  `.viz/ideas/` is ignored by git so ideas do not change when switching branch; their state is
  derived from branch and changeset. One fork per idea, alternatives via "Duplicate". The ideas
  panel is on the **left**, so it can stay open next to the component panel on the right.

- Name of the tool and the command: **`pviz`**.
- **One instance per repo** (no central multi-project server).
- Priority logger: **Weights & Biases**.
- Visual style: **Excalidraw** (hand-drawn).
- Supported agents: Claude Code, Codex, Antigravity (via MCP + `AGENTS.md`).
- Configurable approval: `always | optional | never`.

- Training runs on a **cluster**, results are downloaded locally → start with the
  **`wandb-local`** adapter (reads the downloaded runs); the **`wandb-api`** adapter comes
  later, to monitor runs still in progress on the cluster live.

## 10. Open questions

- How are results downloaded from the cluster (rsync of the `wandb/` folder, `wandb` CLI, CSV
  export from the website)? This determines the exact format the local adapter must read.
- Ideas: is a "Compare with…" view between two forks (e.g. an idea and its duplicate) worth it?
  Are canvas proposals still needed once ideas exist (§7.6)?
