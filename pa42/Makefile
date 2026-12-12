include ../scripts/assignment.mk

.PHONY: test-targets test-hosted
test: test-targets test-hosted
test-targets: all
	$(PYTHON) $(ROOT)/scripts/storage.py run --prune-under obj/pa42-targets -- \
		$(PYTHON) $(ROOT)/scripts/check_export_census.py --target-intrinsics --hosted std \
		--check-target-profile --app "$(abspath $(RUSTGM_TEST_APP))" --out "$(ROOT)/obj/pa42-targets/$$(date +%s%N)"

test-hosted: all
	$(PYTHON) $(ROOT)/scripts/storage.py run --prune-under obj/pa42-hosted -- \
		$(PYTHON) $(ROOT)/scripts/check_hosted_fixture.py --assignment pa42 --run-supported \
		--app "$(abspath $(RUSTGM_TEST_APP))" --out "$(ROOT)/obj/pa42-hosted/$$(date +%s%N)"
