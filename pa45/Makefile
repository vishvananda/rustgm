include ../scripts/assignment.mk

PA45_WORK ?= $(ROOT)/obj/pa45
PA45_OPT_LEVEL ?= 3
RUSTGM_TEST_JOBS ?= 2
ifdef RUSTGM_STAGE0
PA45_STAGE0_ARG := --stage0 "$(RUSTGM_STAGE0)"
else
PA45_STAGE0_ARG :=
endif

.PHONY: test-hosted test-self-hosting
test: test-hosted
test-hosted:
	$(PYTHON) "$(ROOT)/scripts/storage.py" run --prune-under obj/pa45-hosted -- \
		$(PYTHON) "$(ROOT)/scripts/check_hosted_fixture.py" --assignment pa45 \
		--app "$(abspath $(RUSTGM_TEST_APP))" --out "$(ROOT)/obj/pa45-hosted/$$(date +%s%N)"

test-self-hosting:
	$(PYTHON) "$(ROOT)/scripts/pa37_self_host.py" \
		--work "$(PA45_WORK)" \
		--optimization "$(PA45_OPT_LEVEL)" \
		--jobs "$(RUSTGM_TEST_JOBS)" \
		$(PA45_STAGE0_ARG) $(if $(PA45_ARTIFACT),--artifact "$(PA45_ARTIFACT)") $(PA45_ARGS) \
		complete --build-stage0
