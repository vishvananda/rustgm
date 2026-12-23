PYTHON ?= python3
CARGO ?= cargo
export CARGO_TARGET_DIR := $(CURDIR)/obj/student

.PHONY: all setup-backend setup-reference setup-rust-src backend-example test-upstream inception test-host-tools test-pa39
.PHONY: test-hosted-pa43
all:
	$(CARGO) build --release --locked

setup-backend:
	$(PYTHON) scripts/setup_backend.py

setup-reference:
	$(PYTHON) scripts/setup_reference.py

setup-rust-src:
	$(PYTHON) scripts/setup_rust_src.py --with-upstream-crates

.PHONY: bootstrap test-pa36
bootstrap:
	$(MAKE) -f scripts/self_host.mk ROOT="$(CURDIR)" test-bootstrap

inception:
	$(MAKE) -C pa46 test-self-hosting

test-pa36:
	$(MAKE) -C pa36 test

test-host-tools: test-pa36
	$(MAKE) -C pa38 test

test-pa39:
	$(MAKE) -C pa39 test

test-hosted-pa43:
	$(MAKE) -C pa43 test-hosted

backend-example:
	@set -eu; \
	config=$$($(PYTHON) scripts/backend.py --library-config); \
	folder=$$(printf '%s\n' "$$config" | sed -n 's/^folder=//p'); \
	mkdir -p obj/lowir-example; \
	$(CC) $(CPPFLAGS) $(CFLAGS) -std=c11 -Wall -Wextra -Werror -I"$$folder" \
		-c examples/lowir-library/return42.c -o obj/lowir-example/producer.o; \
	$(CC) $(LDFLAGS) obj/lowir-example/producer.o "$$folder/liburc_c_api.a" \
		-pthread -ldl -lm -o obj/lowir-example/producer; \
	obj/lowir-example/producer obj/lowir-example/return42.o; \
	$(CC) $(LDFLAGS) -Wl,--gc-sections obj/lowir-example/return42.o -o obj/lowir-example/return42; \
	status=0; obj/lowir-example/return42 || status=$$?; \
	test "$$status" -eq 42; \
	printf 'LowIR example returned %s\n' "$$status"

test-upstream:
	$(PYTHON) scripts/upstream.py --verify
