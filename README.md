# Mycel core

The libraries behind [Mycel](https://github.com/getmycel/mycel), a self-hosted, Typst-native
workspace: the block document model and its conversion to and from Typst, the Typst engine
(native and WebAssembly), document import, the editor schema and the local store.

Everything here is [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option. The Mycel
app itself (web, desktop, Android) is AGPL and lives in the
[app repository](https://github.com/getmycel/mycel), which includes this one as the `core/`
submodule.

## What's here

| Path | Name | What it is |
|---|---|---|
| `crates/doc-model` | `mycel-doc-model` | Block document model (Tiptap/ProseMirror JSON) and `.typ` ⇄ blocks |
| `crates/typst-world` | `mycel-world` | Typst `World`, package store, fonts, the `@mycel/sdk` package, `Engine` (SVG, PDF, diagnostics) |
| `crates/convert` | `mycel-convert` | `.docx` and Markdown import to Typst |
| `crates/sync` | `mycel-sync` | Sync protocol: device keys, signed per-author entry logs, version vectors |
| `crates/sync-client` | `mycel-sync-client` | Connects a device to a sync server over WebSocket (tokio, rustls) |
| `crates/engine-wasm` | `mycel-engine-wasm` | WebAssembly bindings for the engine |
| `crates/convert-wasm` | `mycel-convert-wasm` | WebAssembly bindings for import (a separate, small module) |
| `packages/editor` | `@mycel/editor` | Tiptap 3 schema mirroring the Rust model |
| `packages/engine` | `@mycel/engine` | Typed TS API over the engine, host loop (`compileSettled`) |
| `packages/store` | `@mycel/store` | Workspace and asset storage interfaces |
| `sdk/` | `@mycel/sdk:0.1.0` | Typst source of the SDK, built into the engine |
| `examples/plugins/` | | Test copies of plugin versions; the plugins are in [mycel-plugins](https://github.com/getmycel/mycel-plugins) |
| `examples/` | | Sample documents and import fixtures |

## Building

Needs Rust (stable, with the `wasm32-unknown-unknown` target), `wasm-bindgen-cli` 0.2.130 and
Bun 1.4.

```sh
cargo clippy --workspace --all-targets -j 6 -- -D warnings
cargo test --workspace -j 6
bun install
bun run build:wasm && bun run fonts
bun run test
```

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md).
