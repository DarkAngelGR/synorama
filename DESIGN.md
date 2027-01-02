# Synorama (native Rust) - design

**Why:** an island, desktop widgets and live wallpapers without running a stranger's program.

**Approaches:** Tauri (easier to polish, uses more memory) or pure native Rust (lightest, more work).
Native Rust was chosen.

**Features**
- Island: clock, current song with controls, volume, CPU and memory. Hides during full screen.
- Widgets: clock and calendar, now playing, system, quick notes. Draggable, each can be turned off.
- Live wallpapers: built-in animations plus the user's own video. Paused when covered or full screen.
- Wallpaper Engine: lists the installed wallpapers from Steam's folders. Videos are played by Synorama itself; the rest
  are handed to Wallpaper Engine with its documented `-control` commands. Synorama's own wallpaper is off meanwhile.
- Taskbar page: position, alignment, icon size, grouping, search, clock seconds, task view, End task, auto-hide and
  see-through. What was there before is remembered, and Undo puts it back.
- Settings window (from the tray menu, or by starting Synorama again).
- Media page: downloads, requests and upcoming releases from Radarr and Sonarr.
- Calendar: events from a private .ics link, on their own page, the calendar widget and ten minutes before they start.
- Look: one table in `themes.rs` holds every theme. Everything is written for the plain dark look; `draw.rs` swaps in the theme's
  text colours, and the cards, windows, built-in wallpapers and (if chosen) the taskbar take theirs from the table. A test checks
  that each theme can be read. New themes go at the end, because the choice is saved by number.
- Installing: the program copies itself to `%LOCALAPPDATA%\Programs\Synorama`, and removes itself with `--uninstall`.
- Two shortcuts: open the island, open clipboard history and paste from it. Registered with Windows, never
  a keyboard hook, and released during games and full screen.

**Rules:** network only in online.rs (weather for a typed town; lyrics while their page is open; the calendar link, which is encrypted like the API keys;
once a day the newest version number from GitHub, if the user agreed) and library.rs
(the user's own Radarr and Sonarr, plus posters from TMDB and TheTVDB; API keys are encrypted with Windows' DPAPI
and sent only to the typed address, redirects are never followed), no admin rights to run, no injection into other programs,
with one exception the user asked for: the see-through taskbar. When it is on, Explorer loads a small helper (`app/clear`)
through Windows' own interface for developer tools (xamlOM.h). It changes the opacity, colour and blur of the taskbar's background and
nothing else, puts it back when Synorama ends or crashes, and is never loaded while the option is off. Games are not touched.
Windows' libraries and programs are taken from Windows' own folder only, never from beside `synorama.exe` (build.rs, start of main.rs).

**Layout:** `app/src` - `main.rs` (windows, tray, timers), `draw.rs` (Direct2D), `system.rs`
(volume, stats, media, full screen), `island.rs`, `widgets.rs`, `wallpaper.rs`, `config.rs`,
`calendar.rs` (reading .ics), `install.rs`, `engine.rs` (Wallpaper Engine), `taskbar.rs`, `keys.rs` (shortcuts), `settings.rs`, `pages.rs` (the island's extra pages).

**History:** this folder is a git repository. Personal files and builds are ignored.
