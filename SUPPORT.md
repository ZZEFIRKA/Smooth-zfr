# Smooth-zfr support

Use [Q&A](https://github.com/ZZEFIRKA/Smooth-zfr/discussions/categories/q-a) if you need help setting something up. For changes you'd like to see, join the [feature suggestions discussion](https://github.com/ZZEFIRKA/Smooth-zfr/discussions/1) or post in [Ideas](https://github.com/ZZEFIRKA/Smooth-zfr/discussions/categories/ideas), and describe what you're trying to do.

If something is broken, [check the issue tracker](https://github.com/ZZEFIRKA/Smooth-zfr/issues) first. If you can't find a match, [open an issue](https://github.com/ZZEFIRKA/Smooth-zfr/issues/new) with the Smooth-zfr version from **Settings → About**, the Windows build from `winver`, and the shortest steps that reproduce the problem. Say what you expected and what happened instead. For layout problems, a screenshot and the affected monitor's display scale help.

Keep private calendar links, Spotify credentials and personal information out of posts and screenshots. Don't attach the entire Smooth-zfr data folder.

If you just need your Windows taskbar back, quit Smooth-zfr from **Settings → About**. If the app won't open, run `smooth.exe --restore`.

## Optional connections

Open **Settings → Weather and accounts**.

- **Spotify:** Follow the in-app guide to create a personal app in the [Spotify dashboard](https://developer.spotify.com/dashboard). Copy and register the redirect URI `http://127.0.0.1:43827/callback`, enter the Client ID and approve access in your browser. No client secret is needed. Full library and playlist capabilities depend on Spotify's restrictions. Absolute player volume requires a supported active Web API playback device; the Windows session mixer is separate.
- **Google Calendar:** Under **Integrate calendar**, copy the secret iCal address into **Add a calendar** and press Enter. Smooth-zfr refreshes subscribed feeds every five minutes and when the calendar opens. Add events at the original provider. Synced events can be hidden and restored locally, but hiding does not delete the provider's record.

## Compatibility

Background/tray apps can be combined into movable groups. Start and taskbar pins now use independent Windows sources in **Settings → Bar → Start and Windows taskbar pins**. Start follows the supported Windows `Export-StartLayout` app order, refreshing on changes, periodically, or with Refresh. The export does not include native app-folder names or membership on Windows 11; Smooth preserves its known local group membership, orders those groups by the first matching native pin, and places new pins separately until you group them locally. It cannot detect native folder edits. A failed/incomplete snapshot leaves the last complete list (or saved local layout on launch) intact. Windows pins are never modified by Smooth. Existing custom taskbar pins stay custom unless you explicitly enable Windows taskbar following. Disable either source to use your own Smooth pins again. Installing an app never pins it. The legacy option to append Smooth Start pins to a custom bar is disabled by default, and may be explicitly enabled only with both Windows sources turned off. Some apps need playback restarted after a preferred output changes. Headset charge is available only when Windows reports it. Fullscreen apps, dynamic wallpapers, tray menus and external editors vary by Windows build and application.

## Build from source

Use Windows x64, stable Rust (MSVC), Visual Studio C++ Build Tools and a Windows SDK.

```powershell
cargo build --release --locked -p smooth-shell
cargo test --workspace --locked --profile fast
```

Before the first launch, `.\Import-Start.ps1` can optionally seed a local layout and manually supplied folder mappings. Automatic Start pin order does not require this script; Windows exports no folder boundaries on the tested Windows 11 build.

## Local data and credits

Settings and locally cached data are stored under `%LOCALAPPDATA%\Smooth-zfr`. Keep that folder private. Calendar URLs are stored locally; Spotify credentials use Windows account encryption (DPAPI). Disconnect to remove the saved Spotify session, and revoke access in Spotify's account settings if needed.

The original shell is by fursonek and Smooth contributors. The motion, shapes and compose crates retain their MIT or Apache-2.0 licenses. Weather data by [Open-Meteo](https://open-meteo.com), CC BY 4.0. Smooth-zfr is independent of Microsoft, Spotify and Google.
