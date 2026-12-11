# @mycel/sdk

The Typst package documents and plugins use to reach Mycel: data from the web and the page they're
compiled in. It's built into Mycel's engine (`crates/typst-world/src/sdk.rs` embeds these files), so
it always matches the engine that serves it, and it works only inside Mycel: a document importing it
doesn't compile with the plain `typst` CLI.

```typst
#import "@mycel/sdk:0.1.0": request, when-ready

#let res = request("https://api.github.com/repos/typst/typst")
#when-ready(res, r => [★ #r.json.stargazers_count])
```

| Function | What it gives |
| --- | --- |
| `request(url, method:, headers:)` | `(status: "loading" \| "ok" \| "error", code, content-type, text, json)`. Mycel fetches in the background and compiles again when the answer arrives. |
| `request-bytes(url, …)` | The same, with the body as bytes (images). |
| `current-page()` | The page being compiled (id, title, …). |
| `current-user()` | The viewer (id, name, …). |
| `when-ready(res, f, loading:, error:)` | `f(res)` once `res` is `"ok"`, a placeholder before, the error after. |

Fetching is allowed only from hosts a plugin declares (see [mycel-plugins](https://github.com/getmycel/mycel-plugins)) or the user
approved. Typst itself never touches the network: the engine serves `/r/…` and `/ctx/…` files.

Licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
