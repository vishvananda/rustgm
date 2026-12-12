include ../scripts/assignment.mk

.PHONY: test-hosted
test: test-hosted
test-hosted: all
	$(PYTHON) $(ROOT)/scripts/storage.py run --prune-under obj/pa43-hosted-async -- \
		$(PYTHON) $(ROOT)/scripts/check_pa43_hosted.py --app "$(abspath $(RUSTGM_TEST_APP))"
