import { Fragment, useEffect, useMemo, useRef, useState, type ReactNode } from "react";

import { fileRefPath, type Component, type Snapshot } from "./api";
import { fuzzyMatch, matchWord, splitWords, type Word } from "./fuzzy";

const MAX_FILES = 50;
const MAX_COMPONENTS = 8;
const isGlob = (p: string) => /[*?[{]/.test(p);

interface FileEntry {
  path: string;
  component: Component;
}

interface ComponentEntry {
  component: Component;
  label: string;
  words: Word[];
}

type Result =
  | { kind: "component"; component: Component; label: string; score: number; labelHits: number[]; descHits: Word[] }
  | { kind: "file"; component: Component; path: string; score: number; hits: number[] };

/** Files of each shown component: resolved by the server, or the literal paths (fork-only components). */
function indexFiles(project: Snapshot, components: Component[]): FileEntry[] {
  const entries: FileEntry[] = [];
  for (const c of components) {
    const resolved = project.files[c.id];
    const paths = resolved
      ? resolved.flatMap((f) => f.matches)
      : (c.files ?? []).map(fileRefPath).filter((p) => !isGlob(p));
    for (const path of new Set(paths)) entries.push({ path, component: c });
  }
  return entries;
}

/**
 * Fuzzy score of a path: every token must match the file name or the path; the file name
 * scores more, and an exact name or name prefix even more. Null if some token doesn't match.
 */
function scorePath(path: string, query: string, tokens: string[]): { score: number; hits: number[] } | null {
  const slash = path.lastIndexOf("/");
  const name = path.slice(slash + 1);
  let score = 0;
  const hits: number[] = [];
  for (const t of tokens) {
    const inName = fuzzyMatch(t, name);
    const inPath = fuzzyMatch(t, path);
    const nameScore = inName ? inName.score + 2 * t.length : -Infinity;
    if (inName && nameScore >= (inPath?.score ?? -Infinity)) {
      score += nameScore;
      hits.push(...inName.positions.map((i) => i + slash + 1));
    } else if (inPath) {
      score += inPath.score;
      hits.push(...inPath.positions);
    } else return null;
  }
  const lowerName = name.toLowerCase();
  if (lowerName === query) score += 100;
  else if (lowerName.startsWith(query)) score += 50;
  return { score, hits };
}

/** Fuzzy score of a component: every token must match its label, its id or a word of its description. */
function scoreComponent(
  e: ComponentEntry,
  tokens: string[],
): { score: number; labelHits: number[]; descHits: Word[] } | null {
  let score = 0;
  const labelHits: number[] = [];
  const descHits: Word[] = [];
  for (const t of tokens) {
    const inLabel = fuzzyMatch(t, e.label);
    const inId = e.component.id !== e.label ? fuzzyMatch(t, e.component.id) : null;
    const inDesc = matchWord(t, e.words);
    const labelScore = inLabel?.score ?? -Infinity;
    const idScore = inId ? inId.score * 0.8 : -Infinity;
    const descScore = inDesc?.score ?? -Infinity;
    const best = Math.max(labelScore, idScore, descScore);
    if (best === -Infinity) return null;
    score += best;
    if (best === labelScore && inLabel) labelHits.push(...inLabel.positions);
    else if (best === descScore && inDesc) descHits.push(inDesc.word);
  }
  return { score, labelHits, descHits };
}

/** `text` with the characters at `hits` (offsets relative to `offset`) wrapped in <mark>. */
function highlight(text: string, hits: Set<number>, offset = 0): ReactNode {
  const parts: ReactNode[] = [];
  let i = 0;
  while (i < text.length) {
    const marked = hits.has(i + offset);
    let j = i + 1;
    while (j < text.length && hits.has(j + offset) === marked) j++;
    const chunk = text.slice(i, j);
    parts.push(marked ? <mark key={i}>{chunk}</mark> : <Fragment key={i}>{chunk}</Fragment>);
    i = j;
  }
  return parts;
}

const SNIPPET_BEFORE = 40;
const SNIPPET_LENGTH = 180;

/** Excerpt of a description around the first matched word, with the matched words highlighted. */
function snippet(description: string, words: Word[]): ReactNode {
  const first = words.reduce<Word | null>((a, w) => (!a || w.start < a.start ? w : a), null);
  let start = 0;
  if (first && first.start > SNIPPET_BEFORE) {
    start = description.indexOf(" ", first.start - SNIPPET_BEFORE) + 1;
    if (start <= 0 || start > first.start) start = first.start;
  }
  const end = Math.min(description.length, start + SNIPPET_LENGTH);
  const hits = new Set<number>();
  for (const w of words) for (let i = w.start; i < w.end; i++) hits.add(i);
  return (
    <>
      {start > 0 && "…"}
      {highlight(description.slice(start, end), hits, start)}
      {end < description.length && "…"}
    </>
  );
}

const isTyping = (el: EventTarget | null) =>
  el instanceof HTMLElement && (el.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(el.tagName));

/**
 * Fuzzy search over the components (label, id, description) and the files linked to them;
 * picking a result zooms on the box (for a file: the box that contains it). `/` opens it from
 * anywhere on the canvas.
 */
export function FileSearch({
  project,
  components,
  onPick,
  onOpenChange,
}: {
  project: Snapshot;
  components: Component[];
  onPick: (componentId: string, path?: string) => void;
  /** The box appeared, or is gone (after its closing animation). */
  onOpenChange?: (open: boolean) => void;
}) {
  const [open, setOpen] = useState(false);
  // While closing, the box stays mounted to play the collapse animation; it unmounts at its end.
  const [closing, setClosing] = useState(false);
  const [query, setQuery] = useState("");
  const [active, setActive] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLUListElement>(null);
  const rootRef = useRef<HTMLDivElement>(null);

  const files = useMemo(() => indexFiles(project, components), [project, components]);
  const entries = useMemo<ComponentEntry[]>(
    () =>
      components.map((c) => ({
        component: c,
        label: c.label ?? c.id,
        words: splitWords(c.description ?? ""),
      })),
    [components],
  );

  // Components first, then files; the keyboard moves across both lists.
  const results = useMemo<Result[]>(() => {
    const q = query.trim().toLowerCase();
    if (!q) return [];
    const tokens = q.split(/\s+/);
    const comps: Extract<Result, { kind: "component" }>[] = [];
    for (const e of entries) {
      const m = scoreComponent(e, tokens);
      if (m) comps.push({ kind: "component", component: e.component, label: e.label, ...m });
    }
    comps.sort((a, b) => b.score - a.score || a.label.localeCompare(b.label));
    const found: Extract<Result, { kind: "file" }>[] = [];
    for (const f of files) {
      const m = scorePath(f.path, q, tokens);
      if (m) found.push({ kind: "file", component: f.component, path: f.path, ...m });
    }
    found.sort((a, b) => b.score - a.score || a.path.length - b.path.length || a.path.localeCompare(b.path));
    return [...comps.slice(0, MAX_COMPONENTS), ...found.slice(0, MAX_FILES)];
  }, [entries, files, query]);

  useEffect(() => setActive(0), [query]);

  const show = () => {
    setOpen(true);
    setClosing(false);
  };
  const close = () => {
    if (!open) return;
    if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) setOpen(false);
    else setClosing(true);
  };
  const onBoxAnimationEnd = (e: React.AnimationEvent) => {
    // On phones the animation is `pviz-search-collapse-full`.
    if (closing && e.animationName.startsWith("pviz-search-collapse")) {
      setOpen(false);
      setClosing(false);
    }
  };

  useEffect(() => {
    if (open) inputRef.current?.select();
  }, [open]);

  useEffect(() => {
    if (!open) return;
    onOpenChange?.(true);
    return () => onOpenChange?.(false);
  }, [open, onOpenChange]);

  // `/` opens the search (unless the user is typing somewhere else).
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "/" || e.ctrlKey || e.metaKey || e.altKey || isTyping(e.target)) return;
      e.preventDefault();
      e.stopPropagation();
      show();
      inputRef.current?.select();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, []);

  // Click outside: close.
  useEffect(() => {
    if (!open) return;
    const onDown = (e: PointerEvent) => {
      if (!rootRef.current?.contains(e.target as Node)) close();
    };
    window.addEventListener("pointerdown", onDown, true);
    return () => window.removeEventListener("pointerdown", onDown, true);
  }, [open]);

  useEffect(() => {
    listRef.current?.querySelector(".active")?.scrollIntoView({ block: "nearest" });
  }, [active]);

  const pick = (r: Result) => {
    close();
    inputRef.current?.blur();
    onPick(r.component.id, r.kind === "file" ? r.path : undefined);
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    // Keep Excalidraw's shortcuts away from what is typed here.
    e.stopPropagation();
    if (e.key === "Escape") {
      close();
      inputRef.current?.blur();
    } else if (e.key === "ArrowDown") {
      e.preventDefault();
      setActive((i) => Math.min(i + 1, results.length - 1));
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setActive((i) => Math.max(i - 1, 0));
    } else if (e.key === "Enter" && results[active]) {
      e.preventDefault();
      pick(results[active]);
    }
  };

  const q = query.trim();
  // The area is always as wide as the open box (the closed chip sits at its right end):
  // Excalidraw centers its toolbar in the space left by this area, so a change of width
  // would shift the toolbar.
  return (
    <div className="pviz-search" ref={rootRef}>
      {!open ? (
        <button className="pviz-chip-button pviz-search-chip" onClick={show} title="Search files and components (/)">
          <SearchIcon />
        </button>
      ) : (
        <div className={`pviz-search-box ${closing ? "closing" : ""}`} onAnimationEnd={onBoxAnimationEnd}>
          <SearchIcon />
          <input
            ref={inputRef}
            autoFocus
            value={query}
            placeholder="Search files and components…"
            spellCheck={false}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={onKeyDown}
          />
        </div>
      )}
      {open && !closing && q && (
        <ul className="pviz-search-results" ref={listRef}>
          {results.length === 0 && (
            <li className="pviz-search-empty">
              {project.orphans.some((p) => scorePath(p, q.toLowerCase(), q.toLowerCase().split(/\s+/)))
                ? "Only files that belong to no component match."
                : "No component or file matches."}
            </li>
          )}
          {results.map((r, i) => {
            const label = r.component.label ?? r.component.id;
            const header =
              (i === 0 || results[i - 1].kind !== r.kind) &&
              results.some((o) => o.kind !== r.kind) ? (
                <li className="pviz-search-section" aria-hidden>
                  {r.kind === "component" ? "Components" : "Files"}
                </li>
              ) : null;
            const common = {
              className: i === active ? "active" : "",
              onPointerEnter: () => setActive(i),
              onClick: () => pick(r),
            };
            if (r.kind === "component") {
              const description = r.component.description ?? "";
              return (
                <Fragment key={`c:${r.component.id}`}>
                  {header}
                  <li {...common} className={`pviz-search-comp ${common.className}`} title={r.component.id}>
                    <span className="pviz-search-name">{highlight(r.label, new Set(r.labelHits))}</span>
                    <span className="pviz-search-component">{r.component.kind ?? ""}</span>
                    {description && <span className="pviz-search-desc">{snippet(description, r.descHits)}</span>}
                  </li>
                </Fragment>
              );
            }
            const slash = r.path.lastIndexOf("/");
            const hits = new Set(r.hits);
            return (
              <Fragment key={`f:${r.component.id}:${r.path}`}>
                {header}
                <li {...common} title={`${r.path} → ${label}`}>
                  <span className="pviz-search-name">{highlight(r.path.slice(slash + 1), hits, slash + 1)}</span>
                  <span className="pviz-search-dir">{slash > 0 ? highlight(r.path.slice(0, slash), hits) : ""}</span>
                  <span className="pviz-search-component">{label}</span>
                </li>
              </Fragment>
            );
          })}
        </ul>
      )}
    </div>
  );
}

function SearchIcon() {
  return (
    <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden>
      <circle cx="11" cy="11" r="7" />
      <path d="m20 20-3.5-3.5" />
    </svg>
  );
}
