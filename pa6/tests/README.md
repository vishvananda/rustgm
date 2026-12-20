# PA6 required fixtures

A path can start with [`self::super`](spec/self-aliases/parents.rs).
Start in the current module and go up one level for each leading `super`.
Apply the same rule to named imports, globs and expressions. Reject a
path that [climbs above the crate root](spec/self-aliases/above.rs).

`manifest.json` declares outcomes before reference generation. `spec/names/`
exercises namespaces, lexical scopes, imports, privacy and normalization;
`spec/modules/` contains isolated source packages with explicitly listed
auxiliary module files. Only primary inputs have text sidecars. Auxiliary files
are discovery-checked and included in reference receipts.

The [parameter names](spec/names/parameter-names/) cases distinguish
foreign and required trait declarations from functions, methods and
closures with bodies. They also check duplicate items, unresolved types
and repeated names within a pattern.

Run `make -C pa6 test` for exact text/stdout/stderr/status comparison and
`python3 scripts/check_syntax.py pa6` for the independent pinned-rustc checks.
The variant-as-type fixture explicitly separates name resolution from PA9 type
validity. No raw fragments are excluded from independent checking.

The module-primitive fallback cases preserve canonical bare primitive types when
a same-named module is visible, including an imported module. Real nominal and
alias shadows and qualified module members remain ordinary resolved bindings.
Pinned metadata accepts both new sources; their text sidecars are pending the
integrator's reviewed scoped generation.

The primitive-members cluster extends the ordinary module/primitive rule to
failed member paths. Real module members and nominal/alias shadows take their
normal routes; private, ambiguous, qualified and import failures remain errors.
All ten pinned metadata outcomes were declared and observed before the compiler
change. Candidate names and actual trait-member LowIR checks pass; generated
sidecars remain pending the integrator's reviewed scoped generation.
