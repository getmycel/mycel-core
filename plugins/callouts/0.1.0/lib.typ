// @mycel/callouts:0.1.0 — a built-in Mycel plugin.
//
// Boxes that set a passage apart, in the five kinds GitHub and many docs
// sites use: note, tip, important, warning and caution. Plain Typst: no
// network, and no symbols a font might lack (the check and cross are drawn).

/// The kinds: their title, colour and the mark in their badge ("i", "!",
/// or a drawn `check` or `cross`).
#let kinds = (
  note: (title: "Note", color: rgb("#2f5f9e"), mark: "i"),
  tip: (title: "Tip", color: rgb("#2f7a4e"), mark: "check"),
  important: (title: "Important", color: rgb("#7b3fb8"), mark: "!"),
  warning: (title: "Warning", color: rgb("#9a6400"), mark: "!"),
  caution: (title: "Caution", color: rgb("#b3261e"), mark: "cross"),
)

/// A round badge holding the kind's mark, sized to the title text.
#let _badge(color, mark) = {
  let r = 0.5em
  let pen = (paint: white, thickness: 0.14em, cap: "round", join: "round")
  let inner = if mark == "check" {
    curve(stroke: pen, curve.move((0.27 * r, 1.0 * r)), curve.line((0.82 * r, 1.48 * r)), curve.line((1.72 * r, 0.55 * r)))
  } else if mark == "cross" {
    let (a, b) = (0.6 * r, 1.4 * r)
    curve(stroke: pen, curve.move((a, a)), curve.line((b, b)), curve.move((b, a)), curve.line((a, b)))
  } else {
    box(width: 2 * r, height: 2 * r, align(center + horizon, text(fill: white, size: 0.75em, weight: "bold", mark)))
  }
  // The circle and the mark as layers of one box: a circle offsets content placed inside it.
  box(baseline: 0.18em, width: 2 * r, height: 2 * r, {
    place(top + left, circle(radius: r, fill: color))
    place(top + left, inner)
  })
}

/// A callout of `kind` around `body`.
///
/// - kind (str): `"note"`, `"tip"`, `"important"`, `"warning"` or `"caution"`.
/// - title (auto, none, content): The heading; `auto` is the kind's name, `none` leaves it out.
/// - body (content): What the callout says.
#let callout(kind: "note", title: auto, body) = {
  assert(kind in kinds, message: "callout kind must be one of " + kinds.keys().join(", "))
  let k = kinds.at(kind)
  let heading = if title == auto { k.title } else { title }
  block(
    width: 100%,
    breakable: true,
    fill: k.color.lighten(92%),
    stroke: (left: 3pt + k.color),
    inset: (left: 12pt, rest: 10pt),
    radius: (right: 3pt),
    {
      if heading != none {
        block(sticky: true, below: 0.65em, text(fill: k.color, weight: "bold")[
          #_badge(k.color, k.mark) #h(0.3em) #heading
        ])
      }
      body
    },
  )
}

/// Information worth noticing, even when skimming.
#let note(title: auto, body) = callout(kind: "note", title: title, body)
/// Advice that makes something easier.
#let tip(title: auto, body) = callout(kind: "tip", title: title, body)
/// Something the reader needs to know.
#let important(title: auto, body) = callout(kind: "important", title: title, body)
/// Something that needs attention to avoid a problem.
#let warning(title: auto, body) = callout(kind: "warning", title: title, body)
/// A risk, or a step that can't be undone.
#let caution(title: auto, body) = callout(kind: "caution", title: title, body)
