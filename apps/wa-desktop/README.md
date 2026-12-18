# wa-desktop

An unofficial desktop WhatsApp client written in Rust with [Iced](https://iced.rs). Version 0.0.2-alpha.

It is built on [whatsapp-rust](https://github.com/oxidezap/whatsapp-rust) by [oxidezap](https://github.com/oxidezap). This project is not affiliated with WhatsApp or Meta, and using an unofficial client may put your account at risk.

## Run

### Linux build prerequisite

Building or testing the desktop app requires the ALSA development files. On Debian and Ubuntu, install them before running Cargo:

```bash
sudo apt install pkg-config libasound2-dev
pkg-config --modversion alsa
```

If Cargo reports `Package 'alsa' was not found`, make sure the `pkg-config` command prints an ALSA version. The runtime library alone does not provide `alsa.pc`.

### Launch

```bash
cargo run --release -p wa-desktop
```

## Linux Actions preview

The **WA Desktop Linux** workflow stores a short-lived Linux x86_64 preview
artifact after the desktop checks, optimized build and fresh-profile smoke pass.
It contains the exact checked-out source SHA (the checkout merge SHA for a
pull request), Rust/Cargo versions, target and renderer features, the locked
dependency file, ELF dependencies, and content checksums. On this public
repository, treat the artifact as public. It is an unsigned CI preview, not a
release or updater. Only run an artifact from a workflow and source you trust.

Extract the inner tarball (it preserves the executable bit) and verify it
before launching without a linked account:

```bash
tar -xzf wa-desktop-linux-x86_64.tar.gz
sha256sum -c SHA256SUMS
demo_dir=$(mktemp -d)
XDG_CACHE_HOME="$demo_dir/cache" ICED_BACKEND=tiny-skia \
  ./wa-desktop --demo --data-dir "$demo_dir/data"
```

The binary is built on Ubuntu 24.04; it needs a compatible glibc, the native
libraries listed in `NATIVE-LIBRARIES.txt` (including ALSA), and an X11 or
Wayland session. On Ubuntu 24.04, `libasound2t64` provides ALSA, and
`libxkbcommon-x11-0` provides the keyboard library loaded at runtime for
X11. Use `ICED_BACKEND=tiny-skia` to select software rendering when
GPU acceleration is unavailable. The CI smoke checks that fallback in a
fresh synthetic X11 profile; it does not verify GPU acceleration, audio
hardware, a different distribution, or live-account behavior.

## Known limitations

This is an alpha. Statuses from other people are not shown yet, voice notes, videos and documents cannot be played or opened, no desktop notifications are sent, and video and group calls are not supported. It has only been tried on Linux.

## License

MIT. See [LICENSE](../../LICENSE), which keeps the copyright notice of the original whatsapp-rust author.
