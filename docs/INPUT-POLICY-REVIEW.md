# Queued input policy review

Base: `15ab4c2`. Source-only review checkpoint; no changes to the low-level keyboard state machine, native Win+D or the authenticated broker wire protocol.

Previously a queued elevated key was accepted whenever **either** Windows shortcuts or clipboard shortcuts remained enabled. Disabling one did not reject the other's delayed action. Local hook messages also lacked a current-policy check, and a stationary, unused physical-menu focus grant was not revoked by a new helper policy.

- Use a single current policy for local hook flags, helper flags, and dispatch. Independent Win/clipboard opt-outs, game bare-Win-only mode, the current menu owner and Ready state must all agree when a queued action is dispatched. Media and Alt+Tab remain local with their existing capture rules. A hands-off diagnostic, like a trial, cannot take global keys.
- Filter disallowed buffered relay events in both broker workers. Keep the originating discrete menu capability on a pending focus request and recheck at send. Revoke existing grants when a received policy disallows that specific action; a bare-Win grant survives unrelated opt-outs or combinations-only restriction. Existing one-shot age, foreground, parent PID/class, secure transport, normal UAC consent and shutdown rules remain unchanged.
- This is a current-policy gate, not retroactive replay of keys already intercepted before a settings change. Policy transport may coalesce rapid changes; it does not establish a new per-gesture protocol or claim to distinguish every disable/re-enable ABA before the helper observes it.

Validation: synthetic RED 4/4 (old broad permission accepted delayed Win/Clips; old grant survived policy update; hands-off still enabled). Portable GREEN 8/8 from production pure policy, grant, pending focus and frame-codec logic plus 195 core and 6 parser tests. Windows all-target type checking and independent peer review are separate gates. Actual native foreground/physical keyboard, real game and multi-monitor behavior were not exercised.
