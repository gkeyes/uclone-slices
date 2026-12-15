#!/system/bin/sh

ui_print "- Installing UClone Slices"
set_perm_recursive "$MODPATH" 0 0 0755 0644
set_perm "$MODPATH/service.sh" 0 0 0755
set_perm "$MODPATH/bin/ucloned" 0 0 0755
set_perm "$MODPATH/bin/slotctl" 0 0 0755
set_perm "$MODPATH/bin/uclone-process-view" 0 0 0755
set_perm "$MODPATH/bin/uclone-namespace-anchor" 0 0 0755
set_perm "$MODPATH/runtime-entry.sh" 0 0 0755
set_perm "$MODPATH/post-fs-data.sh" 0 0 0755
set_perm "$MODPATH/uninstall.sh" 0 0 0755

# Every install, including reinstalling the same version, gets a fresh identity. The Runtime
# and the namespace anchor use it to tell a completed module install from a namespace that
# was lost unexpectedly within the same boot.
INSTALL_ID=
if [ -r /proc/sys/kernel/random/uuid ]; then
    INSTALL_ID=$(cat /proc/sys/kernel/random/uuid)
fi
if [ -z "$INSTALL_ID" ]; then
    INSTALL_ID="$(date +%s 2>/dev/null)-$$"
fi
printf '%s' "$INSTALL_ID" >"$MODPATH/install.id"
set_perm "$MODPATH/install.id" 0 0 0600
