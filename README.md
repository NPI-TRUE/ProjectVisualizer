# pviz

Mostra l'architettura di un progetto come diagramma in stile Excalidraw, aggiornato in tempo
reale mentre l'agent (Claude Code, Codex, Antigravity) modifica il codice.

## Installazione

```sh
cargo install --path .   # installa il comando pviz
pviz setup               # una volta sola: collega pviz agli agent installati
```

## Uso

Nella repo da visualizzare, di' all'agent:

> inizializza pviz

Oppure da terminale:

| Comando | Cosa fa |
|---|---|
| `pviz` | Apre la UI della repo corrente nel browser |
| `pviz init` | Inizializza pviz nella repo (crea `.viz/`) |
| `pviz check` | Controlla che lo schema sia coerente con il codice |

Guida completa: [docs/GUIDA.md](docs/GUIDA.md) · Design: [DESIGN.md](DESIGN.md)
