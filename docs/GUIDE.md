# pviz

Shows a project's architecture live as an Excalidraw-style diagram and keeps it in sync with
the code. Built to work alongside an agent (Claude Code, Codex, Antigravity): the agent updates
the schema, you watch it change live.

The full design is in [DESIGN.md](../DESIGN.md).

## Installation

Requires Rust (≥ 1.85) and Node.js (≥ 20).

```sh
cargo install --path .
```

The frontend is built automatically (`build.rs`) and embedded in the binary: `pviz` is a
single executable with no other runtime dependencies.

## Usage

**Once per machine**, after installing:

```sh
pviz setup    # registers the pviz MCP server in Claude Code, Codex and Antigravity (those installed)
```

Then, in any repo, just tell the agent **"initialize pviz"**: it creates `.viz/` (only if it
does not exist yet), sets up its instructions, opens the UI in the browser and explores the repo
to write the first version of the architecture, which you see appear live.

Alternatively, from the terminal:

```sh
cd ~/projects/my-repo
pviz init --agents claude-code,codex   # creates .viz/ and the project config for the agents
pviz                                   # starts the UI and opens the browser
```

| Command | What it does |
|---|---|
| `pviz` / `pviz serve` | Starts the UI for the current repo (port 4747 or the first free one). Options: `--port`, `--no-open`, `--root`, `--host` (see below) |
| `pviz init` | Creates `.viz/` and configures the agents. Options: `--name`, `--agents claude-code,codex,antigravity`, `--approval always\|optional\|never`. Safe to re-run: it only updates pviz's own parts |
| `pviz update` | After installing a new pviz version: refreshes what pviz generated in the repo (pviz section of `AGENTS.md` / `CLAUDE.md`, Claude Code hooks, `.viz/schemas/`) for the agents listed in `config.yaml`, and prints what changed |
| `pviz setup` | Registers pviz with the agents at user level (`--agents` to choose them). If `sbx` is installed, also creates the sandbox kit (see below) |
| `pviz sandbox` / `pviz sx` | Opens Claude Code in the project's Docker sandbox, creating it the first time. Option: `--root` (see below) |
| `pviz mcp` | MCP server over stdio: the agent launches it, not you |
| `pviz check` | Checks the schema's consistency (errors, broken links to files or symbols, orphan files, proposals left in progress). `--file PATH` checks a single file; `--hook` for the Claude Code hooks (`Stop`: whole project, `PostToolUse`: the edited file) |
| `pviz schema [--out DIR]` | JSON Schemas of the `.viz/` files |

`pviz` finds the root by walking up from the current folder to `.viz/` or `.git`.
If an instance is already running for that repo, it opens that one instead of starting another.
Several projects can be open at the same time: each instance takes its own port (4747, 4748,
...) and the browser tab title (`pviz · <project>`) tells them apart. The running instance is
recognized by asking it which project it serves (`GET /api/info`), so a stale `.server.json`
left by a killed instance never redirects you to another project's UI.

By default pviz listens only on `127.0.0.1`. To open the UI from another device (a phone or a
tablet on the same network) choose the interface with `--host`: `pviz --host 0.0.0.0` (all
interfaces) or `pviz --host 192.168.1.10` (one address), then browse to
`http://<this machine's address>:<port>`. The UI adapts to small screens. The API has **no
authentication**: whoever reaches that address can read the repo's files, change `.viz/`,
commit and open files in your editor, so use it only on networks you trust.

## Docker Sandboxes

With [Docker Sandboxes](https://docs.docker.com/ai/sandboxes/) (`sbx`) on a Linux host, run this
in a project, on the host:

```sh
pviz sandbox    # or: pviz sx
```

The first time it creates a sandbox with Claude Code, where pviz is already installed and
registered; afterwards it reopens the same one. Each project folder has its own sandbox, named
`claude-<folder>-<hash of the path>`.

- pviz gets into the sandbox through a kit in `~/.config/sbx-kits/pviz`, written by `pviz setup`
  and refreshed each time `pviz sandbox` creates a sandbox. It is generated: do not edit it.
- Sandboxes created directly with `sbx run claude` do not contain pviz, unless you pass
  `--kit ~/.config/sbx-kits/pviz`.
- A sandbox keeps the pviz version it was created with. To upgrade it, delete it with `sbx rm`
  and run `pviz sandbox` again: the project files stay, but Claude's history and the packages
  installed inside are lost.
- Run the UI (`pviz`) on the host: the project folder is shared with the sandbox.
- Commits made in the session carry your git name and email: `pviz sandbox` reads them on the
  host, from the project folder, each time it opens the sandbox. A shell opened with `sbx exec`
  does not get them.

Kits are experimental in `sbx`: a new version may require a pviz update.

## The `.viz/` folder

| File | Written by | Content |
|---|---|---|
| `config.yaml` | user | name, approval mode, agents, styles per `kind`, editor, spacing, edge labels, run sources |
| `architecture.yaml` | agent / user | components, edges, groups, linked files |
| `layout.json` | UI | positions of boxes moved by hand, collapsed groups |
| `sketches.excalidraw` | UI | free drawings on top of the diagram |
| `changesets/` | agent / UI | change proposals (`cs-NNNN.yaml`) |
| `ideas/` | UI | your ideas: notes and forks of the architecture (ignored by git, see below) |
| `schemas/` | pviz | JSON Schemas, used by editors for validation and autocompletion |
| `.server.json` | pviz | port of the running instance (ignored by git) |

Example `architecture.yaml`:

```yaml
components:
  - id: trainer
    label: GRPO trainer
    kind: module            # free-form: module, dataset, model, experiment, service...
    group: grpo
    description: Policy update with group-relative advantages
    files:
      - src/grpo/trainer.py
      - configs/*.yaml                      # glob
      - { path: src/train.py, symbol: main }  # file + symbol (also Class.method / Type::method)
edges:
  - { from: rewards, to: trainer, label: advantages }
groups:
  - { id: grpo, label: GRPO loop }
```

## Working with the agent

`pviz init --agents ...` (or "initialize pviz" said to the agent) sets up everything needed:

| Agent | What gets configured |
|---|---|
| all | pviz section in `AGENTS.md` (the rules to follow) |
| Claude Code | `CLAUDE.md` imports `AGENTS.md`; MCP server in `.mcp.json`; hooks in `.claude/settings.json` that run `pviz check --hook`: `PostToolUse` on `Edit`/`Write` flags a file that belongs to no component right after it is written, `Stop` prevents finishing the work with an inconsistent schema |
| Codex | MCP server in `.codex/config.toml` (only with `pviz init`: with `pviz setup` it is global) |
| Antigravity | reads `AGENTS.md` directly; the MCP server is global only (`~/.gemini/config/mcp_config.json`) and is registered with `pviz setup --agents antigravity` |

The rules in `AGENTS.md` put a **proposal gate** before any code change: the agent must propose
(and, with `approval: always`, wait for approval) before creating, deleting or renaming files or
adding modules, scripts, experiments, entry points, CLI flags or data flows, even when an
existing glob already covers the new file (it then updates the component's description). Only
edits inside existing files that change no interface skip it.

**Keeping existing projects up to date**: the pviz section of `AGENTS.md` / `CLAUDE.md` and
`.viz/schemas/` are refreshed automatically when `pviz` or `pviz mcp` starts, so a new pviz
version brings new rules to every project the next time it is opened (only the text between the
`<!-- pviz:start -->` / `<!-- pviz:end -->` markers is touched). `pviz update` does the same on
demand and also adds what is missing (e.g. hooks of an agent added to `config.yaml` later).

The typical flow:

1. Describe a change to the agent ("add a separate reward model").
2. The agent calls `propose_changeset`: the proposal shows up **immediately** in the diagram as
   a diff (green = new, orange = modified, faded red = to remove) and the **Proposals** panel
   opens.
3. Approve or reject it from the panel, with an optional comment that the agent receives.
4. The agent implements it (the proposal moves to *in progress*: solid stroke), then calls
   `complete_changeset`: the proposal is applied to `architecture.yaml`.
5. In a git repo, the completed proposal waits in **Ready to commit** until it is committed
   from the dialog (even if you leave the `.viz/` files out) or its `cs-NNNN.yaml` is committed. **Commit…** opens a dialog with the message (title of the
   proposal and the first sentence of its note, editable) and the changed files: those changed during the implementation are
   selected; those that already had the same uncommitted changes when the proposal went *in
   progress* are not ("modified before this proposal"). In a repo that does not version `.viz/`,
   the `.viz/` files are listed last and not selected. Next to the file count, the dialog shows
   the total lines added and removed (`+N −M`) by the selected files; new files count all their
   lines as added, binary files count none. Only the selected files are committed
   (anything else you staged stays staged), nothing is pushed. Committing by hand works too: the
   proposal moves to the history, with the SHA of the commit, as soon as its file is committed. Cards you do not want
   to commit now can be hidden with **Hide**; "N hidden · Show" at the end of the section shows them
   again (**Unhide**). Hidden cards are remembered by the browser, per project, not in the
   changeset files.

**Proposals from the canvas**: draw boxes (with a text inside) and arrows with the Excalidraw
tools (click **Edit** first), select them and click **Propose from drawing** (top right). Each box with text becomes a
new component (ellipses become `kind: dataset`), each arrow between two boxes, new or existing,
becomes an edge (its text is the label), free text goes into the note. The proposal is saved as
a *draft* with origin `canvas` and the drawing moves into it. Then tell the agent "implement the
proposals": it completes ids, kinds and files and submits it for your approval.

The approval mode is set in `config.yaml`:
`always` (the agent waits for your approval), `optional` (it proceeds right away, the proposal
stays visible), `never` (tracking only).

MCP tools: `init_project`, `set_architecture` (first draft only), `get_architecture`, `get_component`, `find_components_for_file`,
`propose_changeset`, `list_changesets`, `get_changeset`, `update_changeset`,
`wait_for_approval`, `complete_changeset`, `check_consistency`, `list_ideas`, `get_idea`,
`create_idea`, `update_idea`, `implement_idea`, `list_runs`, `get_run_summary`.

With `ui.autostart: true` in `config.yaml`, the UI starts by itself in the background when the
agent launches `pviz mcp`.

## Ideas

The **Ideas** button (top left) opens a panel with your notes about how the architecture
could change: a space to think before deciding, separate from the proposals.

1. **New idea**: give it a title and write the note (markdown, saved automatically; *Preview*
   to read it formatted).
2. **Fork current architecture** copies the architecture into the idea. **Open on canvas**
   shows the fork instead of the real one (dashed orange frame, banner at the top), with your
   changes marked like proposals: green new, orange modified, faded red removed. It opens in
   view mode, with the banner next to **Edit**; in edit mode the banner moves under the toolbar.
3. Click **Edit** and change the fork by hand: click a box to edit it in the panel on the right
   (label, kind, group, description, files, edges; remove or restore it), or draw boxes with a
   text and arrows, select them and click **Add drawing to idea** (free text goes to the note).
   `.viz/architecture.yaml` is never touched.
4. When you like it, **Copy agent prompt** and paste it to your agent ("Implement the pviz idea
   idea-0003 …"). The agent calls `implement_idea`: pviz checks the working tree is clean,
   creates and switches to the branch `idea/<title>`, and creates a draft proposal with the
   changes of the fork; the agent completes it (files), asks for your approval and implements
   it on that branch. Merging the branch is up to you.
   **Promote to proposal** creates the same draft proposal on the current branch, without a
   branch and without the agent.

**Ideas from the agent**: ask it to explore an alternative without touching the code ("sketch
an idea where the reward model is a separate service"). It calls `create_idea` with a note and
the changes: the idea appears in the panel ("by claude-code") with its fork, ready to open on
the canvas. Ask for changes in chat (`update_idea` adds them on top of the fork, your manual
edits stay), edit it by hand, duplicate it to compare variants, then implement it as above.

The state of an idea follows its branch and proposal: *draft*, *implementing* (also when the
proposal is done on the idea branch but not merged yet), *integrated* (merged), *abandoned*
(branch deleted without merging, or proposal rejected: **Back to draft** to start again).
While implementing, its fork is read-only; **Duplicate** it to keep experimenting (copies are
listed under the original). The current branch is shown at the top right.

If the architecture changes after the fork, the idea says *Main changed since the fork*:
**Update from main** brings main's changes into the fork without losing yours. Elements changed
on both sides are listed as conflicts (your version is kept): choose **Keep mine** or **Take
main's** for each; an idea with open conflicts cannot be implemented.

Ideas live in `.viz/ideas/` (one folder per idea: `note.md`, the fork, the architecture at the
time of the fork, positions and drawings). The folder ignores itself (`.viz/ideas/.gitignore`),
so ideas stay the same when you switch branch; note that `git clean -x` deletes them. Set
`ideas: { track: true }` in `config.yaml` to version them instead.

## Experiment runs

pviz charts the metrics of your runs in the panel of the component they belong to. List the run
sources in `config.yaml`:

```yaml
runs:
  - format: pviz-jsonl
    path: runs/            # one folder per run
```

The `pviz-jsonl` format is one folder per run, easy to write from any language:

```
runs/grpo_baseline-001/
├── meta.json        # {"experiment": "grpo_baseline", "name": "lr=1e-5", "status": "running",
│                    #  "started": "2026-12-16T10:00:00Z", "config": {"lr": 1e-5}}   (all optional)
└── metrics.jsonl    # one JSON object per line: {"step": 120, "ts": 1734370000, "reward/mean": 0.42, "kl": 0.013}
```

- `step` (or `_step`) is the x axis; without it the line number is used. `ts` (or `_timestamp`)
  is optional. Every other number is a metric; nested objects become `parent/child` keys
  (`{"eval": {"acc": 0.8}}` → `eval/acc`). Lines with the same step as the previous one are
  merged, so metrics can be logged separately. `NaN` / `Infinity` (written by Python's `json`)
  are gaps.
- A run belongs to a component when its `experiment` is the component id, or when the
  component's `runs` glob matches the run id or folder:

  ```yaml
  - id: grpo_baseline
    kind: experiment
    runs: "runs/grpo_baseline-*"
    metrics: [reward/mean, kl, loss]   # charts to show (default: all metrics, up to 12)
  ```

- In the panel: the linked runs (newest first; click to show or hide, up to 8 at once, each
  keeps its color), one chart per metric with a shared crosshair and a tooltip, drag to zoom
  (double click to reset), **log** for a logarithmic y axis, **↻** to reload, and a table with
  last / min / max under each chart. Long runs are downsampled on the server keeping the
  min and max of every interval, so spikes stay visible.
- The agent reads runs with `list_runs` (status, steps, last values) and `get_run_summary`
  (config, and count / last / min / max of every metric with their steps).

The W&B adapters (`wandb-local`, `wandb-api`) and live updates while a run is training are
coming next.

## In the UI

- **Diagram generated** from `architecture.yaml`, with automatic layout (ELK). It updates as
  soon as the file changes, even when the agent makes the change.
- **View mode on start** (main and ideas, also when switching between them): drag to pan, click
  a box (or a group header) to open it; nothing can be moved or drawn. At the top center a
  banner says what is on the canvas (*Main*: components and groups, click *Architecture* to open
  the YAML; or the idea), next to **Edit**, which unfolds the toolbar with the hand tool active:
  switch to the selection tool (`V` or `1`) to move boxes and draw. The eye button right of the
  toolbar goes back to view mode.
- **Drag the boxes**: the position is saved in `layout.json` and kept. Edges touching a moved
  box are re-routed with right angles around the other boxes, avoiding the edges already drawn.
  *Menu → Reset automatic layout* to go back to the computed layout.
- **Collapse a group**: click the header of a group ("▾ Backend") to turn it into a single box
  ("▸ Backend · 8 components"); edges to its members point to that box (internal ones are
  hidden, parallel ones merged). Click the collapsed box for the list of its components and
  **Expand group**. *Menu → Collapse / Expand all groups*. The state is saved in
  `layout.json`; a collapsed box says when its components are in open proposals and glows
  with their live activity.
- **Focus**: hover a box (or click it to open its details) to dim everything that is not
  connected to it; its edges are drawn thicker. `Esc` or a click on empty canvas leaves the
  focus (the panel stays open).
- **Edge labels**: with more than 12 edges on screen, labels are shown only on the edges of the
  box in focus and on the edge under the pointer, and take no room in the layout (more compact
  diagram). Set `ui.edge_labels` in `config.yaml`: `auto` (default), `always` or `focus`
  (only in focus, whatever the size).
- **Spacing**: the layout leaves room for the edge labels shown and picks the orientation (horizontal or
  vertical) that best fits the window. If the diagram is still too cramped, increase
  `ui.spacing` in `config.yaml` (default `1`, from `0.5` to `3`; e.g. `spacing: 1.5`).
- **Browser tab**: the title shows the project name (`pviz · <project>`), to tell several pviz
  tabs apart.
- **Search** (magnifier at the top right, or `/`): fuzzy search over the components (label,
  id and description) and the files linked to them. The letters you type must appear in order
  but not necessarily next to each other (`flsrch` finds `FileSearch.tsx`); in descriptions
  each word must match a single word (prefix, letters in order, or one typo). Several words
  must all match. Results are split into **Components** (with an excerpt of the description)
  and **Files**, with the matched parts highlighted; `↑`/`↓` and `Enter`, or a click, zoom on
  the box (for a file, the box that contains it), highlighted for a moment, and open its
  details. A box in a collapsed group expands the group.
- **Click a box**: description, linked files (preview and "Open" in the editor), recent
  activity on its files, incoming and outgoing edges, charts of its runs (see above). Files linked with a `symbol` open at its
  line.
- **Copy ref** (next to the component id in the details panel): copies a reference like
  `pviz:trainer` to paste in the chat with your agent ("why does `pviz:trainer` depend on
  `pviz:dataset`?"). The pviz instructions tell the agent to resolve it with `get_component`.
- **File preview**: outline of the definitions (functions, classes, structs, methods...) for
  Rust, Python, JavaScript/TypeScript and Go, via tree-sitter. Click a symbol to jump to it,
  double-click a symbol or a line to open the editor there. Code is syntax-highlighted (VS Code
  grammars, for the common languages). Markdown files open rendered (tables, task lists,
  highlighted code blocks, Mermaid diagrams); switch to *Source* for the raw text, follow
  relative links to preview other files, double-click a block to open the editor at that line.
- **Live activity**: when a file changes on disk (the agent, your editor, git...), the boxes it
  belongs to glow for a few seconds.
- **Draw freely** with the Excalidraw tools: sketches are saved separately.
- Generated elements cannot be edited by hand: if you delete or rename one, it is restored.
  To change them, edit `architecture.yaml`.
- **Proposals** (top right): proposals to review, in progress and history.
- **Warnings** at the bottom: invalid YAML, edges to missing components, linked files or
  symbols that no longer exist, orphan files.

**Orphan files** are source files (by extension: `.rs`, `.py`, `.ts`, `.go`, ...) that are not
ignored by git and belong to no component. Docs, configs and data are not checked unless listed
in `check.include`; files that are deliberately outside the architecture (tests, scripts) go in
`check.ignore`. Patterns without `/` match at any depth, folders match everything inside:

```yaml
check:
  include: ["configs/**/*.yaml"]   # also these must belong to a component
  ignore: ["tests/", "scripts/*.sh", "*.lock"]
```

Editor: `ui.editor` in `config.yaml` (e.g. `"code -g {path}:{line}"`), otherwise
`$PVIZ_EDITOR`, otherwise VS Code if available, otherwise the system default application.

## Development

```sh
# terminal 1: backend without rebuilding the frontend
PVIZ_SKIP_FRONTEND=1 cargo run -- --no-open
# terminal 2: frontend with hot reload on http://localhost:5173 (proxied to :4747)
cd frontend && npm run dev
```

Layout:

```
src/main.rs        CLI (clap)
src/model.rs       types of the .viz/ files (+ JSON Schema)
src/project.rs     root lookup, init, loading and validation, file and symbol resolution, orphans
src/symbols.rs     tree-sitter outline of source files, symbol lookup
src/changeset.rs   proposals: storage, application, diff overlay
src/ideas.rs       ideas: notes, forks, diff and three-way merge, state from git, implement_idea, ideas from the agent
src/runs.rs        experiment runs: pviz-jsonl reader, link to components, downsampling
src/mcp.rs         MCP server (JSON-RPC over stdio) and pviz check
src/agents.rs      agent integration generated by pviz init
src/server.rs      axum server: REST API, WebSocket, watcher on .viz/ and on the repo, embedded frontend
frontend/src/      React + Excalidraw (App, diagram builder, panels, canvas proposals,
                   ideas panel, fork editor, markdown renderer, run charts)
```
