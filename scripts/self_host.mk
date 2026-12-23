# The optional bootstrap and complete grade share both compiler generations.
PYTHON ?= python3
RUSTGM_TEST_JOBS ?= 2
PA46_WORK ?= $(ROOT)/obj/pa46
PA46_OPT_LEVEL ?= 3
SELF_HOST = $(PYTHON) "$(ROOT)/scripts/self_host.py" \
	--work "$(PA46_WORK)" --optimization "$(PA46_OPT_LEVEL)" --jobs "$(RUSTGM_TEST_JOBS)" \
	$(if $(RUSTGM_STAGE0),--stage0 "$(RUSTGM_STAGE0)") $(if $(RUSTGM_LINKER),--linker "$(RUSTGM_LINKER)") \
	$(if $(RUSTGM_RUST_SRC),--rust-src "$(RUSTGM_RUST_SRC)") $(if $(PA46_ARTIFACT),--artifact "$(PA46_ARTIFACT)") $(PA46_ARGS)

PA_STAGES := $(shell seq 1 30)
TEST_PA_TARGETS := $(addprefix test-pa,$(PA_STAGES))
TEST_THROUGH_TARGETS := $(addprefix test-through-pa,$(PA_STAGES))

.PHONY: stage0 stage1 rustgm-self stage2 rustgm-inception compare compare-rustgm-inception \
	negative-controls test-bootstrap test-self-hosting $(TEST_PA_TARGETS) $(TEST_THROUGH_TARGETS)

stage0:
	$(SELF_HOST) stage0

stage1 rustgm-self:
	$(SELF_HOST) stage1

stage2 rustgm-inception:
	$(SELF_HOST) stage2

compare compare-rustgm-inception:
	$(SELF_HOST) compare

negative-controls:
	$(SELF_HOST) negative-controls

$(TEST_PA_TARGETS): test-pa%:
	$(SELF_HOST) ladder --stage pa$*

$(TEST_THROUGH_TARGETS): test-through-pa%:
	$(SELF_HOST) ladder --through $*

test-bootstrap:
	$(SELF_HOST) test --through 24 --build-stage0

test-self-hosting:
	$(SELF_HOST) complete --build-stage0
