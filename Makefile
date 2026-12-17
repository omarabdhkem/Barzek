.PHONY: build test cross-compile

ANDROID_NDK_HOME ?= $(ANDROID_SDK_ROOT)/ndk/26.1.10909125
ANDROID_NDK_BIN := $(ANDROID_NDK_HOME)/toolchains/llvm/prebuilt/linux-x86_64/bin

build:
	cargo build --workspace

test:
	cargo test --workspace

cross-compile:
	CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER=$(ANDROID_NDK_BIN)/aarch64-linux-android21-clang \
		cargo build -p proxy-bridge --target aarch64-linux-android
	CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER=$(ANDROID_NDK_BIN)/x86_64-linux-android21-clang \
		cargo build -p proxy-bridge --target x86_64-linux-android
