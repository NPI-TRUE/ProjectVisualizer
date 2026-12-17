import { useCallback, useEffect, useRef, useState } from "react";
import {
  CaptureUpdateAction,
  Excalidraw,
  Footer,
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

import { api, connect, type Activity, type ChangedPart, type Layout, type Snapshot } from "./api";
import {
  activityElements,
  buildDiagram,
  componentElementId,
  componentIdOf,
  isActivityElement,
  isGenerated,
  type Box,
} from "./diagram";
import { ComponentPanel } from "./ComponentPanel";
import { ProposalsPanel } from "./ProposalsPanel";
import { FilePreview, type PreviewTarget } from "./FilePreview";
import { CanvasProposalDialog, draftFromSelection, type CanvasDraft } from "./CanvasProposal";
import { Logo } from "./Logo";
import "./styles.css";

const PERSIST_DELAY_MS = 500;
/** How long a box glows after one of its files changed. */
const GLOW_MS = 5000;
const MAX_ACTIVITY = 300;

type Mutable<T> = { -readonly [K in keyof T]: T[K] };

export default function App() {
  const [excalidraw, setExcalidraw] = useState<ExcalidrawImperativeAPI | null>(null);
  const [project, setProject] = useState<Snapshot | null>(null);
  const [connected, setConnected] = useState(false);
  const [selected, setSelected] = useState<string | null>(null);
  const [showProposals, setShowProposals] = useState(false);
  const [preview, setPreview] = useState<PreviewTarget | null>(null);
  const [activity, setActivity] = useState<Activity[]>([]);
  const [sketchSelection, setSketchSelection] = useState(0);
  const [draft, setDraft] = useState<CanvasDraft | null>(null);
  const [showDiagnostics, setShowDiagnostics] = useState(false);
  const [toast, setToast] = useState<string | null>(null);
  const [theme, setTheme] = useState<"light" | "dark">("light");

  const projectRef = useRef<Snapshot | null>(null);
  const layoutRef = useRef<Layout>({ nodes: {} });
  // State of the last render, used to detect what the user changed on the canvas.
  const boxesRef = useRef<Record<string, Box>>({});
  const generatedIdsRef = useRef<Set<string>>(new Set());
  const generatedTextsRef = useRef<Map<string, string>>(new Map());
  const lastSketchesRef = useRef("");
  const renderSeqRef = useRef(0);
  const fittedRef = useRef(false);
  const persistTimerRef = useRef<ReturnType<typeof setTimeout>>();
  const handDownRef = useRef<{ x: number; y: number } | null>(null);
  const selectedRef = useRef<string | null>(null);
  const seenPendingRef = useRef<Set<string>>(new Set());
  // Live activity: component id → time (ms) until which its box glows.
  const activeRef = useRef<Map<string, number>>(new Map());
  const glowTimerRef = useRef<ReturnType<typeof setTimeout>>();

  const notify = useCallback((msg: string) => {
    setToast(msg);
    setTimeout(() => setToast((t) => (t === msg ? null : t)), 4000);
  }, []);

  /** Rebuilds the generated diagram; sketches come from the server or from the current scene. */
  const render = useCallback(
    async (snap: Snapshot, sketchesFromServer: boolean) => {
      if (!excalidraw) return;
      const seq = ++renderSeqRef.current;
      const { elements: generated, boxes } = await buildDiagram(snap.view, layoutRef.current, snap.config);
      if (seq !== renderSeqRef.current) return; // a newer render started meanwhile

      let sketches: ExcalidrawElement[];
      if (sketchesFromServer) {
        sketches = restoreElements(
          (snap.sketches.elements ?? []) as ExcalidrawElement[],
          null,
        ) as ExcalidrawElement[];
        const files = Object.values(snap.sketches.files ?? {}) as BinaryFileData[];
        if (files.length) excalidraw.addFiles(files);
        lastSketchesRef.current = serializeSketches(sketches, snap.sketches.files ?? {});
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
      generatedIdsRef.current = new Set(generated.map((e) => e.id));
      generatedTextsRef.current = new Map(
        generated.filter((e) => e.type === "text").map((e) => [e.id, (e as { originalText: string }).originalText]),
      );

      const glow = activityElements(boxes, activeRef.current.keys());
      excalidraw.updateScene({
        elements: [...glow, ...generated, ...sketches],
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
      elements: [...activityElements(boxesRef.current, activeRef.current.keys()), ...rest],
      captureUpdate: CaptureUpdateAction.NEVER,
    });
    if (activeRef.current.size) {
      const next = Math.min(...activeRef.current.values()) - now;
      glowTimerRef.current = setTimeout(refreshGlow, Math.max(50, next));
    }
  }, [excalidraw]);

  useEffect(() => () => clearTimeout(glowTimerRef.current), []);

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
          setSelected(null);
          setShowProposals(true);
        }
        seenPendingRef.current = new Set(pending);
        if (all || changed.has("layout")) layoutRef.current = structuredClone(snap.layout);
        void render(snap, all || changed.has("sketches"));
      },
      setConnected,
    );
  }, [excalidraw, render, refreshGlow]);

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

    const tampered =
      [...generatedIdsRef.current].some((id) => !present.has(id)) ||
      [...generatedTextsRef.current].some(
        ([id, text]) => (present.get(id) as { originalText?: string } | undefined)?.originalText !== text,
      );

    let moved = false;
    for (const [cid, box] of Object.entries(boxesRef.current)) {
      const el = present.get(componentElementId(cid));
      if (!el) continue;
      if (Math.abs(el.x - box.x) > 0.5 || Math.abs(el.y - box.y) > 0.5) {
        layoutRef.current.nodes[cid] = { x: Math.round(el.x), y: Math.round(el.y) };
        moved = true;
      }
    }
    if (moved) {
      api.saveLayout(layoutRef.current).catch((e) => notify(`Could not save the layout: ${e.message}`));
    }

    const sketches = elements.filter((e) => !isGenerated(e));
    const files = excalidraw.getFiles();
    const json = serializeSketches(sketches, files);
    if (json !== lastSketchesRef.current) {
      lastSketchesRef.current = json;
      api.saveSketches(JSON.parse(json)).catch((e) => notify(`Could not save the sketches: ${e.message}`));
    }

    if (tampered) {
      notify(
        "Generated elements mirror .viz/architecture.yaml: to change them, edit the file or ask the agent.",
      );
    }
    // Re-render to restore tampered elements and to make groups follow moved boxes.
    if (tampered || moved) void render(snap, false);
  }, [excalidraw, notify, render]);

  const onChange = useCallback(
    (elements: readonly ExcalidrawElement[], appState: AppState) => {
      if (appState.theme !== theme) setTheme(appState.theme);

      const ids = Object.keys(appState.selectedElementIds).filter((k) => appState.selectedElementIds[k]);
      const sketchIds = new Set(ids);
      setSketchSelection(elements.filter((e) => sketchIds.has(e.id) && !isGenerated(e)).length);
      if (ids.length === 1) {
        const el = elements.find((e) => e.id === ids[0]);
        const cid = el ? componentIdOf(el) : null;
        if (cid && cid !== selectedRef.current) {
          selectedRef.current = cid;
          setSelected(cid);
          setShowProposals(false);
        }
      }

      clearTimeout(persistTimerRef.current);
      persistTimerRef.current = setTimeout(persist, PERSIST_DELAY_MS);
    },
    [persist, theme],
  );

  const selectComponent = useCallback(
    (cid: string) => {
      if (!excalidraw) return;
      const el = excalidraw.getSceneElements().find((e) => e.id === componentElementId(cid));
      if (!el) return;
      excalidraw.updateScene({
        appState: { selectedElementIds: { [el.id]: true } },
        captureUpdate: CaptureUpdateAction.NEVER,
      });
      excalidraw.scrollToContent(el, { animate: true });
    },
    [excalidraw],
  );

  // With the hand tool Excalidraw only pans: a click (no drag) on a box still
  // opens its details, without switching back to the selection tool.
  const onPointerDownCapture = useCallback(
    (e: React.PointerEvent) => {
      const isHand = excalidraw?.getAppState().activeTool.type === "hand";
      handDownRef.current =
        isHand && e.button === 0 && e.target instanceof HTMLCanvasElement
          ? { x: e.clientX, y: e.clientY }
          : null;
    },
    [excalidraw],
  );

  const onPointerUpCapture = useCallback(
    (e: React.PointerEvent) => {
      const down = handDownRef.current;
      handDownRef.current = null;
      if (!down || !excalidraw || Math.hypot(e.clientX - down.x, e.clientY - down.y) > 4) return;
      const { x, y } = viewportCoordsToSceneCoords(e, excalidraw.getAppState());
      const hit = excalidraw
        .getSceneElements()
        .filter((el) => el.id.startsWith(componentElementId("")))
        .findLast((el) => x >= el.x && x <= el.x + el.width && y >= el.y && y <= el.y + el.height);
      const cid = hit && componentIdOf(hit);
      if (cid) {
        selectedRef.current = cid;
        setSelected(cid);
        setShowProposals(false);
      }
    },
    [excalidraw],
  );

  const closePanel = useCallback(() => {
    selectedRef.current = null;
    setSelected(null);
  }, []);

  const resetLayout = useCallback(async () => {
    const snap = projectRef.current;
    if (!snap) return;
    layoutRef.current = { nodes: {} };
    await api.saveLayout(layoutRef.current);
    await render(snap, false);
    excalidraw?.scrollToContent(undefined, { fitToContent: true, animate: true });
  }, [excalidraw, render]);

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
        setSelected(null);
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

  const component = project?.view.architecture.components.find((c) => c.id === selected) ?? null;
  const pendingCount = project?.changesets.filter((c) => c.status === "pending" || c.status === "draft").length ?? 0;
  const openCount = project?.changesets.filter((c) => c.status === "approved" || c.status === "in_progress").length ?? 0;

  const toggleProposals = () => {
    selectedRef.current = null;
    setSelected(null);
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
  const diagnostics = project?.diagnostics ?? [];
  const errors = diagnostics.filter((d) => d.level === "error").length;
  const warnings = diagnostics.length - errors;
  const empty = project?.initialized && project.architecture.components.length === 0;

  return (
    <div
      className={`pviz-root theme-${theme}`}
      onPointerDownCapture={onPointerDownCapture}
      onPointerUpCapture={onPointerUpCapture}
    >
      <Excalidraw
        excalidrawAPI={setExcalidraw}
        onChange={onChange}
        langCode="en"
        name={project?.name ?? "pviz"}
        UIOptions={{
          canvasActions: { loadScene: false, saveToActiveFile: false, clearCanvas: false },
        }}
        renderTopRightUI={() =>
          project ? (
            <div className="pviz-top-right">
              {project.initialized && sketchSelection > 0 && (
                <button
                  className="pviz-chip-button propose"
                  onClick={openDraft}
                  title="Turn the selected drawing (boxes with text, arrows) into a change proposal"
                >
                  Propose from drawing
                </button>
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
              <div className="pviz-project-chip" title={project.root}>
                <span className={`pviz-dot ${connected ? "on" : "off"}`} />
                {project.name}
              </div>
            </div>
          ) : null
        }
      >
        <MainMenu>
          {project?.initialized && (
            <>
              <MainMenu.Item onSelect={() => openInEditor(".viz/architecture.yaml")}>
                Open architecture.yaml
              </MainMenu.Item>
              <MainMenu.Item onSelect={resetLayout}>Reset automatic layout</MainMenu.Item>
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

        <Footer>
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
        </Footer>
      </Excalidraw>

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

      {!showProposals && component && project && (
        <ComponentPanel
          onShowProposals={toggleProposals}
          component={component}
          project={project}
          activity={activity.filter((a) => a.components.includes(component.id))}
          onClose={closePanel}
          onSelectComponent={selectComponent}
          onPreview={setPreview}
          onOpen={openInEditor}
        />
      )}

      {preview && (
        <FilePreview target={preview} onClose={() => setPreview(null)} onOpen={openInEditor} />
      )}

      {draft && <CanvasProposalDialog draft={draft} onCancel={() => setDraft(null)} onCreate={createProposal} />}

      {toast && <div className="pviz-toast">{toast}</div>}
    </div>
  );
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
