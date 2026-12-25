# Wi-Fi profile safety checkpoint (review only)

## Reproduced source defect

The previous `net.rs` wrote a new password immediately with `WlanSetProfile`
overwrite enabled, ignored its return code, then scheduled a timer identified only
by SSID. A timed-out old attempt called `WlanDeleteProfile` using that name even
if an existing profile was present, the write failed, a later join began, or the
adapter changed. This can destroy a user's saved network credentials. An empty
password for a secured network could also generate an open-network profile.
The review does not execute the old or new live Wi-Fi mutation paths.

## New contract

- The user's explicit selection joins the exact adapter whose list was displayed.
  Known Windows profiles are used without modification. Any new WPA2-Personal/AES
  credentials or explicitly chosen open network use a temporary XML profile with
  a random per-attempt name, no persist flags, and actual raw SSID bytes in hex.
- The worker accepts only the current generation. Cancellation, disconnect,
  radio-off, or a later join invalidates earlier timers. Polling is bounded (eleven
  checks, approximately 16.5 seconds). It verifies the actual connected adapter,
  raw SSID, expected profile name, authentication/cipher/BSS and temporary mode
  before allowing a new profile save. Existing saved-profile status alone can accept a negotiated AES CCMP/GCMP variant with the same exact adapter, profile, raw SSID, security/auth and BSS. It must not be temporary and never becomes eligible for a save. A new temporary profile always requires the exact expected cipher. Failure, ambiguous identity, stale timer,
  failed initial request or disappeared adapter does not save/delete a profile.
- A successful exact temporary join may add its **intended XML** per-user with
  `WlanSetProfile(..., WLAN_PROFILE_USER, ..., false)`. Name collision is never
  resolved by replacing a profile; one alternate unique name can be added instead.
  We do not use `WlanSaveTemporaryProfile` because an externally switched current
  connection could race a save of the wrong temporary profile. No `WlanDeleteProfile`,
  saved password query, arbitrary profile changes, or password logging remain in
  this path. A save failure leaves the connection temporary rather than claiming
  it was saved or changing existing profiles. Open profiles remain manual.
- The profile name need not be the broadcast SSID; the Wi-Fi status uses WinRT's
  connected SSID when available. Failed secured known profiles can ask for a new
  password without deleting the old one. Disconnect targets only the adapter with the shown connected row; if its list/cache has meanwhile disappeared, the stale click is intentionally a no-op rather than guessing another adapter. List/scan failure, lost adapter, radio off
  and location denial remove stale selectable rows; denial remains explicit.
- A network selection presented only by display name must not guess between
  conflicting SSIDs/security variants/profiles. Non-UTF-8/control/empty labels are
  skipped instead of connecting to a lossy name. Existing exact saved profiles may
  negotiate supported Windows security types; new manually synthesized profiles
  are limited to documented open and WPA2 Personal/AES. Other or ambiguous networks
  require Windows network settings rather than a guessed credential format.
- New typed credentials are held only by the current request/temporary attempt,
  never formatted into `Debug` or saved by Smooth before confirmation. Owned
  credential/XML buffers are best-effort wiped on drop; no claim of wiping OS,
  platform UI, allocator or temporary escaped-copy memory. Windows encrypts the
  stored shared key when a successful profile is added.

## Primary API references

- [WLAN_CONNECTION_PARAMETERS](https://learn.microsoft.com/windows/win32/api/wlanapi/ns-wlanapi-wlan_connection_parameters): temporary profile XML and persistence flags.
- [WlanConnect](https://learn.microsoft.com/windows/win32/api/wlanapi/nf-wlanapi-wlanconnect): accepted request is asynchronous, not proof of connection.
- [WLAN_CONNECTION_ATTRIBUTES](https://learn.microsoft.com/windows/win32/api/wlanapi/ns-wlanapi-wlan_connection_attributes) and [WlanQueryInterface](https://learn.microsoft.com/windows/win32/api/wlanapi/nf-wlanapi-wlanqueryinterface): actual current adapter association/profile and status.
- [WlanSetProfile](https://learn.microsoft.com/windows/win32/api/wlanapi/nf-wlanapi-wlansetprofile): per-user add with overwrite disabled.
- [DOT11_CIPHER_ALGORITHM](https://learn.microsoft.com/windows/win32/nativewifi/dot11-cipher-algorithm): documented AES CCMP/GCMP cipher variants (saved-profile confirmation only).
- [WLAN profile v1 schema](https://learn.microsoft.com/openspecs/windows_protocols/ms-gpwl/34054c93-cfcd-44df-89d8-5f2ba7532b67) and [sharedKey](https://learn.microsoft.com/windows/win32/nativewifi/wlan-profileschema-sharedkey-security-element): SSID hex, WPA2 printable passphrases and 64-hex network keys.

## Verification boundary

Synthetic transport tests cover exact successful temporary association, no save
on wrong password/failed request/timeout/wrong adapter or stale timer, cancellation,
exact saved-profile joins, profile-name collisions with add-only fallback, no
security downgrade, duplicate labels, XML escaping, stale list/denial clearing and
redacted request Debug. Native Win32 APIs are compile-checked only. No live Wi-Fi
profile, credentials, connected network names, settings, or network connectivity
were accessed or modified by this review. Live hardware/connection validation
requires a separate authorized disposable test network, not the user's daily Wi-Fi.
