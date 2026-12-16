// Copies Excalidraw fonts into public/fonts so the UI works offline.
// Xiaolai (CJK, ~13MB) is skipped: it is loaded from the CDN fallback if needed.
import { cpSync, existsSync, mkdirSync, readdirSync } from "node:fs";
import { join } from "node:path";

const src = "node_modules/@excalidraw/excalidraw/dist/prod/fonts";
const dst = "public/fonts";
if (!existsSync(src)) {
  console.warn("copy-fonts: Excalidraw fonts not found, skipping");
  process.exit(0);
}
mkdirSync(dst, { recursive: true });
for (const family of readdirSync(src)) {
  if (family === "Xiaolai") continue;
  cpSync(join(src, family), join(dst, family), { recursive: true });
}
