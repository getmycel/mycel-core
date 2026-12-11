#import "@preview/charged-ieee:0.1.4": ieee
#show: ieee.with(title: [Kitchen sink], authors: ())

#title[The *whole* sink]

= Heading with label <intro>
Text with *bold*, _italic_, `code`, #underline[under], #strike[strike], a #link("https://typst.app")[link], https://example.com and $x^2$ inline.\
After a line break~with a no-break space -- and an en dash.

- bullet
  - nested
+ first
+ second

- [ ] open task
- [x] done task

#quote(block: true)[
  A quote.
]

```rust
fn main() {}
```

#line(length: 100%)

#image("logo.svg", alt: "Logo", width: 50%)

$ sum_(i=0)^n i $ <eq>

#figure(caption: [A figure])[
  #rect()
]
#align(right)[*inline body*]

#set text(lang: "en")
#let x = 1

#for i in range(2) [Item #i ]
