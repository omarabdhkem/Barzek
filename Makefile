.PHONY: build test lint bench fmt cross-compile

ANDROID_NDK_HOME ?= $(ANDROID_SDK_ROOT)/ndk/26.1.10909125
ANDROID_NDK_BIN := $(ANDROID_NDK_HOME)/toolchains/llvm/prebuilt/linux-x86_64/bin

build:
	cargo build --workspace

test:
	cargo test --workspace

lint:
	cargo clippy --workspace --all-targets -- -D warnings

bench:
	cargo bench --no-run

fmt:
	cargo fmt --all -- --check

cross-compile:
	@if [ ! -x "$(ANDROID_NDK_BIN)/aarch64-linux-android21-clang" ] || [ ! -x "$(ANDROID_NDK_BIN)/x86_64-linux-android21-clang" ]; then \
		echo "Android NDK not found at $(ANDROID_NDK_HOME); skipping Android cross-compile"; \
	else \
		CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER=$(ANDROID_NDK_BIN)/aarch64-linux-android21-clang \
			cargo build -p proxy-bridge --target aarch64-linux-android; \
		CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER=$(ANDROID_NDK_BIN)/x86_64-linux-android21-clang \
			cargo build -p proxy-bridge --target x86_64-linux-android; \
	fi
