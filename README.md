# Synorama

The name joins the Greek *syn* (together) and *orama* (view): everything in one view.

A small Windows 11 app, written in native Rust, that adds an island at the top of the screen and looks after the desktop around it.

![The open island and three widgets over the Aurora wallpaper](pictures/desktop.png)

- **Island:** clock, current song with lyrics and bars that follow the music, volume, timer, weather, clipboard history, a shelf for files, and battery and headphone messages.
- **Widgets:** clock and calendar, now playing, system, quick notes.
- **Wallpapers:** three built-in animations, your own video, or your Wallpaper Engine library.
- **Taskbar:** position, alignment, icon size, grouping and more, plus a see-through, blurred or coloured background.
- **Movies and TV:** activity, requests and upcoming releases from your own Radarr and Sonarr.

It steps aside in full-screen games, needs no admin rights, and sends nothing anywhere except weather, lyrics and poster look-ups and requests to your own servers.

## Download

1. Get `synorama.zip` from the [latest release](https://github.com/DarkAngelGR/synorama/releases/latest).
2. Unpack it into a folder you will keep, and start `synorama.exe`.
3. Right-click the tray icon for the settings.

The program is not signed, so Windows may show "Windows protected your PC". *More info*, then *Run anyway*, starts it. Each release lists the SHA-256 of the download, or you can build it yourself.

It is made for 64-bit Windows 11 and has been tested on one PC so far.

To remove it, use *Undo* under Settings > Taskbar if you changed the taskbar, turn off starting with Windows, quit from the tray icon, then delete the program and `%APPDATA%\Synorama`.

## Pictures

Drawn by the app itself, with made-up songs, films and notes.

![Lyrics, weather, sound, clipboard, timer, and movies and TV](pictures/pages.png)

| Wallpapers | Taskbar |
| --- | --- |
| ![Wallpaper settings](pictures/wallpapers.png) | ![Taskbar settings](pictures/taskbar.png) |

## Building

Needs [Rust](https://rustup.rs) with the MSVC tools.

```
cd app
cargo build --release
```

The result is `app/target/release/synorama.exe`. Settings are kept in `%APPDATA%\Synorama`. `release.ps1` makes the download, and `synorama.exe --pictures <folder>` draws the pictures above.

## See-through taskbar

Windows has no setting for this, so when it is turned on Explorer loads a small helper (`app/clear`) through Windows' interface for developer tools. It changes only the taskbar's background and puts it back when Synorama closes. It has not been tested with anti-cheat software.

[DESIGN.md](DESIGN.md) explains how the parts fit together.

## Licence

[MIT](LICENSE). [THIRD-PARTY.md](THIRD-PARTY.md) lists what others made.
