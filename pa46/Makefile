# RustGM Programming Assignment 46: Cargo builds.
# The suite runs rustc's command lines and Cargo workspaces with your compiler
# as rustc, and compares them with the pinned toolchain's recorded results.
ROOT := $(abspath ..)
PYTHON ?= python3
ifeq ($(origin RUSTGM_TEST_APP),undefined)
RUSTGM_TEST_APP := $(if $(wildcard $(ROOT)/dev/rustgm),$(ROOT)/dev/rustgm,$(ROOT)/obj/student/release/rustgm)
test check test-regressions: all
endif
RUSTGM_TEST_JOBS ?= 2
PA46_ARGS ?=
.PHONY: all test check
.DEFAULT_GOAL := test
all:
	$(MAKE) -C $(ROOT) all
test check:
	$(PYTHON) $(ROOT)/scripts/storage.py run --prune-under obj/pa46 --prune-under obj/tests/pa46 -- \
		$(PYTHON) $(ROOT)/scripts/grade_cargo.py --app "$(RUSTGM_TEST_APP)" \
		--jobs "$(RUSTGM_TEST_JOBS)" $(PA46_ARGS)

.PHONY: test-regressions
test-regressions:
	$(PYTHON) "$(ROOT)/scripts/storage.py" run --prune-under obj/hosted-fixtures --prune-under obj/pa46/toolchain -- \
		$(PYTHON) "$(ROOT)/scripts/check_hosted_fixture.py" --assignment pa46 \
		--app "$(abspath $(RUSTGM_TEST_APP))"
