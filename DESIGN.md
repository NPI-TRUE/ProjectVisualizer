# ProjectVisualizer (`pviz`) — Design

> Stato: fasi 0, 1 e 2 implementate (vedi §7). Ultimo aggiornamento: 2026-12-16

## 1. Obiettivo

Uno strumento locale, indipendente dal progetto e dall'agent, che mostra in tempo reale
l'**architettura** di un progetto come diagramma in stile Excalidraw, insieme ai **risultati
degli esperimenti**, e che tiene schema e codice sincronizzati.

Principi:

1. **Lo schema viene prima del codice.** Un cambiamento (descritto in chat o disegnato sul canvas)
   compare prima nello schema come *proposta*, poi viene implementato.
2. **Agnostico rispetto al progetto.** Nessuna assunzione su linguaggio, framework o tipo di
   esperimento (GRPO è solo il primo caso d'uso).
3. **Agnostico rispetto all'agent.** Funziona con Claude Code, Codex, Antigravity (e qualsiasi
   agent che supporti MCP). Le integrazioni specifiche sono solo un rinforzo opzionale.
4. **I file sono la fonte di verità.** Tutto lo stato vive in `.viz/` dentro al repo, è testuale,
   versionabile con git e leggibile/modificabile da agent e umani.

## 2. Architettura generale

```
┌──────────────────────────── pviz (singolo binario Rust) ───────────────────────────┐
│                                                                                    │
│  pviz serve ──► HTTP (axum) ── frontend embedded (React + Excalidraw)              │
│       │         WebSocket ───► push aggiornamenti al browser                       │
│       │                                                                            │
│       └──► file watcher (notify) su .viz/, file sorgente, cartelle dei run         │
│                                                                                    │
│  pviz mcp   ──► server MCP (stdio, crate rmcp) lanciato dall'agent                 │
│  pviz check ──► verifica coerenza schema ↔ codice (CLI, usabile da hook/CI)        │
│  pviz init  ──► crea .viz/ e configura gli agent scelti                            │
└────────────────────────────────────────────────────────────────────────────────────┘
                 ▲                                     ▲
                 │ legge/scrive                         │ legge/scrive
                 ▼                                     ▼
            .viz/*.yaml  ◄──────── fonte di verità ────────►  agent (via MCP)
```

- `pviz mcp` e `pviz serve` **non comunicano direttamente**: entrambi leggono/scrivono i file in
  `.viz/` (scritture atomiche: file temporaneo + rename). Il watcher del server rileva le modifiche
  e aggiorna la UI. Questo evita IPC e funziona anche se la UI non è aperta.
- **Un'istanza per repo**: `pviz serve` si lancia nella root del repo, sceglie una porta libera
  e la scrive in `.viz/.server.json` (ignorato da git), così `pviz open` e l'agent sanno a quale
  URL si trova la UI. Più repo = più istanze indipendenti.
- Il frontend viene compilato e incluso nel binario (`rust-embed`): un solo eseguibile da installare.
- Packaging desktop opzionale in futuro con **Tauri**, senza riscrivere il frontend.

### Stack

| Parte | Tecnologia |
|---|---|
| Backend / CLI | Rust, `axum`, `tokio`, `notify`, `serde_yaml`, `rmcp`, `clap`, `rust-embed` |
| Analisi codice (simboli) | `tree-sitter` (per risolvere `symbol` → righe) |
| Frontend | React + TypeScript + Vite |
| Canvas | `@excalidraw/excalidraw` (MIT) |
| Layout automatico | `elkjs` |
| Grafici | `uPlot` (veloce con molte migliaia di punti) |

## 3. File in `.viz/`

```
.viz/
├── config.yaml          # impostazioni del progetto
├── architecture.yaml    # stato corrente (implementato) dell'architettura
├── changesets/          # proposte di modifica (pending, approvate, completate...)
│   ├── cs-0001.yaml
│   └── cs-0002.yaml
├── layout.json          # posizioni dei nodi spostati a mano (gestito dalla UI)
└── sketches.excalidraw  # disegni liberi / note dell'utente (non semantici)
```

### 3.1 `config.yaml`

```yaml
project: grpo-experiments
approval: always          # always | optional | never
agents: [claude-code, codex, antigravity]

check:
  ignore:                 # file che non devono appartenere a nessun componente
    - "**/__pycache__/**"
    - "*.lock"
    - ".viz/**"
    - "runs/**"

runs:
  - path: runs/           # cartella dei run
    format: pviz-jsonl    # pviz-jsonl | csv | tensorboard (adapter)
```

- `approval: always` — ogni changeset deve essere approvato nella UI prima dell'implementazione.
- `approval: optional` — l'agent può procedere subito; la proposta resta visibile e revisionabile.
- `approval: never` — l'agent aggiorna schema e codice direttamente (solo tracciamento).

### 3.2 `architecture.yaml`

```yaml
components:
  - id: data_augmentation
    label: Data Augmentation
    kind: module              # libero: module | dataset | model | experiment | service | ...
    group: data_pipeline      # opzionale, per raggruppare visivamente
    description: Flip, crop e color jitter sulle immagini di training
    files:
      - src/data/augment.py
      - src/data/transforms/*.py
      - path: src/train.py
        symbol: build_dataloader
    origin: cs-0003           # changeset che lo ha introdotto (tracciabilità)

  - id: grpo_baseline
    label: GRPO baseline
    kind: experiment
    files: [experiments/grpo_baseline.py, configs/grpo_baseline.yaml]
    runs: "runs/grpo_baseline-*"   # collega i run di questo esperimento
    metrics: [reward/mean, kl, loss, completion_length]

edges:
  - from: data_augmentation
    to: grpo_baseline
    label: train_loader

groups:
  - id: data_pipeline
    label: Data pipeline
```

- `kind` è una stringa libera: lo stile visivo per kind è configurabile, nessun tipo è cablato.
- `files` accetta path, glob, o `{path, symbol}`. I simboli sono preferiti ai numeri di riga
  (che cambiano); la posizione viene risolta al volo con tree-sitter.

### 3.3 Changeset (`changesets/cs-NNNN.yaml`)

`architecture.yaml` contiene solo lo stato **implementato**. Le modifiche passano da un changeset:

```yaml
id: cs-0004
title: Aggiungere reward model separato
origin: chat              # chat | canvas
author: claude-code       # o "user"
status: pending           # draft | pending | approved | in_progress | done | rejected
created: 2026-12-16T18:30:00Z
note: >
  L'utente vuole separare il calcolo del reward dal loop di training.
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
    set: { description: "Usa il reward model esterno" }
  - op: remove_edge
    edge: { from: old_reward_fn, to: grpo_baseline }
```

Ciclo di vita:

```
draft ──► pending ──► approved ──► in_progress ──► done  (merge in architecture.yaml)
              └──────► rejected
```

- Con `approval: optional|never` si salta da `pending` direttamente a `in_progress`.
- A `done`, le operazioni vengono applicate ad `architecture.yaml`; il changeset resta come storico.

### 3.4 `layout.json` e `sketches.excalidraw`

- Il layout automatico (ELK) posiziona i nodi. Se l'utente sposta un nodo, la posizione viene
  salvata in `layout.json` e rispettata: ELK posiziona solo i nodi nuovi.
- `sketches.excalidraw` contiene disegni liberi e note dell'utente, sovrapposti al diagramma.

## 4. Visualizzazione

Il diagramma semantico viene convertito in elementi Excalidraw (rettangoli + frecce collegate,
stile a mano). Ogni elemento porta `customData.pvizId` per il collegamento al modello.

Diff visiva dei changeset aperti:

| Stato | Resa |
|---|---|
| Implementato | tratto solido, colore normale |
| Aggiunto (proposto) | 🟢 verde, tratteggiato |
| Modificato (proposto) | 🟡 giallo, bordo evidenziato |
| Rimosso (proposto) | 🔴 rosso, barrato / opaco |
| In implementazione | animazione leggera / badge |
| Attività live | riquadro illuminato quando l'agent modifica uno dei suoi file |

### Interfaccia

- **Homepage** in stile Excalidraw (componente `WelcomeScreen`), relativa al repo corrente:
  nome progetto, proposte in sospeso, ultimi run, avvisi di coerenza, aiuto/scorciatoie.
  Se `.viz/` non esiste: pulsante "Inizializza progetto".
- **Canvas** al centro, toolbar Excalidraw in alto.
- **Menu a sinistra**: progetti, export, impostazioni (modalità approvazione, agent).
- **Sidebar destra** (al click su un riquadro): descrizione, file collegati (anteprima + "apri
  nell'editor"), commit recenti su quei file, grafici dei run collegati, changeset che lo toccano.
- **Pannello modifiche in sospeso**: lista changeset con *approva / rifiuta / commenta*.
- **Avvisi di coerenza**: file orfani, link rotti (badge in basso).
- **Vista esperimenti**: confronto metriche fra run selezionati.

### Proposte dal canvas

1. L'utente disegna (box, frecce, testo) con gli strumenti di Excalidraw.
2. Seleziona gli elementi → "Crea proposta" + nota testuale.
3. Il backend crea un changeset `draft` con `origin: canvas`: box con testo → `add_component`,
   frecce collegate → `add_edge`, più la nota e gli elementi originali.
4. Quando l'utente chiede all'agent di "implementare le proposte", l'agent le legge via MCP,
   le rifinisce (id, kind, file) e le porta avanti nel ciclo di vita.

## 5. Integrazione con gli agent

### 5.1 Livello universale (tutti gli agent)

**Server MCP** (`pviz mcp`, stdio). Tool:

| Tool | Scopo |
|---|---|
| `get_architecture` | schema corrente + changeset aperti |
| `get_component(id)` | dettagli, file, run collegati |
| `find_components_for_file(path)` | a quale riquadro appartiene un file |
| `propose_changeset(title, note, operations)` | crea un changeset `pending` |
| `list_changesets(status?)` / `get_changeset(id)` | lettura proposte (anche quelle dal canvas) |
| `update_changeset(id, operations?, status?)` | rifinire o avanzare una proposta |
| `wait_for_approval(id, timeout)` | blocca finché l'utente approva/rifiuta (con timeout) |
| `complete_changeset(id)` | `done` + merge in `architecture.yaml` |
| `check_consistency()` | file orfani, link rotti, changeset rimasti `in_progress` |
| `list_runs(component?)` / `get_run_summary(id)` | risultati degli esperimenti |

Se `wait_for_approval` va in timeout, l'agent si ferma e chiede all'utente di approvare nella UI.

**File di istruzioni**: `pviz init` aggiunge una sezione (tra marcatori, per aggiornarla senza
toccare il resto) ad `AGENTS.md`, letto da Codex e Antigravity. Per Claude Code, `CLAUDE.md`
importa `@AGENTS.md`. Contenuto: "prima di modificare il codice proponi il changeset; dichiara i
file di ogni componente; a fine lavoro esegui `check_consistency`".

**`pviz check`**: CLI che esce con errore se ci sono incoerenze. Usabile da qualsiasi agent,
da pre-commit o da CI.

**Watcher del server**: vede le modifiche ai file indipendentemente da quale agent le faccia →
attività live e avvisi di coerenza sempre aggiornati nella UI.

### 5.2 Rinforzi specifici (opzionali)

- **Claude Code**: hook in `.claude/settings.json`
  - `PostToolUse` su `Edit|Write` → `pviz check --file <path>` (segnala subito file orfani)
  - `Stop` → `pviz check` (impedisce di chiudere il lavoro con schema incoerente)
- **Codex / Antigravity**: configurazione MCP generata da `pviz init`; rinforzo tramite
  istruzioni + `pviz check` (e hook equivalenti se/quando disponibili).

`pviz init --agents claude-code,codex,antigravity` genera tutto quanto sopra per gli agent scelti.

## 6. Risultati degli esperimenti

Indipendenti dal tipo di esperimento: un formato nativo semplice + adapter.

**Formato nativo `pviz-jsonl`**:

```
runs/<run_id>/
├── meta.json        # { "experiment": "grpo_baseline", "started": "...", "config": {...}, "status": "running" }
└── metrics.jsonl    # una riga per step: {"step": 120, "ts": 1734370000, "reward/mean": 0.42, "kl": 0.013}
```

- Facile da scrivere da qualsiasi linguaggio (append di una riga JSON); opzionale un piccolo
  helper Python.
- Il watcher legge in streaming le nuove righe → grafici live durante il training.

**Adapter W&B (prioritario)** — due modalità, configurabili in `config.yaml`:

1. **Locale** (`format: wandb-local`): legge la cartella `wandb/run-*/` che W&B scrive sempre
   sulla macchina dove gira il training (anche in modalità online).
   - `files/config.yaml`, `files/wandb-summary.json`, `files/wandb-metadata.json` → config e metriche finali
   - `run-<id>.wandb` (log binario di record protobuf) → storia completa delle metriche,
     letta in streaming mentre il file cresce → grafici live
2. **Remoto** (`format: wandb-api`): interroga l'API di W&B (entity/project + API key da
   variabile d'ambiente `WANDB_API_KEY`). Necessario quando il training gira su un'altra
   macchina (es. cluster GPU) e la cartella `wandb/` non è disponibile in locale.
   Polling periodico per i run in corso.

```yaml
runs:
  - format: wandb-local
    path: wandb/
  - format: wandb-api
    entity: my-team
    project: grpo
    poll_seconds: 30
```

Il collegamento run ↔ componente usa `runs:` (glob sul nome/gruppo/tag W&B) o il campo
`config.pviz_experiment` se impostato nel `wandb.init(config=...)`.

**Altri adapter** (fasi successive): CSV, TensorBoard, MLflow.

## 7. Fasi

| Fase | Contenuto |
|---|---|
| ✅ **0 — Fondamenta** | struttura repo, formati `.viz/` (con JSON Schema), `pviz init` |
| ✅ **1 — Viewer** | `pviz serve`, watcher + WebSocket, rendering Excalidraw + ELK, `layout.json`, sidebar con file e "apri nell'editor", homepage |
| ✅ **2 — Agent loop** | `pviz mcp`, changeset + diff visiva, pannello approvazioni, modalità `approval`, generazione istruzioni/MCP config/hook |
| **3 — Coerenza e canvas** | `pviz check`, file orfani/link rotti, attività live, proposte dal canvas, simboli via tree-sitter |
| **4 — Esperimenti** | adapter W&B (locale + API), grafici live, confronto run, `pviz-jsonl` |
| **5 — Extra** | timeline dell'architettura da git, adapter CSV/TensorBoard, packaging Tauri |

## 8. Decisioni prese

- Server MCP implementato a mano (JSON-RPC 2.0 su stdio, protocolli 2024-11-05 → 2025-06-18),
  senza dipendenze esterne. Le scritture passano dai file: la UI le vede tramite il watcher.
- In modalità `always` l'agent non può né passare a `in_progress` né completare una proposta
  non approvata; solo l'utente (dalla UI) può approvare o rifiutare.
- **Inizializzazione dall'agent**: `pviz setup` registra il server MCP a livello utente; in ogni
  repo l'utente dice "inizializza pviz" e l'agent chiama `init_project` (idempotente, rifiuta
  cartelle che non sono repo git) e poi `set_architecture` (solo se l'architettura è vuota).
  Nelle repo non inizializzate gli strumenti rispondono che vanno ignorati. La radice del progetto
  è, in ordine: `--root`, le *roots* MCP comunicate dal client, la cartella corrente.
- `pviz check` (fase 2) controlla errori, collegamenti rotti e proposte rimaste `in_progress`;
  i file orfani arrivano con la fase 3.

- Nome del tool e del comando: **`pviz`**.
- **Un'istanza per repo** (niente server centrale multi-progetto).
- Logger prioritario: **Weights & Biases**.
- Stile visivo: **Excalidraw** (a mano).
- Agent supportati: Claude Code, Codex, Antigravity (via MCP + `AGENTS.md`).
- Approvazione configurabile: `always | optional | never`.

- Training su **cluster**, risultati scaricati in locale → si parte dall'adapter
  **`wandb-local`** (legge i run scaricati); l'adapter **`wandb-api`** viene dopo, per
  monitorare dal vivo i run ancora in corso sul cluster.

## 9. Domande aperte

- Come vengono scaricati i risultati dal cluster (rsync della cartella `wandb/`, `wandb` CLI,
  export CSV dal sito)? Determina il formato esatto che l'adapter locale deve leggere.
