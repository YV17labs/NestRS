# A layer written for one edge names its view, and the compiler holds it there

**2026-12-25.** An interceptor or an exception filter bound on an edge it does not serve
compiled, booted and ran. Run on the seven edges, each kind written for each: 84 of 98
bindings found no view and said nothing. The demo's audit filed a line with no status, a
page's filter declined every error, and a layer answering in place of the handler, a queue's
deduplication, answered `200` on a route and protected nothing. `Layer::serves` said the edge
to an app-wide list alone: a layer a host bound never had it read.

**The view is a parameter of the trait, so the layer's own `impl` line says it.**
`impl Interceptor<HttpView>` is handed a `UnitContext<'_, HttpView>`, whose `cx.view()` is that
view with no `Option`; bound where units are another edge's, it does not compile, at the
attribute. `impl Interceptor` names none and runs on every edge, as every layer did. No layer
writes a line for it, and one that read its view by hand loses some. Correctness decided.

- One blanket impl makes a layer naming no view one of every view, which coherence allows
  because `EveryEdge`, the default no app writes, is unsized and no edge's view is.
- `EveryEdge`, `UnitsOf` and `EdgeView` are `#[doc(hidden)]` at the crate's root rather than under
  `__private`: rustc prints the path it finds, and an error reading
  `nest_rs::core::__private::EveryEdge` sends its reader to a door that is closed.
- An app's list is of one set of units, `GlobalInterceptors<(…)>` or
  `GlobalInterceptors<(…), HttpView>`, each declared once. It is filtered as a site is composed,
  so a layer of one edge costs the others nothing.
- `stage = unit` stays the visible opening of a module's interceptor; `view` says its edge.
- `Layer::serves` is gone. It could name one unit of an edge, which no layer did: a layer reads
  `cx.unit()`.
- Guards keep `GuardFor<V>` (`check-http-stays-on-guard.md`): one guard decides at a request and
  at a unit, a layer runs where it is bound.
- Each mistake about a view answers the line to write, held by a snapshot
  (`nest-rs-macro-hygiene`): the view first in a list, a layer of one edge in the list of every
  edge, `cx.view()` where the `impl` names none, a type that is no view.

**Refused:**

- **The boot refusing a layer whose `serves` is false there**: written and run. It names the
  layer whose author already thought of it, and not the one saying nothing, the demo's own.
- **An attribute or an associated type**: a line in every layer for what its header can say.
- **The edge inferred**, off the body or when `switch_to` first answers `None`: a guess, or a
  verdict given once the unit ran.
- **A rule of `nestrs lint`**: a type can hold it.

What it leaves: a layer naming no view that asks for one with `cx.switch_to` finds `None` off
that edge, as its type says it may.
