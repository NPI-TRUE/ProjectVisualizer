import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import {
  CaptureUpdateAction,
  Excalidraw,
  MainMenu,
  WelcomeScreen,
  restoreElements,
  viewportCoordsToSceneCoords,
} from "@excalidraw/excalidraw";
import type { ExcalidrawElement } from "@excalidraw/excalidraw/element/types";
import type {
  AppState,
  BinaryFileData,
  BinaryFiles,
  ExcalidrawImperativeAPI,
} from "@excalidraw/excalidraw/types";
import "@excalidraw/excalidraw/index.css";

import { api, connect, type Activity, type ChangedPart, type Fork, type Layout, type Snapshot } from "./api";
import {
  activityElements,
  boxElementId,
  buildDiagram,
  collapsedGroupIdOf,
  componentElementId,
  componentIdOf,
  edgeAt,
  groupHeaderIdOf,
  groupNodeKey,
  groupShapeId,
  isActivityElement,
  isGenerated,
  styleScene,
  type Box,
  type Focus,
  type FocusInfo,
} from "./diagram";
import { ComponentPanel, GroupPanel } from "./ComponentPanel";
import { ProposalsPanel } from "./ProposalsPanel";
import { FilePreview, type PreviewTarget } from "./FilePreview";
import { CanvasProposalDialog, draftFromSelection, type CanvasDraft } from "./CanvasProposal";
import { IdeasPanel } from "./IdeasPanel";
import { ForkComponentPanel } from "./ForkEditor";
import { Logo } from "./Logo";
import { FileSearch } from "./FileSearch";
import { panelOffsets, useLayoutMode } from "./layoutMode";
import "./styles.css";

const PERSIST_DELAY_MS = 500;
/** How long a box glows after one of its files changed. */
const GLOW_MS = 5000;
const MAX_ACTIVITY = 300;
/** How long the box found with the search stays highlighted. */
const FLASH_MS = 1500;
/** Delay before the focus follows the pointer, so that crossing boxes doesn't flicker. */
const HOVER_DELAY_MS = 120;
/** How close (screen pixels) the pointer must be to an edge to show its label. */
const EDGE_HOVER_PX = 8;
const NO_HOVER: Focus = { box: null, edge: null };

type Mutable<T> = { -readonly [K in keyof T]: T[K] };

/** Fork of an idea, if it exists. */
const forkOf = (snap: Snapshot | null, ideaId: string | null): Fork | null =>
  (ideaId && snap?.ideas.find((i) => i.id === ideaId)?.fork) || null;

/** What the canvas shows: the main architecture, or the fork of an idea (fork mode). */
function sourceOf(snap: Snapshot, ideaId: string | null) {
  const fork = forkOf(snap, ideaId);
  return fork
    ? { view: fork.view, layout: fork.layout, sketches: fork.sketches }
    : { view: snap.view, layout: snap.layout, sketches: snap.sketches };
}

type ViewPhase = "edit" | "closing" | "view" | "leaving" | "entering";
/** Keep in sync with the animations in styles.css (fork mode). */
const TOOLBAR_FOLD_MS = 180;
const FORK_BAR_MOVE_MS = 260;

const EyeIcon = () => (
  <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" strokeWidth="1.75" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12z" />
    <circle cx="12" cy="12" r="3" />
  </svg>
);

const PencilIcon = () => (
  <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="1.75" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d="M4 20h4L19 9a2.83 2.83 0 0 0-4-4L4 16v4z" />
    <path d="M13.5 6.5l4 4" />
  </svg>
);

export default function App() {
  const [excalidraw, setExcalidraw] = useState<ExcalidrawImperativeAPI | null>(null);
  const [project, setProject] = useState<Snapshot | null>(null);
  const [connected, setConnected] = useState(false);
  const [selected, setSelected] = useState<string | null>(null);
  const [selectedGroup, setSelectedGroup] = useState<string | null>(null);
  const [showProposals, setShowProposals] = useState(false);
  const [preview, setPreview] = useState<PreviewTarget | null>(null);
  const [activity, setActivity] = useState<Activity[]>([]);
  const [sketchSelection, setSketchSelection] = useState(0);
  const [draft, setDraft] = useState<CanvasDraft | null>(null);
  const [showDiagnostics, setShowDiagnostics] = useState(false);
  const [toast, setToast] = useState<string | null>(null);
  const [theme, setTheme] = useState<"light" | "dark">("light");
  const [showIdeas, setShowIdeas] = useState(false);
  const [openIdeaId, setOpenIdeaId] = useState<string | null>(null);
  // Idea whose fork is on the canvas (fork mode), null for the main architecture.
  const [forkId, setForkId] = useState<string | null>(null);
  const forkRef = useRef<string | null>(null);
  // Diagram last rendered, to skip re-renders when only the notes of the ideas changed.
  const lastViewKeyRef = useRef("");
  // The ideas panel covers the left of the canvas.
  const ideasPanelRef = useRef(false);
  ideasPanelRef.current = showIdeas;
  // Room in the window (phone / tablet / desktop): see layoutMode.ts.
  const screen = useLayoutMode();
  const screenRef = useRef(screen);
  screenRef.current = screen;
  // Phones: the bottom sheet of the open panel is pulled up to (almost) full height.
  const [sheetFull, setSheetFull] = useState(false);
  // The canvas (main or an idea's fork) opens read-only (Excalidraw's view mode), to explore
  // it without moving or drawing anything by mistake; Edit unlocks it.
  // The switch is animated in steps: "closing" (the toolbar folds) → "view" (Excalidraw's view
  // mode, Edit — and the idea's banner — move up in place of the toolbar) → "leaving" (they move
  // back down) → "entering" (the toolbar unfolds) → "edit".
  const [viewPhase, setViewPhase] = useState<ViewPhase>("view");
  const viewPhaseTimerRef = useRef<ReturnType<typeof setTimeout>>(undefined);
  // Not before `pviz init`: the empty canvas is the place to start from. While connecting the
  // project is unknown: view mode, so the toolbar doesn't flash on startup.
  const canView = project?.initialized ?? true;
  const viewing = canView && (viewPhase === "view" || viewPhase === "leaving");
  const viewModeRef = useRef(false);
  viewModeRef.current = viewing;
  const rootRef = useRef<HTMLDivElement>(null);
  const [searchOpen, setSearchOpen] = useState(false);
  // The open search box would reach the banner (measured, only while they share a row).
  const [barOverlaps, setBarOverlaps] = useState(false);
  const forkBarRef = useRef<HTMLDivElement>(null);
  // Excalidraw's toolbar row, where the view-mode button goes (absent in view mode).
  const [toolbarSlot, setToolbarSlot] = useState<HTMLElement | null>(null);

  const projectRef = useRef<Snapshot | null>(null);
  const layoutRef = useRef<Layout>({ nodes: {} });
  // State of the last render, used to detect what the user changed on the canvas.
  const boxesRef = useRef<Record<string, Box>>({});
  // Components hidden in a collapsed group → key of the group's box.
  const hiddenRef = useRef<Record<string, string>>({});
  const generatedIdsRef = useRef<Set<string>>(new Set());
  const generatedTextsRef = useRef<Map<string, string>>(new Map());
  const lastSketchesRef = useRef("");
  const renderSeqRef = useRef(0);
  const fittedRef = useRef(false);
  const persistTimerRef = useRef<ReturnType<typeof setTimeout>>();
  const clickDownRef = useRef<{ x: number; y: number; hand: boolean; header: string | null } | null>(null);
  const selectedRef = useRef<string | null>(null);
  const selectedGroupRef = useRef<string | null>(null);
  const seenPendingRef = useRef<Set<string>>(new Set());
  // Live activity: component id → time (ms) until which its box glows.
  const activeRef = useRef<Map<string, number>>(new Map());
  const glowTimerRef = useRef<ReturnType<typeof setTimeout>>();
  // Box found with the search: its key and until when (ms) it stays highlighted.
  const flashRef = useRef<{ key: string; until: number } | null>(null);
  // Focus: what the last build knows about edges and labels, what is under the pointer
  // (applied, and waiting for HOVER_DELAY_MS), and whether the focus of the open panel
  // was dismissed (Escape, click on empty canvas).
  const focusInfoRef = useRef<FocusInfo | null>(null);
  const hoverRef = useRef<Focus>(NO_HOVER);
  const pendingHoverRef = useRef<Focus>(NO_HOVER);
  const hoverTimerRef = useRef<ReturnType<typeof setTimeout>>();
  const focusTimerRef = useRef<ReturnType<typeof setTimeout>>();
  const focusDismissedRef = useRef(false);

  const notify = useCallback((msg: string) => {
    setToast(msg);
    setTimeout(() => setToast((t) => (t === msg ? null : t)), 4000);
  }, []);

  /** Boxes to light up: active components, or the collapsed group hiding them. */
  const glowKeys = () => new Set([...activeRef.current.keys()].map((id) => hiddenRef.current[id] ?? id));

  /** Halos to draw now: live activity and the box just found with the search. */
  const haloElements = (boxes: Record<string, Box>) => {
    if (flashRef.current && flashRef.current.until <= Date.now()) flashRef.current = null;
    return activityElements(boxes, glowKeys(), flashRef.current?.key);
  };

  /** What is in focus: the box under the pointer, else the box whose panel is open. */
  const focusNow = (): Focus => {
    const { box, edge } = hoverRef.current;
    if (box || focusDismissedRef.current) return { box, edge };
    const cid = selectedRef.current;
    const gid = selectedGroupRef.current;
    return { box: cid ? (hiddenRef.current[cid] ?? cid) : gid ? groupNodeKey(gid) : null, edge };
  };

  /** Rebuilds the generated diagram; sketches come from the server or from the current scene. */
  const render = useCallback(
    async (snap: Snapshot, sketchesFromServer: boolean) => {
      if (!excalidraw) return;
      const seq = ++renderSeqRef.current;
      const source = sourceOf(snap, forkRef.current);
      lastViewKeyRef.current = `${forkRef.current}:${JSON.stringify(source.view)}`;
      const { elements: generated, boxes, hidden, focus } = await buildDiagram(
        source.view,
        layoutRef.current,
        snap.config,
      );
      if (seq !== renderSeqRef.current) return; // a newer render started meanwhile

      let sketches: ExcalidrawElement[];
      if (sketchesFromServer) {
        sketches = restoreElements(
          (source.sketches.elements ?? []) as ExcalidrawElement[],
          null,
        ) as ExcalidrawElement[];
        const files = Object.values(source.sketches.files ?? {}) as BinaryFileData[];
        if (files.length) excalidraw.addFiles(files);
        lastSketchesRef.current = serializeSketches(sketches, source.sketches.files ?? {});
      } else {
        sketches = excalidraw.getSceneElements().filter((e) => !isGenerated(e));
      }

      // Keep the user's arrows attached to generated boxes after a rebuild.
      const byId = new Map(generated.map((e) => [e.id, e as Mutable<ExcalidrawElement>]));
      for (const s of sketches) {
        if (s.type !== "arrow") continue;
        for (const binding of [s.startBinding, s.endBinding]) {
          const target = binding && byId.get(binding.elementId);
          if (target) target.boundElements = [...(target.boundElements ?? []), { id: s.id, type: "arrow" }];
        }
      }

      boxesRef.current = boxes;
      hiddenRef.current = hidden;
      focusInfoRef.current = focus;
      generatedIdsRef.current = new Set(generated.map((e) => e.id));
      generatedTextsRef.current = new Map(
        generated.filter((e) => e.type === "text").map((e) => [e.id, (e as { originalText: string }).originalText]),
      );

      const glow = haloElements(boxes);
      excalidraw.updateScene({
        elements: styleScene([...glow, ...generated, ...sketches], focus, focusNow()),
        captureUpdate: CaptureUpdateAction.NEVER,
      });

      if (!fittedRef.current && generated.length + sketches.length > 0) {
        fittedRef.current = true;
        excalidraw.scrollToContent(undefined, { fitToContent: true, animate: false });
      }
    },
    [excalidraw],
  );

  /** Redraws the halos of the boxes with live activity (without a new layout). */
  const refreshGlow = useCallback(() => {
    if (!excalidraw) return;
    clearTimeout(glowTimerRef.current);
    const appState = excalidraw.getAppState();
    // Don't replace the scene under the user's pointer.
    if (appState.newElement || appState.editingTextElement || appState.selectedElementsAreBeingDragged) {
      glowTimerRef.current = setTimeout(refreshGlow, 300);
      return;
    }
    const now = Date.now();
    for (const [id, until] of activeRef.current) if (until <= now) activeRef.current.delete(id);
    const rest = excalidraw.getSceneElements().filter((e) => !isActivityElement(e));
    excalidraw.updateScene({
      elements: [...haloElements(boxesRef.current), ...rest],
      captureUpdate: CaptureUpdateAction.NEVER,
    });
    // Next change: the end of an activity glow or of the search highlight.
    const deadlines = [...activeRef.current.values()];
    if (flashRef.current) deadlines.push(flashRef.current.until);
    if (deadlines.length) glowTimerRef.current = setTimeout(refreshGlow, Math.max(50, Math.min(...deadlines) - now));
  }, [excalidraw]);

  useEffect(() => () => clearTimeout(glowTimerRef.current), []);

  /** Applies the current focus to the scene (opacity and labels only, no new layout). */
  const applyFocus = useCallback(() => {
    const info = focusInfoRef.current;
    if (!excalidraw || !info) return;
    clearTimeout(focusTimerRef.current);
    const appState = excalidraw.getAppState();
    // Don't replace the scene under the user's pointer.
    if (appState.newElement || appState.editingTextElement || appState.selectedElementsAreBeingDragged) {
      focusTimerRef.current = setTimeout(applyFocus, 300);
      return;
    }
    const scene = excalidraw.getSceneElements();
    const next = styleScene(scene, info, focusNow());
    if (next !== scene) excalidraw.updateScene({ elements: next, captureUpdate: CaptureUpdateAction.NEVER });
  }, [excalidraw]);

  useEffect(
    () => () => {
      clearTimeout(focusTimerRef.current);
      clearTimeout(hoverTimerRef.current);
    },
    [],
  );

  /** The focus follows the pointer after HOVER_DELAY_MS (at once if it goes back). */
  const setHover = useCallback(
    (next: Focus) => {
      const same = (a: Focus) => a.box === next.box && a.edge === next.edge;
      if (same(pendingHoverRef.current)) return;
      pendingHoverRef.current = next;
      clearTimeout(hoverTimerRef.current);
      if (same(hoverRef.current)) return;
      hoverTimerRef.current = setTimeout(() => {
        hoverRef.current = next;
        applyFocus();
      }, HOVER_DELAY_MS);
    },
    [applyFocus],
  );

  const onPointerUpdate = useCallback(
    ({ pointer, button }: { pointer: { x: number; y: number }; button: "down" | "up" }) => {
      const info = focusInfoRef.current;
      if (!excalidraw || !info || button === "down") return;
      const appState = excalidraw.getAppState();
      const tool = appState.activeTool.type;
      if (!viewModeRef.current && tool !== "hand" && tool !== "selection") {
        setHover(NO_HOVER);
        return;
      }
      const { x, y } = pointer;
      const scene = excalidraw.getSceneElements();
      const hit = scene
        .filter((el) => componentIdOf(el) || collapsedGroupIdOf(el))
        .findLast((el) => x >= el.x && x <= el.x + el.width && y >= el.y && y <= el.y + el.height);
      const cid = hit && componentIdOf(hit);
      const gid = hit && collapsedGroupIdOf(hit);
      const box = cid || (gid ? groupNodeKey(gid) : null);
      const edge = box ? null : edgeAt(scene, info, x, y, EDGE_HOVER_PX / appState.zoom.value);
      setHover({ box, edge });
    },
    [excalidraw, setHover],
  );

  /** Leaves the focus (Escape, click on empty canvas); the panel stays open. */
  const dismissFocus = useCallback(() => {
    focusDismissedRef.current = true;
    clearTimeout(hoverTimerRef.current);
    hoverRef.current = NO_HOVER;
    pendingHoverRef.current = NO_HOVER;
    applyFocus();
  }, [applyFocus]);

  // A box selected (panel opened): it gets the focus.
  useEffect(() => {
    focusDismissedRef.current = false;
    applyFocus();
  }, [selected, selectedGroup, applyFocus]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const t = e.target as HTMLElement | null;
      if (e.key !== "Escape" || t?.closest("input, textarea, [contenteditable]")) return;
      dismissFocus();
    };
    // Capture phase: Excalidraw stops Escape from bubbling.
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [dismissFocus]);

  /** Runs the steps of an animated edit/view switch, one after the other. */
  const runViewPhases = useCallback((steps: [ViewPhase, number][]) => {
    clearTimeout(viewPhaseTimerRef.current);
    const next = (i: number) => {
      if (i >= steps.length) return;
      const [phase, ms] = steps[i];
      setViewPhase(phase);
      viewPhaseTimerRef.current = setTimeout(() => next(i + 1), ms);
    };
    next(0);
  }, []);
  const enterViewMode = () => runViewPhases([["closing", TOOLBAR_FOLD_MS], ["view", 0]]);
  const leaveViewMode = () => runViewPhases([["leaving", FORK_BAR_MOVE_MS], ["entering", TOOLBAR_FOLD_MS], ["edit", 0]]);
  useEffect(() => () => clearTimeout(viewPhaseTimerRef.current), []);

  // Follow Excalidraw's toolbar row (it is unmounted in view mode and remounted after).
  useEffect(() => {
    const root = rootRef.current;
    if (!root) return;
    const find = () => setToolbarSlot(root.querySelector<HTMLElement>(".App-toolbar-container"));
    find();
    const observer = new MutationObserver(find);
    observer.observe(root, { childList: true, subtree: true });
    return () => observer.disconnect();
  }, []);

  // Phones: Excalidraw's mobile main menu closes only from its button, and while it is open it
  // swallows every Escape (e.g. the one closing the file preview). A tap elsewhere or Escape
  // closes it, as on desktop.
  useEffect(() => {
    if (screen.mode !== "compact" || !excalidraw) return;
    const menuOpen = () => excalidraw.getAppState().openMenu === "canvas";
    const close = () => excalidraw.updateScene({ appState: { openMenu: null }, captureUpdate: CaptureUpdateAction.NEVER });
    const onPointerDown = (e: PointerEvent) => {
      const t = e.target as Element | null;
      if (menuOpen() && !t?.closest(".dropdown-menu, .main-menu-trigger")) close();
    };
    // Window, capture: before Excalidraw's own listener on the document stops the event.
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape" && menuOpen()) close();
    };
    window.addEventListener("pointerdown", onPointerDown, true);
    window.addEventListener("keydown", onKeyDown, true);
    return () => {
      window.removeEventListener("pointerdown", onPointerDown, true);
      window.removeEventListener("keydown", onKeyDown, true);
    };
  }, [screen.mode, excalidraw]);

  // Tab title, to tell several pviz tabs apart.
  const projectName = project?.name;
  useEffect(() => {
    document.title = projectName ? `pviz · ${projectName}` : "pviz";
  }, [projectName]);

  // Start with the hand tool: the diagram is mostly explored (pan, click a box for its
  // details), drawing is the exception.
  useEffect(() => {
    excalidraw?.setActiveTool({ type: "hand" });
  }, [excalidraw]);

  // Live connection to `pviz serve`.
  useEffect(() => {
    if (!excalidraw) return;
    return connect(
      (msg) => {
        if (msg.type === "activity") {
          const newest = [...msg.events].reverse();
          setActivity((prev) => (msg.history ? newest : [...newest, ...prev]).slice(0, MAX_ACTIVITY));
          if (!msg.history) {
            const until = Date.now() + GLOW_MS;
            const touched = msg.events.flatMap((e) => e.components);
            for (const c of touched) activeRef.current.set(c, until);
            if (touched.length) refreshGlow();
          }
          return;
        }
        const snap = msg.project;
        const changed = new Set<ChangedPart>(msg.changed);
        const all = changed.has("all");
        projectRef.current = snap;
        setProject(snap);
        // A new proposal waiting for approval: show it right away.
        const pending = snap.changesets.filter((c) => c.status === "pending").map((c) => c.id);
        if (pending.some((id) => !seenPendingRef.current.has(id))) {
          selectedRef.current = null;
          selectedGroupRef.current = null;
          setSelected(null);
          setSelectedGroup(null);
          setShowProposals(true);
        }
        seenPendingRef.current = new Set(pending);
        if (forkRef.current) {
          if (!forkOf(snap, forkRef.current)) {
            // The idea (or its fork) is gone: back to the main architecture.
            forkRef.current = null;
            setForkId(null);
            layoutRef.current = structuredClone(snap.layout);
            void render(snap, true);
            return;
          }
          // In fork mode the layout and the sketches of main are not shown.
          if (all) layoutRef.current = structuredClone(sourceOf(snap, forkRef.current).layout);
          const key = `${forkRef.current}:${JSON.stringify(sourceOf(snap, forkRef.current).view)}`;
          if (!all && key === lastViewKeyRef.current) return;
          void render(snap, all);
          return;
        }
        // Notes of the ideas or a branch switch alone do not change the main diagram.
        if (!all && [...changed].every((c) => c === "ideas" || c === "git")) return;
        if (all || changed.has("layout")) layoutRef.current = structuredClone(snap.layout);
        void render(snap, all || changed.has("sketches"));
      },
      setConnected,
    );
  }, [excalidraw, render, refreshGlow]);

  /** Saves the layout of what is on the canvas (main or the idea's fork). */
  const saveLayout = useCallback(() => {
    const ideaId = forkRef.current;
    const layout = layoutRef.current;
    return (ideaId ? api.ideas.saveLayout(ideaId, layout) : api.saveLayout(layout)).catch((e) =>
      notify(`Could not save the layout: ${e.message}`),
    );
  }, [notify]);

  /** Saves moved boxes and sketches; restores generated elements edited by hand. */
  const persist = useCallback(async () => {
    const snap = projectRef.current;
    if (!excalidraw || !snap?.initialized) return;

    const appState = excalidraw.getAppState();
    if (appState.selectedElementsAreBeingDragged || appState.editingTextElement || appState.newElement) {
      persistTimerRef.current = setTimeout(persist, PERSIST_DELAY_MS);
      return;
    }

    const elements = excalidraw.getSceneElements();
    const present = new Map(elements.map((e) => [e.id, e]));

    // Edge labels can be off the canvas: they are shown only in focus.
    const labels = focusInfoRef.current?.labels;
    const expected = (id: string) => present.has(id) || !labels?.has(id);
    const tampered =
      [...generatedIdsRef.current].some((id) => !present.has(id) && !labels?.has(id)) ||
      [...generatedTextsRef.current].some(
        ([id, text]) =>
          expected(id) && (present.get(id) as { originalText?: string } | undefined)?.originalText !== text,
      );

    let moved = false;
    for (const [key, box] of Object.entries(boxesRef.current)) {
      const el = present.get(boxElementId(key));
      if (!el) continue;
      if (Math.abs(el.x - box.x) > 0.5 || Math.abs(el.y - box.y) > 0.5) {
        layoutRef.current.nodes[key] = { x: Math.round(el.x), y: Math.round(el.y) };
        moved = true;
      }
    }
    const ideaId = forkRef.current;
    if (moved) saveLayout();

    const sketches = elements.filter((e) => !isGenerated(e));
    const files = excalidraw.getFiles();
    const json = serializeSketches(sketches, files);
    if (json !== lastSketchesRef.current) {
      lastSketchesRef.current = json;
      (ideaId ? api.ideas.saveSketches(ideaId, JSON.parse(json)) : api.saveSketches(JSON.parse(json))).catch((e) =>
        notify(`Could not save the sketches: ${e.message}`),
      );
    }

    if (tampered) {
      notify(
        ideaId
          ? "In an idea, change boxes from the panel on the right (click a box), or draw new ones and click “Add drawing to idea”."
          : "Generated elements mirror .viz/architecture.yaml: to change them, edit the file or ask the agent.",
      );
    }
    // Re-render to restore tampered elements and to make groups follow moved boxes.
    if (tampered || moved) void render(snap, false);
  }, [excalidraw, notify, render, saveLayout]);

  /** Shows the details of a component (closing the other panels). */
  const openComponent = useCallback((cid: string) => {
    selectedRef.current = cid;
    selectedGroupRef.current = null;
    setSelected(cid);
    setSelectedGroup(null);
    setShowProposals(false);
  }, []);

  /** Shows the members of a collapsed group. */
  const openGroup = useCallback((gid: string) => {
    selectedGroupRef.current = gid;
    selectedRef.current = null;
    setSelectedGroup(gid);
    setSelected(null);
    setShowProposals(false);
  }, []);

  const onChange = useCallback(
    (elements: readonly ExcalidrawElement[], appState: AppState) => {
      if (appState.theme !== theme) setTheme(appState.theme);

      const ids = Object.keys(appState.selectedElementIds).filter((k) => appState.selectedElementIds[k]);
      const sketchIds = new Set(ids);
      setSketchSelection(elements.filter((e) => sketchIds.has(e.id) && !isGenerated(e)).length);
      if (ids.length === 1) {
        const el = elements.find((e) => e.id === ids[0]);
        const cid = el ? componentIdOf(el) : null;
        const gid = el ? collapsedGroupIdOf(el) : null;
        if (cid && cid !== selectedRef.current) openComponent(cid);
        if (gid && gid !== selectedGroupRef.current) openGroup(gid);
      }

      clearTimeout(persistTimerRef.current);
      persistTimerRef.current = setTimeout(persist, PERSIST_DELAY_MS);
    },
    [persist, theme],
  );

  /**
   * Collapses or expands groups; the state is saved in layout.json. The view then frames
   * the group (or the whole diagram when several groups change), unless `scroll` is false.
   */
  const setCollapsed = useCallback(
    async (groups: string[], collapse: boolean, scroll = true) => {
      const snap = projectRef.current;
      if (!snap || !excalidraw) return;
      // The selected box may be about to disappear: don't let it reopen its panel.
      excalidraw.updateScene({ appState: { selectedElementIds: {} }, captureUpdate: CaptureUpdateAction.NEVER });
      const current = new Set(layoutRef.current.collapsed ?? []);
      for (const g of groups) {
        if (collapse) current.add(g);
        else current.delete(g);
      }
      layoutRef.current = { ...layoutRef.current, collapsed: [...current].sort() };
      void saveLayout();
      const view = sourceOf(snap, forkRef.current).view;
      // Panels of what just disappeared from the diagram.
      if (collapse && selectedRef.current && groups.includes(view.architecture.components.find((c) => c.id === selectedRef.current)?.group ?? "")) {
        selectedRef.current = null;
        setSelected(null);
      }
      if (!collapse && selectedGroupRef.current && groups.includes(selectedGroupRef.current)) {
        selectedGroupRef.current = null;
        setSelectedGroup(null);
      }
      await render(snap, false);
      if (!scroll) return;
      const target =
        groups.length === 1
          ? excalidraw.getSceneElements().find((e) => e.id === groupShapeId(groups[0], collapse))
          : undefined;
      excalidraw.scrollToContent(target, { fitToContent: !target || !collapse, animate: true });
    },
    [excalidraw, render, saveLayout],
  );

  const selectComponent = useCallback(
    async (cid: string) => {
      if (!excalidraw) return;
      // Hidden in a collapsed group: expand it first.
      const hiddenIn = hiddenRef.current[cid];
      if (hiddenIn) {
        const snap = projectRef.current;
        const gid = snap && sourceOf(snap, forkRef.current).view.architecture.components.find((c) => c.id === cid)?.group;
        if (gid) await setCollapsed([gid], false, false);
      }
      const el = excalidraw.getSceneElements().find((e) => e.id === componentElementId(cid));
      if (!el) return false;
      // Only bring the box into view and show its details: selecting it on the canvas would
      // open Excalidraw's style panel (colors, stroke...) and switch to the selection tool.
      excalidraw.updateScene({ appState: { selectedElementIds: {} }, captureUpdate: CaptureUpdateAction.NEVER });
      openComponent(cid);
      // Zoom on the box, centered in the part of the canvas not covered by the panels.
      excalidraw.scrollToContent(el, {
        fitToViewport: true,
        viewportZoomFactor: 0.3,
        minZoom: 0.6,
        maxZoom: 1.25,
        animate: true,
        canvasOffsets: panelOffsets(screenRef.current, ideasPanelRef.current, !viewModeRef.current),
      });
      return true;
    },
    [excalidraw, setCollapsed, openComponent],
  );

  /** Highlights a box for a moment, to spot it right away. */
  const flashComponent = useCallback(
    (cid: string) => {
      flashRef.current = { key: hiddenRef.current[cid] ?? cid, until: Date.now() + FLASH_MS };
      refreshGlow();
    },
    [refreshGlow],
  );

  // Clicks without drag, with the selection or the hand tool: the header of a group
  // collapses it. With the hand tool Excalidraw only pans: a click on a box still opens
  // its details, without switching back to the selection tool.
  /** Group whose header (the "▾ label" of an expanded group) is under the pointer. */
  const headerAt = useCallback(
    (e: React.PointerEvent) => {
      if (!excalidraw) return null;
      const { x, y } = viewportCoordsToSceneCoords(e, excalidraw.getAppState());
      const PAD = 6;
      const header = excalidraw
        .getSceneElements()
        .find(
          (el) =>
            groupHeaderIdOf(el) &&
            x >= el.x - PAD &&
            x <= el.x + el.width + PAD &&
            y >= el.y - PAD &&
            y <= el.y + el.height + PAD,
        );
      return header ? groupHeaderIdOf(header) : null;
    },
    [excalidraw],
  );

  const onPointerDownCapture = useCallback(
    (e: React.PointerEvent) => {
      const tool = excalidraw?.getAppState().activeTool.type;
      // View mode pans like the hand tool, whatever tool was active before.
      const hand = viewModeRef.current || tool === "hand";
      if ((!hand && tool !== "selection") || e.button !== 0 || !(e.target instanceof HTMLCanvasElement)) {
        clickDownRef.current = null;
        return;
      }
      const header = headerAt(e);
      // A click on a group header is ours: Excalidraw must not select what lies below.
      if (header) e.stopPropagation();
      clickDownRef.current = { x: e.clientX, y: e.clientY, hand, header };
    },
    [excalidraw, headerAt],
  );

  const onPointerUpCapture = useCallback(
    (e: React.PointerEvent) => {
      const down = clickDownRef.current;
      clickDownRef.current = null;
      if (!down || !excalidraw || Math.hypot(e.clientX - down.x, e.clientY - down.y) > 4) return;
      if (down.header) {
        void setCollapsed([down.header], true);
        return;
      }
      const { x, y } = viewportCoordsToSceneCoords(e, excalidraw.getAppState());
      const hit = excalidraw
        .getSceneElements()
        .filter((el) => componentIdOf(el) || collapsedGroupIdOf(el))
        .findLast((el) => x >= el.x && x <= el.x + el.width && y >= el.y && y <= el.y + el.height);
      if (!hit) dismissFocus();
      else if (focusDismissedRef.current) {
        // Clicked again on a box after leaving the focus: back in focus.
        focusDismissedRef.current = false;
        applyFocus();
      }
      if (!down.hand) return;
      const cid = hit && componentIdOf(hit);
      const gid = hit && collapsedGroupIdOf(hit);
      if (cid) openComponent(cid);
      else if (gid) openGroup(gid);
    },
    [excalidraw, openComponent, openGroup, setCollapsed, dismissFocus, applyFocus],
  );

  const closePanel = useCallback(() => {
    selectedRef.current = null;
    selectedGroupRef.current = null;
    setSelected(null);
    setSelectedGroup(null);
  }, []);

  const resetLayout = useCallback(async () => {
    const snap = projectRef.current;
    if (!snap) return;
    // Positions only: collapsed groups stay collapsed.
    layoutRef.current = { nodes: {}, collapsed: layoutRef.current.collapsed };
    await saveLayout();
    await render(snap, false);
    excalidraw?.scrollToContent(undefined, { fitToContent: true, animate: true });
  }, [excalidraw, render, saveLayout]);

  /** Enters fork mode for an idea (null: back to the main architecture). */
  const showFork = useCallback(
    async (ideaId: string | null) => {
      const snap = projectRef.current;
      if (!snap || ideaId === forkRef.current) return;
      // Save what was edited in the current mode before switching.
      clearTimeout(persistTimerRef.current);
      await persist();
      excalidraw?.updateScene({ appState: { selectedElementIds: {} }, captureUpdate: CaptureUpdateAction.NEVER });
      forkRef.current = ideaId && forkOf(snap, ideaId) ? ideaId : null;
      setForkId(forkRef.current);
      // Whatever is opened (an idea or main) starts in view mode.
      clearTimeout(viewPhaseTimerRef.current);
      setViewPhase("view");
      selectedRef.current = null;
      selectedGroupRef.current = null;
      setSelected(null);
      setSelectedGroup(null);
      layoutRef.current = structuredClone(sourceOf(snap, forkRef.current).layout);
      await render(snap, true);
    },
    [excalidraw, persist, render],
  );

  const selectInIdea = useCallback(
    async (ideaId: string, cid: string) => {
      if (forkRef.current !== ideaId) await showFork(ideaId);
      await selectComponent(cid);
    },
    [showFork, selectComponent],
  );

  const openInEditor = useCallback(
    (path: string, line?: number) => api.open(path, line).catch((e) => notify(e.message)),
    [notify],
  );

  /** Opens the dialog to turn the selected sketches into a proposal. */
  const openDraft = useCallback(() => {
    const snap = projectRef.current;
    if (!excalidraw || !snap) return;
    setDraft(
      draftFromSelection(excalidraw.getSceneElements(), excalidraw.getAppState().selectedElementIds, snap.view.architecture),
    );
  }, [excalidraw]);

  /** Fork mode: the selected drawing becomes part of the fork right away; free text goes to the note. */
  const addDrawingToIdea = useCallback(async () => {
    const snap = projectRef.current;
    const ideaId = forkRef.current;
    const idea = snap?.ideas.find((i) => i.id === ideaId);
    if (!excalidraw || !idea?.fork) return;
    const d = draftFromSelection(
      excalidraw.getSceneElements(),
      excalidraw.getAppState().selectedElementIds,
      idea.fork.view.architecture,
    );
    if (!d.operations.length && !d.extraNote.length) {
      notify("Nothing to add: draw boxes with a text inside, or arrows between boxes, then select them.");
      return;
    }
    try {
      if (d.operations.length) await api.ideas.apply(idea.id, d.operations);
      if (d.extraNote.length) {
        const text = d.extraNote.map((t) => `- ${t}`).join("\n");
        await api.ideas.update(idea.id, { note: idea.note.trim() ? `${idea.note.trimEnd()}\n\n${text}\n` : `${text}\n` });
      }
      const consumed = new Set(d.consumed);
      excalidraw.updateScene({
        elements: excalidraw.getSceneElements().filter((e) => !consumed.has(e.id)),
        appState: { selectedElementIds: {} },
        captureUpdate: CaptureUpdateAction.IMMEDIATELY,
      });
      const n = d.operations.length;
      notify(
        [n && `${n} ${n === 1 ? "change" : "changes"} added to the idea.`, d.extraNote.length && "Text added to the note.", ...d.warnings]
          .filter(Boolean)
          .join(" "),
      );
    } catch (e) {
      notify(`Could not change the idea: ${(e as Error).message}`);
    }
  }, [excalidraw, notify]);

  const createProposal = useCallback(
    async (title: string, note: string) => {
      if (!excalidraw || !draft) return;
      try {
        const { id } = await api.canvasProposal({
          title,
          note: note || undefined,
          operations: draft.operations,
          elements: draft.elements,
        });
        // The drawing now lives in the proposal (shown as a draft in the diagram).
        const consumed = new Set(draft.consumed);
        excalidraw.updateScene({
          elements: excalidraw.getSceneElements().filter((e) => !consumed.has(e.id)),
          appState: { selectedElementIds: {} },
          captureUpdate: CaptureUpdateAction.IMMEDIATELY,
        });
        setDraft(null);
        selectedRef.current = null;
        selectedGroupRef.current = null;
        setSelected(null);
        setSelectedGroup(null);
        setShowProposals(true);
        notify(`${id} saved as a draft: ask your agent to “implement the proposals”.`);
      } catch (e) {
        notify(`Could not create the proposal: ${(e as Error).message}`);
      }
    },
    [excalidraw, draft, notify],
  );

  const initProject = useCallback(() => {
    api.init().catch((e) => notify(`Initialization failed: ${e.message}`));
  }, [notify]);

  const forkIdea = (forkId && project?.ideas.find((i) => i.id === forkId && i.fork)) || null;
  const shownView = project ? sourceOf(project, forkIdea ? forkId : null).view : null;
  // Panels in fork mode read the fork (with its diff marks) instead of the open proposals.
  const shownProject = project && forkIdea?.fork ? { ...project, view: forkIdea.fork.view } : project;
  const component = shownView?.architecture.components.find((c) => c.id === selected) ?? null;
  const group = shownView?.architecture.groups.find((g) => g.id === selectedGroup) ?? null;
  const groupIds = shownView?.architecture.groups.map((g) => g.id) ?? [];
  const implementingIdeas = project?.ideas.filter((i) => i.state === "implementing").length ?? 0;
  const branchIdea = project?.branch ? project.ideas.find((i) => i.branch === project.branch) : undefined;
  const forkLocked = forkIdea?.state === "implementing" || forkIdea?.state === "integrated";

  const openIdeas = (ideaId: string | null = openIdeaId) => {
    if (screen.singlePanel) {
      closePanel();
      setShowProposals(false);
    }
    setShowIdeas(true);
    setOpenIdeaId(ideaId);
  };
  const pendingCount = project?.changesets.filter((c) => c.status === "pending" || c.status === "draft").length ?? 0;
  const openCount = project?.changesets.filter((c) => c.status === "approved" || c.status === "in_progress").length ?? 0;
  useBusyFavicon(openCount > 0);

  const toggleProposals = () => {
    selectedRef.current = null;
    selectedGroupRef.current = null;
    setSelected(null);
    setSelectedGroup(null);
    setShowProposals((v) => !v);
  };

  const review = async (id: string, decision: "approve" | "reject", note: string) => {
    try {
      await api.review(id, decision, note);
      notify(decision === "approve" ? `${id} approved: the agent can proceed.` : `${id} rejected.`);
    } catch (e) {
      notify(`Error: ${(e as Error).message}`);
    }
  };
  // Only one panel fits: a panel opened on the right closes the Ideas.
  const rightPanelOpen = showProposals || selected !== null || selectedGroup !== null;
  useEffect(() => {
    if (screen.singlePanel && rightPanelOpen) setShowIdeas(false);
  }, [screen.singlePanel, rightPanelOpen, selected, selectedGroup]);
  const anyPanelOpen = rightPanelOpen || showIdeas;
  useEffect(() => {
    if (!anyPanelOpen) setSheetFull(false);
  }, [anyPanelOpen]);

  const diagnostics = project?.diagnostics ?? [];
  // In view mode the banner shares the row of the search: when the open box would reach it, the
  // banner moves down a row until the search closes. (Phones held upright: already below.)
  const barUp = viewing && viewPhase === "view";
  const compact = screen.mode === "compact";
  const searchInBarRow = searchOpen && barUp && (!compact || screen.short);
  const measureBar = searchInBarRow && !compact;
  useLayoutEffect(() => {
    if (!measureBar) return;
    const check = () => {
      const bar = forkBarRef.current;
      const search = rootRef.current?.querySelector(".pviz-search");
      if (!bar || !search) return;
      // The box is still growing: use its final width. The bar is centered on the window.
      const boxWidth = parseFloat(getComputedStyle(search).getPropertyValue("--pviz-search-width"));
      const boxLeft = search.getBoundingClientRect().right - boxWidth;
      setBarOverlaps(window.innerWidth / 2 + bar.offsetWidth / 2 + 8 > boxLeft);
    };
    check();
    window.addEventListener("resize", check);
    return () => window.removeEventListener("resize", check);
  }, [measureBar, screen.mode, forkId]);
  // On phones the box takes the whole row.
  const barLowered = searchInBarRow && (compact || barOverlaps);

  const errors = diagnostics.filter((d) => d.level === "error").length;
  const warnings = diagnostics.length - errors;
  const empty = project?.initialized && project.architecture.components.length === 0;

  // pviz's chips: in Excalidraw's top-right slot on wide windows; on narrower ones in pviz's
  // own top bar (Excalidraw's mobile UI drops that slot in view mode).
  const wide = screen.mode === "wide";
  const topChips = project ? (
    <div className="pviz-top-right">

      {project.initialized && sketchSelection > 0 && !forkIdea && (
        <button
          className="pviz-chip-button propose"
          onClick={openDraft}
          title="Turn the selected drawing (boxes with text, arrows) into a change proposal"
        >
          <span className="pviz-ellipsis">Propose from drawing</span>
        </button>
      )}
      {sketchSelection > 0 && forkIdea && !forkLocked && !viewing && (
        <button
          className="pviz-chip-button propose"
          onClick={addDrawingToIdea}
          title="Boxes with text become components of the idea, arrows become edges, free text goes to the note"
        >
          <span className="pviz-ellipsis">Add drawing to idea</span>
        </button>
      )}
      {project.initialized && shownView && shownView.architecture.components.length > 0 && (
        <FileSearch
          project={project}
          components={shownView.architecture.components}
          onPick={async (cid) => {
            setShowProposals(false);
            if (await selectComponent(cid)) flashComponent(cid);
          }}
          onOpenChange={setSearchOpen}
        />
      )}
      {project.initialized && (
        <button
          className={`pviz-chip-button ${pendingCount ? "attention" : ""} ${showProposals ? "active" : ""}`}
          onClick={toggleProposals}
          title="Change proposals"
        >
          Proposals
          {pendingCount > 0 && <span className="pviz-count-badge">{pendingCount}</span>}
          {!pendingCount && openCount > 0 && <span className="pviz-count-badge muted">{openCount}</span>}
        </button>
      )}
      {/* Narrow windows: the branch and the project are in the main menu. */}
      {wide && (
        <>
          {project.branch && (
            <button
              className={`pviz-chip-button pviz-branch-chip ${branchIdea ? "idea" : ""}`}
              title={branchIdea ? `${project.branch}: branch of the idea “${branchIdea.title}”` : `Current git branch: ${project.branch}`}
              onClick={() => branchIdea && openIdeas(branchIdea.id)}
            >
              <span className="pviz-ellipsis">⎇ {project.branch}</span>
            </button>
          )}
          <div className="pviz-project-chip" title={`${project.name}: ${project.root}`}>
            <span className={`pviz-dot ${connected ? "on" : "off"}`} />
            <span className="pviz-ellipsis">{project.name}</span>
          </div>
        </>
      )}
    </div>
  ) : null;
  const ideasChip = project?.initialized ? (
    <button
      className={`pviz-chip-button pviz-ideas-chip ${showIdeas ? "active" : ""}`}
      onClick={() => (showIdeas ? setShowIdeas(false) : openIdeas())}
      title="Ideas: notes and experimental forks of the architecture"
    >
      Ideas
      {implementingIdeas > 0 && <span className="pviz-count-badge muted">{implementingIdeas}</span>}
    </button>
  ) : null;

  return (
    <div
      ref={rootRef}
      className={`pviz-root theme-${theme} pviz-${screen.mode} ${screen.short ? "pviz-short" : ""} ${viewing ? "pviz-viewing" : "pviz-editing"} ${sheetFull ? "pviz-sheet-full" : ""} ${showIdeas ? "pviz-ideas-open" : ""} ${forkIdea ? "pviz-fork-mode" : ""} ${viewPhase === "closing" ? "pviz-toolbar-closing" : ""} ${viewPhase === "entering" ? "pviz-toolbar-entering" : ""}`}
      onPointerDownCapture={onPointerDownCapture}
      onPointerUpCapture={onPointerUpCapture}
      // Off the canvas (panels, toolbars) nothing is under the pointer.
      onPointerMoveCapture={(e) => {
        if (!(e.target instanceof HTMLCanvasElement)) setHover(NO_HOVER);
      }}
      onPointerLeave={() => setHover(NO_HOVER)}
    >
      <Excalidraw
        excalidrawAPI={setExcalidraw}
        onChange={onChange}
        onPointerUpdate={onPointerUpdate}
        langCode="en"
        name={project?.name ?? "pviz"}
        viewModeEnabled={viewing}
        UIOptions={{
          canvasActions: { loadScene: false, saveToActiveFile: false, clearCanvas: false },
        }}
        renderTopRightUI={() => (screen.mode === "wide" ? topChips : null)}
      >
        <MainMenu>
          {!wide && project && (
            <>
              <MainMenu.ItemCustom>
                <div className="pviz-menu-project" title={project.root}>
                  <span className={`pviz-dot ${connected ? "on" : "off"}`} />
                  <b>{project.name}</b>
                  {project.branch && <span className="pviz-menu-branch">⎇ {project.branch}</span>}
                </div>
              </MainMenu.ItemCustom>
              {branchIdea && (
                <MainMenu.Item onSelect={() => openIdeas(branchIdea.id)}>
                  Idea of this branch: {branchIdea.title}
                </MainMenu.Item>
              )}
              <MainMenu.Separator />
            </>
          )}
          {project?.initialized && (
            <>
              <MainMenu.Item onSelect={() => openInEditor(".viz/architecture.yaml")}>
                Open architecture.yaml
              </MainMenu.Item>
              <MainMenu.Item onSelect={resetLayout}>Reset automatic layout</MainMenu.Item>
              {groupIds.length > 0 && (
                <>
                  <MainMenu.Item onSelect={() => setCollapsed(groupIds, true)}>Collapse all groups</MainMenu.Item>
                  <MainMenu.Item onSelect={() => setCollapsed(groupIds, false)}>Expand all groups</MainMenu.Item>
                </>
              )}
              <MainMenu.Separator />
            </>
          )}
          <MainMenu.DefaultItems.SaveAsImage />
          <MainMenu.DefaultItems.Export />
          <MainMenu.DefaultItems.Help />
          <MainMenu.Separator />
          <MainMenu.DefaultItems.ToggleTheme />
          <MainMenu.DefaultItems.ChangeCanvasBackground />
        </MainMenu>

        <WelcomeScreen>
          <WelcomeScreen.Hints.MenuHint />
          <WelcomeScreen.Hints.ToolbarHint />
          <WelcomeScreen.Hints.HelpHint />
          <WelcomeScreen.Center>
            <WelcomeScreen.Center.Logo>
              <Logo />
            </WelcomeScreen.Center.Logo>
            <WelcomeScreen.Center.Heading>
              {!project ? (
                "Connecting to pviz…"
              ) : !project.initialized ? (
                <>
                  This repo has no <code>.viz/</code> folder yet.
                  <br />
                  Initialize it to start tracking the architecture.
                </>
              ) : empty ? (
                <>
                  The architecture of <b>{project.name}</b> is still empty.
                  <br />
                  Ask your agent to describe the project in <code>.viz/architecture.yaml</code>
                  <br />
                  or start drawing: everything updates live.
                </>
              ) : null}
            </WelcomeScreen.Center.Heading>
            <WelcomeScreen.Center.Menu>
              {project && !project.initialized && (
                <WelcomeScreen.Center.MenuItem onSelect={initProject} shortcut={null}>
                  Initialize project
                </WelcomeScreen.Center.MenuItem>
              )}
              {project?.initialized && (
                <WelcomeScreen.Center.MenuItem
                  onSelect={() => openInEditor(".viz/architecture.yaml")}
                  shortcut={null}
                >
                  Open architecture.yaml
                </WelcomeScreen.Center.MenuItem>
              )}
              <WelcomeScreen.Center.MenuItemHelp />
            </WelcomeScreen.Center.Menu>
          </WelcomeScreen.Center>
        </WelcomeScreen>
      </Excalidraw>

      {/* Outside Excalidraw's Footer (which packs its items to the left): always centered. */}
      <div className="pviz-footer">
        {!connected && <span className="pviz-badge offline">Disconnected, reconnecting…</span>}
        {diagnostics.length > 0 && (
          <button
            className={`pviz-badge ${errors ? "error" : "warning"}`}
            onClick={() => setShowDiagnostics((v) => !v)}
          >
            {[
              errors && `${errors} ${errors === 1 ? "error" : "errors"}`,
              warnings && `${warnings} ${warnings === 1 ? "warning" : "warnings"}`,
            ]
              .filter(Boolean)
              .join(" · ")}
          </button>
        )}
      </div>

      {showDiagnostics && diagnostics.length > 0 && (
        <div className="pviz-diagnostics">
          <div className="pviz-diagnostics-header">
            <b>Project problems</b>
            <button className="pviz-icon-button" onClick={() => setShowDiagnostics(false)} aria-label="Close">
              ×
            </button>
          </div>
          <ul>
            {diagnostics.map((d, i) => (
              <li key={i} className={d.level}>
                <span className="pviz-diag-source">{d.source}</span> {d.message}
              </li>
            ))}
          </ul>
        </div>
      )}

      {showProposals && project && (
        <ProposalsPanel
          project={project}
          onClose={() => setShowProposals(false)}
          onSelectComponent={(id) => {
            setShowProposals(false);
            selectComponent(id);
          }}
          onReview={review}
        />
      )}

      {!showProposals && component && project && forkIdea && (
        <ForkComponentPanel
          key={`${forkIdea.id}:${component.id}`}
          idea={forkIdea}
          component={component}
          onClose={closePanel}
          onSelectComponent={selectComponent}
          onCollapseGroup={(gid) => setCollapsed([gid], true)}
          notify={notify}
          viewOnly={viewing}
        />
      )}

      {!showProposals && component && project && !forkIdea && (
        <ComponentPanel
          onShowProposals={toggleProposals}
          component={component}
          project={project}
          activity={activity.filter((a) => a.components.includes(component.id))}
          onClose={closePanel}
          onSelectComponent={selectComponent}
          onPreview={setPreview}
          onOpen={openInEditor}
          onCollapseGroup={(gid) => setCollapsed([gid], true)}
          theme={theme}
        />
      )}

      {!showProposals && group && shownProject && (
        <GroupPanel
          group={group}
          project={shownProject}
          activity={activity}
          onClose={closePanel}
          onSelectComponent={selectComponent}
          onExpand={() => setCollapsed([group.id], false)}
        />
      )}

      {screen.mode === "compact" ? (
        <div className="pviz-topbar">
          {ideasChip}
          {/* Excalidraw's mobile toolbar has no room for the view-mode switch: it sits here. */}
          {canView && !viewing && (
            <button
              className="pviz-view-toggle"
              onClick={enterViewMode}
              disabled={viewPhase !== "edit"}
              title="View mode: explore without changing anything"
              aria-label="View mode"
            >
              <EyeIcon />
            </button>
          )}
          {topChips}
        </div>
      ) : (
        <>
          {ideasChip}
          {screen.mode === "medium" && <div className="pviz-topbar">{topChips}</div>}
        </>
      )}

      {/* Phones: handle on top of the bottom sheet, to pull it up to full height and back. */}
      {screen.mode === "compact" && !screen.short && anyPanelOpen && (
        <button
          className="pviz-sheet-handle"
          onClick={() => setSheetFull((v) => !v)}
          aria-label={sheetFull ? "Shrink the panel" : "Expand the panel"}
          title={sheetFull ? "Shrink the panel" : "Expand the panel"}
        />
      )}

      {showIdeas && project?.initialized && (
        <IdeasPanel
          project={project}
          openId={openIdeaId}
          onOpenIdea={setOpenIdeaId}
          forkId={forkIdea ? forkId : null}
          onShowFork={(id) => void showFork(id)}
          onClose={() => setShowIdeas(false)}
          onSelectComponent={(ideaId, cid) => void selectInIdea(ideaId, cid)}
          onShowProposals={() => {
            if (!showProposals) toggleProposals();
          }}
          notify={notify}
        />
      )}

      {project?.initialized && (
        <div
          ref={forkBarRef}
          className={`pviz-fork-bar ${barUp ? "with-edit" : ""} ${barUp && !barLowered ? "up" : ""}`}
        >
          {forkIdea && (
            <div
              className="pviz-fork-banner"
              title={
                forkLocked
                  ? "The idea is being implemented: its fork is read-only"
                  : viewing
                    ? "You are viewing the fork of an idea: switch to Edit to change it"
                    : "You are editing the fork of an idea: changes don't touch the main architecture"
              }
            >
              <span className="pviz-fork-label">Idea</span>
              <button className="pviz-fork-title" onClick={() => openIdeas(forkIdea.id)} title="Open the note">
                {forkIdea.title}
              </button>
              <span className="pviz-fork-meta">
                {forkLocked
                  ? "read-only"
                  : (() => {
                      const n = forkIdea.fork?.changes.length ?? 0;
                      return n ? `${n} ${n === 1 ? "change" : "changes"}` : "no changes";
                    })()}
              </span>
              <button className="pviz-fork-button" onClick={() => void showFork(null)}>
                Back to main
              </button>
            </div>
          )}
          {!forkIdea && shownView && (
            <div className="pviz-fork-banner main" title="The architecture of the project, from .viz/architecture.yaml">
              <span className="pviz-fork-label">Main</span>
              <button
                className="pviz-fork-title"
                onClick={() => openInEditor(".viz/architecture.yaml")}
                title="Open architecture.yaml in the editor"
              >
                Architecture
              </button>
              <span className="pviz-fork-meta">
                {(() => {
                  const n = shownView.architecture.components.length;
                  const g = shownView.architecture.groups.length;
                  return [`${n} ${n === 1 ? "component" : "components"}`, g && `${g} ${g === 1 ? "group" : "groups"}`]
                    .filter(Boolean)
                    .join(" · ");
                })()}
              </span>
            </div>
          )}
          {/* View mode hides the toolbar: Edit takes its place (right of the banner). */}
          <button
            className="pviz-view-toggle pviz-edit-button"
            onClick={leaveViewMode}
            title={forkIdea ? "Edit mode: move boxes, draw, change the idea" : "Edit mode: move boxes, draw sketches"}
            tabIndex={viewPhase === "view" ? 0 : -1}
            aria-hidden={viewPhase !== "view"}
          >
            <PencilIcon />
            Edit
          </button>
        </div>
      )}

      {/* Edit mode: the switch to view mode sits next to Excalidraw's toolbar. */}
      {canView &&
        !viewing &&
        toolbarSlot &&
        screen.mode !== "compact" &&
        createPortal(
          <button
            className="pviz-view-toggle"
            onClick={enterViewMode}
            disabled={viewPhase !== "edit"}
            title="View mode: explore without changing anything"
            aria-label="View mode"
          >
            <EyeIcon />
          </button>,
          toolbarSlot,
        )}

      {preview && (
        <FilePreview
          target={preview}
          theme={theme}
          onClose={() => setPreview(null)}
          onOpen={openInEditor}
          onNavigate={(path) => setPreview({ path })}
        />
      )}

      {draft && <CanvasProposalDialog draft={draft} onCancel={() => setDraft(null)} onCreate={createProposal} />}

      {toast && <div className="pviz-toast">{toast}</div>}
    </div>
  );
}

/** Period of the tab icon pulse, in ms. */
const FAVICON_PULSE_MS = 2000;

/**
 * While `busy` (a proposal is being implemented), the tab icon fades in and out slowly,
 * so a pviz tab in the background shows that an agent is at work in its project.
 * Browsers do not animate favicons, so the frames are swapped by hand. Background tabs
 * throttle timers to about once a second: the fade then degrades into a slow blink.
 */
function useBusyFavicon(busy: boolean) {
  useEffect(() => {
    const link = document.querySelector<HTMLLinkElement>('link[rel="icon"]');
    if (!busy || !link) return;
    const original = link.href;
    let cancelled = false;
    let timer: number | undefined;
    fetch(original)
      .then((res) => res.text())
      .then((svg) => {
        if (cancelled) return;
        let last = "";
        const tick = () => {
          const phase = (Date.now() % FAVICON_PULSE_MS) / FAVICON_PULSE_MS;
          const opacity = (0.25 + 0.75 * (0.5 + 0.5 * Math.cos(2 * Math.PI * phase))).toFixed(1);
          if (opacity === last) return;
          last = opacity;
          link.href = "data:image/svg+xml," + encodeURIComponent(svg.replace("<g ", `<g opacity="${opacity}" `));
        };
        tick();
        timer = window.setInterval(tick, 100);
      })
      .catch(() => {});
    return () => {
      cancelled = true;
      clearInterval(timer);
      link.href = original;
    };
  }, [busy]);
}

/** Sketch document in Excalidraw file format, with only the files actually used. */
function serializeSketches(elements: readonly ExcalidrawElement[], allFiles: BinaryFiles | Record<string, unknown>) {
  const used: Record<string, unknown> = {};
  for (const e of elements) {
    const fileId = (e as { fileId?: string }).fileId;
    if (fileId && (allFiles as Record<string, unknown>)[fileId]) used[fileId] = (allFiles as Record<string, unknown>)[fileId];
  }
  return JSON.stringify({ type: "excalidraw", version: 2, source: "pviz", elements, files: used });
}
