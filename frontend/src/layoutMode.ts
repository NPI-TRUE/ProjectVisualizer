import { useEffect, useState } from "react";

/**
 * How much room the window has:
 * - `wide`: everything as designed for a desktop window;
 * - `medium` (tablets, small laptop windows): Excalidraw keeps its desktop UI, but pviz's
 *   chips leave the toolbar's row and the banner drops its details;
 * - `compact` (phones): Excalidraw switches to its mobile UI (toolbar on top only while
 *   editing, menu at the bottom), so pviz draws its own top bar and panels become sheets.
 */
export type LayoutMode = "compact" | "medium" | "wide";

/** Excalidraw's mobile breakpoints (MQ_MAX_WIDTH_PORTRAIT, MQ_MAX_HEIGHT_LANDSCAPE,
 *  MQ_MAX_WIDTH_LANDSCAPE): keep in sync, or pviz and Excalidraw would disagree on the UI. */
const COMPACT_QUERY = "(max-width: 729.98px), (max-height: 499.98px) and (max-width: 999.98px)";
/** Below this the chips no longer fit next to Excalidraw's toolbar and the banner. */
const MEDIUM_QUERY = "(max-width: 1199.98px)";
/** Below this two side panels (Ideas on the left, details on the right) leave no canvas. */
const SINGLE_PANEL_QUERY = "(max-width: 999.98px)";
/** Phone held in landscape: panels on the side instead of bottom sheets. */
const SHORT_QUERY = "(max-height: 499.98px)";

function useMediaQuery(query: string): boolean {
  const [matches, setMatches] = useState(() => window.matchMedia(query).matches);
  useEffect(() => {
    const mql = window.matchMedia(query);
    const update = () => setMatches(mql.matches);
    update();
    mql.addEventListener("change", update);
    return () => mql.removeEventListener("change", update);
  }, [query]);
  return matches;
}

export interface Layout {
  mode: LayoutMode;
  /** Only one panel at a time: opening one closes the other. */
  singlePanel: boolean;
  /** Compact and short (phone in landscape): panels on the side, not at the bottom. */
  short: boolean;
}

export function useLayoutMode(): Layout {
  const compact = useMediaQuery(COMPACT_QUERY);
  const medium = useMediaQuery(MEDIUM_QUERY);
  const singlePanel = useMediaQuery(SINGLE_PANEL_QUERY);
  const short = useMediaQuery(SHORT_QUERY);
  return {
    mode: compact ? "compact" : medium ? "medium" : "wide",
    singlePanel: singlePanel || compact,
    short: compact && short,
  };
}

/** Space the open panel takes on each side of the canvas, to center a box in what is left. */
export function panelOffsets(layout: Layout, ideasOpen: boolean, editing: boolean) {
  const w = window.innerWidth;
  const h = window.innerHeight;
  if (layout.mode === "compact") {
    // Top bar (+ banner row, + Excalidraw's toolbar while editing).
    const top = editing ? 160 : 112;
    if (layout.short) return { top: editing ? 120 : 64, bottom: 72, left: 0, right: Math.min(360, w / 2) + 16 };
    return { top, bottom: Math.round(h * SHEET_FRACTION) + 16, left: 0, right: 0 };
  }
  const top = layout.mode === "medium" && editing ? 124 : 72;
  return { top, bottom: 72, right: PANEL_SPACE, left: ideasOpen && !layout.singlePanel ? PANEL_SPACE : 0 };
}

/** Width of a side panel plus its margins. */
export const PANEL_SPACE = 392;
/** Height of a bottom sheet (fraction of the window), when not expanded. Keep in sync with
 *  `--pviz-sheet-height` in styles.css. */
export const SHEET_FRACTION = 0.55;
