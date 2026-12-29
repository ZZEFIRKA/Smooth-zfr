# Compact Spotify player geometry

> The geometry review below is historical. The current [Spotify volume contract](SPOTIFY-VOLUME-ACCEPTANCE.md) does not offer a Windows app-session volume slider in this panel.

The old footer allocated 23% of the panel to volume, then subtracted 14 + 32 + 35 + 14 DIP. At e.g. 768×1366/200% or 1080×1920/200% with Smooth 125%, the adjustable Spotify slider was zero-width; fixed 195-DIP transport keys also exceeded their available central lane. A short 1280×720/200% surface left only 8 DIP below the queue controls but advertised a full row.

The shared pure layout keeps the normal wide footer, gives compact transport/progress/volume bounded nonoverlapping regions, and reserves only enough extra vertical room for one queue row. The ultra-short 720p/200% + 140% Smooth interface case (including maximum edge offset) uses tighter padding and existing controls, not a new interaction. Actual painted row capacity, wheel hit regions and compact queue/history buttons use the same rectangles. Source-bound Web/Windows volume, read-only state, transport, provider identities and user actions are unchanged. No Spotify requests or user session changes are made by the fixtures.

Exact production Rust geometry and real Rect operations passed all 3 portable tests, including old zero-width behavior, wide coordinates, fractional DPI and ultra-short queue capacity at maximum supported scale/edge offset. An isolated native offscreen EN/RU/PL fixture covers the same dimensions and synthetic exact Web/Windows/read-only controls, native-priority and Web-only transport. Native compile/execution is pending the hosted Windows gate; no actual Spotify or user profile activity.
