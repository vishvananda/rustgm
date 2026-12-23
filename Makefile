PYTHON ?= python3
CARGO ?= cargo
GUARDED = $(PYTHON) scripts/storage.py run --
export CARGO_INCREMENTAL := 0
ROOT := $(CURDIR)
export CARGO_TARGET_DIR := $(ROOT)/obj/rust
ACTIVE_PAS := pa1 pa2 pa3 pa4 pa5 pa6 pa7 pa8 pa9 pa10 pa11 pa12 pa13 pa14 pa15 pa16 pa17 pa18 pa19 pa20 pa21 pa22 pa23 pa24 pa25 pa26 pa27 pa28 pa29 pa30 pa31 pa34 pa40 pa41 pa42 pa43 pa44 pa46
WORKLOAD_PAS := pa32 pa33 pa35 pa36 pa37 pa38 pa39 pa45
RUSTGM_TEST_APP ?= $(ROOT)/dev/rustgm
REF_TEST_APP ?= $(ROOT)/dev/rustgm-ref

.PHONY: all test test-release test-debug test-debug-invariants test-maintainer test-report test-pa34-driver test-workloads test-host-tools test-pa39 setup-rust-src inception ref-test lint setup-audit audit-rust test-harness test-backend test-native test-maintainer-native test-layouts test-upstream test-rustc perf perf-literals perf-ast perf-crate-ast perf-names perf-expanded perf-expanded-crate perf-types perf-layouts perf-body-ir perf-ownership perf-lowir clean tidy tidy-build check-space
all:
	$(PYTHON) scripts/storage.py run --no-prune -- $(CARGO) build --manifest-path dev/Cargo.toml --release --locked
.PHONY: observe
# Optimized incremental compiler for whole-crate observation; never release evidence.
observe:
	$(PYTHON) scripts/storage.py run --no-prune -- env CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=8 $(CARGO) build --manifest-path dev/Cargo.toml --profile observe --locked --bin rustgm
.PHONY: toolchain
# RustGM's sysroot laid out as rustc's under obj/toolchain (PA45), for
# RUSTC=obj/toolchain/bin/rustgm cargo check. Install metadata and objects for the current compiler.
# Example: make toolchain TOOLCHAIN_ARGS='--compiler obj/rust/dev-fast/rustgm'
toolchain:
	$(PYTHON) scripts/storage.py run --no-prune -- $(PYTHON) scripts/rustgm_toolchain.py $(TOOLCHAIN_ARGS)
.PHONY: test-rustc-interface
# The PA45 maintainer probe that preceded `make test-pa45`: queries, probes,
# programs and Cargo workspaces against the pinned rustc. Needs `make toolchain`.
test-rustc-interface:
	$(PYTHON) scripts/storage.py run --prune-under obj/parallel/rustc-interface -- $(PYTHON) scripts/check_rustc_interface.py --rustgm obj/toolchain/bin/rustgm --cargo
.PHONY: fastcheck
# Example: make fastcheck FAST_ARGS='expanded_cli --lib-case names::tests::semantic_record_sizes'
fastcheck:
	$(PYTHON) scripts/fastcheck.py $(FAST_ARGS)
.PHONY: integration-check
# Integration: the whole private unit binary, every harness suite group and the
# active course text suites against one dev-fast build, at the granted width.
# Example: make integration-check INTEGRATION_ARGS='--max-output-gib 24'
integration-check:
	$(PYTHON) scripts/integration_check.py $(ACTIVE_PAS) $(INTEGRATION_ARGS)
.PHONY: smoke
SMOKE_CASES := expanded_cli::expanded_cli_preserves_stdin_name_and_explicit_crate_name \
	constant_patterns::executed_constants_supply_patterns \
	constructor_matches::constructor_reads_and_moves_reject_invalid_places \
	--lib-case names::tests::shared_source_keeps_requested_children_and_literal_ranges
smoke:
	$(PYTHON) scripts/fastcheck.py $(SMOKE_CASES) $(SMOKE_ARGS)
.PHONY: tidy-archive
tidy-archive:
	$(PYTHON) scripts/resources.py run --wait-seconds 0 $(ARCHIVE_RESOURCE_ARGS) -- $(PYTHON) scripts/archive_scratch.py $(ARCHIVE_ARGS)
# The release tests and the course text suites each run whether or not the
# other fails; the target fails if either does.
test:
	@status=0; $(MAKE) test-release || status=1; $(MAKE) test-report || status=1; exit $$status
test-release:
	$(GUARDED) $(CARGO) test --manifest-path dev/Cargo.toml --release --locked --no-fail-fast
.PHONY: test-compiler
test-compiler:
	$(GUARDED) $(PYTHON) scripts/maintainer_suites.py cli --app "$(RUSTGM_TEST_APP)" $(CLI_TEST_ARGS)
test-debug:
	$(GUARDED) $(CARGO) test --manifest-path dev/Cargo.toml --locked --no-fail-fast
test-debug-invariants:
	$(GUARDED) $(CARGO) test --manifest-path dev/Cargo.toml --locked --lib
test-maintainer: test-backend
	$(GUARDED) $(CARGO) test --manifest-path dev/Cargo.toml --release --locked --no-fail-fast -- --include-ignored
test-report: all
	@status=0; for stage in $(ACTIVE_PAS); do $(PYTHON) scripts/course.py $$stage --app "$(RUSTGM_TEST_APP)" || status=1; done; exit $$status
	$(GUARDED) $(PYTHON) scripts/course.py --released-units --app "$(RUSTGM_TEST_APP)"
	@echo 'PA1-PA46: all 46 assignments active'
setup-rust-src:
	$(PYTHON) scripts/setup_rust_src.py --with-upstream-crates
.PHONY: test-reductions
test-reductions: all
	@status=0; for check in check native env counts; do \
		$(PYTHON) scripts/storage.py run --prune-under obj/reductions -- \
		$(PYTHON) tests/reductions/$$check.py --app "$(RUSTGM_TEST_APP)" --work obj/reductions || status=1; \
	done; exit $$status

test-pa34-driver: all
	$(GUARDED) $(PYTHON) scripts/grade_pa34_driver.py --app "$(RUSTGM_TEST_APP)"
test-workloads: all
	$(GUARDED) $(PYTHON) scripts/grade_consumers.py pa32 --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/grade_consumers.py pa33 --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/grade_consumers.py pa35 --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/grade_consumers.py pa37 --app "$(RUSTGM_TEST_APP)"
.PHONY: bootstrap test-pa36
bootstrap: all
	$(MAKE) -C pa46 test-bootstrap RUSTGM_STAGE0="$(ROOT)/obj/rust/release/rustgm"

inception: all
	$(MAKE) -C pa46 test-self-hosting RUSTGM_STAGE0="$(ROOT)/obj/rust/release/rustgm"
test-host-tools: test-pa36 test-pa38
test-pa36: all
	$(GUARDED) $(PYTHON) scripts/grade_host_tools.py --stage pa36 --app "$(RUSTGM_TEST_APP)"
test-pa38: all
	$(GUARDED) $(PYTHON) scripts/grade_host_tools.py --app "$(RUSTGM_TEST_APP)"
test-pa39: all
	$(GUARDED) $(PYTHON) scripts/grade_host_tools.py --stage pa39 --app "$(RUSTGM_TEST_APP)"
.PHONY: test-pa40 test-native-pa40
PA40_NATIVE = $(PYTHON) scripts/storage.py run --prune-under obj/pa40-unwind -- \
	$(PYTHON) scripts/check_pa40_unwind.py --app "$(RUSTGM_TEST_APP)"
test-pa40: all
	$(GUARDED) $(PYTHON) scripts/course.py pa40 --app "$(RUSTGM_TEST_APP)"
	$(PA40_NATIVE)
.PHONY: test-pa41 test-hosted-pa41
PA41_HOSTED = $(PYTHON) scripts/storage.py run --prune-under obj/pa41-hosted-editions -- \
	$(PYTHON) scripts/check_pa41_editions.py --app "$(RUSTGM_TEST_APP)"
test-pa41: all
	$(GUARDED) $(PYTHON) scripts/course.py pa41 --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/check_native.py pa41 --app "$(RUSTGM_TEST_APP)"
	$(PA41_HOSTED)
test-hosted-pa41: all
	$(PA41_HOSTED)
.PHONY: test-hosted-pa43
test-hosted-pa43: all
	$(PYTHON) scripts/storage.py run --prune-under obj/pa43-hosted-async -- \
		$(PYTHON) scripts/check_pa43_hosted.py --app "$(RUSTGM_TEST_APP)"
.PHONY: test-hosted-pa44 test-transport-pa44
test-hosted-pa44: all
	$(PYTHON) scripts/storage.py run --prune-under obj/pa44-hosted -- \
		$(PYTHON) scripts/check_hosted_fixture.py --assignment pa44 --app "$(RUSTGM_TEST_APP)" \
		--out "obj/pa44-hosted/$$(date +%s%N)"
test-transport-pa44: all
	$(PYTHON) scripts/storage.py run --prune-under obj/pa44-transport -- \
		$(PYTHON) scripts/check_pa44_source_transport.py --app "$(RUSTGM_TEST_APP)" \
		--rustc "$$(rustup which rustc)" --out "obj/pa44-transport/$$(date +%s%N)"
.PHONY: test-hosted-pa46
test-hosted-pa46: all
	$(PYTHON) scripts/storage.py run --prune-under obj/pa46-hosted -- \
		$(PYTHON) scripts/check_hosted_fixture.py --assignment pa46 --app "$(RUSTGM_TEST_APP)" \
		--out "obj/pa46-hosted/$$(date +%s%N)"
.PHONY: test-pa45
# PA45: rustc's command line and Cargo workspaces, the pinned toolchain's results
# recorded under obj/oracle-cache/pa45. PA45_ARGS='--family workspaces' selects.
test-pa45: all
	$(MAKE) -C pa45 test RUSTGM_TEST_APP="$(RUSTGM_TEST_APP)"
test-pa%: all
	$(PYTHON) scripts/course.py pa$* --app "$(RUSTGM_TEST_APP)"
ref-test: all
	@status=0; for stage in $(ACTIVE_PAS); do $(PYTHON) scripts/course.py $$stage --app "$(REF_TEST_APP)" --bless || status=1; done; exit $$status
ref-test-pa%: all
	$(PYTHON) scripts/course.py pa$* --app "$(REF_TEST_APP)" --bless
.PHONY: fmt-check
fmt-check:
	$(CARGO) fmt --manifest-path dev/Cargo.toml --all -- --check
lint: fmt-check
	$(PYTHON) scripts/storage.py run --no-prune -- $(CARGO) clippy --manifest-path dev/Cargo.toml --all-targets --all-features --locked -- -D warnings
setup-audit:
	$(PYTHON) -m venv obj/audit-venv
	obj/audit-venv/bin/pip install -r scripts/requirements-audit.txt
audit-rust:
	obj/audit-venv/bin/python -m unittest discover -s scripts/audit_tests -v
	obj/audit-venv/bin/python scripts/rust_audit.py --root .
.PHONY: audit-test-placement
AUDIT_PLACEMENT_ARGS ?=
audit-test-placement:
	obj/audit-venv/bin/python scripts/audit_pa_feature_placement.py --fail-on-early \
		--json-out obj/parallel/assignment-placement/audit.json $(AUDIT_PLACEMENT_ARGS)
test-harness:
	$(PYTHON) -m unittest discover -s scripts/tests -v
	$(PYTHON) scripts/maintainer_suites.py check
	$(PYTHON) scripts/check_layout.py
.PHONY: test-target-units
TARGET_UNITS_RUSTGM ?= $(ROOT)/obj/rust/release/rustgm
test-target-units:
	$(PYTHON) scripts/storage.py run --prune-under obj/qualification/target-units -- $(PYTHON) scripts/check_target_units.py --rustgm "$(TARGET_UNITS_RUSTGM)"
.PHONY: test-host-builds
test-host-builds: all
	$(PYTHON) scripts/storage.py run --prune-under obj/qualification/host-graph -- $(PYTHON) scripts/check_host_graph.py --app "$(RUSTGM_TEST_APP)"
	$(PYTHON) scripts/storage.py run --prune-under obj/qualification/host-graph -- $(PYTHON) scripts/check_host_graph.py --local --app "$(RUSTGM_TEST_APP)"
test-backend:
	$(PYTHON) scripts/backend.py --test
	$(PYTHON) scripts/backend.py --test-object
	$(PYTHON) scripts/backend.py --test-assembly
	$(PYTHON) scripts/backend.py --test-library
	$(PYTHON) scripts/backend.py --test-bridge
test-maintainer-native: test-backend
	$(GUARDED) $(CARGO) test --manifest-path dev/Cargo.toml --release --locked --no-fail-fast -- --ignored
	$(GUARDED) $(PYTHON) scripts/check_native.py --released-units --app "$(RUSTGM_TEST_APP)"
test-native: test-maintainer-native
	$(GUARDED) $(PYTHON) scripts/check_native.py pa11 --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/check_native.py pa12 --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/check_native.py pa13 --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/check_native.py pa14 --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/check_native.py pa16 --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/check_native.py pa17 --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/check_native.py pa18 --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/check_native.py pa19 --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/check_native.py pa20 --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/check_native.py pa21 --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/check_native.py pa22 --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/check_native.py pa23 --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/check_native.py pa24 --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/check_native.py pa25 --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/check_native.py pa26 --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/check_native.py pa27 --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/check_native.py pa28 --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/check_native.py pa29 --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/check_native.py pa30 --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/check_native.py pa31 --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/check_instance_linkage.py --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/check_native.py pa34 --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/check_native.py pa46 --app "$(RUSTGM_TEST_APP)"
	$(PA40_NATIVE)
	$(PA41_HOSTED)
test-native-pa40: all
	$(PA40_NATIVE)
test-native-pa%: all
	$(GUARDED) $(PYTHON) scripts/check_native.py pa$* --app "$(RUSTGM_TEST_APP)"
test-layouts: all
	$(PYTHON) scripts/check_layouts.py pa12 --app "$(RUSTGM_TEST_APP)"
test-upstream:
	$(PYTHON) scripts/upstream.py --verify
test-rustc: all test-layouts
	$(PYTHON) scripts/check_rustc.py
	$(GUARDED) $(PYTHON) scripts/check_syntax.py --released-units --app "$(RUSTGM_TEST_APP)"
	$(PYTHON) scripts/check_literals.py --app "$(RUSTGM_TEST_APP)"
	$(PYTHON) scripts/check_syntax.py pa3 --app "$(RUSTGM_TEST_APP)"
	$(PYTHON) scripts/check_syntax.py pa4 --app "$(RUSTGM_TEST_APP)"
	$(PYTHON) scripts/check_syntax.py pa5 --app "$(RUSTGM_TEST_APP)"
	$(PYTHON) scripts/check_syntax.py pa6 --app "$(RUSTGM_TEST_APP)"
	$(PYTHON) scripts/check_syntax.py pa7 --app "$(RUSTGM_TEST_APP)"
	$(PYTHON) scripts/check_syntax.py pa8 --app "$(RUSTGM_TEST_APP)"
	$(PYTHON) scripts/check_syntax.py pa9 --app "$(RUSTGM_TEST_APP)"
	$(PYTHON) scripts/check_syntax.py pa10 --app "$(RUSTGM_TEST_APP)"
	$(PYTHON) scripts/check_syntax.py pa11 --app "$(RUSTGM_TEST_APP)"
	$(PYTHON) scripts/check_syntax.py pa12 --app "$(RUSTGM_TEST_APP)"
	$(PYTHON) scripts/check_syntax.py pa13 --app "$(RUSTGM_TEST_APP)"
	$(PYTHON) scripts/check_syntax.py pa14 --app "$(RUSTGM_TEST_APP)"
	$(PYTHON) scripts/check_syntax.py pa15 --app "$(RUSTGM_TEST_APP)"
	$(PYTHON) scripts/check_syntax.py pa16 --app "$(RUSTGM_TEST_APP)"
	$(PYTHON) scripts/check_syntax.py pa17 --app "$(RUSTGM_TEST_APP)"
	$(PYTHON) scripts/check_syntax.py pa18 --app "$(RUSTGM_TEST_APP)"
	$(PYTHON) scripts/check_syntax.py pa19 --app "$(RUSTGM_TEST_APP)"
	$(PYTHON) scripts/check_syntax.py pa20 --app "$(RUSTGM_TEST_APP)"
	$(PYTHON) scripts/check_syntax.py pa21 --app "$(RUSTGM_TEST_APP)"
	$(PYTHON) scripts/check_syntax.py pa22 --app "$(RUSTGM_TEST_APP)"
	$(PYTHON) scripts/check_syntax.py pa23 --app "$(RUSTGM_TEST_APP)"
	$(PYTHON) scripts/check_syntax.py pa24 --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/check_syntax.py pa25 --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/check_syntax.py pa26 --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/check_syntax.py pa27 --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/check_syntax.py pa28 --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/check_syntax.py pa29 --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/check_syntax.py pa30 --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/check_syntax.py pa31 --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/check_syntax.py pa34 --app "$(RUSTGM_TEST_APP)"
	$(GUARDED) $(PYTHON) scripts/check_syntax.py pa46 --app "$(RUSTGM_TEST_APP)"
.PHONY: perf-codegen
perf-codegen:
	$(PYTHON) scripts/codegen_bench.py $(CODEGEN_ARGS)
perf: all
	$(GUARDED) $(PYTHON) scripts/measure_lexer.py
perf-literals: all
	$(GUARDED) $(PYTHON) scripts/measure_lexer.py --stage literals
perf-ast: all
	$(GUARDED) $(PYTHON) scripts/measure_lexer.py --stage ast
perf-crate-ast: all
	$(GUARDED) $(PYTHON) scripts/measure_lexer.py --stage crate-ast
perf-names: all
	$(GUARDED) $(PYTHON) scripts/measure_lexer.py --stage names
perf-expanded: all
	$(GUARDED) $(PYTHON) scripts/measure_lexer.py --stage expanded
perf-expanded-crate: all
	$(GUARDED) $(PYTHON) scripts/measure_lexer.py --stage expanded-crate
perf-types: all
	$(GUARDED) $(PYTHON) scripts/measure_lexer.py --stage types
perf-layouts: all
	$(GUARDED) $(PYTHON) scripts/measure_lexer.py --stage layouts
perf-body-ir: all
	$(GUARDED) $(PYTHON) scripts/measure_lexer.py --stage body-ir
perf-lowir: all
	$(GUARDED) $(PYTHON) scripts/measure_lexer.py --stage lowir
perf-ownership: all
	$(GUARDED) $(PYTHON) scripts/measure_lexer.py --stage ownership
clean:
	$(CARGO) clean --manifest-path dev/Cargo.toml

check-space:
	$(PYTHON) scripts/storage.py check
tidy:
	$(PYTHON) scripts/storage.py prune --apply
tidy-build:
	$(PYTHON) scripts/storage.py prune --apply --build-cache
