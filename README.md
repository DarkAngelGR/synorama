# Synorama

The name joins the Greek *syn* (together) and *orama* (view): everything in one view.

A small Windows 11 app, written in native Rust, that adds an island at the top of the screen and looks after the desktop around it.

![The open island and three widgets over the Aurora wallpaper](pictures/desktop.png)

- **Island:** clock, current song with lyrics and bars that follow the music, volume, timer, weather, calendar events, clipboard history, a shelf for files, and battery and headphone messages.
- **Widgets:** clock and calendar with your next event, now playing, system, quick notes.
- **Wallpapers:** three built-in animations, your own video, or your Wallpaper Engine library.
- **Taskbar:** position, alignment, icon size, grouping and more, plus a see-through, blurred or coloured background.
- **Look:** 15 themes that colour the island, widgets and windows, and if you like the built-in wallpapers and the taskbar too. Your own accent colour, and three island sizes.
- **Movies and TV:** activity, requests and upcoming releases from your own Radarr and Sonarr.

It steps aside in full-screen games, needs no admin rights, and sends nothing anywhere except weather, lyrics and poster look-ups, requests to your own servers and calendar, and a question to GitHub once a day about new versions. Lyrics, clipboard history and new versions are asked about at the first start.

## Install

1. Download [synorama.exe](https://github.com/DarkAngelGR/synorama/releases/latest/download/synorama.exe).
2. Open it, choose what you would like, and press *Install and start*.

That is all. It needs no admin rights, adds itself to the Start menu, and can be removed like any other app under Windows' Settings > Apps. To update, open a newer download; your settings stay. It also runs without installing, if you turn that switch off.

The program is not signed, so Windows may show "Windows protected your PC". *More info*, then *Run anyway*, starts it. Since 1.1.0 every download is built and tested by GitHub from the code here, and comes with its SHA-256. With GitHub's own tool you can check where a file was made: `gh attestation verify synorama.exe --repo DarkAngelGR/synorama`.

It is made for 64-bit Windows 11 and has been tested on one PC so far. `synorama.exe --install` installs without asking anything.

## Pictures

Drawn by the app itself, with made-up songs, films and notes.

![Lyrics, weather, sound, clipboard, calendar, and movies and TV](pictures/pages.png)

![The light look, with coming events](pictures/light.png)

![One desktop in six themes: Ocean, Ember, Forest, Neon, Sky and Blossom](pictures/themes.png)

| Wallpapers | Taskbar |
| --- | --- |
| ![Wallpaper settings](pictures/wallpapers.png) | ![Taskbar settings](pictures/taskbar.png) |

## Building

Needs [Rust](https://rustup.rs) with the MSVC tools.

```
cd app
cargo build --release
```

The result is `app/target/release/synorama.exe`. Settings are kept in `%APPDATA%\Synorama`. `release.ps1` makes the download; GitHub runs it for every version tag, and `publish.ps1` puts the result on the release page. `synorama.exe --pictures <folder>` draws the pictures above.

## See-through taskbar

Windows has no setting for this, so when it is turned on Explorer loads a small helper (`app/clear`) through Windows' interface for developer tools. It changes only the taskbar's background and puts it back when Synorama closes. It has not been tested with anti-cheat software.

[DESIGN.md](DESIGN.md) explains how the parts fit together. [SECURITY.md](SECURITY.md) says how to report a safety problem.

## Licence

[MIT](LICENSE). [THIRD-PARTY.md](THIRD-PARTY.md) lists what others made.
