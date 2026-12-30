# Spotify Desktop: local Windows app volume

> Historical 1.8-era implementation, superseded in the rebuild. The owner now requires internal Spotify volume only; do not restore the Windows app-volume route from this note. See [current acceptance](SPOTIFY-VOLUME-ACCEPTANCE.md).

The native Spotify accessibility range may report a level but its setter is not reliable.
Keep a valid Spotify Connect/Web device first. Without it, Smooth can offer a distinctly
labelled **Windows app volume** slider for a verified, locally playing Spotify Desktop
audio session, without Spotify login or new API credentials. This is the Windows audio
session scalar, not Spotify's internal/remote volume, and it does not change system
master volume, the independent session mute flag, routing or another app.

Safety and limits:

- One visible Spotify root with SID and Windows session checked together on its retained process token with the official Store family or a known
  standalone install location and locally trusted Authenticode signer Spotify AB. The
  standalone trust check is cache-only; it verifies the image on disk, not a cryptographic
  claim about the process's mapped bytes or protection from the same user's tampering.
- Enumerate active render endpoints on a worker. Require exactly one active, single-process
  Spotify audio session and prove its owner is the live root or same-image child through
  creation-checked ancestry. Reject browser/shared sessions, ambiguous devices, expired
  PID/session/endpoint, or missing evidence. A positive session meter proves recent local
  audio; an active but silent stream alone does not. Allow 3 seconds of quiet grace for
  the same validated identity. A supported meter is required to acquire a new lease.
  If the user explicitly sets the Windows app scalar to zero and exact raw zero readback
  succeeds, retain the same ticket across continuous observations of that unique active
  session at zero (maximum 4 seconds between observations). The user can raise their
  own zero setting after the meter falls silent, without treating an unknown/silent
  session as local playback. A provider/panel reset, changed or missing/ambiguous session,
  loss of observation, or nonzero scalar clears this special proof. Independent mute,
  a previously silent session, inaccessible/nonstandard installs or remote Connect
  may remain read-only; use Spotify or Windows mixer where necessary.
- Commit an explicit user slider gesture against its exact provider generation and
  session ticket. Re-discover the unique session before a write and check the original
  PID lifetime, session instance and active endpoint plus current permission immediately
  before `ISimpleAudioVolume::SetMasterVolume`. Show only measured readback after the
  pending edit; report failure or uncertainty. A native call already in progress cannot
  be rolled back automatically, and Win32 does not provide atomic topology+session write
  transactions. No stale target is deliberately remapped.
- Independent local polling and Web command workers. No Web lock held across HTTP.
  A failed read of the actual Web player can permit local fallback; a proven current
  Web device still takes precedence even if unrelated playlist/queue loading fails.
  A successful remote/nonadjustable Connect device remains read-only. On provider
  change, an old queued command may only refresh, never replay a mutation through
  the replacement provider. Pointer, keyboard and queued accessibility volume actions
  carry immutable source/operation identity. No local probe in hands-off mode.

API references:
- [IAudioSessionControl2::GetProcessId (including multi-process success HRESULT)](https://learn.microsoft.com/en-us/windows/win32/api/audiopolicy/nf-audiopolicy-iaudiosessioncontrol2-getprocessid)
- [GetSessionInstanceIdentifier](https://learn.microsoft.com/en-us/windows/win32/api/audiopolicy/nf-audiopolicy-iaudiosessioncontrol2-getsessioninstanceidentifier)
- [ISimpleAudioVolume::SetMasterVolume](https://learn.microsoft.com/en-us/windows/win32/api/audioclient/nf-audioclient-isimpleaudiovolume-setmastervolume) and [GetMasterVolume](https://learn.microsoft.com/en-us/windows/win32/api/audioclient/nf-audioclient-isimpleaudiovolume-getmastervolume)
- [IAudioMeterInformation](https://learn.microsoft.com/en-us/windows/win32/api/endpointvolume/nn-endpointvolume-iaudiometerinformation) (session QI optional)
- [GetPackageFamilyName](https://learn.microsoft.com/en-us/windows/win32/api/appmodel/nf-appmodel-getpackagefamilyname)
- [WinVerifyTrust](https://learn.microsoft.com/en-us/windows/win32/api/wintrust/nf-wintrust-winverifytrust)

Validation: nine portable native-session policy fixtures, five portable provider/edit
fixtures, 175 portable core tests, and a Windows shell identity fixture compiled in all-target Windows GNU
cross-check. Live Windows Spotify installation, mixer/device and offscreen visual checks
remain pending; no real Spotify account, hardware, volume, playback or settings operated
during cloud review. Source review only, not a stable release.
