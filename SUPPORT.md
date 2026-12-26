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

Smooth follows the ordered Windows Start snapshot separately from the taskbar. **Settings > Start and search > Edit Windows Start** opens the native editor; the app order refreshes on return. Windows exports individual apps without folder boundaries, so known Smooth folders remain local. Smooth does not write the native pin store. Upgrading a previously migrated 1.1.4 profile may restore its old native Start exclusions once; later deliberate unpins stay excluded unless explicitly re-pinned.

Running apps remain on the taskbar; unpinning only removes the idle icon. The retired hidden-app list is removed from independent dock profiles on upgrade. Native taskbar following is opt-in and local unpins of imported dock pins never change Windows' own pins. Click the thin right edge of a visible Smooth taskbar (top-right for a top-mounted bar) to reveal the desktop; click again to restore the native window set. Win+D uses the same Windows toggle. If a keyboard key is held, finish the key gesture before clicking the corner or press Win+D yourself.

Choose **Settings > Panels > Device battery** or open **Sound > Wireless devices**. Supported Bluetooth and wireless USB devices can show reported charge; approximate values are marked. Proprietary 2.4 GHz receivers vary and may expose no usable telemetry. The G703 direct USB charging path was verified; that is not a guarantee of every receiver. An unavailable or disconnected device never displays a fabricated charge. Some apps need playback restarted after an output change. Fullscreen apps, dynamic wallpapers and tray behavior vary by Windows build.

**Administrator apps:** Smooth normally runs without elevation. Its default administrator-shortcut support asks for standard Windows UAC permission once per session, only when it encounters an elevated foreground app. If accepted, a limited input helper handles physical Win gestures and exits with Smooth. The UI, ordinary app launches and updater remain unelevated. If declined, Windows keeps elevated-app shortcuts; retry or turn the option off under **Settings > Shortcuts**. A standard account supplying a different administrator's credentials cannot enable the same-user helper. The unsigned executable may show an unknown-publisher UAC prompt. There is no persistent elevated startup task or UAC bypass.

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
## Project folders and diagnostics (development builds after 1.3.0)

In **Start and search → Project folders**, choose **Browse** and pick a folder with a drive-letter path. The path stays in your local settings. Unpinning removes the shortcut only. In Start, enter `>` to browse saved folders alongside profiles and settings. The following commands also work on compact displays.

| Query | Open the selected folder in |
| --- | --- |
| `>dir Studio` | File Explorer |
| `>code Studio` | A new VS Code window |
| `>wt Studio` | Windows Terminal |

These commands use standard install locations. Windows Terminal needs its app execution alias enabled. Paths containing a semicolon are unavailable in Terminal. A missing folder or program produces a local notification. Smooth never installs a missing editor.

Under **About → Local diagnostics**, Refresh updates the readings without contacting services. P50 is the median time spent updating the shell UI. P95 is the time within which 95% of the sampled updates completed. Both use up to 120 recent updates and exclude time waiting for the next screen refresh. Reset clears timings and graphics counters. Service ages measure the time since data reached this process, including cached data. No samples means the source has not provided a reading in this session.
