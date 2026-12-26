# Spotify OAuth lifetime and disconnect

Public review 8f008d's expired-session refresh fetched an OAuth response and unconditionally
wrote the saved DPAPI-encrypted session. Disconnect removed that file but did not invalidate
the pending response. A late refresh could therefore recreate the old session, or overwrite
a newer login. The synthetic legacy ordering test fails with a recreated file.

- Authorize each login/client-ID change/disconnect under a monotonically increasing
  process-local auth generation. Workers, OAuth callbacks, login-completion messages, the
  Web library cache and the provider/command revision are scoped to that generation,
  including Web→Web account replacement. The source-bound Spotify Windows app session
  proof is unchanged. A pending login does not enable the local fallback.
- Token HTTP and DPAPI encryption/decryption run outside the auth mutex. The short
  encrypted-file commit and disconnect share that mutex; stale callbacks/refresh results
  do not write. Refresh also requires the original encrypted bytes and client ID to match
  before committing. An old bearer cannot start subsequent API reads or writes after its
  authorization changes, and stale snapshot/results do not restore it. No replay across
  providers or automatic retry of a mutation. A network call already admitted/in flight
  when disconnect occurs cannot be undone.
- Disconnect first revokes local authority, creates a nonsecret marker at a separate
  app-owned path, then attempts deletion of the saved session and its app-owned temp.
  If old credentials remain but the marker is present, the next run refuses them;
  ambiguous marker inspection fails closed. Only a fresh explicit login may clear a
  marker after successful local encrypted commit and exact readback. If both marker
  persistence and session cleanup fail, the UI reports that stopping access for the
  current run is not proof of durable removal; retry Disconnect remains available.
  This removes local access, not Spotify's server-side application authorization.
- Standalone `--spotify-login` uses the existing exclusive shell instance/profile
  slot (same Windows session/profile semantics). It still connects when the shell
  is not running; otherwise it directs the caller to the running shell's settings.
  Do not claim safety against unsupported shared-profile cross-Windows-session use,
  an older app version or unrelated same-user external file tampering.

Validation: eight portable authority fixtures (including blocked fake HTTP,
replacement login, failed deletion/restart marker, ordinary matching encrypted
refresh/changed bytes, and standalone slot denial) pass; existing five
portable source/volume fixtures pass. The old unconditional-commit ordering
was reproduced with synthetic numeric data and failed its no-resurrection
assertion. No real credentials, Spotify account, browser, HTTP or hardware
operation was used. Windows all-target compilation/native validation awaits the
next hosted Windows source gate after cloud resets; no runtime/release claim.
