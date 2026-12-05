// @mycel/sdk:0.1.0 — the Mycel host SDK.
//
// Typst compilation is pure: packages cannot touch the network. Inside Mycel,
// this package is *virtual*: the host World serves the files under `/r/...`
// and `/ctx/...`. Missing resources come back as `(status: "loading")`, the
// host fetches them in the background and recompiles once they arrive.

// Hex-encode a string (UTF-8) so it can be used as a single path segment.
#let _hex(s) = {
  array(bytes(s))
    .map(b => {
      let h = str(b, base: 16)
      if h.len() == 1 { "0" + h } else { h }
    })
    .join()
}

#let _key(descriptor) = _hex(json.encode(descriptor, pretty: false))

#let _resource(kind, descriptor) = json(
  read("/r/" + kind + "/" + _key(descriptor), encoding: none),
)

/// Fetch a URL through the Mycel resource broker.
///
/// Returns a dictionary with:
/// - `status`: `"loading"`, `"ok"` or `"error"`
/// - `code`: HTTP status code (when `"ok"`)
/// - `content-type`: response content type (when `"ok"`)
/// - `text`: the body as a string, if it is valid UTF-8
/// - `json`: the parsed body, if it is JSON
/// - `error`: an error message (when `"error"`)
#let request(url, method: "GET", headers: (:)) = _resource(
  "http",
  (url: url, method: method, headers: headers),
)

/// The raw response body as bytes, or `none` while loading or on error.
/// Useful for images: `image(request-bytes(url))`.
#let request-bytes(url, method: "GET", headers: (:)) = {
  let descriptor = (url: url, method: method, headers: headers)
  let res = _resource("http", descriptor)
  if res.status == "ok" {
    read("/r/http-body/" + _key(descriptor), encoding: none)
  } else { none }
}

/// Information about the page being rendered (id, title, ...).
#let current-page() = json(read("/ctx/page.json", encoding: none))

/// Information about the viewer (id, name, ...).
#let current-user() = json(read("/ctx/user.json", encoding: none))

/// Render `body(value)` once a resource is ready, with placeholders otherwise.
#let when-ready(
  res,
  loading: box(fill: luma(235), inset: 6pt, radius: 3pt)[Loading…],
  error: msg => box(stroke: red, inset: 6pt, radius: 3pt, text(red)[#msg]),
  body,
) = {
  if res.status == "ok" { body(res) } else if res.status == "error" {
    error(res.at("error", default: "request failed"))
  } else { loading }
}
