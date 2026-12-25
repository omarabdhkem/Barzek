# android-oem-bridge workspace Makefile
#
# Targets mirror the repository validation gate and the release packaging
# layout used by .github/workflows/release-artifacts.yml.

.PHONY: build test lint bench fmt doc fixtures-check package-check

# Default target: build the workspace.
build:
	cargo build --workspace

# Run the full workspace test suite (unit + integration + doc tests).
test:
	cargo test --workspace

# Lint all workspace targets; warnings are denied to match CI/validation gate.
lint:
	cargo clippy --workspace --all-targets -- -D warnings

# Ensure benchmarks compile (no benchmark execution).
bench:
	cargo bench --no-run

# Check formatting for the whole workspace.
fmt:
	cargo fmt --all -- --check

# Round-trip every fixture encoding through llvm-mc (local check; needs llvm-mc).
fixtures-check:
	python3 scripts/check-encodings.py

# Build workspace API documentation without external dependencies.
doc:
	cargo doc --workspace --no-deps

# Verify the clean release bundle layout used by .github/workflows/release-artifacts.yml.
# This does not build release artifacts; it checks that the source/package inputs exist
# and that the runtime/source bundle compositions are well-defined.
package-check:
	@set -eu; \
	echo "== release packaging inputs =="; \
	for p in Cargo.toml Cargo.lock Makefile README.md LICENSE crates docs .github/workflows/release-artifacts.yml; do \
		test -e "$$p" || { echo "missing required packaging input: $$p" >&2; exit 1; }; \
	done; \
	echo "== runtime bundle (expected contents) =="; \
	printf '%s\n' libproxy_bridge.so README.md LICENSE SHA256SUMS.txt; \
	echo "== clean source bundle (expected contents) =="; \
	printf '%s\n' Cargo.toml Cargo.lock Makefile README.md LICENSE SHA256SUMS.txt crates/ docs/; \
	echo "== forbidden in clean source bundle =="; \
	printf '%s\n' .github/ .opencode/ .devcontainer/ AGENTS.md CLAUDE.md .gitattributes .gitignore; \
	echo "ok"



# Run the differential fixtures on an independent aarch64 emulator.
# Needs clang with an aarch64 target, lld and qemu-aarch64-static.
ORACLE_DUMP ?= /tmp/oracle-fixtures.json

oracle-check:
	ORACLE_DUMP=$(ORACLE_DUMP) cargo test -p translation-core --test differential dump_fixtures_for_oracle_harness
	python3 scripts/oracle-harness.py $(ORACLE_DUMP)

.PHONY: oracle-check
