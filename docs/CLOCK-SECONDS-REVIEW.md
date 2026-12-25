# Clock seconds (review source)

Settings → General → Clock → **Show seconds** (EN/RU/PL). Disabled by default for new and migrated configurations; persisted separately from 12/24-hour/automatic formatting.

When enabled, the status clock, detached clock, Home and Calendar current-time header show actual local seconds. 24-hour mode uses HH:mm:ss; 12-hour mode preserves the existing hour/AM/PM convention. Event times, calendar parsing, countdowns and existing minute-only layout stay unchanged.

An independent clock tick samples wall time once and schedules the next real second boundary. Only enabled, actually visible clocks request it; hiding the clock or disabling the preference cancels it. The visibility check follows the actual floating Home/Calendar slot and verifies the intended monitor and surface identity, even if the status clock is hidden. A separate refresh topic excludes unrelated tray groups, AI quota, clipboard and pill; the pre-existing minute, timer and network workers remain separate. Status/detached controls reserve measured digit/suffix width and keep their existing click targets; the header reduces text size if space is tight.

Portable tests: 134 unit + 6 garbage-input tests passed (including old-config migration/round-trip, 12/24-hour midnight/noon/rollover, unchanged minute-only format, and boundary/cancellation policy). Windows GNU all-target typecheck passed, compiling synthetic exact panel-slot, monitor, visibility/topic tests and an ignored native font/render fixture for EN/RU/PL at 100/150/200% DPI, status/detached geometry and localized settings action. Live Windows/offscreen execution still awaits host reconnect. No live profile, installation or main/release change.
