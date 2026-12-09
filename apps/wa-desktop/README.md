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

## Known limitations

This is an alpha. Statuses from other people are not shown yet, voice notes, videos and documents cannot be played or opened, no desktop notifications are sent, and video and group calls are not supported. It has only been tried on Linux.

## License

MIT. See [LICENSE](../../LICENSE), which keeps the copyright notice of the original whatsapp-rust author.
