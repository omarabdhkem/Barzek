#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

TMP_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/gen-mock-rom-e2e.XXXXXX")"
trap 'rm -rf "$TMP_ROOT"' EXIT

cargo build --quiet -p test-fixtures --bin gen-mock-rom
cargo build --quiet -p rom-analyzer --bin rom-analyzer

TARGET_DIR="${CARGO_TARGET_DIR:-$REPO_ROOT/target}"
GEN_ROM="$TARGET_DIR/debug/gen-mock-rom"
ANALYZER="$TARGET_DIR/debug/rom-analyzer"

for oem in hyperos oxygenos oneui; do
    rom_dir="$TMP_ROOT/$oem/rom"
    report_dir="$TMP_ROOT/$oem/report"
    log_file="$TMP_ROOT/$oem/analyzer.log"

    "$GEN_ROM" --oem "$oem" --out-dir "$rom_dir" >/dev/null
    "$ANALYZER" --output-dir "$report_dir" "$rom_dir" >"$log_file"

    report="$report_dir/bridge-plan.json"
    if [[ ! -f "$report" ]]; then
        echo "ERROR: missing JSON report for $oem at $report" >&2
        exit 1
    fi

    python3 - "$report" "$oem" <<'PY'
import json
import sys

report_path, oem = sys.argv[1], sys.argv[2]
with open(report_path, encoding="utf-8") as handle:
    plan = json.load(handle)

expected = {
    "hyperos": {
        "service": "vendor.xiaomi.hardware.display@1.0",
        "init_service": "vendor.xiaomi.hardware.camera",
        "library": "lib64/libmiui_blur.so",
        "binary": "bin/hw/vendor.xiaomi.hardware.display@1.0-service",
        "apk": "priv-app/MiuiSystemUI.apk",
        "vendor_library": "libmiui_blur.so",
    },
    "oxygenos": {
        "service": "vendor.oplus.hardware.charging@1.0",
        "init_service": "vendor.oplus.hardware.display",
        "library": "lib64/liboplus_ui.so",
        "binary": "bin/hw/vendor.oplus.hardware.charging@1.0-service",
        "apk": "priv-app/OplusLauncher.apk",
        "vendor_library": "liboplus_ui.so",
    },
    "oneui": {
        "service": "vendor.samsung.hardware.health@1.0",
        "init_service": "vendor.samsung.hardware.camera",
        "library": "lib64/libsamsung_sysui.so",
        "binary": "bin/hw/vendor.samsung.hardware.health@1.0-service",
        "apk": "priv-app/OneUiHome.apk",
        "vendor_library": "libsamsung_sysui.so",
    },
}[oem]

assert plan["schema_version"] == 1, "unexpected schema version"
files = plan["files"]
summary = plan["summary"]
assert summary["total_files"] == len(files), "summary total does not match files"
assert summary["proxy_required"] >= 1, "expected at least one PROXY_REQUIRED artifact"
assert summary["translate_arm64"] >= 1, "expected at least one TRANSLATE_ARM64 artifact"
assert summary["mock_hal_needed"] >= 2, "expected HAL descriptor files to need mocks"

def find_file(suffix):
    matches = [entry for entry in files if entry["path"].replace("\\", "/").endswith(suffix)]
    assert matches, f"missing report entry ending with {suffix}"
    return matches[0]

for suffix in (expected["binary"], expected["library"]):
    entry = find_file(suffix)
    assert entry["kind"] == "elf", f"{suffix} should be classified as an ELF"
    assert entry["architecture"] == "aarch64", f"{suffix} should be aarch64"
    assert entry["dependencies"], f"{suffix} should declare DT_NEEDED dependencies"

for entry in files:
    if entry["kind"] in ("elf", "apk_native_lib"):
        assert entry["architecture"] == "aarch64", f"unexpected architecture for {entry['path']}"

apk = find_file(expected["apk"])
assert apk["kind"] == "apk"
assert apk["classification"] == "TRANSLATE_ARM64"
assert apk["has_arm64_native_libs"] is True
assert apk["is_pure_java_dex"] is False
assert "lib/arm64-v8a/libnative_ui.so" in apk["native_libraries"]

native_ui = find_file(f'{expected["apk"]}!/lib/arm64-v8a/libnative_ui.so')
assert native_ui["kind"] == "apk_native_lib"
assert native_ui["architecture"] == "aarch64"
assert native_ui["dependencies"]

manifest = find_file("etc/vintf/manifest.xml")
assert manifest["classification"] == "MOCK_HAL_NEEDED"
assert expected["service"] in manifest["hal_services"]

rc_entries = [
    entry
    for entry in files
    if entry["kind"] == "hal_rc" and entry["path"].endswith(".rc")
]
assert rc_entries, "expected at least one init .rc descriptor"
assert any(expected["init_service"] in entry["hal_services"] for entry in rc_entries)

service_names = {service["name"] for service in plan["hal_services"]}
assert expected["service"] in service_names
assert expected["init_service"] in service_names
assert expected["vendor_library"] in plan["vendor_libraries"]
PY

    echo "PASS: $oem e2e smoke test"
done

echo "All OEM mock ROM e2e checks passed."
