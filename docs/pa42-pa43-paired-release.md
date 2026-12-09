# PA42 and PA43 release contract

PA42 checks the selected Linux x86-64 target from typed Rust through
linked code. The course suite keeps target attributes, vector layouts,
explicit registers and aliases, clobbers, symbols and labels, global and
naked forms, and unwind effects. The original-std target census identifies
recognized declarations separately from operations that the configured
backend does not provide. Native observers check actual ABI and
cross-language unwind behavior. A host without AVX-512 still has to
compile the applicable object. Only executing it is optional there.

PA43 checks generated Future, Coroutine and iterator state against the
actual source declarations. The hosted and native controls check
suspension, resumption, initialization, cleanup, and typed results. A
fresh crate consumes transported generated bodies. Ordinary authored
implementations still use their own checked source. The additional loan,
pinning and cancellation obligations in PA44 remain required.

The paired release keeps all five prerequisite units in place. The PA26,
PA27, PA28, PA30 and PA31 finite suites include the newly released units.
Other separately retained units still carry their own requirements.

- [PA42 course manifest](../pa42/tests/manifest.json)
- [PA42 backend capability opponents](../pa42/tests/spec/asm-native/backend-gaps.json)
- [PA43 course manifest](../pa43/tests/manifest.json)
- [PA43 generated-body inventory](../pa43/tests/generated-export-census.json)
- [PA43 separate source consumer](../pa43/tests/spec/source-generated-transport/outcomes.json)
