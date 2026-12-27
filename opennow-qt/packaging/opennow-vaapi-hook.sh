#!/bin/sh

case "$(uname -m)" in
    x86_64) opennow_multiarch=x86_64-linux-gnu opennow_ld_abi=x86-64 ;;
    aarch64) opennow_multiarch=aarch64-linux-gnu opennow_ld_abi=AArch64 ;;
    *) opennow_multiarch='' opennow_ld_abi='' ;;
esac

opennow_host_libva() {
    [ -n "$opennow_ld_abi" ] || return 1
    opennow_ld_cache=$(PATH="$PATH:/sbin:/usr/sbin" ldconfig -p 2>/dev/null) || return 1
    for opennow_library in libva.so.2 libva-drm.so.2; do
        printf '%s\n' "$opennow_ld_cache" \
            | grep -q "^[[:space:]]*$opennow_library (libc6,$opennow_ld_abi)" || return 1
    done
}

if ! opennow_host_libva; then
    opennow_libva_fallback="${this_dir:?}/usr/lib/libva-fallback"
    case ":${LD_LIBRARY_PATH-}:" in
        *":$opennow_libva_fallback:"*) ;;
        *) LD_LIBRARY_PATH="$opennow_libva_fallback${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" ;;
    esac
    export LD_LIBRARY_PATH
    if [ "${LIBVA_DRIVERS_PATH+x}" != x ]; then
        LIBVA_DRIVERS_PATH=/usr/lib/dri:/usr/lib64/dri
        if [ -n "$opennow_multiarch" ]; then
            LIBVA_DRIVERS_PATH="$LIBVA_DRIVERS_PATH:/usr/lib/$opennow_multiarch/dri"
        fi
        export LIBVA_DRIVERS_PATH
    fi
fi

opennow_ivy_bridge_render_node() {
    opennow_drm_root="${OPENNOW_DRM_SYSFS:-/sys/class/drm}"
    for opennow_render in "$opennow_drm_root"/renderD*/device; do
        [ -r "$opennow_render/vendor" ] || continue
        [ -r "$opennow_render/device" ] || continue
        opennow_vendor=$(cat "$opennow_render/vendor" 2>/dev/null) || continue
        opennow_device_id=$(cat "$opennow_render/device" 2>/dev/null) || continue
        if [ "$opennow_vendor" = "0x8086" ] && [ "$opennow_device_id" = "0x0152" ]; then
            return 0
        fi
    done
    return 1
}

opennow_has_i965_driver() {
    if [ -n "${LIBVA_DRIVERS_PATH:-}" ]; then
        opennow_paths=$LIBVA_DRIVERS_PATH
    else
        opennow_paths="${OPENNOW_DEFAULT_LIBVA_DRIVERS_PATH:-/usr/lib64/dri-nonfree:/usr/lib64/dri-freeworld:/usr/lib64/dri:/usr/lib/x86_64-linux-gnu/dri:/usr/lib/dri}"
    fi
    while [ -n "$opennow_paths" ]; do
        case "$opennow_paths" in
            *:*)
                opennow_dir=${opennow_paths%%:*}
                opennow_paths=${opennow_paths#*:}
                ;;
            *)
                opennow_dir=$opennow_paths
                opennow_paths=''
                ;;
        esac
        if [ -f "$opennow_dir/i965_drv_video.so" ]; then
            return 0
        fi
    done
    return 1
}

if [ "${LIBVA_DRIVER_NAME:-}" = "" ] && opennow_ivy_bridge_render_node && opennow_has_i965_driver; then
    LIBVA_DRIVER_NAME=i965
    export LIBVA_DRIVER_NAME
fi
