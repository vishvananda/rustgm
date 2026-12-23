include ../scripts/assignment.mk
include ../scripts/self_host.mk

.PHONY: test-hosted
test: test-hosted
test-hosted: all
	$(PYTHON) "$(ROOT)/scripts/storage.py" run --prune-under obj/pa46-hosted -- \
		$(PYTHON) "$(ROOT)/scripts/check_hosted_fixture.py" --assignment pa46 \
		--app "$(abspath $(RUSTGM_TEST_APP))" --out "$(ROOT)/obj/pa46-hosted/$$(date +%s%N)"
