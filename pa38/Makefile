# RustGM Programming Assignment 38: host tools and procedural macros.
# The suite builds each build script and macro host with your compiler, then
# compares them with the pinned rustc's recorded results.
ROOT := $(abspath ..)
PYTHON ?= python3
RUSTGM_TEST_APP ?= $(ROOT)/dev/rustgm
RUSTGM_TEST_JOBS ?= 2
PA38_ARGS ?=
.PHONY: all test check
.DEFAULT_GOAL := test
all:
	$(MAKE) -C $(ROOT) all
test check: all
	$(PYTHON) $(ROOT)/scripts/storage.py run -- $(PYTHON) $(ROOT)/scripts/grade_host_tools.py \
		--app "$(RUSTGM_TEST_APP)" --jobs "$(RUSTGM_TEST_JOBS)" $(PA38_ARGS)
