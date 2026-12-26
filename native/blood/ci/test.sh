#!/usr/bin/env bash
# Tests every package that runs on this system, with the libraries the tests open. blood.yml runs it on all but Intel
# Macs, which Blood has no release for (platform_macos/ci/test_intel.sh).
# Usage: test.sh [PACKAGE...]
set -euo pipefail
cd "$(dirname "$0")/.."

work=${RUNNER_TEMP:-$(mktemp -d)}
packages=("$@")
run=()
case "$(uname -s)" in
    Linux)
        [[ $# -gt 0 ]] || packages=(base protocol hid webrtc transport core_services core_gfn core_app platform_linux platform engine streamer streamer_ffi platform_windows platform_macos awdl_helper)
        ./ffmpeg.sh ../opennow-streamer/vendor/ffmpeg-sys-next out/ffmpeg
        run=(xvfb-run -a)
        ;;
    Darwin)
        [[ $# -gt 0 ]] || packages=(base protocol hid webrtc transport core_services core_gfn core_app platform_macos awdl_helper platform engine streamer streamer_ffi)
        platform_macos/opus/build_opus.sh
        ;;
    *)
        [[ $# -gt 0 ]] || packages=(base protocol hid webrtc transport core_services core_gfn core_app platform_windows platform engine streamer streamer_ffi)
        ;;
esac

cmake -S platform/libraries -B "$work/libraries" -DCMAKE_BUILD_TYPE=Release -DCMAKE_OSX_DEPLOYMENT_TARGET=13.0
cmake --build "$work/libraries" --config Release --parallel
case "$(uname -s)" in
    Linux)
        # A sound device that plays nothing.
        printf 'pcm.!default { type null }\nctl.!default { type null }\n' >"$work/silent.conf"
        export LD_LIBRARY_PATH=$PWD/out/ffmpeg:$work/libraries/lib
        silent=$work/silent.conf
        ;;
    # macOS drops this variable when it starts bash, so it is set here and not in the workflow.
    Darwin) export DYLD_LIBRARY_PATH=$work/libraries/lib ;;
    # Blood looks beside the program and in System32, and the test program's folder changes.
    *) cp "$work"/libraries/lib/*.dll "$(cygpath -u "$SYSTEMROOT")/System32/" ;;
esac
export SDL_AUDIODRIVER=dummy

blood pkg fetch
failed=()
for package in "${packages[@]}"; do
    echo "== $package"
    # The tests of platform_linux bring a sound setup of their own.
    if [[ $package == platform && -n ${silent:-} ]]; then export ALSA_CONFIG_PATH=$silent; else unset ALSA_CONFIG_PATH; fi
    # The bash of macOS calls an empty list an unset variable.
    ${run[@]+"${run[@]}"} blood test "$package" --slowest 3 --timeout=120 --show-output 2>&1 | tee "$work/tests.log" || failed+=("$package")
    # On Linux only the tests that blood.yml runs with a sound server and a mock driver may skip themselves.
    if [[ $package == platform_linux && $(uname -s) == Linux ]] && grep -a SKIPPED "$work/tests.log" | grep -av "parity/audio/pipewire.sh\|tools/run_cuda_mock.py"; then
        failed+=("$package skipped tests")
    fi
done
[[ ${#failed[@]} -eq 0 ]] || { printf 'failed: %s\n' "${failed[@]}"; exit 1; }
