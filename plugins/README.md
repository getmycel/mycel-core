# Mycel plugins

A plugin is an ordinary Typst package with a `[tool.mycel]` section in its `typst.toml`. It declares
the hosts its functions may fetch from (through [`@mycel/sdk`](../sdk)) and the commands it adds to
the editor's `#` menu:

```toml
[tool.mycel]
permissions = { http = ["api.github.com"] }

[[tool.mycel.commands]]
name = "github"              # what the menu matches
label = "GitHub repo card"   # what it shows
description = "A live card for a GitHub repository"
call = "repo-card"           # the package function a command inserts
args = [{ name = "repo", type = "string", positional = true, placeholder = "typst/typst" }]
```

`args` entries take `name`, `type` (`string`, `number`, `bool` or `content`: how the value is
written), `positional` and `placeholder`. Hosts are bare names (`api.github.com`), approved by the
user when the plugin is installed.

## How Mycel loads them

Nothing here is compiled into the engine. The app packs each folder into its plugin catalog
(`apps/web/plugin-catalog.ts`: `plugins/index.json` and `<name>-<version>.tar.gz`), and the engine
fetches `@mycel/<name>:<version>` from there the first time a document imports it. Plugins from
this folder are always installed. Bump a plugin's version when you change it: browsers and the
offline cache keep a version's files.

Other plugins are ordinary packages from Typst Universe (`@preview/…`) or the user's library
(`@local/…`), installed under Library → Plugins.

## Plugins here

- [`github-card`](github-card): a card for a GitHub repository, its description and stars.

Licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
