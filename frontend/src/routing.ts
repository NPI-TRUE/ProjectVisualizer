// Orthogonal edge routing for the diagram, used where ELK's routes are not valid
// (edges whose ends were moved by hand, ELK routes now crossing a moved box).
//
// A* on a sparse grid made of the lines around every box (plus the ports on the box sides
// and the middle of the gaps between boxes). The cost of a path is its length, plus a
// penalty for every bend and for running along an edge already drawn, so paths go around
// the boxes with few bends and without overlapping each other.

export interface Point {
  x: number;
  y: number;
}

export interface RouterBox {
  x: number;
  y: number;
  width: number;
  height: number;
  /** Only rectangles can have ports off the middle of a side. */
  shape: "rectangle" | "ellipse" | "diamond";
}

/** Distance of the grid lines from the boxes, also the length of the first/last segment. */
const MARGIN = 22;
/** Paths may pass this close to a box (in narrow gaps), never closer. */
const CLEARANCE = 6;
const BEND_COST = 50;
/** Cost per pixel of running along an edge already drawn (on top of the length). */
const OVERLAP_COST = 6;
const OVERLAP_FIXED = 40;
/** Ports on a side, as fractions of its length; spread out so edges don't share a start. */
const PORT_FRACTIONS = [0.5, 0.3, 0.7];
const PORT_REUSE_COST = 45;
/** Segments closer than this are considered on top of each other. */
const BUCKET = 4;

// Directions: right, down, left, up.
const DX = [1, 0, -1, 0];
const DY = [0, 1, 0, -1];
type Side = 0 | 1 | 2 | 3; // the outward direction of a box side

const round = (v: number) => Math.round(v * 2) / 2;

/** True if the segment a→b passes through the rectangle (inflated by `pad`). */
function segmentHitsRect(a: Point, b: Point, r: { x: number; y: number; width: number; height: number }, pad: number) {
  // Liang–Barsky clipping.
  const xmin = r.x - pad;
  const xmax = r.x + r.width + pad;
  const ymin = r.y - pad;
  const ymax = r.y + r.height + pad;
  const dx = b.x - a.x;
  const dy = b.y - a.y;
  let t0 = 0;
  let t1 = 1;
  const clip = (p: number, q: number) => {
    if (p === 0) return q >= 0;
    const t = q / p;
    if (p < 0) {
      if (t > t1) return false;
      if (t > t0) t0 = t;
    } else {
      if (t < t0) return false;
      if (t < t1) t1 = t;
    }
    return true;
  };
  return (
    clip(-dx, a.x - xmin) && clip(dx, xmax - a.x) && clip(-dy, a.y - ymin) && clip(dy, ymax - a.y) && t1 - t0 > 1e-6
  );
}

/** True if a route passes through the box. */
export function pathHitsBox(points: Point[], box: RouterBox) {
  for (let i = 0; i < points.length - 1; i++) {
    if (segmentHitsRect(points[i], points[i + 1], box, -1)) return true;
  }
  return false;
}

class MinHeap {
  private items: { key: number; state: number }[] = [];
  get size() {
    return this.items.length;
  }
  push(key: number, state: number) {
    const a = this.items;
    a.push({ key, state });
    let i = a.length - 1;
    while (i > 0) {
      const p = (i - 1) >> 1;
      if (a[p].key <= a[i].key) break;
      [a[p], a[i]] = [a[i], a[p]];
      i = p;
    }
  }
  pop() {
    const a = this.items;
    const top = a[0];
    const last = a.pop()!;
    if (a.length) {
      a[0] = last;
      let i = 0;
      for (;;) {
        const l = 2 * i + 1;
        const r = l + 1;
        let m = i;
        if (l < a.length && a[l].key < a[m].key) m = l;
        if (r < a.length && a[r].key < a[m].key) m = r;
        if (m === i) break;
        [a[m], a[i]] = [a[i], a[m]];
        i = m;
      }
    }
    return top;
  }
}

interface Port {
  /** On the box border. */
  at: Point;
  /** MARGIN away from the border, on the grid. */
  stub: Point;
  side: Side;
  id: string;
}

export class OrthogonalRouter {
  private readonly boxes: Record<string, RouterBox>;
  private readonly xs: number[];
  private readonly ys: number[];
  private readonly xIndex = new Map<number, number>();
  private readonly yIndex = new Map<number, number>();
  private readonly free: Uint8Array;
  /** Drawn segments, by rounded coordinate: horizontal ones by y, vertical ones by x. */
  private readonly horizontal = new Map<number, [number, number][]>();
  private readonly vertical = new Map<number, [number, number][]>();
  private readonly portUse = new Map<string, number>();

  constructor(boxes: Record<string, RouterBox>) {
    this.boxes = boxes;
    const list = Object.values(boxes);
    const xs = new Set<number>();
    const ys = new Set<number>();
    const borderXs: number[] = [];
    const borderYs: number[] = [];
    for (const b of list) {
      borderXs.push(b.x - MARGIN, b.x + b.width + MARGIN);
      borderYs.push(b.y - MARGIN, b.y + b.height + MARGIN);
      for (const f of PORT_FRACTIONS) {
        xs.add(round(b.x + b.width * f));
        ys.add(round(b.y + b.height * f));
      }
    }
    for (const v of borderXs) xs.add(round(v));
    for (const v of borderYs) ys.add(round(v));
    // Channels in the middle of the gaps between boxes.
    const middles = (vals: number[], out: Set<number>) => {
      const s = [...new Set(vals.map(round))].sort((a, b) => a - b);
      for (let i = 0; i < s.length - 1; i++) out.add(round((s[i] + s[i + 1]) / 2));
    };
    middles(borderXs, xs);
    middles(borderYs, ys);
    this.xs = [...xs].sort((a, b) => a - b);
    this.ys = [...ys].sort((a, b) => a - b);
    this.xs.forEach((v, i) => this.xIndex.set(v, i));
    this.ys.forEach((v, i) => this.yIndex.set(v, i));

    // Grid points not inside any box.
    const nx = this.xs.length;
    this.free = new Uint8Array(nx * this.ys.length).fill(1);
    for (const b of list) {
      const x0 = b.x - CLEARANCE;
      const x1 = b.x + b.width + CLEARANCE;
      const y0 = b.y - CLEARANCE;
      const y1 = b.y + b.height + CLEARANCE;
      for (let yi = 0; yi < this.ys.length; yi++) {
        const y = this.ys[yi];
        if (y <= y0 || y >= y1) continue;
        for (let xi = 0; xi < nx; xi++) {
          const x = this.xs[xi];
          if (x > x0 && x < x1) this.free[yi * nx + xi] = 0;
        }
      }
    }
  }

  /** Registers a drawn path, so that later routes avoid running along it. */
  addPath(points: Point[]) {
    for (let i = 0; i < points.length - 1; i++) {
      const a = points[i];
      const b = points[i + 1];
      if (Math.abs(a.y - b.y) < 0.5) {
        push(this.horizontal, Math.round(a.y / BUCKET), [Math.min(a.x, b.x), Math.max(a.x, b.x)]);
      } else if (Math.abs(a.x - b.x) < 0.5) {
        push(this.vertical, Math.round(a.x / BUCKET), [Math.min(a.y, b.y), Math.max(a.y, b.y)]);
      }
    }
  }

  private overlap(horizontal: boolean, at: number, from: number, to: number) {
    const map = horizontal ? this.horizontal : this.vertical;
    const key = Math.round(at / BUCKET);
    const lo = Math.min(from, to);
    const hi = Math.max(from, to);
    let len = 0;
    for (let k = key - 1; k <= key + 1; k++) {
      for (const [a, b] of map.get(k) ?? []) len += Math.max(0, Math.min(b, hi) - Math.max(a, lo));
    }
    return len;
  }

  private ports(key: string): Port[] {
    const b = this.boxes[key];
    const fractions = b.shape === "rectangle" ? PORT_FRACTIONS : [0.5];
    const out: Port[] = [];
    for (const side of [0, 1, 2, 3] as Side[]) {
      for (const f of fractions) {
        let at: Point;
        if (side === 0) at = { x: b.x + b.width, y: b.y + b.height * f };
        else if (side === 2) at = { x: b.x, y: b.y + b.height * f };
        else if (side === 1) at = { x: b.x + b.width * f, y: b.y + b.height };
        else at = { x: b.x + b.width * f, y: b.y };
        at = { x: round(at.x), y: round(at.y) };
        const stub = { x: round(at.x + DX[side] * MARGIN), y: round(at.y + DY[side] * MARGIN) };
        out.push({ at, stub, side, id: `${key}:${side}:${f}` });
      }
    }
    return out;
  }

  private node(p: Point) {
    const xi = this.xIndex.get(p.x);
    const yi = this.yIndex.get(p.y);
    if (xi === undefined || yi === undefined) return -1;
    const id = yi * this.xs.length + xi;
    return this.free[id] ? id : -1;
  }

  /** Orthogonal route between two boxes (border to border), or null if there is none. */
  route(from: string, to: string): Point[] | null {
    if (!this.boxes[from] || !this.boxes[to]) return null;
    const nx = this.xs.length;
    const nodes = nx * this.ys.length;
    const cost = new Float64Array(nodes * 4).fill(Infinity);
    const prev = new Int32Array(nodes * 4).fill(-1);
    const heap = new MinHeap();
    const startPort = new Map<number, Port>();

    const targets = new Map<number, Port[]>();
    for (const p of this.ports(to)) {
      const n = this.node(p.stub);
      if (n >= 0) targets.set(n, [...(targets.get(n) ?? []), p]);
    }
    if (!targets.size) return null;
    const targetPoints = [...targets.values()].flat().map((p) => p.stub);
    const h = (n: number) => {
      const x = this.xs[n % nx];
      const y = this.ys[Math.floor(n / nx)];
      let best = Infinity;
      for (const t of targetPoints) best = Math.min(best, Math.abs(t.x - x) + Math.abs(t.y - y));
      return best;
    };

    for (const p of this.ports(from)) {
      const n = this.node(p.stub);
      if (n < 0) continue;
      const state = n * 4 + p.side;
      const c = MARGIN + (this.portUse.get(p.id) ?? 0) * PORT_REUSE_COST;
      if (c < cost[state]) {
        cost[state] = c;
        startPort.set(state, p);
        heap.push(c + h(n), state);
      }
    }

    // Best complete path: reaching a target stub, then the last segment into the box.
    let best = Infinity;
    let bestState = -1;
    let bestEnd: Port | null = null;

    while (heap.size) {
      const { key, state } = heap.pop();
      if (key >= best) break;
      const g = cost[state];
      if (key - h(state >> 2) > g + 1e-9) continue; // stale entry
      const n = state >> 2;
      const dir = state & 3;

      const ends = targets.get(n);
      if (ends) {
        for (const p of ends) {
          const inward = (p.side + 2) % 4;
          const total = g + (dir === inward ? 0 : BEND_COST) + MARGIN + (this.portUse.get(p.id) ?? 0) * PORT_REUSE_COST;
          if (dir !== p.side && total < best) {
            best = total;
            bestState = state;
            bestEnd = p;
          }
        }
      }

      const xi = n % nx;
      const yi = Math.floor(n / nx);
      for (let d = 0; d < 4; d++) {
        if (d === (dir + 2) % 4) continue; // no U-turns
        const nxi = xi + DX[d];
        const nyi = yi + DY[d];
        if (nxi < 0 || nyi < 0 || nxi >= nx || nyi >= this.ys.length) continue;
        const m = nyi * nx + nxi;
        if (!this.free[m]) continue;
        const horizontal = d % 2 === 0;
        const len = horizontal ? Math.abs(this.xs[nxi] - this.xs[xi]) : Math.abs(this.ys[nyi] - this.ys[yi]);
        const over = horizontal
          ? this.overlap(true, this.ys[yi], this.xs[xi], this.xs[nxi])
          : this.overlap(false, this.xs[xi], this.ys[yi], this.ys[nyi]);
        const c =
          g + len + (d === dir ? 0 : BEND_COST) + (over > 0 ? OVERLAP_FIXED + over * OVERLAP_COST : 0);
        const next = m * 4 + d;
        if (c < cost[next]) {
          cost[next] = c;
          prev[next] = state;
          heap.push(c + h(m), next);
        }
      }
    }
    if (bestState < 0 || !bestEnd) return null;

    const path: Point[] = [bestEnd.at];
    let s = bestState;
    for (;;) {
      const n = s >> 2;
      path.push({ x: this.xs[n % nx], y: this.ys[Math.floor(n / nx)] });
      if (prev[s] < 0) break;
      s = prev[s];
    }
    const start = startPort.get(s)!;
    path.push(start.at);
    path.reverse();

    this.portUse.set(start.id, (this.portUse.get(start.id) ?? 0) + 1);
    this.portUse.set(bestEnd.id, (this.portUse.get(bestEnd.id) ?? 0) + 1);
    return simplify(path);
  }
}

function push<K, V>(map: Map<K, V[]>, key: K, value: V) {
  const list = map.get(key);
  if (list) list.push(value);
  else map.set(key, [value]);
}

/** Drops the points in the middle of straight runs. */
function simplify(points: Point[]) {
  const out: Point[] = [];
  for (const p of points) {
    const n = out.length;
    if (n && out[n - 1].x === p.x && out[n - 1].y === p.y) continue;
    if (n >= 2) {
      const a = out[n - 2];
      const b = out[n - 1];
      if ((a.x === b.x && b.x === p.x) || (a.y === b.y && b.y === p.y)) {
        out[n - 1] = p;
        continue;
      }
    }
    out.push(p);
  }
  return out;
}
