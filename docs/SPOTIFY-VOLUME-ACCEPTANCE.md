# Spotify player and volume acceptance

The Spotify player changes **Spotify's own playback volume**, not Windows
app-session volume, mute or the Windows master. The existing separate
Windows Sound/mixer panel remains independent. Do not offer a Windows
volume choice, treat it as the same slider, or use it after a Spotify
permission error or incomplete response.

The controllable Spotify Connect level requires the current authorized
account, the exact active unrestricted device that reported support, and
a measured percentage. Before a write reprove the device and exact
action lease. Follow a successful write with a read-only check on that
same device; use the actual measured result, including hardware
quantization, not the requested percentage. A denied, accepted or
uncertain write is never silently replayed or sent to another provider.
Retain definitive volume PUT 403 for the exact account/device and honor
the full valid Retry-After interval. [Spotify’s endpoint reference](https://developer.spotify.com/personal/documentation/web-api/reference/set-volume-for-users-playback)
requires a compatible Spotify Premium account and playback-modification
scope; a 403 by itself does not identify the account, scope or device
restriction. Player, library, queue and liked
access report independent failures rather than disabling independent
playback evidence or repeatedly requesting a known denied scope.

Some builds of Spotify Desktop expose a native UI Automation range that
reports their internal volume but accepts SetValue without visibly
changing it. A read-only native indication is permitted only from the
exact verified Spotify control, never from WASAPI or the general mixer.
Do not enable a native write unless the actual Spotify target and fresh
measured readback can be proved. When no controllable Spotify source is
known, show the limitation instead of substituting a slider.

Playback metadata from GSMTC and exact Spotify Connect are independent
of the native Desktop UI Automation tree. Win32 fallback first proves
one visible, non-minimized, non-cloaked signed/package Spotify Desktop
window and its current user/session, lifetime, rendered provider and
view. Automatic reads do not invoke or select native controls. An
explicit legacy native UI action does not provide authoritative resulting
playback or a stable Spotify URI for every UIA row; stronger native
same-track binding remains follow-up, separate from Web item proof.

Required real-client acceptance on a disposable standard Windows setup:
check Spotify's own readback while Spotify is minimized/in the background,
for two possible Connect destinations, through 403/429/disconnect, and
when the exact local app does not expose a controllable range. Confirm the
independent Windows Sound slider still works as before and is never
called by Spotify's panel. Test that changing volume in the real Spotify
player updates the measured Smooth-zfr level, and the reverse where
permitted. Hosted tests cover synthetic source/authorization/GUI
boundaries only and use no account, physical device, or installation.

The fifth checkpoint ages stalled Web proofs out of the action surface
while identified cached metadata remains read-only. Player, library, action
and internal-volume workers obey one authorization-scoped server
Retry-After deadline. Earlier read receipts do not rearm controls after
the hold. Never replay an accepted or uncertain mutation.
