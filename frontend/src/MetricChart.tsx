import { useEffect, useRef } from "react";
import uPlot from "uplot";
import "uplot/dist/uPlot.min.css";

/**
 * Categorical palette for runs, assigned in this fixed order (validated for color vision
 * deficiencies on the adjacent pairs, light on #ffffff and dark on pviz's #232329).
 * At most 8 runs are plotted at once: a 9th color is never generated.
 */
export const RUN_COLORS = {
  light: ["#257de0", "#f47230", "#00b894", "#f2a600", "#ee7fac", "#008a17", "#6a4ce2", "#ec4647"],
  dark: ["#338ced", "#e76624", "#00a888", "#d28e05", "#e24d8b", "#0aac23", "#9887ef", "#eb6263"],
};
export const MAX_PLOTTED_RUNS = RUN_COLORS.light.length;

const CHROME = {
  light: { ink: "#6b6b76", grid: "#ececf1", axis: "#c2c2c8" },
  dark: { ink: "#a0a0aa", grid: "#33333c", axis: "#4a4a54" },
};

export interface ChartSeries {
  label: string;
  color: string;
}

interface Props {
  /** One series per run, in the order of the columns of `data` after x. */
  series: ChartSeries[];
  /** `[x, y1, y2, ...]` with a shared x (see `uPlot.join`). */
  data: uPlot.AlignedData;
  theme: "light" | "dark";
  /** Charts with the same key share the crosshair. */
  syncKey?: string;
  height?: number;
  logScale?: boolean;
}

/** Line chart of one metric across runs: crosshair and tooltip on hover. */
export function MetricChart({ series, data, theme, syncKey, height = 150, logScale }: Props) {
  const box = useRef<HTMLDivElement>(null);
  const tip = useRef<HTMLDivElement>(null);
  const plot = useRef<uPlot | null>(null);
  const shape = `${series.map((s) => s.label + s.color).join("|")}|${theme}|${syncKey}|${height}|${logScale}`;

  // (Re)create the chart when the series, theme or size options change.
  useEffect(() => {
    const el = box.current;
    if (!el) return;
    const chrome = CHROME[theme];
    const axis: uPlot.Axis = {
      stroke: chrome.ink,
      font: "11px system-ui, sans-serif",
      grid: { stroke: chrome.grid, width: 1 },
      ticks: { stroke: chrome.axis, width: 1, size: 4 },
    };
    const opts: uPlot.Options = {
      width: Math.max(el.clientWidth, 100),
      height,
      legend: { show: false },
      cursor: {
        sync: syncKey ? { key: syncKey } : undefined,
        points: { size: 8, width: 2 },
        drag: { x: true, y: false, setScale: true },
      },
      scales: { x: { time: false }, y: logScale ? { distr: 3 } : {} },
      axes: [
        { ...axis, size: 30, values: (_u, ticks) => ticks.map(formatValue) },
        { ...axis, size: 46, values: (_u, ticks) => ticks.map(formatValue) },
      ],
      series: [
        { label: "step" },
        ...series.map((s) => ({ label: s.label, stroke: s.color, width: 2, spanGaps: true })),
      ],
      hooks: {
        setCursor: [(u) => renderTooltip(u, tip.current, series)],
      },
    };
    const u = new uPlot(opts, data, el);
    plot.current = u;
    const ro = new ResizeObserver(() => {
      if (el.clientWidth > 0) u.setSize({ width: el.clientWidth, height });
    });
    ro.observe(el);
    return () => {
      ro.disconnect();
      u.destroy();
      plot.current = null;
    };
    // `data` is applied by the effect below; `shape` covers the other props.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [shape]);

  useEffect(() => {
    plot.current?.setData(data);
  }, [data]);

  return (
    <div className="pviz-chart">
      <div ref={box} />
      <div ref={tip} className="pviz-chart-tip" hidden />
    </div>
  );
}

function renderTooltip(u: uPlot, tip: HTMLDivElement | null, series: ChartSeries[]) {
  if (!tip) return;
  const idx = u.cursor.idx;
  if (idx == null || u.cursor.left == null || u.cursor.left < 0) {
    tip.hidden = true;
    return;
  }
  const rows: string[] = [];
  for (let i = 1; i < u.series.length; i++) {
    const v = u.data[i][idx];
    if (v == null) continue;
    const s = series[i - 1];
    rows.push(
      `<div><i style="background:${s.color}"></i><span>${escapeHtml(s.label)}</span><b>${formatValue(v)}</b></div>`,
    );
  }
  if (rows.length === 0) {
    tip.hidden = true;
    return;
  }
  tip.innerHTML = `<div class="pviz-chart-tip-x">step ${formatValue(u.data[0][idx])}</div>${rows.join("")}`;
  tip.hidden = false;
  const left = u.over.offsetLeft + u.cursor.left;
  const flip = u.cursor.left > u.bbox.width / uPlot.pxRatio / 2;
  tip.style.left = flip ? "" : `${left + 12}px`;
  tip.style.right = flip ? `${u.root.clientWidth - left + 12}px` : "";
  tip.style.top = `${u.over.offsetTop + 4}px`;
}

const compact = new Intl.NumberFormat("en", { maximumSignificantDigits: 3, notation: "compact" });

/** Short numbers for axes and tooltips: 1.23k, 0.0421, 3.1e-5. */
export function formatValue(v: number | null | undefined): string {
  if (v == null || !Number.isFinite(v)) return "–";
  const a = Math.abs(v);
  if (a !== 0 && a < 1e-3) return v.toExponential(1);
  if (a < 1000) return String(Number(v.toPrecision(3)));
  return compact.format(v);
}

function escapeHtml(s: string) {
  return s.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]!);
}
