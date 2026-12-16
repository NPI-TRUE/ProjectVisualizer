# pviz — notes for agents

- The design and the phases are in `DESIGN.md`; usage is in `docs/GUIDE.md`.
- **Dogfooding**: pviz's architecture is described in `.viz/architecture.yaml`. When you add,
  remove or rename modules/files, update that file too (components, `files`, `edges`).
- Rust backend in `src/`, React + Excalidraw frontend in `frontend/src/`.
- Checks: `cargo build` (also builds the frontend via `build.rs`) and `cd frontend && npx tsc -b`.
  Use `PVIZ_SKIP_FRONTEND=1` to build only the Rust code.
- Everything is in English: UI text, user-facing messages, agent prompts, docs, code and comments.
