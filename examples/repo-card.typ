// A Universe template + a Mycel SDK "plugin" fetching live data.
#import "@preview/charged-ieee:0.1.4": ieee
#import "@mycel/sdk:0.1.0": request, when-ready

#show: ieee.with(
  title: [Mycel spike: templates and live data],
  authors: ((name: "Mycel", organization: [getmycel]),),
  abstract: [An unmodified Typst Universe template, plus a card rendered from an HTTP request made through `@mycel/sdk`.],
)

= A repository card

#let repo-card(name) = when-ready(request("https://api.github.com/repos/" + name), res => {
  let d = res.json
  box(stroke: 0.5pt, radius: 4pt, inset: 8pt, width: 100%)[
    *#d.full_name* \
    #d.description \
    #text(gray)[★ #d.stargazers_count · #d.language]
  ]
})

#repo-card("typst/typst")
