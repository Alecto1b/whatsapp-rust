#!/usr/bin/env bash
# Package only the release binary and public build inputs/reports.
set -euo pipefail
export LC_ALL=C

smoke() {
    local binary=$1 profile=$2 attempt
    local title='^(\([0-9]+\) )?WhatsApp$'
    cd "$profile"
    mkdir -m 700 home config cache data state runtime
    # DemoChats never starts the account backend. Start without ambient runner,
    # account, D-Bus or Wayland settings; preserve only this Xvfb's credentials.
    env -i PATH=/usr/bin:/bin LC_ALL=C HOME="$profile/home" \
        XDG_CONFIG_HOME="$profile/config" XDG_CACHE_HOME="$profile/cache" \
        XDG_DATA_HOME="$profile/data" XDG_STATE_HOME="$profile/state" \
        XDG_RUNTIME_DIR="$profile/runtime" DISPLAY="${DISPLAY:?}" \
        XAUTHORITY="${XAUTHORITY:?}" ICED_BACKEND=tiny-skia \
        "$binary" --demo --data-dir "$profile/data/wa-desktop" >demo.log 2>&1 &
    smoke_pid=$!
    trap 'kill "$smoke_pid" 2>/dev/null || true; wait "$smoke_pid" 2>/dev/null || true' EXIT
    for ((attempt = 0; attempt < 40; attempt++)); do
        if ! kill -0 "$smoke_pid" 2>/dev/null; then
            echo 'WA Desktop exited before showing its demo window.' >&2
            return 1
        fi
        if xdotool search --onlyvisible --all --name --pid "$smoke_pid" "$title" >/dev/null 2>&1; then
            sleep 1
            if kill -0 "$smoke_pid" 2>/dev/null &&
                xdotool search --onlyvisible --all --name --pid "$smoke_pid" "$title" >/dev/null 2>&1; then
                echo 'WA Desktop demo window is visible (fresh X11 profile, tiny-skia).'
                return 0
            fi
        fi
        sleep 0.5
    done
    echo 'WA Desktop did not show a stable demo window before the deadline.' >&2
    return 1
}

package() {
    local sha target binary stage artifact_dir archive epoch script
    sha=$(git rev-parse HEAD)
    [[ $sha == "${GITHUB_SHA:?}" ]] || {
        echo 'Checkout SHA differs from the workflow SHA.' >&2
        return 1
    }
    git diff --quiet HEAD -- || {
        echo 'Tracked sources are dirty; refusing to package this build.' >&2
        return 1
    }
    target=${WA_DESKTOP_TARGET:?}
    [[ $target == x86_64-unknown-linux-gnu ]]
    binary="${CARGO_TARGET_DIR:?}/$target/release/wa-desktop"
    [[ -f $binary && ! -L $binary && -x $binary ]]
    epoch=$(git show -s --format=%ct HEAD)
    script=$(realpath "${BASH_SOURCE[0]}")

    # Keep this mktemp path in script scope: EXIT runs after package() returns.
    package_workspace=$(mktemp -d -- "${RUNNER_TEMP:?}/wa-desktop-package.XXXXXXXX")
    readonly package_workspace
    trap 'rm -rf --one-file-system -- "$package_workspace"' EXIT
    stage="$package_workspace/stage"
    mkdir -m 700 "$stage" "$package_workspace/profile"
    install -m 0755 -- "$binary" "$stage/wa-desktop"

    # Smoke the staged bytes, not a different binary. Bound startup and teardown.
    timeout --kill-after=5s 35s xvfb-run -a \
        -s '-screen 0 1280x900x24 -nolisten tcp' \
        bash "$script" smoke "$stage/wa-desktop" "$package_workspace/profile"

    install -m 0644 -- Cargo.lock LICENSE "$stage/"
    {
        echo 'Direct ELF dependencies (graphics and desktop services may also load at runtime):'
        readelf -dW "$stage/wa-desktop" | awk '/\(NEEDED\)/ { print $NF; found = 1 } END { if (!found) exit 1 }'
    } > "$stage/NATIVE-LIBRARIES.txt"
    (
        cd "$stage"
        sha256sum wa-desktop Cargo.lock > SHA256SUMS
        sha256sum -c SHA256SUMS
        {
            printf 'source_sha=%s\ntarget=%s\n' "$sha" "$target"
            printf 'cargo_profile=release\ndesktop_features=default (gpu / iced/wgpu); iced/tiny-skia available\n'
            printf 'smoke=fresh X11 profile, --demo, tiny-skia, visible window, no account backend\n'
            printf 'binary_sha256=%s\ncargo_lock_sha256=%s\n' \
                "$(awk 'NR == 1 { print $1 }' SHA256SUMS)" \
                "$(awk 'NR == 2 { print $1 }' SHA256SUMS)"
            rustc --version --verbose
            cargo --version
        } > BUILD-INFO.txt
    )
    artifact_dir="$RUNNER_TEMP/wa-desktop-artifact"
    mkdir -m 700 "$artifact_dir"
    archive="$artifact_dir/wa-desktop-linux-x86_64.tar.gz"
    tar --sort=name --mtime="@$epoch" --owner=0 --group=0 --numeric-owner \
        -czf "$archive" -C "$stage" \
        wa-desktop Cargo.lock LICENSE SHA256SUMS BUILD-INFO.txt NATIVE-LIBRARIES.txt
}

case "${1:-}" in
    smoke) smoke "$2" "$3" ;;
    package) package ;;
    *) echo 'Expected: package or smoke.' >&2; exit 2 ;;
esac
