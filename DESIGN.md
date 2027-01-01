# Notch (native Rust) - design

**Why:** an island, desktop widgets and live wallpapers without running a stranger's program.

**Approaches:** Tauri (easier to polish, uses more memory) or pure native Rust (lightest, more work).
Native Rust was chosen.

**Features**
- Island: clock, current song with controls, volume, CPU and memory. Hides during full screen.
- Widgets: clock and calendar, now playing, system, quick notes. Draggable, each can be turned off.
- Live wallpapers: built-in animations plus the user's own video. Paused when covered or full screen.
- Settings window (from the tray menu, or by starting Notch again).
- Media page: downloads, requests and upcoming releases from Radarr and Sonarr.
- Two shortcuts: open the island, open clipboard history and paste from it. Registered with Windows, never
  a keyboard hook, and released during games and full screen.

**Rules:** network only in online.rs (weather for a typed town; lyrics while their page is open) and library.rs
(the user's own Radarr and Sonarr, plus posters from TMDB and TheTVDB; API keys are encrypted with Windows' DPAPI
and sent only to the typed address, redirects are never followed), no admin rights to run, no injection into other programs.

**Layout:** `app/src` - `main.rs` (windows, tray, timers), `draw.rs` (Direct2D), `system.rs`
(volume, stats, media, full screen), `island.rs`, `widgets.rs`, `wallpaper.rs`, `config.rs`,
`keys.rs` (shortcuts), `settings.rs`, `pages.rs` (the island's extra pages).

**History:** this folder is a git repository. Personal files and builds are ignored.
