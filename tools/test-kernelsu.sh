#!/usr/bin/env bash
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
SERVICE="$ROOT/kernelsu/service.sh"
CUSTOMIZE="$ROOT/kernelsu/customize.sh"

bash -n "$SERVICE"
bash -n "$CUSTOMIZE"
bash -n "$ROOT/kernelsu/runtime-entry.sh"
bash -n "$ROOT/kernelsu/post-fs-data.sh"
bash -n "$ROOT/kernelsu/uninstall.sh"
grep -F -x 'umask 077' "$SERVICE" >/dev/null
grep -F -x 'RUNTIME_ROOT=/data/adb/uclone-slices-v2' "$SERVICE" >/dev/null
grep -F 'CE_STORAGE_ROOT=/data/misc_ce/0/uclone-slices-v2' "$SERVICE" >/dev/null
grep -F 'DE_STORAGE_ROOT=/data/misc_de/0/uclone-slices-v2' "$SERVICE" >/dev/null
grep -F 'BUILD_ID=$(sed -n '\''s/^runtimeBuildId=//p'\'' "$MODDIR/module.prop")' "$SERVICE" >/dev/null
grep -F '[ ! -L "$DIRECTORY" ]' "$SERVICE" >/dev/null
grep -F 'chown 0:0 "$DIRECTORY"' "$SERVICE" >/dev/null
grep -F 'chmod 0700 "$DIRECTORY"' "$SERVICE" >/dev/null
grep -F '0:0:700' "$SERVICE" >/dev/null
grep -F 'readlink "/proc/$PID/exe"' "$SERVICE" >/dev/null
grep -F '[ -S "$SOCKET" ]' "$SERVICE" >/dev/null
grep -F 'UCLONE_EXPECTED_BUILD_ID="$BUILD_ID" "$MODDIR/bin/slotctl" check-runtime' "$SERVICE" >/dev/null
grep -F 'chmod 0600 "$SOCKET"' "$SERVICE" >/dev/null
grep -F 'kill -9 "$PID"' "$SERVICE" >/dev/null
grep -F '/system/bin/nsenter -t 1 -m --' "$SERVICE" >/dev/null
grep -F '"$MODDIR/bin/ucloned"' "$SERVICE" >/dev/null
grep -F 'mv -f "$LOG_FILE" "$LOG_FILE.1"' "$SERVICE" >/dev/null
grep -F 'ucloned upgrade replaced anchor build=' "$SERVICE" >/dev/null
grep -F 'INSTALL_ID=$(cat "$MODDIR/install.id" 2>/dev/null)' "$SERVICE" >/dev/null
grep -F 'RUNTIME_INSTALL_FILE=$RUNTIME_ROOT/runtime-install-id' "$SERVICE" >/dev/null
grep -F '[ "$MODE" = "restart" ] || exit 0' "$SERVICE" >/dev/null
grep -F 'ANCHOR_OLD_INSTALL=$(cut -d '\'' '\'' -f6 "$ANCHOR_RECORD" 2>/dev/null)' "$SERVICE" >/dev/null
grep -F '[ "$ANCHOR_OLD_INSTALL" != "$INSTALL_ID" ]' "$SERVICE" >/dev/null
grep -F 'printf '\''%s'\'' "$INSTALL_ID" >"$RUNTIME_INSTALL_FILE"' "$SERVICE" >/dev/null
grep -F 'runtime namespace anchor could not be started; a reboot is required' "$ROOT/kernelsu/runtime-entry.sh" >/dev/null
if grep -E 'package|mount|disable|enable|reconcile|rescue' "$SERVICE" >/dev/null; then
    exit 1
fi
grep -F -x 'id=uclone-slices-v2' "$ROOT/kernelsu/module.prop" >/dev/null
grep -E -x 'runtimeBuildId=[0-9]+\.[0-9]+\.[0-9]+' "$ROOT/kernelsu/module.prop" >/dev/null

grep -F 'install.id' "$ROOT/native/namespace_anchor.cpp" >/dev/null
grep -F 'set_perm "$MODPATH/install.id" 0 0 0600' "$CUSTOMIZE" >/dev/null
grep -F 'write_install_id' "$ROOT/tools/test-native-namespaces.py" >/dev/null

# The installer must generate a fresh identity on every run, including a same-version
# reinstall, and write it where the Runtime and anchor read it.
CUSTOMIZE_LAB=$(mktemp -d)
trap 'rm -rf -- "$CUSTOMIZE_LAB"' EXIT
mkdir -p "$CUSTOMIZE_LAB/bin"
first=$(
    MODPATH=$CUSTOMIZE_LAB
    ui_print() { :; }
    set_perm_recursive() { :; }
    set_perm() { :; }
    . "$CUSTOMIZE"
    cat "$MODPATH/install.id"
)
second=$(
    MODPATH=$CUSTOMIZE_LAB
    ui_print() { :; }
    set_perm_recursive() { :; }
    set_perm() { :; }
    . "$CUSTOMIZE"
    cat "$MODPATH/install.id"
)
test -n "$first"
test -n "$second"
test "$first" != "$second"
case "$first" in
    *[!A-Za-z0-9-]*) exit 1 ;;
esac
