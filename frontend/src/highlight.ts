// Syntax highlighting with Shiki (the TextMate grammars of VS Code), shared by the file preview
// and the code blocks of rendered markdown.
//
// Everything is loaded lazily: the Shiki core and the themes on the first highlight, each
// grammar the first time a file in that language is opened. Only the curated languages below
// are bundled (all the grammars would add ~11 MB to the binary).

import type { CSSProperties } from "react";
import type { HighlighterCore, LanguageRegistration, ThemedToken } from "shiki/core";

export type Tokens = ThemedToken[][];

type Grammar = { default: LanguageRegistration[] };

// Shiki language id → grammar module.
const LANGS: Record<string, () => Promise<Grammar>> = {
  astro: () => import("shiki/langs/astro.mjs"),
  bat: () => import("shiki/langs/bat.mjs"),
  c: () => import("shiki/langs/c.mjs"),
  clojure: () => import("shiki/langs/clojure.mjs"),
  cmake: () => import("shiki/langs/cmake.mjs"),
  cpp: () => import("shiki/langs/cpp.mjs"),
  csharp: () => import("shiki/langs/csharp.mjs"),
  css: () => import("shiki/langs/css.mjs"),
  csv: () => import("shiki/langs/csv.mjs"),
  dart: () => import("shiki/langs/dart.mjs"),
  diff: () => import("shiki/langs/diff.mjs"),
  dockerfile: () => import("shiki/langs/dockerfile.mjs"),
  dotenv: () => import("shiki/langs/dotenv.mjs"),
  elixir: () => import("shiki/langs/elixir.mjs"),
  fish: () => import("shiki/langs/fish.mjs"),
  glsl: () => import("shiki/langs/glsl.mjs"),
  go: () => import("shiki/langs/go.mjs"),
  graphql: () => import("shiki/langs/graphql.mjs"),
  haskell: () => import("shiki/langs/haskell.mjs"),
  hcl: () => import("shiki/langs/hcl.mjs"),
  html: () => import("shiki/langs/html.mjs"),
  ini: () => import("shiki/langs/ini.mjs"),
  java: () => import("shiki/langs/java.mjs"),
  javascript: () => import("shiki/langs/javascript.mjs"),
  json: () => import("shiki/langs/json.mjs"),
  json5: () => import("shiki/langs/json5.mjs"),
  jsonc: () => import("shiki/langs/jsonc.mjs"),
  jsonl: () => import("shiki/langs/jsonl.mjs"),
  jsx: () => import("shiki/langs/jsx.mjs"),
  julia: () => import("shiki/langs/julia.mjs"),
  kotlin: () => import("shiki/langs/kotlin.mjs"),
  latex: () => import("shiki/langs/latex.mjs"),
  less: () => import("shiki/langs/less.mjs"),
  lua: () => import("shiki/langs/lua.mjs"),
  make: () => import("shiki/langs/make.mjs"),
  markdown: () => import("shiki/langs/markdown.mjs"),
  mdx: () => import("shiki/langs/mdx.mjs"),
  mermaid: () => import("shiki/langs/mermaid.mjs"),
  nix: () => import("shiki/langs/nix.mjs"),
  "objective-c": () => import("shiki/langs/objective-c.mjs"),
  ocaml: () => import("shiki/langs/ocaml.mjs"),
  perl: () => import("shiki/langs/perl.mjs"),
  php: () => import("shiki/langs/php.mjs"),
  powershell: () => import("shiki/langs/powershell.mjs"),
  proto: () => import("shiki/langs/proto.mjs"),
  python: () => import("shiki/langs/python.mjs"),
  r: () => import("shiki/langs/r.mjs"),
  ruby: () => import("shiki/langs/ruby.mjs"),
  rust: () => import("shiki/langs/rust.mjs"),
  scala: () => import("shiki/langs/scala.mjs"),
  scss: () => import("shiki/langs/scss.mjs"),
  shellscript: () => import("shiki/langs/shellscript.mjs"),
  sql: () => import("shiki/langs/sql.mjs"),
  svelte: () => import("shiki/langs/svelte.mjs"),
  swift: () => import("shiki/langs/swift.mjs"),
  terraform: () => import("shiki/langs/terraform.mjs"),
  toml: () => import("shiki/langs/toml.mjs"),
  tsx: () => import("shiki/langs/tsx.mjs"),
  typescript: () => import("shiki/langs/typescript.mjs"),
  vue: () => import("shiki/langs/vue.mjs"),
  wgsl: () => import("shiki/langs/wgsl.mjs"),
  xml: () => import("shiki/langs/xml.mjs"),
  yaml: () => import("shiki/langs/yaml.mjs"),
  zig: () => import("shiki/langs/zig.mjs"),
};

// Other names (file extensions, fence info strings) → Shiki language id.
const ALIASES: Record<string, string> = {
  bash: "shellscript", sh: "shellscript", zsh: "shellscript", shell: "shellscript", console: "shellscript",
  bats: "shellscript", ps1: "powershell", psm1: "powershell", cmd: "bat", batch: "bat",
  js: "javascript", mjs: "javascript", cjs: "javascript", node: "javascript",
  ts: "typescript", mts: "typescript", cts: "typescript",
  py: "python", pyi: "python", pyw: "python", rs: "rust", rb: "ruby", kt: "kotlin", kts: "kotlin",
  cs: "csharp", "c#": "csharp", h: "c", cc: "cpp", cxx: "cpp", hpp: "cpp", hh: "cpp", hxx: "cpp",
  "c++": "cpp", cu: "cpp", cuh: "cpp", m: "objective-c", mm: "objective-c", objc: "objective-c",
  yml: "yaml", md: "markdown", markdown: "markdown", htm: "html", xhtml: "html", svg: "xml",
  xsd: "xml", plist: "xml", sass: "scss", jsonl: "jsonl", ndjson: "jsonl", geojson: "json",
  ipynb: "json", webmanifest: "json", cfg: "ini", conf: "ini", properties: "ini", env: "dotenv",
  tf: "terraform", tfvars: "terraform", hs: "haskell", ex: "elixir", exs: "elixir", ml: "ocaml",
  mli: "ocaml", clj: "clojure", cljs: "clojure", edn: "clojure", pl: "perl", pm: "perl",
  jl: "julia", tex: "latex", sty: "latex", mk: "make", makefile: "make", docker: "dockerfile",
  gql: "graphql", protobuf: "proto", patch: "diff", vert: "glsl", frag: "glsl", glslx: "glsl",
  mmd: "mermaid", sc: "scala", golang: "go",
};

// Files recognised by their name rather than their extension.
const FILENAMES: Record<string, string> = {
  dockerfile: "dockerfile", containerfile: "dockerfile", makefile: "make", gnumakefile: "make",
  "cmakelists.txt": "cmake", ".bashrc": "shellscript", ".zshrc": "shellscript", ".profile": "shellscript",
  ".gitconfig": "ini", ".editorconfig": "ini", "cargo.lock": "toml", "pipfile": "toml",
  gemfile: "ruby", rakefile: "ruby", "justfile": "make",
};

/** Shiki language id for a fence info string or an extension, if it is supported. */
export function resolveLang(name: string | undefined | null): string | null {
  if (!name) return null;
  const n = name.toLowerCase();
  const id = ALIASES[n] ?? n;
  return id in LANGS ? id : null;
}

/** Shiki language id for a project file, from its name or extension. */
export function langForPath(path: string): string | null {
  const name = path.split("/").pop()!.toLowerCase();
  if (FILENAMES[name]) return FILENAMES[name];
  if (name.startsWith(".env")) return "dotenv";
  if (name.startsWith("dockerfile")) return "dockerfile";
  const dot = name.lastIndexOf(".");
  return dot > 0 ? resolveLang(name.slice(dot + 1)) : null;
}

/** Bigger inputs are shown without colors: tokenizing them would freeze the UI. */
const MAX_CHARS = 400_000;

let highlighter: Promise<HighlighterCore> | null = null;
const loading = new Map<string, Promise<void>>();

function getHighlighter(): Promise<HighlighterCore> {
  highlighter ??= (async () => {
    const [{ createHighlighterCore }, { createJavaScriptRegexEngine }, light, dark] = await Promise.all([
      import("shiki/core"),
      import("shiki/engine/javascript"),
      import("shiki/themes/github-light.mjs"),
      import("shiki/themes/github-dark.mjs"),
    ]);
    return createHighlighterCore({
      themes: [light.default, dark.default],
      langs: [],
      engine: createJavaScriptRegexEngine({ forgiving: true }),
    });
  })();
  return highlighter;
}

async function loadLang(h: HighlighterCore, lang: string): Promise<void> {
  if (h.getLoadedLanguages().includes(lang)) return;
  let p = loading.get(lang);
  if (!p) {
    p = LANGS[lang]().then((m) => h.loadLanguage(m.default));
    loading.set(lang, p);
  }
  await p;
}

/**
 * Tokens of `code`, one array per line, with both the light and the dark colors (as the
 * `--shiki-light` / `--shiki-dark` CSS variables, see `tokenStyle`). `null` when the language is
 * not supported or the input is too big.
 */
export async function highlight(code: string, lang: string | null): Promise<Tokens | null> {
  if (!lang || !(lang in LANGS) || code.length > MAX_CHARS) return null;
  try {
    const h = await getHighlighter();
    await loadLang(h, lang);
    return h.codeToTokens(code, {
      lang,
      themes: { light: "github-light", dark: "github-dark" },
      defaultColor: false,
      tokenizeMaxLineLength: 2000,
    }).tokens;
  } catch (e) {
    console.warn(`pviz: highlighting failed (${lang})`, e);
    return null;
  }
}

/** Inline style of a token: CSS variables picked up by the `.pviz-tok` rules (light/dark). */
export function tokenStyle(t: ThemedToken): CSSProperties | undefined {
  return t.htmlStyle as CSSProperties | undefined;
}
