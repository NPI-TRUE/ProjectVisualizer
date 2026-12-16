# pviz — note per gli agent

- Il design e le fasi sono in `DESIGN.md`; l'uso in `docs/GUIDA.md`.
- **Dogfooding**: l'architettura di pviz è descritta in `.viz/architecture.yaml`. Quando aggiungi,
  rimuovi o rinomini moduli/file, aggiorna anche quel file (componenti, `files`, `edges`).
- Backend Rust in `src/`, frontend React + Excalidraw in `frontend/src/`.
- Verifiche: `cargo build` (compila anche il frontend via `build.rs`) e `cd frontend && npx tsc -b`.
  Usa `PVIZ_SKIP_FRONTEND=1` per compilare solo il Rust.
- I testi della UI e dei messaggi per l'utente sono in italiano; codice e commenti in inglese.
