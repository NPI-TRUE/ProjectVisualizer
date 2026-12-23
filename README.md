<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/logo-dark.svg" />
    <source media="(prefers-color-scheme: light)" srcset="docs/images/logo.svg" />
    <img alt="pviz" src="docs/images/logo.svg" height="64" />
  </picture>
</p>

Shows a project's architecture as an Excalidraw-style diagram, updated live while the agent
(Claude Code, Codex, Antigravity) changes the code.

![pviz showing its own architecture](docs/images/architecture.png)

*pviz showing its own architecture (`.viz/architecture.yaml`).*

## Installation

```sh
cargo install --path .   # installs the pviz command
pviz setup               # once: connects pviz to the installed agents
```

## Usage

In the repo you want to visualize, tell the agent:

> initialize pviz

Or from the terminal:

| Command | What it does |
|---|---|
| `pviz` | Opens the UI for the current repo in the browser |
| `pviz init` | Initializes pviz in the repo (creates `.viz/`) |
| `pviz sandbox` (or `pviz sx`) | Opens Claude Code in the project's Docker sandbox, with pviz already configured |
| `pviz update` | Refreshes the agent instructions and schemas after upgrading pviz |
| `pviz check` | Checks that the schema is consistent with the code |

Full guide: [docs/GUIDE.md](docs/GUIDE.md) · Design: [DESIGN.md](DESIGN.md)
