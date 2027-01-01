# Synorama

The name joins the Greek *syn* (together) and *orama* (view): everything in one view.

A small Windows 11 app, written in native Rust, that adds an island at the top of the screen and looks after the desktop around it.

- **Island:** clock, current song with lyrics and bars that follow the music, volume, timer, weather, clipboard history, a shelf for files, and battery and headphone messages.
- **Widgets:** clock and calendar, now playing, system, quick notes.
- **Wallpapers:** three built-in animations, your own video, or your Wallpaper Engine library.
- **Taskbar:** position, alignment, icon size, grouping and more, plus a see-through, blurred or coloured background.
- **Movies and TV:** activity, requests and upcoming releases from your own Radarr and Sonarr.

It steps aside in full-screen games, needs no admin rights, and sends nothing anywhere except weather, lyrics and poster look-ups and requests to your own servers.

## Building

Needs [Rust](https://rustup.rs) with the MSVC tools.

```
cd app
cargo build --release
```

The result is `app/target/release/synorama.exe`. Settings are kept in `%APPDATA%\Synorama`.

## See-through taskbar

Windows has no setting for this, so when it is turned on Explorer loads a small helper (`app/clear`) through Windows' interface for developer tools. It changes only the taskbar's background and puts it back when Synorama closes. It has not been tested with anti-cheat software.

[DESIGN.md](DESIGN.md) explains how the parts fit together.
