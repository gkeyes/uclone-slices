#!/system/bin/sh

umask 077

MODDIR=${0%/*}
RUNTIME_ROOT=/data/adb/uclone-slices-v2
CE_STORAGE_ROOT=/data/misc_ce/0/uclone-slices-v2
DE_STORAGE_ROOT=/data/misc_de/0/uclone-slices-v2
SOCKET=$RUNTIME_ROOT/runtime.sock
PID_FILE=$RUNTIME_ROOT/ucloned.pid
RUNTIME_INSTALL_FILE=$RUNTIME_ROOT/runtime-install-id
BUILD_ID=$(sed -n 's/^runtimeBuildId=//p' "$MODDIR/module.prop")
INSTALL_ID=$(cat "$MODDIR/install.id" 2>/dev/null)
case "$INSTALL_ID" in
    ''|*[!A-Za-z0-9-]*) INSTALL_ID= ;;
esac
MODE=${1-}
PID=
PID_EXE=

[ -n "$BUILD_ID" ] || exit 1

secure_directory() {
    DIRECTORY=$1
    [ ! -L "$DIRECTORY" ] || return 1
    if [ -e "$DIRECTORY" ]; then
        [ -d "$DIRECTORY" ] || return 1
    else
        mkdir "$DIRECTORY" || return 1
    fi
    chown 0:0 "$DIRECTORY" || return 1
    chmod 0700 "$DIRECTORY" || return 1
    [ "$(stat -c '%u:%g:%a' "$DIRECTORY" 2>/dev/null)" = '0:0:700' ]
}

secure_existing_directory() {
    DIRECTORY=$1
    [ ! -L "$DIRECTORY" ] || return 1
    [ -e "$DIRECTORY" ] || return 0
    [ -d "$DIRECTORY" ] || return 1
    chown 0:0 "$DIRECTORY" || return 1
    chmod 0700 "$DIRECTORY" || return 1
    [ "$(stat -c '%u:%g:%a' "$DIRECTORY" 2>/dev/null)" = '0:0:700' ]
}

secure_directory "$RUNTIME_ROOT" || exit 1
secure_existing_directory "$CE_STORAGE_ROOT" || exit 1
secure_existing_directory "$DE_STORAGE_ROOT" || exit 1

runtime_transport_ready() {
    [ -f "$PID_FILE" ] || return 1
    PID=$(cat "$PID_FILE" 2>/dev/null)
    case "$PID" in
        ''|*[!0-9]*) return 1 ;;
    esac
    kill -0 "$PID" 2>/dev/null || return 1
    PID_EXE=$(readlink "/proc/$PID/exe" 2>/dev/null)
    [ "$PID_EXE" = "$MODDIR/bin/ucloned" ] || return 1
    if [ -n "$INSTALL_ID" ]; then
        [ "$(cat "$RUNTIME_INSTALL_FILE" 2>/dev/null)" = "$INSTALL_ID" ] || return 1
    fi
    [ -S "$SOCKET" ] || return 1
    UCLONE_EXPECTED_BUILD_ID="$BUILD_ID" "$MODDIR/bin/slotctl" check-runtime >/dev/null 2>&1 || return 1
    [ ! -L "$SOCKET" ] || return 1
    chown 0:0 "$SOCKET" || return 1
    chmod 0600 "$SOCKET" || return 1
    [ "$(stat -c '%u:%g:%a' "$SOCKET" 2>/dev/null)" = '0:0:600' ]
}

if runtime_transport_ready; then
    [ "$MODE" = "restart" ] || exit 0
fi

case "$PID_EXE" in
    "$MODDIR/bin/ucloned"|"$MODDIR/bin/ucloned (deleted)")
        kill -9 "$PID" 2>/dev/null
        ;;
esac

rm -f "$PID_FILE" "$SOCKET"
# Keep exactly the previous start's log so the file cannot grow across boots.
LOG_FILE=$RUNTIME_ROOT/ucloned.log
[ ! -f "$LOG_FILE" ] || mv -f "$LOG_FILE" "$LOG_FILE.1"
printf 'ucloned start %s build=%s\n' "$(date '+%Y-%m-%d %H:%M:%S')" "$BUILD_ID" >"$LOG_FILE"
# A module install stops the old Runtime but can leave a namespace anchor record from
# the previous install within this boot. The anchor refuses same-boot reconstruction, so
# replace only a record from another build or another install: the old Runtime was
# already stopped for that install. A record from the current install stays untouched
# and fail-closed.
ANCHOR_RECORD=$RUNTIME_ROOT/namespace-anchor
if [ -f "$ANCHOR_RECORD" ]; then
    ANCHOR_OLD_BUILD=$(cut -d ' ' -f1 "$ANCHOR_RECORD" 2>/dev/null)
    ANCHOR_OLD_INSTALL=$(cut -d ' ' -f6 "$ANCHOR_RECORD" 2>/dev/null)
    ANCHOR_REPLACE=
    if [ -n "$ANCHOR_OLD_BUILD" ] && [ "$ANCHOR_OLD_BUILD" != "$BUILD_ID" ]; then
        ANCHOR_REPLACE=1
    fi
    if [ -n "$INSTALL_ID" ] && [ "$ANCHOR_OLD_INSTALL" != "$INSTALL_ID" ]; then
        ANCHOR_REPLACE=1
    fi
    if [ -n "$ANCHOR_REPLACE" ]; then
        ANCHOR_OLD_PID=$(cut -d ' ' -f3 "$ANCHOR_RECORD" 2>/dev/null)
        case "$ANCHOR_OLD_PID" in
            ''|*[!0-9]*) ;;
            *)
                if kill -0 "$ANCHOR_OLD_PID" 2>/dev/null; then
                    ANCHOR_OLD_CMD=$(tr '\0' ' ' <"/proc/$ANCHOR_OLD_PID/cmdline" 2>/dev/null)
                    case "$ANCHOR_OLD_CMD" in
                        *uclone-namespace-anchor*) kill -9 "$ANCHOR_OLD_PID" 2>/dev/null ;;
                    esac
                fi
                ;;
        esac
        rm -f "$ANCHOR_RECORD"
        printf 'ucloned upgrade replaced anchor build=%s with %s\n' "$ANCHOR_OLD_BUILD" "$BUILD_ID" >>"$LOG_FILE"
    fi
fi
ANCHOR_PID=$("$MODDIR/bin/uclone-namespace-anchor" --check 2>/dev/null) || ANCHOR_PID=
if [ -n "$ANCHOR_PID" ]; then
    UCLONE_RUNTIME_ROOT="$RUNTIME_ROOT" \
    UCLONE_RUNTIME_SOCKET="$SOCKET" \
    UCLONE_BUILD_ID="$BUILD_ID" \
    /system/bin/nsenter -t "$ANCHOR_PID" -m -- \
    "$MODDIR/bin/ucloned" >>"$LOG_FILE" 2>&1 &
else
UCLONE_RUNTIME_ROOT="$RUNTIME_ROOT" \
UCLONE_RUNTIME_SOCKET="$SOCKET" \
UCLONE_BUILD_ID="$BUILD_ID" \
/system/bin/nsenter -t 1 -m -- \
/system/bin/unshare -m -- /system/bin/sh "$MODDIR/runtime-entry.sh" "$MODDIR" >>"$LOG_FILE" 2>&1 &
fi
echo "$!" >"$PID_FILE"
if [ -n "$INSTALL_ID" ]; then
    printf '%s' "$INSTALL_ID" >"$RUNTIME_INSTALL_FILE"
fi
