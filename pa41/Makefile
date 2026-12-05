include ../scripts/assignment.mk

.PHONY: test-hosted
test: test-hosted
test-hosted: all
	$(PYTHON) $(ROOT)/scripts/storage.py run --prune-under obj/pa41-hosted-editions -- \
		$(PYTHON) $(ROOT)/scripts/check_pa41_editions.py --app "$(abspath $(RUSTGM_TEST_APP))"
