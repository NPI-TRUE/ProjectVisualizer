import { useEffect, useMemo, useRef, useState } from "react";

import { fileRefPath, type Component, type Snapshot } from "./api";

const MAX_RESULTS = 50;
const isGlob = (p: string) => /[*?[{]/.test(p);

interface Hit {
  path: string;
  component: Component;
}

/** Files of each shown component: resolved by the server, or the literal paths (fork-only components). */
function indexFiles(project: Snapshot, components: Component[]): Hit[] {
  const hits: Hit[] = [];
  for (const c of components) {
    const resolved = project.files[c.id];
    const paths = resolved
      ? resolved.flatMap((f) => f.matches)
      : (c.files ?? []).map(fileRefPath).filter((p) => !isGlob(p));
    for (const path of new Set(paths)) hits.push({ path, component: c });
  }
  return hits;
}

/** Lower is better: exact file name, then name prefix, then name substring, then path substring. */
function rank(path: string, query: string, tokens: string[]): number | null {
  const p = path.toLowerCase();
  if (!tokens.every((t) => p.includes(t))) return null;
  const name = p.slice(p.lastIndexOf("/") + 1);
  if (name === query) return 0;
  if (name.startsWith(query)) return 1;
  if (name.includes(query)) return 2;
  return 3;
}

const isTyping = (el: EventTarget | null) =>
  el instanceof HTMLElement && (el.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(el.tagName));

/**
 * Search box for the files linked to the components; picking a result zooms on the box
 * that contains the file. `/` opens it from anywhere on the canvas.
 */
export function FileSearch({
  project,
  components,
  onPick,
}: {
  project: Snapshot;
  components: Component[];
  onPick: (componentId: string, path: string) => void;
}) {
  const [open, setOpen] = useState(false);
  // While closing, the box stays mounted to play the collapse animation; it unmounts at its end.
  const [closing, setClosing] = useState(false);
  const [query, setQuery] = useState("");
  const [active, setActive] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLUListElement>(null);
  const rootRef = useRef<HTMLDivElement>(null);

  const all = useMemo(() => indexFiles(project, components), [project, components]);

  const results = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return [];
    const tokens = q.split(/\s+/);
    return all
      .map((h) => ({ ...h, score: rank(h.path, q, tokens) }))
      .filter((h): h is Hit & { score: number } => h.score !== null)
      .sort((a, b) => a.score - b.score || a.path.length - b.path.length || a.path.localeCompare(b.path))
      .slice(0, MAX_RESULTS);
  }, [all, query]);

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
    if (closing && e.animationName === "pviz-search-collapse") {
      setOpen(false);
      setClosing(false);
    }
  };

  useEffect(() => {
    if (open) inputRef.current?.select();
  }, [open]);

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

  const pick = (h: Hit) => {
    close();
    inputRef.current?.blur();
    onPick(h.component.id, h.path);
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
        <button className="pviz-chip-button pviz-search-chip" onClick={show} title="Search a file (/)">
          <SearchIcon />
        </button>
      ) : (
        <div className={`pviz-search-box ${closing ? "closing" : ""}`} onAnimationEnd={onBoxAnimationEnd}>
          <SearchIcon />
          <input
            ref={inputRef}
            autoFocus
            value={query}
            placeholder="Search a file…"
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
              {project.orphans.some((p) => p.toLowerCase().includes(q.toLowerCase()))
                ? "Only files that belong to no component match."
                : "No file of the components matches."}
            </li>
          )}
          {results.map((h, i) => {
            const slash = h.path.lastIndexOf("/");
            return (
              <li
                key={`${h.component.id}:${h.path}`}
                className={i === active ? "active" : ""}
                onPointerEnter={() => setActive(i)}
                onClick={() => pick(h)}
                title={`${h.path} → ${h.component.label ?? h.component.id}`}
              >
                <span className="pviz-search-name">{h.path.slice(slash + 1)}</span>
                <span className="pviz-search-dir">{slash > 0 ? h.path.slice(0, slash) : ""}</span>
                <span className="pviz-search-component">{h.component.label ?? h.component.id}</span>
              </li>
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
