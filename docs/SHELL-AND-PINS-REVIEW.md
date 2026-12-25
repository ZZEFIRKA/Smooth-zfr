# Combined Windows shell checkpoint

For integration after Smooth-zfr 1.1.2. The two independently reviewed changes are kept as parents of this checkpoint. No version, main-branch, release or installed-profile changes are part of it.

1. [Shell visibility and fullscreen switching](SHELL-VISIBILITY-REVIEW.md): keep Explorer's taskbars hidden through focus and display changes, preserve native shortcuts and recovery, and direct explicit launches/switching to the selected app without disabling the other monitor's dock.
2. [Start pin live synchronization](NATIVE-PINS-REVIEW.md): read Windows pins in their current order, keep known folders and the separate dock, and reflect Smooth's Pin/Unpin actions immediately.

Use the workspace suite and the two opt-in native probes described in the review notes. The taskbar probe uses an isolated desktop; the Start probe uses read-only Windows metadata and a sanitized test profile. These are not a live test of the user's game or interactive shell. Windows exposes no folder membership in the supported Start export; exclusive/elevated fullscreen retains the usual Windows focus/input restrictions.
