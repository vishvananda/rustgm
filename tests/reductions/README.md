# Compiler regressions

Run `make test-reductions` from the repository root. This maintainer suite
checks saved reductions from v1sol (through `00b4b4f4`), v1opus and nearby
review controls. The manifest records the source path, hash, proposed
assignment, cfg and expected status for each compile. Assignment numbers
describe feature ownership while the reductions await independent handout
and placement review. These files are outside the student export.

- `check.py` compares declared compile outcomes with pinned rustc and the
  selected RustGM compiler. Use `--group bootstrap` to select the integration
  regressions. Use `--group feature-gates` to replay seven positive and
  negative pairs from the PA26 unsized parameter and PA31 negative coherence
  packets. These use the original assignment files and their declared
  outcomes. A rejected control needs status 1 and a diagnostic. Inspect
  the JSON for the diagnostic and any blocked companion cases.
- `native.py` links independently emitted clients, replays metadata and
  checks the observable effects of polling a completed future at O0 and O3.
  The PA29 override clients have synthetic main functions. Only those
  entry points are localized before testing for a collision. Each imported
  client must agree under full metadata replay. Both readers must reject
  a truncated indexed closure provider. The PA31 rotation probe from Sol
  `5de67cbd` checks direct intrinsic lowering against pinned rustc at zero,
  exact-width and oversized shift counts.
- `env.py` checks the PA34 guest environments against separate rustc builds,
  then compiles and runs both RustGM source graphs with a native exit check.
- `counts.py` checks counting views against the full listings and diagnostics,
  including file output, failed analyses and incompatible options.

Each driver accepts `--app` and `--work`. Use the storage wrapper when
running a driver directly. A typical focused command is

```sh
python3 scripts/storage.py run --prune-under obj/reductions -- \
  python3 tests/reductions/check.py --app dev/rustgm \
  --work obj/reductions --group bootstrap
```
