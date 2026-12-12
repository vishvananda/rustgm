ROOT := $(abspath ..)
PA := $(notdir $(CURDIR))
PYTHON ?= python3

ifeq ($(origin RUSTGM_TEST_APP),undefined)
RUSTGM_TEST_APP := $(ROOT)/obj/student/release/rustgm
test-text: all
endif

.PHONY: all test test-text check
.DEFAULT_GOAL := test
all:
	$(MAKE) -C "$(ROOT)" all

test: test-text
test-text:
	$(PYTHON) "$(ROOT)/scripts/course.py" $(PA) --app "$(abspath $(RUSTGM_TEST_APP))"

check: test
