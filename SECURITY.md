# Security

Only the [newest version](https://github.com/DarkAngelGR/synorama/releases/latest) gets fixes. Synorama looks for it once a day if you let it.

## Reporting a problem

Please do not describe the problem in a public issue. Use [Report a vulnerability](https://github.com/DarkAngelGR/synorama/security/advisories/new) on the Security page, which only the author can read. Say which version it is about and how to make it happen.

## What Synorama does with your things

- It runs as you, without admin rights, and listens on no network port.
- Server keys and the calendar link are encrypted by Windows for your account. Like all such secrets, other programs running as you could still ask for them.
- Keys are sent only to the address you typed, and redirects are not followed.
- Clipboard history stays in memory, leaves out what password managers mark as secret, and is gone when Synorama closes.
- Everything it asks the internet for is listed at the top of the [README](README.md).
