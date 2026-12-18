import { useCallback, useEffect, useMemo, useState } from "react";
import uPlot from "uplot";
import { api, type Component, type RunSummary, type Series } from "./api";
import { MAX_PLOTTED_RUNS, MetricChart, RUN_COLORS, formatValue } from "./MetricChart";

/** Metrics charted when the component does not list its own `metrics`. */
const MAX_AUTO_METRICS = 12;
const MAX_POINTS = 1000;

interface Props {
  component: Component;
  theme: "light" | "dark";
}

/**
 * "Experiments" section of the component panel: linked runs and one chart per metric.
 * Render it with `key={component.id}` so another component starts from a fresh state.
 */
export function RunsSection({ component, theme }: Props) {
  const [runs, setRuns] = useState<RunSummary[] | null>(null);
  const [warnings, setWarnings] = useState<string[]>([]);
  const [error, setError] = useState<string | null>(null);
  /** Plotted runs → color slot. A run keeps its color while it stays plotted. */
  const [slots, setSlots] = useState<Record<string, number>>({});
  /** Loaded series, keyed by run id; `keys` tells which metrics were requested. */
  const [loaded, setLoaded] = useState<Record<string, { keys: string; series: Series }>>({});
  const [refresh, setRefresh] = useState(0);
  const [logScale, setLogScale] = useState(false);

  useEffect(() => {
    let alive = true;
    api
      .runs(component.id)
      .then((res) => {
        if (!alive) return;
        const sorted = [...res.runs].sort((a, b) => runTime(b).localeCompare(runTime(a)));
        setRuns(sorted);
        setWarnings(res.warnings);
        setError(null);
        // Keep the plotted runs that still exist; by default the most recent ones.
        setSlots((prev) => {
          const ids = new Set(sorted.map((r) => r.id));
          const kept = Object.fromEntries(Object.entries(prev).filter(([id]) => ids.has(id)));
          if (Object.keys(kept).length > 0) return kept;
          return Object.fromEntries(sorted.slice(0, MAX_PLOTTED_RUNS).map((r, i) => [r.id, i]));
        });
      })
      .catch((e) => alive && setError(String(e.message ?? e)));
    return () => {
      alive = false;
    };
  }, [component.id, refresh]);

  const plotted = useMemo(() => (runs ?? []).filter((r) => r.id in slots), [runs, slots]);

  const metrics = useMemo(() => {
    if (component.metrics && component.metrics.length > 0) return component.metrics;
    const all = new Set(plotted.flatMap((r) => r.metrics));
    return [...all].sort();
  }, [component.metrics, plotted]);
  const charted = metrics.slice(0, MAX_AUTO_METRICS);
  const keysKey = charted.join(",");

  // Load the series of the plotted runs (again after a refresh or when the metrics change).
  useEffect(() => {
    let alive = true;
    for (const run of plotted) {
      const have = loaded[run.id];
      if (have && have.keys === keysKey) continue;
      api
        .runMetrics(run.id, charted, MAX_POINTS)
        .then((res) => alive && setLoaded((l) => ({ ...l, [run.id]: { keys: keysKey, series: res.series } })))
        .catch((e) => alive && setError(String(e.message ?? e)));
    }
    return () => {
      alive = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [plotted, keysKey]);

  const reload = useCallback(() => {
    setLoaded({});
    setRefresh((n) => n + 1);
  }, []);

  const toggle = (id: string) =>
    setSlots((prev) => {
      if (id in prev) {
        const rest = { ...prev };
        delete rest[id];
        return rest;
      }
      const used = new Set(Object.values(prev));
      const free = [...Array(MAX_PLOTTED_RUNS).keys()].find((i) => !used.has(i));
      return free === undefined ? prev : { ...prev, [id]: free };
    });

  const hasLink = !!component.runs || (component.metrics?.length ?? 0) > 0;
  if (runs === null && !error) return null;
  if (!hasLink && runs !== null && runs.length === 0) return null;

  const colors = RUN_COLORS[theme];
  const full = Object.keys(slots).length >= MAX_PLOTTED_RUNS;

  return (
    <section className="pviz-runs">
      <h3>
        Experiments
        <span className="pviz-runs-actions">
          <button
            className={`pviz-small-button ${logScale ? "active" : ""}`}
            onClick={() => setLogScale((v) => !v)}
            title="Logarithmic y axis (positive values only)"
          >
            log
          </button>
          <button className="pviz-small-button" onClick={reload} title="Reload the runs">
            ↻
          </button>
        </span>
      </h3>

      {error && <p className="pviz-error">{error}</p>}
      {warnings.map((w) => (
        <p key={w} className="pviz-empty">
          ⚠ {w}
        </p>
      ))}

      {runs && runs.length === 0 && (
        <p className="pviz-empty">
          {component.runs ? (
            <>
              No runs match <code>{component.runs}</code>.
            </>
          ) : (
            <>No linked runs.</>
          )}{" "}
          Runs are read from the sources in <code>runs</code> of <code>.viz/config.yaml</code>.
        </p>
      )}

      {runs && runs.length > 0 && (
        <ul className="pviz-run-list">
          {runs.map((r) => {
            const slot = slots[r.id];
            const on = slot !== undefined;
            return (
              <li key={r.id}>
                <button
                  className={`pviz-run ${on ? "on" : ""}`}
                  onClick={() => toggle(r.id)}
                  disabled={!on && full}
                  title={
                    !on && full
                      ? `At most ${MAX_PLOTTED_RUNS} runs at once: hide one first`
                      : `${on ? "Hide" : "Show"} ${r.path}`
                  }
                >
                  <i style={on ? { background: colors[slot] } : undefined} />
                  <span className="pviz-run-name">{r.name ?? r.id}</span>
                  {r.status && <span className={`pviz-run-status ${r.status}`}>{r.status}</span>}
                  <span className="pviz-run-steps">{r.rows} steps</span>
                </button>
              </li>
            );
          })}
        </ul>
      )}

      {plotted.length > 0 && metrics.length > MAX_AUTO_METRICS && (
        <p className="pviz-empty">
          Showing {MAX_AUTO_METRICS} of {metrics.length} metrics: list the ones to chart in the{" "}
          <code>metrics</code> of the component.
        </p>
      )}

      {plotted.length > 0 &&
        charted.map((key) => (
          <MetricBlock
            key={key}
            metric={key}
            runs={plotted}
            loaded={loaded}
            slots={slots}
            colors={colors}
            theme={theme}
            syncKey={`pviz-runs-${component.id}`}
            logScale={logScale}
          />
        ))}
    </section>
  );
}

function MetricBlock({
  metric,
  runs,
  loaded,
  slots,
  colors,
  theme,
  syncKey,
  logScale,
}: {
  metric: string;
  runs: RunSummary[];
  loaded: Record<string, { series: Series }>;
  slots: Record<string, number>;
  colors: string[];
  theme: "light" | "dark";
  syncKey: string;
  logScale: boolean;
}) {
  const withData = useMemo(
    () => runs.filter((r) => loaded[r.id]?.series.metrics[metric]?.some((v) => v != null)),
    [runs, loaded, metric],
  );
  const data = useMemo(() => {
    const tables: uPlot.AlignedData[] = withData.map((r) => {
      const s = loaded[r.id].series;
      const col = s.metrics[metric];
      const xs: number[] = [];
      const ys: (number | null)[] = [];
      col.forEach((v, i) => {
        if (v == null || (logScale && v <= 0)) return;
        xs.push(s.step[i]);
        ys.push(v);
      });
      return [xs, ys];
    });
    return tables.length > 0 ? uPlot.join(tables) : null;
  }, [withData, loaded, metric, logScale]);

  const missing = runs.filter((r) => !r.metrics.includes(metric));
  return (
    <div className="pviz-metric">
      <div className="pviz-metric-title">{metric}</div>
      {data ? (
        <MetricChart
          series={withData.map((r) => ({ label: r.name ?? r.id, color: colors[slots[r.id]] }))}
          data={data}
          theme={theme}
          syncKey={syncKey}
          logScale={logScale}
        />
      ) : (
        <p className="pviz-empty">
          {runs.some((r) => r.metrics.includes(metric) && !loaded[r.id]) ? "Loading…" : "No values logged yet."}
        </p>
      )}
      {data && (
        <details className="pviz-metric-values">
          <summary>Values</summary>
          <table>
            <thead>
              <tr>
                <th>Run</th>
                <th>Last</th>
                <th>Min</th>
                <th>Max</th>
              </tr>
            </thead>
            <tbody>
              {withData.map((r) => {
                const vals = loaded[r.id].series.metrics[metric].filter((v): v is number => v != null);
                return (
                  <tr key={r.id}>
                    <td>
                      <span className="pviz-run-cell">
                        <i style={{ background: colors[slots[r.id]] }} />
                        <span>{r.name ?? r.id}</span>
                      </span>
                    </td>
                    <td>{formatValue(r.last[metric])}</td>
                    <td>{formatValue(Math.min(...vals))}</td>
                    <td>{formatValue(Math.max(...vals))}</td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </details>
      )}
      {missing.length > 0 && missing.length < runs.length && (
        <p className="pviz-metric-missing">Not logged by {missing.map((r) => r.name ?? r.id).join(", ")}</p>
      )}
    </div>
  );
}

/** Sort key: newest runs first. */
function runTime(r: RunSummary) {
  return r.started ?? r.updated ?? r.id;
}
