# Fullscreen and Start repair checkpoint

Based on 1.1.3 (`6179300`), without a version change. This combines:

- [Elevated-game input and pointer focus](ELEVATED-INPUT-REVIEW.md), including the least-privilege broker and real-click foreground activation.
- [Start exclusion and explicit pin intent](START-EXCLUSION-REVIEW.md), preserving local removals and re-pins across native refresh, catalog aliases and profile migration.

The before-state game failure and the after-state were reproduced on the real host using candidate `ad0ed24` and the user's UAC consent and physical actions. Four high-game Win/Start focus cycles and seven second-monitor window selections were verified; the user confirmed the fixes. All temporary processes, including the elevated helper, exited gracefully, and the original installation and configuration were restored byte-identically before release. The 1.1.4 release changes version metadata and documentation only from that candidate.
