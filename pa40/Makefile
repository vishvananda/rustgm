include ../scripts/assignment.mk

.PHONY: test-native
test: test-native
test-native: all
	$(PYTHON) $(ROOT)/scripts/storage.py run --prune-under obj/pa40-unwind -- \
		$(PYTHON) $(ROOT)/scripts/check_pa40_unwind.py --app "$(abspath $(RUSTGM_TEST_APP))"
