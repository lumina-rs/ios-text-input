#!/usr/bin/env bash
set -euo pipefail

HARNESS_DIR="$(cd "$(dirname "$0")" && pwd)"
SDK_PATH="$(xcrun --sdk iphonesimulator --show-sdk-path)"
DEPLOY_TARGET="17.0"
TARGET_TRIPLE="arm64-apple-ios${DEPLOY_TARGET}-simulator"
APP_DIR="${HARNESS_DIR}/build/IosTextInputHarness.app"
BUNDLE_ID="dev.iostextinput.harness"
SIM_NAME="${IOS_SIM_DEVICE:-}"
OUT_LOG="${HARNESS_DIR}/build/stdout.log"
ERR_LOG="${HARNESS_DIR}/build/stderr.log"

echo "Building Rust staticlib for aarch64-apple-ios-sim (iOS ${DEPLOY_TARGET}+)..."
IPHONEOS_DEPLOYMENT_TARGET="${DEPLOY_TARGET}" \
    cargo build --manifest-path "${HARNESS_DIR}/Cargo.toml" --target aarch64-apple-ios-sim

LIB_PATH="${HARNESS_DIR}/target/aarch64-apple-ios-sim/debug/libios_text_input_harness.a"
rm -rf "${APP_DIR}" "${OUT_LOG}" "${ERR_LOG}"
mkdir -p "${APP_DIR}"
cp "${HARNESS_DIR}/Info.plist" "${APP_DIR}/Info.plist"

echo "Compiling and linking Swift UIKit host (${TARGET_TRIPLE})..."
xcrun --sdk iphonesimulator swiftc \
    -target "${TARGET_TRIPLE}" \
    -sdk "${SDK_PATH}" \
    -parse-as-library \
    "${HARNESS_DIR}/main.swift" \
    "${LIB_PATH}" \
    -framework UIKit \
    -framework Foundation \
    -framework CoreFoundation \
    -o "${APP_DIR}/IosTextInputHarness"

# Resolve simulator UDID (reuse booted simulator or boot SIM_NAME).
UDID="$(xcrun simctl list devices booted -j | python3 -c '
import json, sys
data = json.load(sys.stdin)
for devs in data.get("devices", {}).values():
    for d in devs:
        if d.get("state") == "Booted":
            print(d["udid"])
            sys.exit(0)
')"

STARTED_SIM=0
if [[ -z "${UDID}" ]]; then
    UDID="$(xcrun simctl list devices available -j | python3 -c "
import json, sys
preferred = sys.argv[1]
data = json.load(sys.stdin)
fallback = None
for runtime, devs in sorted(data.get('devices', {}).items(), reverse=True):
    if 'iOS' not in runtime:
        continue
    for d in devs:
        if not d.get('isAvailable'):
            continue
        if preferred and d.get('name') == preferred:
            print(d['udid'])
            sys.exit(0)
        if fallback is None and d.get('name', '').startswith('iPhone'):
            fallback = d['udid']
if not preferred and fallback:
    print(fallback)
    sys.exit(0)
" "${SIM_NAME}")"
    if [[ -z "${UDID}" ]]; then
        if [[ -n "${SIM_NAME}" ]]; then
            echo "No available iOS Simulator named '${SIM_NAME}'" >&2
        else
            echo "No available iPhone iOS Simulator found" >&2
        fi
        exit 1
    fi
    echo "Booting iOS Simulator (${UDID})..."
    xcrun simctl boot "${UDID}"
    xcrun simctl bootstatus "${UDID}" -b
    STARTED_SIM=1
else
    # Ensure a pre-booted simulator (e.g. started in the background by CI) has
    # finished booting before `simctl install`.
    xcrun simctl bootstatus "${UDID}" -b
fi

cleanup() {
    if [[ "${STARTED_SIM}" -eq 1 && "${KEEP_SIM:-0}" != "1" ]]; then
        xcrun simctl shutdown "${UDID}" || true
    fi
}
trap cleanup EXIT

# Force the Simulator software keyboard on even when a Mac hardware keyboard is attached.
defaults write com.apple.iphonesimulator ConnectHardwareKeyboard -bool false || true

echo "Installing ${BUNDLE_ID} onto ${UDID}..."
xcrun simctl install "${UDID}" "${APP_DIR}"

echo "Launching ${BUNDLE_ID}..."
LAUNCH_LINE="$(xcrun simctl launch \
    --stdout="${OUT_LOG}" \
    --stderr="${ERR_LOG}" \
    --terminate-running-process \
    "${UDID}" "${BUNDLE_ID}")"
echo "${LAUNCH_LINE}"
APP_PID="$(echo "${LAUNCH_LINE}" | awk '{print $NF}')"

SCREENSHOT_TAKEN=0
for _ in $(seq 1 40); do
    if [[ -n "${HARNESS_SCREENSHOT:-}" && "${SCREENSHOT_TAKEN}" -eq 0 && -f "${OUT_LOG}" ]]; then
        if grep -q "HARNESS_HITTEST_PASS" "${OUT_LOG}"; then
            sleep 0.7
            xcrun simctl io "${UDID}" screenshot "${HARNESS_SCREENSHOT}" || true
            SCREENSHOT_TAKEN=1
        fi
    fi
    if ! kill -0 "${APP_PID}" 2>/dev/null; then
        break
    fi
    sleep 0.5
done

echo "--- stdout ---"
cat "${OUT_LOG}" 2>/dev/null || true
echo "--- stderr ---"
cat "${ERR_LOG}" 2>/dev/null || true

if [[ -f "${OUT_LOG}" ]] && grep -q "HARNESS_ALL_PASS" "${OUT_LOG}"; then
    echo "PASS: ios-text-input Simulator verification succeeded."
    exit 0
else
    echo "FAIL: HARNESS_ALL_PASS not observed." >&2
    exit 1
fi
