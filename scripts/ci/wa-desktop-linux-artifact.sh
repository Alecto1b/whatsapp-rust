#!/usr/bin/env bash
# Package only the release binary and public build inputs/reports.
set -euo pipefail
export LC_ALL=C

# Emit fixed, allowlisted markers, never the raw stderr (paths, addresses,
# and arbitrary output). The private capture is discarded with the profile.
report_demo_stderr() {
    if [[ ! -s demo.stderr ]]; then
        echo 'No demo stderr was captured.' >&2
        return
    fi
    head -c 8192 demo.stderr | awk '
        /panicked at/ { panic = 1 }
        /Library libxkbcommon-x11[.]so could not be loaded[.]/ { xkb = 1 }
        /error while loading shared libraries|cannot open shared object file/ { loader = 1 }
        /failed to open display|cannot open display|X11 connection|XOpenDisplay|Authorization required/ { display = 1 }
        /tiny-skia|tiny_skia|softbuffer|[Cc]ompositor/ { renderer = 1 }
        /tray unavailable|D-Bus|DBus|dbus/ { dbus = 1 }
        END {
            if (panic) print "  stderr marker: Rust panic"
            if (xkb) print "  stderr marker: libxkbcommon-x11 could not be loaded"
            if (loader) print "  stderr marker: shared library loader error"
            if (display) print "  stderr marker: X11 display connection or authorization"
            if (renderer) print "  stderr marker: renderer or compositor reference"
            if (dbus) print "  stderr marker: D-Bus or tray reference (not necessarily fatal)"
            if (!(panic || xkb || loader || display || renderer || dbus))
                print "  No allowlisted marker in the first 8192 stderr bytes."
        }
    ' >&2
}

smoke() {
    local binary=$1 profile=$2 attempt status poll
    local title='^(\([0-9]+\) )?WhatsApp$'
    cd "$profile"
    mkdir -m 700 home config cache data state runtime
    ulimit -c 0
    if ! xdotool getdisplaygeometry >/dev/null 2>&1; then
        echo 'Cannot query the isolated Xvfb display before launch.' >&2
        return 1
    fi
    # Keep the first 8 KiB only, draining the remaining stderr until exit.
    mkfifo -m 600 demo.stderr.pipe
    { head -c 8192 > demo.stderr; cat >/dev/null; } < demo.stderr.pipe &
    smoke_log_pid=$!
    smoke_pid=
    trap '
        if [[ -n $smoke_pid ]]; then
            kill "$smoke_pid" 2>/dev/null || true
            wait "$smoke_pid" 2>/dev/null || true
        fi
        kill "$smoke_log_pid" 2>/dev/null || true
        wait "$smoke_log_pid" 2>/dev/null || true
    ' EXIT
    # DemoChats never starts the account backend. Start without ambient runner,
    # account, D-Bus or Wayland settings; preserve only this Xvfb's credentials.
    env -i PATH=/usr/bin:/bin LC_ALL=C HOME="$profile/home" \
        XDG_CONFIG_HOME="$profile/config" XDG_CACHE_HOME="$profile/cache" \
        XDG_DATA_HOME="$profile/data" XDG_STATE_HOME="$profile/state" \
        XDG_RUNTIME_DIR="$profile/runtime" DISPLAY="${DISPLAY:?}" \
        XAUTHORITY="${XAUTHORITY:?}" ICED_BACKEND=tiny-skia RUST_LOG=warn \
        "$binary" --demo --data-dir "$profile/data/wa-desktop" >/dev/null 2>demo.stderr.pipe &
    smoke_pid=$!
    for ((attempt = 0; attempt < 40; attempt++)); do
        if ! kill -0 "$smoke_pid" 2>/dev/null; then
            status=0
            wait "$smoke_pid" 2>/dev/null || status=$?
            smoke_pid=
            # Give the collector a bounded chance to finish draining the pipe.
            for poll in 1 2 3 4 5; do
                kill -0 "$smoke_log_pid" 2>/dev/null || break
                sleep 0.05
            done
            printf 'WA Desktop exited before showing its demo window (exit %s).\n' "$status" >&2
            report_demo_stderr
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
    report_demo_stderr
    return 1
}

package() {
    local sha target binary stage unpacked artifact_dir archive epoch script status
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
    local rustc_info cargo_info
    # Rustup selects the checkout toolchain here, not in the temporary stage.
    rustc_info=$(rustc --version --verbose)
    cargo_info=$(cargo --version)
    epoch=$(git show -s --format=%ct HEAD)
    script=$(realpath "${BASH_SOURCE[0]}")

    # Keep this mktemp path in script scope: EXIT runs after package() returns.
    package_workspace=$(mktemp -d -- "${RUNNER_TEMP:?}/wa-desktop-package.XXXXXXXX")
    readonly package_workspace
    trap 'rm -rf --one-file-system -- "$package_workspace"' EXIT
    stage="$package_workspace/stage"
    mkdir -m 700 "$stage" "$package_workspace/profile"
    install -m 0755 -- "$binary" "$stage/wa-desktop"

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
            printf '%s\n%s\n' "$rustc_info" "$cargo_info"
        } > BUILD-INFO.txt
    )
    archive="$package_workspace/wa-desktop-linux-x86_64.tar.gz"
    tar --sort=name --mtime="@$epoch" --owner=0 --group=0 --numeric-owner \
        -czf "$archive" -C "$stage" \
        wa-desktop Cargo.lock LICENSE SHA256SUMS BUILD-INFO.txt NATIVE-LIBRARIES.txt

    # Confirm the artifact's actual contents and executable mode before
    # smoke-launching the extracted bytes with a fresh, isolated profile.
    unpacked="$package_workspace/unpacked"
    mkdir -m 700 "$unpacked"
    tar -xzf "$archive" -C "$unpacked"
    (cd "$unpacked" && sha256sum -c SHA256SUMS)
    [[ -f $unpacked/wa-desktop && ! -L $unpacked/wa-desktop && -x $unpacked/wa-desktop ]]

    # Bound startup and teardown.
    if timeout --kill-after=5s 35s xvfb-run -a \
        -s '-screen 0 1280x900x24 -nolisten tcp' \
        bash "$script" smoke "$unpacked/wa-desktop" "$package_workspace/profile"; then
        :
    else
        status=$?
        printf 'Linux demo smoke failed (runner exit %s); no archive will be uploaded.\n' "$status" >&2
        return "$status"
    fi

    artifact_dir="$RUNNER_TEMP/wa-desktop-artifact"
    mkdir -m 700 "$artifact_dir"
    mv -- "$archive" "$artifact_dir/"
}

case "${1:-}" in
    smoke) smoke "$2" "$3" ;;
    package) package ;;
    *) echo 'Expected: package or smoke.' >&2; exit 2 ;;
esac
