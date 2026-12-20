import { Fragment, useEffect, useMemo, useState, type ReactNode, type Ref } from "react";
import ReactMarkdown, { type Components, type ExtraProps } from "react-markdown";
import remarkGfm from "remark-gfm";
import { highlight, resolveLang, tokenStyle, type Tokens } from "./highlight";

interface Props {
  /** Path of the markdown file, to resolve its relative links. */
  path: string;
  content: string;
  theme: "light" | "dark";
  containerRef?: Ref<HTMLDivElement>;
  /** Double-click on a block: open the file in the editor at that (source) line. */
  onOpenLine: (line: number) => void;
  /** Click on a relative link to another project file. */
  onNavigate?: (path: string) => void;
}

/**
 * Rendered view of a markdown file (GitHub flavour: tables, task lists, strikethrough...).
 * Code blocks are highlighted like in the file preview and ```mermaid blocks are drawn.
 * Every block carries the `data-line` of its first source line, so the outline and
 * "open in editor" keep working. Raw HTML in the source is not rendered.
 */
export function MarkdownView({ path, content, theme, containerRef, onOpenLine, onNavigate }: Props) {
  // YAML front matter: shown as a highlighted block, the rest is rendered as markdown.
  const { frontMatter, body, offset } = useMemo(() => splitFrontMatter(content), [content]);

  const components = useMemo<Components>(() => {
    const line = (node: ExtraProps["node"]) => (node?.position ? node.position.start.line + offset : undefined);
    const block =
      <T extends keyof JSX.IntrinsicElements>(Tag: T) =>
      ({ node, ...rest }: JSX.IntrinsicElements[T] & ExtraProps) => {
        const El = Tag as unknown as (p: object) => ReactNode;
        return <El {...rest} data-line={line(node)} />;
      };
    const heading =
      <T extends "h1" | "h2" | "h3" | "h4" | "h5" | "h6">(Tag: T) =>
      ({ node, ...rest }: JSX.IntrinsicElements[T] & ExtraProps) => {
        const El = Tag as unknown as (p: object) => ReactNode;
        return <El {...rest} data-line={line(node)} data-slug={slug(textOf(node))} />;
      };
    return {
      h1: heading("h1"),
      h2: heading("h2"),
      h3: heading("h3"),
      h4: heading("h4"),
      h5: heading("h5"),
      h6: heading("h6"),
      p: block("p"),
      ul: block("ul"),
      ol: block("ol"),
      li: block("li"),
      blockquote: block("blockquote"),
      table: ({ node, ...rest }) => (
        <div className="pviz-md-table" data-line={line(node)}>
          <table {...rest} />
        </div>
      ),
      hr: block("hr"),
      pre: ({ node }) => {
        const code = node?.children[0];
        if (!code || code.type !== "element") return null;
        const classes = (code.properties.className as string[] | undefined) ?? [];
        const lang = classes.find((c) => c.startsWith("language-"))?.slice("language-".length);
        const text = textOf(code).replace(/\n$/, "");
        return lang?.toLowerCase() === "mermaid" ? (
          <Mermaid code={text} theme={theme} line={line(node)} />
        ) : (
          <CodeBlock code={text} lang={lang} line={line(node)} />
        );
      },
      a: ({ node: _node, href, children, ...rest }) => {
        if (!href) return <a {...rest}>{children}</a>;
        if (/^[a-z][a-z0-9+.-]*:/i.test(href)) {
          return (
            <a {...rest} href={href} target="_blank" rel="noopener noreferrer">
              {children}
            </a>
          );
        }
        return (
          <a
            {...rest}
            href={href}
            title={href}
            onClick={(e) => {
              e.preventDefault();
              if (href.startsWith("#")) {
                const root = (e.currentTarget as HTMLElement).closest(".pviz-md-file");
                const target = root?.querySelector(`[data-slug="${CSS.escape(href.slice(1).toLowerCase())}"]`);
                target?.scrollIntoView({ block: "start", behavior: "smooth" });
              } else {
                const file = resolvePath(path, href);
                if (file) onNavigate?.(file);
              }
            }}
          >
            {children}
          </a>
        );
      },
      img: ({ node: _node, src, alt, ...rest }) =>
        typeof src === "string" && /^(https?:|data:image\/)/i.test(src) ? (
          <img {...rest} src={src} alt={alt} />
        ) : (
          <span className="pviz-md-img" title={typeof src === "string" ? src : undefined}>
            [image{alt ? `: ${alt}` : ""}]
          </span>
        ),
    };
  }, [offset, path, theme, onNavigate]);

  return (
    <div
      className="pviz-md-file"
      ref={containerRef}
      onDoubleClick={(e) => {
        const el = (e.target as HTMLElement).closest<HTMLElement>("[data-line]");
        if (el?.dataset.line) onOpenLine(Number(el.dataset.line));
      }}
    >
      <article className="pviz-md-article">
        {frontMatter !== null && <CodeBlock code={frontMatter} lang="yaml" line={2} className="pviz-md-frontmatter" />}
        <ReactMarkdown remarkPlugins={[remarkGfm]} components={components}>
          {body}
        </ReactMarkdown>
      </article>
    </div>
  );
}

function CodeBlock({ code, lang, line, className }: { code: string; lang?: string; line?: number; className?: string }) {
  const [tokens, setTokens] = useState<Tokens | null>(null);
  useEffect(() => {
    let current = true;
    setTokens(null);
    highlight(code, resolveLang(lang)).then((t) => current && setTokens(t));
    return () => {
      current = false;
    };
  }, [code, lang]);

  return (
    <div className={`pviz-md-code ${className ?? ""}`} data-line={line}>
      {lang && <span className="pviz-md-code-lang">{lang}</span>}
      <pre>
        <code>
          {tokens
            ? tokens.map((l, i) => (
                <Fragment key={i}>
                  {l.map((t, j) => (
                    <span key={j} className="pviz-tok" style={tokenStyle(t)}>
                      {t.content}
                    </span>
                  ))}
                  {i < tokens.length - 1 && "\n"}
                </Fragment>
              ))
            : code}
        </code>
      </pre>
    </div>
  );
}

let mermaidSeq = 0;

function Mermaid({ code, theme, line }: { code: string; theme: "light" | "dark"; line?: number }) {
  const [svg, setSvg] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let current = true;
    setSvg(null);
    setError(null);
    (async () => {
      const mermaid = (await import("mermaid")).default;
      mermaid.initialize({
        startOnLoad: false,
        securityLevel: "strict",
        theme: theme === "dark" ? "dark" : "default",
      });
      try {
        const { svg } = await mermaid.render(`pviz-mermaid-${++mermaidSeq}`, code);
        if (current) setSvg(svg);
      } catch (e) {
        if (current) setError(e instanceof Error ? e.message : String(e));
      }
    })();
    return () => {
      current = false;
    };
  }, [code, theme]);

  if (error) {
    return (
      <div data-line={line}>
        <p className="pviz-md-error">Mermaid diagram could not be rendered: {error}</p>
        <CodeBlock code={code} lang="mermaid" />
      </div>
    );
  }
  return svg ? (
    // The SVG comes from mermaid with securityLevel "strict" (sanitized with DOMPurify).
    <div className="pviz-md-mermaid" data-line={line} dangerouslySetInnerHTML={{ __html: svg }} />
  ) : (
    <div className="pviz-md-mermaid pending" data-line={line}>
      Rendering diagram…
    </div>
  );
}

function splitFrontMatter(content: string): { frontMatter: string | null; body: string; offset: number } {
  const m = content.match(/^---\r?\n([\s\S]*?)\r?\n---[ \t]*(?:\r?\n|$)/);
  if (!m) return { frontMatter: null, body: content, offset: 0 };
  const head = m[0].endsWith("\n") ? m[0] : m[0] + "\n";
  return { frontMatter: m[1], body: content.slice(m[0].length), offset: head.split("\n").length - 1 };
}

type HastNode = { type: string; value?: string; children?: HastNode[] };

function textOf(node: HastNode | undefined): string {
  if (!node) return "";
  if (node.type === "text") return node.value ?? "";
  return (node.children ?? []).map(textOf).join("");
}

/** GitHub-style heading anchor. */
function slug(text: string): string {
  return text
    .trim()
    .toLowerCase()
    .replace(/[^\p{L}\p{N}\s_-]/gu, "")
    .replace(/\s/g, "-");
}

/** Project path of a relative link found in `from` (without its #fragment / ?query). */
function resolvePath(from: string, href: string): string | null {
  const target = decodeURIComponent(href.split(/[?#]/)[0]);
  if (!target) return null;
  const parts = target.startsWith("/") ? [] : from.split("/").slice(0, -1);
  for (const seg of target.split("/")) {
    if (seg === "" || seg === ".") continue;
    if (seg === "..") {
      if (!parts.length) return null;
      parts.pop();
    } else parts.push(seg);
  }
  return parts.join("/") || null;
}
