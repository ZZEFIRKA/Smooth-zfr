# Keyboard and accessibility review

Base: review/next-safety-and-interactions at 6a73bd6. No version bump, main change, installation or live profile mutation.

- Shift+Tab and Tab now both start from the actual focused field/control. A body edit receives its caret and is revealed using the existing scroll viewport without an extra focus ring. Pointer hit/drag behavior is unchanged.
- Passive labels and the Settings drag grip no longer pretend to be invokable buttons; informational text remains readable, context-only spots retain keyboard context access, and Uninstall confirmation Cancel is an explicit action. UIA verifies semantic role again when queued requests reach the shell.
- Detached tray groups have disjoint full IDs, not Status aliases. Runtime IDs retain full monitor, slot/group, part and generation without truncation. Provider/queued activation binds exact group membership, monitor, command and generation; removal/reuse/rebuild invalidates the old target. Existing search, OTP, Wi-Fi, brightness and notification guards are unchanged.
- Limits: this is detached-group/role/navigation hardening, not universal exact identity for every ordinary same-role unbound UI control.

Regression evidence: original direct reading-order and dynamic tray codec reproduced two red tests, then passed 2/2 on the new code, including after cloud recovery. Exact reconstructed portable suite: 177 unit + 6 garbage-input tests passed; independent static peer GREEN. The narrow EN/RU/PL 100/150% settings/confirmation fixture, detached-group and stale-role provider fixtures are synthetic. Exact Windows GNU cargo check (smooth-shell, all targets) passed, including compilation of these fixtures; only the existing absent cloud resource-icon warning. Actual Windows UIA/renderer runtime deferred until the PC reconnects.
