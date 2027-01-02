## Synorama 1.2.2

Already have Synorama? Open the new `synorama.exe` and it takes over. Your settings stay.

- **Check your server address.** Radarr and Sonarr now need HTTPS over the internet. If you saved a public address starting with `http://`, change it to the server's HTTPS address in Settings. Public addresses entered without a scheme now use HTTPS. Home networks and Tailscale can still use HTTP directly. HTTPS still uses your Windows proxy settings.
- **Your settings stay separate.** A wallpaper file name, server folder or town name can no longer add lines to your settings.
- **Upcoming events get priority.** When a calendar is full, older events make room for reminders. Synorama skips unusually costly repeats and tells you in Settings if it left events out.
- **Slow downloads and oversized replies have limits.** A slow calendar can no longer keep the online checks waiting indefinitely. Long lyrics and download titles have limits too.
- **Startup and taskbar checks are stricter.** Synorama checks for another copy in your Windows session and checks that the taskbar belongs to the shell before loading its helper.

The program is unsigned, so Windows may warn about it the first time. Coloring the taskbar is off until you turn it on. It loads a small helper in Explorer and has not been tested with anti-cheat software.
