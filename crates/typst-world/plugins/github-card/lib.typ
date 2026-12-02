// @mycel/github-card:0.1.0 — a built-in Mycel plugin.
//
// A card for a GitHub repository, fetched live through `@mycel/sdk`. The
// plugin's manifest (`[tool.mycel]` in typst.toml) grants it `api.github.com`.

#import "@mycel/sdk:0.1.0": request, when-ready

/// A card for the GitHub repository `repo` (`"owner/name"`): its full name,
/// description and star count.
///
/// - repo (str): The repository, e.g. `"typst/typst"`.
/// - width (relative): The card's width.
#let repo-card(repo, width: 100%) = when-ready(
  request("https://api.github.com/repos/" + repo),
  res => box(stroke: 0.5pt, radius: 4pt, inset: 8pt, width: width)[
    *#res.json.full_name* \
    #if res.json.description != none [#res.json.description \ ]
    #text(gray)[★ #res.json.stargazers_count]
  ],
)
