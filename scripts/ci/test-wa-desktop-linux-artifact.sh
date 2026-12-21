#!/usr/bin/env bash
# Exercise the package entry point with a fake executable and toolchain.
set -euo pipefail

script=$(realpath -- "${1:-$(dirname -- "${BASH_SOURCE[0]}")/wa-desktop-linux-artifact.sh}")
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
export FIXTURE_CHECKOUT="$scratch/checkout" RUNNER_TEMP="$scratch/runner"
export CARGO_TARGET_DIR="$scratch/target" WA_DESKTOP_TARGET=x86_64-unknown-linux-gnu
export GITHUB_SHA=1234567890abcdef1234567890abcdef12345678
target="$CARGO_TARGET_DIR/$WA_DESKTOP_TARGET/release"
mkdir -p -- "$FIXTURE_CHECKOUT" "$RUNNER_TEMP" "$target"
cd "$FIXTURE_CHECKOUT"
printf '%s\n' 'fixture lock' > Cargo.lock
printf '%s\n' 'fixture license' > LICENSE
printf '%s\n' 'fixture bytes (not an executable format)' > "$target/wa-desktop"
chmod +x -- "$target/wa-desktop"

git() {
    case "$*" in
        'rev-parse HEAD') printf '%s\n' "$GITHUB_SHA" ;;
        'diff --quiet HEAD --') return 0 ;;
        'show -s --format=%ct HEAD') echo 0 ;;
        *) return 2 ;;
    esac
}
rustc() {
    [[ $* == '--version --verbose' ]] || return 2
    local version=2.0.0
    if [[ $PWD == "$FIXTURE_CHECKOUT" ]]; then version=1.0.0; fi
    printf 'rustc %s (fixture)\nrelease: %s\n' "$version" "$version"
}
cargo() {
    [[ $* == '--version' ]] || return 2
    local version=2.0.0
    if [[ $PWD == "$FIXTURE_CHECKOUT" ]]; then version=1.0.0; fi
    printf 'cargo %s (fixture)\n' "$version"
}
readelf() { printf '%s\n' '0x0000000000000001 (NEEDED) Shared library: [libfixture.so]'; }
# Fake the smoke step only; the archive and its checksum are real.
timeout() { [[ ${3:-} == xvfb-run ]]; }
export -f git rustc cargo readelf timeout

bash "$script" package
info=$(tar -xOf "$RUNNER_TEMP/wa-desktop-artifact/wa-desktop-linux-x86_64.tar.gz" BUILD-INFO.txt)
versions=$(printf '%s\n' "$info" | grep -E '^(rustc |release: |cargo )')
expected=$'rustc 1.0.0 (fixture)\nrelease: 1.0.0\ncargo 1.0.0 (fixture)'
if [[ $versions != "$expected" ]]; then
    printf 'BUILD-INFO did not report the checkout toolchain:\n%s\n' "$versions" >&2
    exit 1
fi
printf '%s\n' 'BUILD-INFO reports both tools from the checkout.'
