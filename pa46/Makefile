# RustGM Programming Assignment 46: Cargo builds.
# The suite runs rustc's command lines and Cargo workspaces with your compiler
# as rustc, and compares them with the pinned toolchain's recorded results.
ROOT := $(abspath ..)
PYTHON ?= python3
RUSTGM_TEST_APP ?= $(ROOT)/dev/rustgm
RUSTGM_TEST_JOBS ?= 2
PA46_ARGS ?=
.PHONY: all test check
.DEFAULT_GOAL := test
all:
	$(MAKE) -C $(ROOT) all
test check: all
	$(PYTHON) $(ROOT)/scripts/storage.py run --prune-under obj/pa46 --prune-under obj/tests/pa46 -- \
		$(PYTHON) $(ROOT)/scripts/grade_cargo.py --app "$(RUSTGM_TEST_APP)" \
		--jobs "$(RUSTGM_TEST_JOBS)" $(PA46_ARGS)
