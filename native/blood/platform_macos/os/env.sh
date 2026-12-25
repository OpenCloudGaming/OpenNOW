# Sourced by build.sh and ci/test_intel.sh, from the workspace root, with `arch` set to arm64 or x86_64.
# Makes Blood compile and link through os/clang for macOS MACOSX_DEPLOYMENT_TARGET.
macos=${MACOSX_DEPLOYMENT_TARGET:-13.0}
# Blood refuses to aim below 14.4, so os/clang alone knows the real version.
unset MACOSX_DEPLOYMENT_TARGET
package=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)

export OPENNOW_CLANG=${OPENNOW_CLANG:-$(xcrun --find clang)}
export SDKROOT=${SDKROOT:-$(xcrun --sdk macosx --show-sdk-path)}
export OPENNOW_MACOS_TARGET=$arch-apple-macosx$macos
export OPENNOW_LINK_FLAGS="-L$PWD/base/vendor/lib -L$package/opus/lib"
export OPENNOW_INCLUDE=$PWD/base/vendor/include
export BLOOD_CC=$package/os/clang
export BLOOD_CPU=${BLOOD_CPU:-generic}
# Blood links some outputs with ld itself, which would skip os/clang.
export BLOOD_DIRECT_LD=0
# Blood's trap records subtract symbols from other units. Clang refuses that for Intel, so there the
# linker compiles all units as one.
if [ "$arch" = x86_64 ]; then export BLOOD_LTO=full; fi
# Objects from os/clang must never mix with the ones a plain `blood build` caches. Packages may.
cache=${BLOOD_CACHE_DIR:-$HOME/.cache/blood}
export BLOOD_PKG_CACHE=${BLOOD_PKG_CACHE:-$cache/v1/pkgs}
export BLOOD_CACHE_DIR=$cache/opennow/$OPENNOW_MACOS_TARGET${OPENNOW_OS_SYNC_PRIVATE:+-private}
mkdir -p "$BLOOD_CACHE_DIR"
