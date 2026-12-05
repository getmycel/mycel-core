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

## Plugins here

- [`github-card`](github-card): a card for a GitHub repository, its description and stars.

Licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
