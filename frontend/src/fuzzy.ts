/**
 * Fuzzy matching for the search box.
 *
 * - `fuzzyMatch`: fzf-style matching for short identifiers (file names, paths, labels): the
 *   characters of the pattern must appear in order; consecutive characters and characters at
 *   word boundaries score more, gaps score less.
 * - `matchWord`: word-level matching for prose (descriptions), where a subsequence over the
 *   whole text would match almost anything: the token must match a single word (exactly, as a
 *   prefix, as a substring, as a subsequence or with one typo).
 */

export interface FuzzyMatch {
  score: number;
  /** Indexes of the matched characters in the text. */
  positions: number[];
}

const SCORE_MATCH = 16;
const BONUS_BOUNDARY = 10;
const BONUS_CAMEL = 8;
const BONUS_CONSECUTIVE = 6;
const FIRST_CHAR_MULT = 2;
const GAP_START = 3;
const GAP_EXTENSION = 1;

const SEPARATOR = /[/\\_\-.\s:,;()]/;
const isLower = (c: string) => c !== c.toUpperCase() && c === c.toLowerCase();
const isUpper = (c: string) => c !== c.toLowerCase() && c === c.toUpperCase();
const isDigit = (c: string) => c >= "0" && c <= "9";

/** Bonus for matching the character at `i`: start of the text, of a word, of a camelCase hump. */
function charBonus(text: string, i: number): number {
  if (i === 0) return BONUS_BOUNDARY;
  const prev = text[i - 1];
  const cur = text[i];
  if (SEPARATOR.test(prev)) return BONUS_BOUNDARY;
  if (isLower(prev) && isUpper(cur)) return BONUS_CAMEL;
  if (!isDigit(prev) && isDigit(cur)) return BONUS_CAMEL;
  return 0;
}

/**
 * Best alignment of `pattern` in `text` (case-insensitive), or null if the characters of the
 * pattern don't appear in order. Dynamic programming over (pattern char, text position).
 */
export function fuzzyMatch(pattern: string, text: string): FuzzyMatch | null {
  const pat = pattern.toLowerCase();
  const lower = text.toLowerCase();
  const m = pat.length;
  const n = lower.length;
  if (m === 0) return { score: 0, positions: [] };
  if (m > n) return null;

  // Cheap rejection: most texts don't contain the pattern as a subsequence.
  for (let i = 0, j = 0; i < m; i++, j++) {
    j = lower.indexOf(pat[i], j);
    if (j < 0) return null;
  }

  const bonus = new Array<number>(n);
  for (let j = 0; j < n; j++) bonus[j] = charBonus(text, j);

  // score[i][j]: best score with pattern[i] matched at text[j]; from[i][j]: where pattern[i-1] was.
  // run[i][j]: bonus of the first character of the consecutive run ending at (i, j).
  const score: Float64Array[] = [];
  const from: Int32Array[] = [];
  const run: Float64Array[] = [];
  for (let i = 0; i < m; i++) {
    const s = new Float64Array(n).fill(-Infinity);
    const f = new Int32Array(n).fill(-1);
    const r = new Float64Array(n);
    const ps = i > 0 ? score[i - 1] : null;
    const pr = i > 0 ? run[i - 1] : null;
    // Best previous match at k <= j - 2 (a gap of at least one character), net of the gap penalty.
    let gapBest = -Infinity;
    let gapFrom = -1;
    for (let j = i; j < n; j++) {
      if (ps && j >= 2) {
        gapBest -= GAP_EXTENSION;
        const cand = ps[j - 2] - GAP_START;
        if (cand > gapBest) {
          gapBest = cand;
          gapFrom = j - 2;
        }
      }
      if (lower[j] !== pat[i]) continue;
      if (!ps || !pr) {
        s[j] = SCORE_MATCH + bonus[j] * FIRST_CHAR_MULT;
        r[j] = bonus[j];
        continue;
      }
      if (ps[j - 1] > -Infinity) {
        const runBonus = Math.max(pr[j - 1], bonus[j]);
        s[j] = ps[j - 1] + SCORE_MATCH + Math.max(runBonus, BONUS_CONSECUTIVE);
        f[j] = j - 1;
        r[j] = runBonus;
      }
      if (gapBest > -Infinity) {
        const cand = gapBest + SCORE_MATCH + bonus[j];
        if (cand > s[j]) {
          s[j] = cand;
          f[j] = gapFrom;
          r[j] = bonus[j];
        }
      }
    }
    score.push(s);
    from.push(f);
    run.push(r);
  }

  const last = score[m - 1];
  let end = -1;
  for (let j = 0; j < n; j++) if (last[j] > -Infinity && (end < 0 || last[j] > last[end])) end = j;
  if (end < 0) return null;
  const positions = new Array<number>(m);
  for (let i = m - 1, j = end; i >= 0; i--) {
    positions[i] = j;
    j = from[i][j];
  }
  return { score: last[end], positions };
}

export interface Word {
  /** Lowercased. */
  text: string;
  start: number;
  end: number;
}

/** Words (letters and digits) of a text, with their offsets. */
export function splitWords(text: string): Word[] {
  const words: Word[] = [];
  for (const m of text.matchAll(/[\p{L}\p{N}]+/gu)) {
    const start = m.index ?? 0;
    words.push({ text: m[0].toLowerCase(), start, end: start + m[0].length });
  }
  return words;
}

/** Optimal string alignment distance (edits + adjacent transpositions), stopping past `max`. */
function editDistance(a: string, b: string, max: number): number {
  if (Math.abs(a.length - b.length) > max) return max + 1;
  let prev2: number[] = [];
  let prev = Array.from({ length: b.length + 1 }, (_, j) => j);
  for (let i = 1; i <= a.length; i++) {
    const cur = [i];
    let rowMin = i;
    for (let j = 1; j <= b.length; j++) {
      const cost = a[i - 1] === b[j - 1] ? 0 : 1;
      let d = Math.min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + cost);
      if (i > 1 && j > 1 && a[i - 1] === b[j - 2] && a[i - 2] === b[j - 1]) d = Math.min(d, prev2[j - 2] + 1);
      cur.push(d);
      rowMin = Math.min(rowMin, d);
    }
    if (rowMin > max) return max + 1;
    prev2 = prev;
    prev = cur;
  }
  return prev[b.length];
}

function isSubsequence(pat: string, text: string): boolean {
  let i = 0;
  for (let j = 0; j < text.length && i < pat.length; j++) if (text[j] === pat[i]) i++;
  return i === pat.length;
}

/** Score of `token` (lowercased) against one word, or 0. Scaled by the token length. */
function wordScore(token: string, word: string): number {
  const len = token.length;
  if (word === token) return 20 * len;
  if (word.startsWith(token)) return 16 * len;
  if (len >= 3 && word.includes(token)) return 12 * len;
  if (len >= 3 && word[0] === token[0] && isSubsequence(token, word)) return 9 * len;
  if (len >= 4) {
    // One typo, against the whole word or against its prefix (the user is still typing).
    if (editDistance(token, word, 1) <= 1) return 7 * len;
    if (word.length > len && editDistance(token, word.slice(0, len), 1) <= 1) return 6 * len;
  }
  return 0;
}

/** Best word of `words` matched by `token`, or null. */
export function matchWord(token: string, words: Word[]): { score: number; word: Word } | null {
  const t = token.toLowerCase();
  let best: { score: number; word: Word } | null = null;
  for (const w of words) {
    const s = wordScore(t, w.text);
    if (s > 0 && (!best || s > best.score)) best = { score: s, word: w };
  }
  return best;
}
