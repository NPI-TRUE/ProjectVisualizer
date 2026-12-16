# pviz

Visualizza in tempo reale l'architettura di un progetto come diagramma in stile Excalidraw,
tenendola sincronizzata con il codice. Pensato per lavorare insieme a un agent
(Claude Code, Codex, Antigravity): l'agent aggiorna lo schema, tu lo vedi cambiare dal vivo.

Il design completo è in [DESIGN.md](../DESIGN.md).

## Installazione

Servono Rust (≥ 1.85) e Node.js (≥ 20).

```sh
cargo install --path .
```

Il frontend viene compilato automaticamente (`build.rs`) e incluso nel binario: `pviz` è un
singolo eseguibile, senza altre dipendenze a runtime.

## Uso

**Una volta per computer**, dopo l'installazione:

```sh
pviz setup    # registra il server MCP pviz in Claude Code, Codex e Antigravity (quelli installati)
```

Poi, in qualsiasi repo, basta dire all'agent **"inizializza pviz"**: crea `.viz/` (solo se
non esiste già), configura le sue istruzioni, apre la UI nel browser ed esplora la repo per
scrivere la prima versione dell'architettura, che vedi comparire in tempo reale.

In alternativa, da terminale:

```sh
cd ~/progetti/mia-repo
pviz init --agents claude-code,codex   # crea .viz/ e la configurazione di progetto per gli agent
pviz                                   # avvia la UI e apre il browser
```

| Comando | Cosa fa |
|---|---|
| `pviz` / `pviz serve` | Avvia la UI per la repo corrente (porta 4747 o la prima libera). Opzioni: `--port`, `--no-open`, `--root` |
| `pviz init` | Crea `.viz/` e configura gli agent. Opzioni: `--name`, `--agents claude-code,codex,antigravity`, `--approval always\|optional\|never`. Si può rilanciare: aggiorna solo le parti di pviz |
| `pviz setup` | Registra pviz a livello utente negli agent (`--agents` per sceglierli) |
| `pviz mcp` | Server MCP su stdio: lo lancia l'agent, non tu |
| `pviz check` | Verifica la coerenza dello schema (errori, collegamenti rotti, proposte rimaste in corso). `--hook` per l'hook Stop di Claude Code |
| `pviz schema [--out DIR]` | JSON Schema dei file di `.viz/` |

`pviz` trova la radice risalendo dalla cartella corrente fino a `.viz/` o `.git`.
Se un'istanza è già attiva per quella repo, apre quella invece di avviarne un'altra.

## La cartella `.viz/`

| File | Chi lo scrive | Contenuto |
|---|---|---|
| `config.yaml` | utente | nome, modalità di approvazione, agent, stili per `kind`, editor, spaziatura |
| `architecture.yaml` | agent / utente | componenti, collegamenti, gruppi, file collegati |
| `layout.json` | UI | posizioni dei riquadri spostati a mano |
| `sketches.excalidraw` | UI | disegni liberi sopra al diagramma |
| `changesets/` | agent / UI | proposte di modifica (`cs-NNNN.yaml`) |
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

## Lavorare con l'agent

`pviz init --agents ...` (o "inizializza pviz" detto all'agent) prepara tutto il necessario:

| Agent | Cosa viene configurato |
|---|---|
| tutti | sezione pviz in `AGENTS.md` (le regole da seguire) |
| Claude Code | `CLAUDE.md` importa `AGENTS.md`; server MCP in `.mcp.json`; hook Stop in `.claude/settings.json` che esegue `pviz check` e impedisce di chiudere il lavoro con uno schema incoerente |
| Codex | server MCP in `.codex/config.toml` (solo con `pviz init`: con `pviz setup` è globale) |
| Antigravity | legge direttamente `AGENTS.md`; il server MCP è solo globale (`~/.gemini/config/mcp_config.json`) e si registra con `pviz setup --agents antigravity` |

Il flusso tipico:

1. Descrivi un cambiamento all'agent ("aggiungi un reward model separato").
2. L'agent chiama `propose_changeset`: la proposta compare **subito** nel diagramma come diff
   (verde = nuovo, arancione = modificato, rosso sbiadito = da rimuovere) e si apre il pannello
   **Proposte**.
3. Approvi o rifiuti dal pannello, con un commento opzionale che l'agent riceve.
4. L'agent implementa (la proposta passa a *in corso*: tratto pieno), poi chiama
   `complete_changeset`: la proposta viene applicata ad `architecture.yaml` e finisce nello storico.

La modalità di approvazione si sceglie in `config.yaml`:
`always` (l'agent aspetta la tua approvazione), `optional` (procede subito, la proposta resta
visibile), `never` (solo tracciamento).

Strumenti MCP: `init_project`, `set_architecture` (solo per la prima stesura), `get_architecture`, `get_component`, `find_components_for_file`,
`propose_changeset`, `list_changesets`, `get_changeset`, `update_changeset`,
`wait_for_approval`, `complete_changeset`, `check_consistency`.

Con `ui.autostart: true` in `config.yaml`, la UI parte da sola in background quando l'agent
avvia `pviz mcp`.

## Nella UI

- **Diagramma generato** da `architecture.yaml`, con layout automatico (ELK). Si aggiorna
  appena il file cambia, anche se la modifica la fa l'agent.
- **Trascina i riquadri**: la posizione viene salvata in `layout.json` e rispettata.
  *Menu → Ripristina layout automatico* per tornare al layout calcolato.
- **Spaziatura**: il layout lascia spazio alle etichette dei collegamenti e sceglie
  l'orientamento (orizzontale o verticale) più adatto alla finestra. Se il diagramma è
  ancora troppo fitto, aumenta `ui.spacing` in `config.yaml` (default `1`, da `0.5` a `3`;
  es. `spacing: 1.5`).
- **Clicca un riquadro**: descrizione, file collegati (anteprima e "Apri" nell'editor),
  collegamenti in entrata e in uscita.
- **Disegna liberamente** con gli strumenti di Excalidraw: gli schizzi vengono salvati a parte.
- Gli elementi generati non si modificano a mano: se ne cancelli o rinomini uno viene
  ripristinato. Per cambiarli si modifica `architecture.yaml`.
- **Proposte** (in alto a destra): proposte da approvare, in lavorazione e storico.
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
src/changeset.rs   proposte: salvataggio, applicazione, overlay della diff
src/mcp.rs         server MCP (JSON-RPC su stdio) e pviz check
src/agents.rs      integrazione con gli agent generata da pviz init
src/server.rs      server axum: API REST, WebSocket, file watcher, frontend incluso
frontend/src/      React + Excalidraw (App, diagram builder, pannelli)
```
