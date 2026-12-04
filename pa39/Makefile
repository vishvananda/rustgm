# RustGM Programming Assignment 39: derive and attribute macros.
# The suite builds each build script and macro host, original serde_derive's
# graph included, with your compiler, then compares them with the pinned
# rustc's recorded results.
ROOT := $(abspath ..)
PYTHON ?= python3
RUSTGM_TEST_APP ?= $(ROOT)/dev/rustgm
RUSTGM_TEST_JOBS ?= 2
PA39_ARGS ?=
.PHONY: all test check
.DEFAULT_GOAL := test
all:
	$(MAKE) -C $(ROOT) all
test check: all
	$(PYTHON) $(ROOT)/scripts/storage.py run -- $(PYTHON) $(ROOT)/scripts/grade_host_tools.py \
		--stage pa39 --app "$(RUSTGM_TEST_APP)" --jobs "$(RUSTGM_TEST_JOBS)" $(PA39_ARGS)
