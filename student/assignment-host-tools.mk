ROOT := $(abspath ..)
PA := $(notdir $(CURDIR))
PYTHON ?= python3
RUSTGM_TEST_JOBS ?= 2

ifeq ($(origin RUSTGM_TEST_APP),undefined)
RUSTGM_TEST_APP := $(ROOT)/obj/student/release/rustgm
test: all
endif

.PHONY: all test check
.DEFAULT_GOAL := test
all:
	$(MAKE) -C "$(ROOT)" all

test:
	$(PYTHON) "$(ROOT)/scripts/storage.py" run -- $(PYTHON) "$(ROOT)/scripts/grade_host_tools.py" \
		--stage "$(PA)" --app "$(abspath $(RUSTGM_TEST_APP))" --jobs "$(RUSTGM_TEST_JOBS)" $(RUSTGM_HOST_TOOL_ARGS)

check: test
