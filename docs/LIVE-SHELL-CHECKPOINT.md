# Fullscreen and Start repair checkpoint

Based on 1.1.3 (`6179300`), without a version change. This combines:

- [Elevated-game input and pointer focus](ELEVATED-INPUT-REVIEW.md), including the least-privilege broker and real-click foreground activation.
- [Start exclusion and explicit pin intent](START-EXCLUSION-REVIEW.md), preserving local removals and re-pins across native refresh, catalog aliases and profile migration.

The before-state game failure was reproduced on the real host. The live after-state must be confirmed on an independently verified candidate with the user's UAC consent and real physical actions. The normal installation and saved profile are not part of this checkpoint.
