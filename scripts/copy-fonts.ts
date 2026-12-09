#!/usr/bin/env bun
/**
 * Copy Typst's default fonts (from the `typst-assets` crate in the cargo
 * registry) to `packages/engine/fonts/`. The WASM engine doesn't embed fonts;
 * the app loads them at runtime (later: from the server's font store).
 *
 *     bun scripts/copy-fonts.ts
 */
import { copyFileSync, existsSync, mkdirSync, readdirSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";

const registry = join(homedir(), ".cargo/registry/src");
const assets = readdirSync(registry)
  .map((index) => join(registry, index, "typst-assets-0.15.1/files/fonts"))
  .find(existsSync);
if (!assets) throw new Error("typst-assets 0.15.1 not found; run `cargo fetch` first");

// Skip Foxit Type 1 fonts: they're only used for embedded-PDF rendering.
const fonts = readdirSync(assets).filter((f) => /\.(otf|ttf)$/.test(f));
// The engine tests read from packages/engine/fonts, with a `fonts.json` index.
// The Mycel app copies the same fonts to what it serves with its own script.
for (const dir of ["../packages/engine/fonts"]) {
  const out = join(import.meta.dir, dir);
  mkdirSync(out, { recursive: true });
  for (const font of fonts) copyFileSync(join(assets, font), join(out, font));
  writeFileSync(join(out, "fonts.json"), JSON.stringify(fonts));
  console.log(`copied ${fonts.length} fonts to ${out}`);
}
