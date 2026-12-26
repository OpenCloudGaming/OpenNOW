#!/usr/bin/env bash
# Builds static OpenSSL into base/vendor, where package.blood looks before the system's own copy.
# usage: build.sh [OPENSSL_TARGET]
# OPENNOW_OPENSSL_ARCHIVE names a downloaded release archive for offline builds.
# On Windows run it from Git Bash inside a Visual Studio prompt, with Strawberry Perl and NASM,
# or LLVM's clang-cl for ARM64, whose plain target has no assembly and so no AES instructions.
set -euo pipefail

version=3.5.9
sha256=603f5602e2eef00d77fbd429d34dcd5822bb301757a1bc9cdb24c670f1eb859a
prefix="$(cd "$(dirname "$0")/.." && pwd)/vendor"

case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) target=linux-x86_64 ;;
    Linux-aarch64) target=linux-aarch64 ;;
    Darwin-arm64) target=darwin64-arm64-cc ;;
    Darwin-x86_64) target=darwin64-x86_64-cc ;;
    # The Visual Studio prompt says what it builds for, which may not be this machine's processor.
    MINGW*|MSYS*) if [ "${VSCMD_ARG_TGT_ARCH:-}" = arm64 ]; then target=VC-WIN64-CLANGASM-ARM; else target=VC-WIN64A; fi ;;
    *) target= ;;
esac
target="${1:-$target}"
[ -n "$target" ] || { echo "name an OpenSSL target for this machine" >&2; exit 2; }
stamp="$version $target ${MACOSX_DEPLOYMENT_TARGET:-}"
[ "$(cat "$prefix/openssl.stamp" 2>/dev/null)" = "$stamp" ] && exit 0

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
if [ -n "${OPENNOW_OPENSSL_ARCHIVE:-}" ]; then
    cp "$OPENNOW_OPENSSL_ARCHIVE" "$work/openssl.tar.gz"
else
    curl -fsSL --retry 5 --retry-all-errors -o "$work/openssl.tar.gz" "https://github.com/openssl/openssl/releases/download/openssl-$version/openssl-$version.tar.gz"
fi
if command -v sha256sum >/dev/null; then sum=$(sha256sum < "$work/openssl.tar.gz"); else sum=$(shasum -a 256 < "$work/openssl.tar.gz"); fi
[ "${sum%% *}" = "$sha256" ] || { echo "the OpenSSL download does not match its checksum" >&2; exit 1; }
tar -xzf "$work/openssl.tar.gz" -C "$work"
cd "$work/openssl-$version"

options=(no-shared no-apps no-tests no-docs no-module no-engine)
rm -rf "$prefix/lib" "$prefix/include"
mkdir -p "$prefix/lib"
if [[ "$target" == VC-* ]]; then
    export PATH="/c/Strawberry/perl/bin:/c/Program Files/NASM:$PATH"
    perl Configure "$target" "${options[@]}"
    nmake -nologo build_libs
    cp libssl.lib libcrypto.lib "$prefix/lib/"
else
    perl Configure "$target" "${options[@]}" -fPIC
    make -j"$(getconf _NPROCESSORS_ONLN)" build_libs >/dev/null
    cp libssl.a libcrypto.a "$prefix/lib/"
fi
cp -R include "$prefix/include"
echo "$stamp" > "$prefix/openssl.stamp"
