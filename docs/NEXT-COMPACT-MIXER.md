# Compact sound mixer (review)

- Output and microphone show their actual Windows default device in one compact selector each. Opening one selector expands its current exact endpoint list; selecting the existing default only closes it.
- Settings → General → Sound → Show per-app audio routing is off by default, including old configurations. The ordinary app volume/mute controls remain visible. Enabling the setting exposes the previous per-app output selector and explicit reset; disabling it does not change Windows routing assignments.
- Device/menu actions are bound to their exact current mixer, generation, endpoint ID and input/output flow; the audio worker re-enumerates the active requested flow before changing the default. No automatic routing writes, fake selection, name-based fallback or change to the existing per-app routing setter.
- Added synthetic default/round-trip, height, stale-action/flow-ID fixtures and an isolated offscreen spot check. No real device, microphone, user audio or Windows routing action was tested here.
