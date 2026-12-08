// @mycel/github-card:0.2.0 — a built-in Mycel plugin.
//
// Cards for GitHub repositories, issues and pull requests, fetched live
// through `@mycel/sdk`. The plugin's manifest (`[tool.mycel]` in typst.toml)
// grants it `api.github.com`.

#import "@mycel/sdk:0.1.0": request, when-ready

/// GitHub's message for a failed request (a rate limit, something unknown),
/// shown in the card's place instead of a compile error that stops the page.
#let _failure(res, what) = {
  let json = res.at("json", default: none)
  let message = if type(json) == dictionary { json.at("message", default: none) }
  box(stroke: red, inset: 6pt, radius: 3pt, text(red)[
    GitHub: #if message != none [#message] else [HTTP #res.code] (#what)
  ])
}

/// A card for the GitHub repository `repo` (`"owner/name"`): its full name,
/// description and star count.
///
/// - repo (str): The repository, e.g. `"typst/typst"`.
/// - width (relative): The card's width.
#let repo-card(repo, width: 100%) = when-ready(
  request("https://api.github.com/repos/" + repo),
  res => if res.code != 200 { _failure(res, repo) } else {
    box(stroke: 0.5pt, radius: 4pt, inset: 8pt, width: width)[
      *#res.json.full_name* \
      #if res.json.description != none [#res.json.description \ ]
      #text(gray)[★ #res.json.stargazers_count]
    ]
  },
)

/// The state of an issue or pull request as GitHub shows it: a label and its colour.
#let _state(item) = {
  let pr = item.at("pull_request", default: none)
  if pr != none {
    if pr.at("merged_at", default: none) != none { ("Merged", rgb("#8250df")) }
    else if item.state == "closed" { ("Closed", rgb("#cf222e")) }
    else if item.at("draft", default: false) == true { ("Draft", rgb("#6e7781")) }
    else { ("Open", rgb("#1a7f37")) }
  } else if item.state == "open" { ("Open", rgb("#1a7f37")) }
  else if item.at("state_reason", default: none) == "not_planned" { ("Not planned", rgb("#6e7781")) }
  else { ("Closed", rgb("#8250df")) }
}

/// A label as a small pill in its GitHub colour.
#let _label(label) = {
  let color = rgb("#" + label.at("color", default: "d0d7de"))
  // Dark text on light labels, white on dark ones, as GitHub does.
  let (r, g, b, ..) = color.components(alpha: false)
  let light = 0.299 * r / 100% + 0.587 * g / 100% + 0.114 * b / 100% > 0.6
  box(fill: color, radius: 1em, inset: (x: 0.5em, y: 0.15em), text(
    size: 0.8em,
    fill: if light { black } else { white },
    label.name,
  ))
}

/// A card for a GitHub issue or pull request: its title and number, whether
/// it's open, closed or merged, who opened it, its labels and comment count.
///
/// - issue (str): `"owner/name#number"`, e.g. `"typst/typst#1"`.
/// - width (relative): The card's width.
#let issue-card(issue, width: 100%) = {
  let parts = issue.split("#")
  assert(
    parts.len() == 2 and parts.at(0).contains("/") and parts.at(1).match(regex("^\d+$")) != none,
    message: "issue-card wants \"owner/name#number\", got " + repr(issue),
  )
  let (repo, number) = parts
  when-ready(
    request("https://api.github.com/repos/" + repo + "/issues/" + number),
    res => if res.code != 200 { _failure(res, issue) } else {
      let item = res.json
      let (state, color) = _state(item)
      let kind = if item.at("pull_request", default: none) != none { "Pull request" } else { "Issue" }
      box(stroke: 0.5pt, radius: 4pt, inset: 8pt, width: width)[
        #box(fill: color, radius: 1em, inset: (x: 0.55em, y: 0.2em), text(size: 0.8em, fill: white, weight: "bold", state))
        #h(0.3em) #text(gray)[#kind in #repo] \
        *#item.title* #text(gray)[\##item.number] \
        #text(gray, size: 0.9em)[
          by #item.user.login
          #if item.comments > 0 [· #item.comments #if item.comments == 1 [comment] else [comments]]
        ]
        #if item.labels.len() > 0 [ \ #item.labels.map(_label).join(h(0.3em))]
      ]
    },
  )
}
