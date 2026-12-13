# AGENTS.md

Guidance for AI coding agents (and humans) working on **Mycel core**: the MIT/Apache libraries
behind the Mycel app. The README lists what each crate and package is.

This repository is also the `core/` submodule of the app repository
(`getmycel/mycel`). The app's `docs/PROGRESS.md` and `docs/DEVLOG.md` are the handoff log
and session notes for both; there are none here.

## Working across both repositories

Many changes touch both: a new engine message changes `crates/typst-world`,
`crates/engine-wasm` and `packages/engine` here, and the app's engine host and native
engine there. Make the change in the app's `core/` checkout, commit and push it here first,
then commit the new submodule pointer in the app. The app's CI can only check out a commit
that is pushed here.

## Conventions

### Rust
- **Follow the `rust-best-practices` skill** (Apollo GraphQL's Rust handbook) for all Rust
  code: load it before writing or reviewing Rust. In short:
  - Borrow instead of cloning. Take `&str` and `&[T]` parameters.
  - No `unwrap()` and no unjustified `expect()` in library code. Use
    `#[expect(lint, reason = "...")]` instead of `#[allow]`.
  - Library errors use `thiserror` enums. `anyhow` is only for binaries and examples.
  - Name tests by behaviour (`thing_should_do_x_when_y`).
  - Public items get `///` docs, with `# Errors` / `# Panics` sections where relevant.
- Workspace lints live in the root `Cargo.toml` (`[workspace.lints]`). Every crate opts in
  with `[lints] workspace = true`. `clippy.toml` allows unwrap/expect in tests.
- Typst crates are pinned to **0.15.1**, here and in the app. Check their APIs in
  `~/.cargo/registry/src/*/typst-*-0.15.1` or via the LSP, not from memory.
- Memory is limited on the dev machine, so build with `-j 6`.

### JavaScript / TypeScript
- Use **Bun** as the package manager, script runner and test runner. Do not use npm, pnpm
  or yarn.
- The packages export TypeScript source (`main: src/index.ts`); nothing is published yet.

### Typst
- Typst output must stay **portable**. A `.typ` exported by Mycel must compile with the plain
  `typst` CLI. The exception is documents that explicitly import `@mycel/sdk`.
- Inside a `#let` in markup, a method chain does not continue onto the next line. Wrap
  multi-line expressions in `{ ... }` or `( ... )`.

## Commands

```sh
cargo clippy --workspace --all-targets -j 6 -- -D warnings   # lint (must be clean)
cargo test --workspace -j 6                                  # tests
cargo run -p mycel-world --release --example compile -- examples/repo-card.typ out.pdf
cargo run -p mycel-doc-model --release --example templates -- charged-ieee ilm   # template gate
bun run fixtures                                             # regenerate editor fixtures
bun run build:wasm && bun run fonts                          # WASM engine + convert module, test fonts
bun run test                                                 # editor + engine (WASM) + store tests
```

## Git

- Remotes: `origin` is `git@github.com:getmycel/mycel-core.git`.
- Commit only when asked. Use atomic, logically separated commits.

These follow the app's rules (its `AGENTS.md`, "Git"), adapted to core.

### Parallel work

Several sessions work at once, across Mycel's repositories.

- **Where core work happens:** the `mycel-core` clone stays on `main`. Branches are worked on
  in `mycel-core-dev`, a worktree beside it that the app builds against (the app's
  `AGENTS.md`, "Changing core, plugins or themes"). Switch branches there instead of adding
  more core worktrees, so the app always builds against the branch it shows. One session
  works in it at a time.
- **Start from a fresh `origin/main`.** When a branch is merged, delete it and switch
  `mycel-core-dev` back to `main`.
- **Only the branch's owner rewrites its history.** While working, merge `origin/main` into the
  branch instead of rebasing. Rebase once, just before merging, and push with
  `--force-with-lease`. A branch someone else rebased is reset onto the remote, not merged.
- **Push core first.** A change that needs the app goes in here first; the app then pins the
  new commit (see "Working across both repositories").
- **One heavy build at a time.** The dev machine has 14 GB of memory: two `cargo` or WASM builds
  at once run it out, across all of Mycel's repositories. Run them through the app's
  `scripts/build-lock.sh` (one machine-wide lock, `~/.cache/mycel-build.lock`), for example
  `../mycel/scripts/build-lock.sh cargo test --workspace`.
- **Merge in small pieces.** Merge a branch once CI passes and it has been tried by hand.
