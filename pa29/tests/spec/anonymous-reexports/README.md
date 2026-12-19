# Unnamed re-exports through a glob of a dependency module

`outcomes.json` declares one provider, a relay crate, six clients and their
independent outcomes. They were declared when these bytes were written, and
the pinned rustc confirmed them before any RustGM run of these bytes.

The provider follows num_conv 0.2's `pub mod prelude { pub use
crate::{Extend as _, Truncate as _, Widen as _}; }`, which time-macros reaches
with `use num_conv::prelude::*;` before calling `x.truncate()`. An unnamed
import binds no name, but a glob of its module still brings the trait into
scope for method calls. A glob of a dependency's module must therefore see
the module's public unnamed re-exports, so the provider's metadata has to
publish them. RustGM published only named bindings; within one crate the same
glob already worked.

- `provider` declares `Truncate` and `Widen`, re-exported only as `_` from the
  public module `prelude`. Its `nested` module re-exports `prelude::*`. Its
  `limited` module imports `Hidden` as `pub(crate) use ... as _` and `Quiet`
  as a private `use ... as _`, and uses both itself.
- `relay` is a second crate whose public `prelude` re-exports
  `narrow::prelude::*`.

The three accepted clients execute:

- `glob-client` globs `narrow::prelude` and calls `truncate`, `shorten` and
  `widen`.
- `nested-client` globs `narrow::nested`.
- `relay-client` globs `relay::prelude`; it names `narrow` only through the
  relay's metadata.

Three opponents are rejected with E0599:

- `crate-limited` globs `limited` and calls `hidden`.
- `private-limited` globs `limited` and calls `quiet`.
- `module-path` imports `narrow::prelude` by name without a glob and calls
  `shorten`.

Without `core`, `u32` has no inherent `truncate`. With the real `core`, its
unstable inherent `u32::truncate` is why time-macros failed with E0658 rather
than E0599 when the trait was missing.
