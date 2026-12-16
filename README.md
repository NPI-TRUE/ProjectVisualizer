# pviz

Visualizza in tempo reale l'architettura di un progetto come diagramma in stile Excalidraw,
tenendola sincronizzata con il codice. Pensato per lavorare insieme a un agent
(Claude Code, Codex, Antigravity): l'agent aggiorna lo schema, tu lo vedi cambiare dal vivo.

Il design completo è in [DESIGN.md](DESIGN.md).

## Installazione

Servono Rust (≥ 1.85) e Node.js (≥ 20).

```sh
cargo install --path .
```

Il frontend viene compilato automaticamente (`build.rs`) e incluso nel binario: `pviz` è un
singolo eseguibile, senza altre dipendenze a runtime.

## Uso

```sh
cd ~/progetti/mia-repo
pviz init --agents claude-code,codex   # una volta per repo: crea .viz/
pviz                                   # avvia la UI e apre il browser
```

| Comando | Cosa fa |
|---|---|
| `pviz` / `pviz serve` | Avvia la UI per la repo corrente (porta 4747 o la prima libera). Opzioni: `--port`, `--no-open`, `--root` |
| `pviz init` | Crea `.viz/` con i file di default. Opzioni: `--name`, `--agents`, `--approval always\|optional\|never` |
| `pviz schema [--out DIR]` | JSON Schema dei file di `.viz/` |

`pviz` trova la radice risalendo dalla cartella corrente fino a `.viz/` o `.git`.
Se un'istanza è già attiva per quella repo, apre quella invece di avviarne un'altra.

## La cartella `.viz/`

| File | Chi lo scrive | Contenuto |
|---|---|---|
| `config.yaml` | utente | nome, modalità di approvazione, agent, stili per `kind`, editor |
| `architecture.yaml` | agent / utente | componenti, collegamenti, gruppi, file collegati |
| `layout.json` | UI | posizioni dei riquadri spostati a mano |
| `sketches.excalidraw` | UI | disegni liberi sopra al diagramma |
| `changesets/` | agent / UI | proposte di modifica (fase 2) |
| `schemas/` | pviz | JSON Schema, usati dagli editor per validazione e autocompletamento |
| `.server.json` | pviz | porta dell'istanza attiva (ignorato da git) |

Esempio di `architecture.yaml`:

```yaml
components:
  - id: trainer
    label: GRPO trainer
    kind: module            # libero: module, dataset, model, experiment, service...
    group: grpo
    description: Policy update with group-relative advantages
    files:
      - src/grpo/trainer.py
      - configs/*.yaml                      # glob
      - { path: src/train.py, symbol: main }  # file + simbolo
edges:
  - { from: rewards, to: trainer, label: advantages }
groups:
  - { id: grpo, label: GRPO loop }
```

## Nella UI

- **Diagramma generato** da `architecture.yaml`, con layout automatico (ELK). Si aggiorna
  appena il file cambia, anche se la modifica la fa l'agent.
- **Trascina i riquadri**: la posizione viene salvata in `layout.json` e rispettata.
  *Menu → Ripristina layout automatico* per tornare al layout calcolato.
- **Clicca un riquadro**: descrizione, file collegati (anteprima e "Apri" nell'editor),
  collegamenti in entrata e in uscita.
- **Disegna liberamente** con gli strumenti di Excalidraw: gli schizzi vengono salvati a parte.
- Gli elementi generati non si modificano a mano: se ne cancelli o rinomini uno viene
  ripristinato. Per cambiarli si modifica `architecture.yaml`.
- **Avvisi** in basso: YAML non valido, collegamenti verso componenti inesistenti,
  file collegati che non esistono più.

Editor: `ui.editor` in `config.yaml` (es. `"code -g {path}:{line}"`), altrimenti
`$PVIZ_EDITOR`, altrimenti VS Code se presente, altrimenti l'applicazione di sistema.

## Sviluppo

```sh
# terminale 1: backend senza ricompilare il frontend
PVIZ_SKIP_FRONTEND=1 cargo run -- --no-open
# terminale 2: frontend con hot reload su http://localhost:5173 (proxy verso :4747)
cd frontend && npm run dev
```

Struttura:

```
src/main.rs        CLI (clap)
src/model.rs       tipi dei file di .viz/ (+ JSON Schema)
src/project.rs     ricerca della radice, init, caricamento e validazione, risoluzione file
src/server.rs      server axum: API REST, WebSocket, file watcher, frontend incluso
frontend/src/      React + Excalidraw (App, diagram builder, pannelli)
```
