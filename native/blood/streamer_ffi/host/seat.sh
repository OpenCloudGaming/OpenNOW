#!/usr/bin/env bash
# Starts sessions on a stand-in seat with a Rust and a Blood library, and shows where they differ.
# PEER is nvst-peer-probe from Qt's build. Usage: seat.sh WORK RUST_LIBRARY BLOOD_LIBRARY PEER [SCENARIO...]
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
work=$1 rust=$2 blood=$3 peer=$4
shift 4
scenarios=("$@")
if [[ ${#scenarios[@]} == 0 ]]; then
    scenarios=(plays unified no-play old-seat no-password refuse-options refuse-describe refuse-setup refuse-announce refuse-play drop-after-setup http-403 http-404 http-503
        untrusted stop-while-starting destroy-while-starting silent-media no-video twice video video-loss video-shuffled video-gap video-destroy)
fi
mkdir -p "$work"/{rust,blood}
if [[ ! -f $work/seat.pem ]]; then
    new_key=(-newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes)
    openssl req -x509 "${new_key[@]}" -days 30 -subj "/CN=Stand-in seat authority" -keyout "$work/authority.key" -out "$work/authority.pem" 2>/dev/null
    openssl req "${new_key[@]}" -subj "/CN=127.0.0.1" -keyout "$work/seat.key" -out "$work/seat.csr" 2>/dev/null
    openssl x509 -req -in "$work/seat.csr" -CA "$work/authority.pem" -CAkey "$work/authority.key" -days 30 -extfile <(echo "subjectAltName=IP:127.0.0.1") -out "$work/seat.pem" 2>/dev/null
fi
# A sound device that plays nothing, so that this runs on a machine without one.
printf 'pcm.!default { type null }\nctl.!default { type null }\n' >"$work/silent.conf"
export ALSA_CONFIG_PATH=$work/silent.conf
system=/etc/ssl/certs/ca-certificates.crt
cat "$system" "$work/authority.pem" >"$work/roots.crt"
failed=0
for scenario in "${scenarios[@]}"; do
    for side in rust blood; do
        library=${!side}
        # The system's list of trusted certificates, with the seat's authority added for this process alone.
        roots=$work/roots.crt
        [[ $scenario == untrusted ]] && roots=$system
        unshare -rm bash -c 'mount --bind "$1" "$2" && shift 2 && LD_LIBRARY_PATH=$1 exec python3 "${@:2}"' _ "$roots" "$system" \
            "$(dirname "$library")" "$here/seat.py" "$library" "$peer" "$work/seat.pem" "$work/seat.key" "$scenario" \
            >"$work/$side/$scenario" 2>"$work/$side/$scenario.log" || echo "$scenario: $side failed, see $work/$side/$scenario.log"
    done
    if [[ -s $work/rust/$scenario ]] && diff "$work/rust/$scenario" "$work/blood/$scenario" >"$work/$scenario.diff"; then
        echo "$scenario: same"
    else
        echo "$scenario: DIFFERENT, see $work/$scenario.diff"
        failed=1
    fi
done
exit $failed
