// Generates cli/web/index.html — the simulator UI embedded in the riscvsim
// binary for `riscvsim serve`. It is built from the SAME sources as the
// hosted studyriscv.com/simulator/ page (frontend/simulator/index.html +
// frontend/src/pipeline-sim.ts), with the engine switched to remote mode so
// the page talks to the local server instead of loading WASM.
//
// Run from the repo root (or anywhere):  node cli/build-web.mjs
// Re-run whenever the simulator page or pipeline-sim.ts changes, then
// rebuild the CLI.

import { build } from "../frontend/node_modules/esbuild/lib/main.js";
import { readFileSync, writeFileSync, mkdirSync } from "node:fs";
import { dirname, isAbsolute, resolve } from "node:path";
import { localBuildOptions } from "../frontend/src/local-stubs/plugin.mjs";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, "..");

const result = await build(localBuildOptions(repo));

const bundle = result.outputFiles[0].text.replace(/<\/script/gi, "<\\/script");

let html = readFileSync(resolve(repo, "frontend/simulator/index.html"), "utf8");

// Point site links at the hosted site (this copy is served from localhost).
html = html
  .replace('href="/"', 'href="https://studyriscv.com/"')
  .replace('href="/learn/"', 'href="https://studyriscv.com/learn/"')
  .replace(/<link rel="icon"[^>]*>\n?/g, "")
  .replace(/<link rel="canonical"[^>]*>\n?/, "");

// The localhost server only serves this document and the simulation API.
// Drop the hosted navigation and account bootstrap. Embed the simulator
// styles with system fonts. The local esbuild plugin already includes dock.css.
html = html
  .replace(/[ \t]*<script type="module">\s*import \{ initNav \}[\s\S]*?<\/script>/, "")
  .replace(/<link rel="stylesheet" href="\/src\/styles\/([\w-]+)\.css" \/>/g, (_, name) => {
    if (!["tokens", "workspace", "stage-fit", "glossary"].includes(name)) return "";
    const css = readFileSync(resolve(repo, "frontend/src/styles", name + ".css"), "utf8")
      .replace(/@font-face\s*\{[^}]*\}/g, "");
    return `<style>\n${css}\n</style>`;
  })
  .replace("</head>", `<style>
    body.is-remote .ws-frame { height: 100dvh; }
    #site-nav:empty, .workspace-rail:empty, body.is-remote #editorHint { display: none; }
    @media (max-width: 899px) {
      body.is-remote .ws[data-has-lesson="false"] .ws__toolbar.ws-top { grid-template-columns: minmax(0, 1fr) auto; }
      body.is-remote .ws-top__right { display: flex; }
      body.is-remote .ws-top__right > :not(#btnResetTool) { display: none; }
      body.is-remote #btnResetTool { width: 44px; height: 44px; }
    }
  </style></head>`);

if (html.includes('"/src/')) throw new Error("Unbundled hosted dependency in local simulator");

// A replacement function keeps literal $& sequences in bundled JavaScript.
// Swap the module script for the inlined remote-mode bundle.
const scriptTag = '<script type="module" src="../src/pipeline-sim.ts"></script>';
if (!html.includes(scriptTag)) {
  throw new Error("simulator/index.html script tag not found — update build-web.mjs");
}
html = html.replace(
  scriptTag,
  () => `<script>window.__RISCVSIM_REMOTE__ = true;</script>\n<script type="module">${bundle}</script>`,
);

const outFlag = process.argv.indexOf("--out");
const outDir = outFlag > 0 && process.argv[outFlag + 1]
  ? (isAbsolute(process.argv[outFlag + 1]) ? process.argv[outFlag + 1] : resolve(process.cwd(), process.argv[outFlag + 1]))
  : resolve(here, "web");
mkdirSync(outDir, { recursive: true });
writeFileSync(resolve(outDir, "index.html"), html);
const shown = outFlag > 0 ? resolve(outDir, "index.html") : "cli/web/index.html";
console.log(`✓ wrote ${shown} (${(html.length / 1024).toFixed(1)} kB)`);
