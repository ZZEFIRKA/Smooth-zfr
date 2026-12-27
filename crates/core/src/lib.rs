//! Everything the shell decides without asking Windows. All of it is unit-tested.
pub mod accessibility;
pub mod agents;
pub mod calc;
pub mod calendar_sync;
pub mod calendar_entries;
pub mod codes;
pub mod codex_usage;
pub mod custom_shortcuts;
pub mod workspace;
pub mod palette_code;
pub mod config;
pub mod display_profiles;
pub mod config_persistence;
pub mod date;
pub mod edit;
pub mod feeds;
pub mod guard_policy;
pub mod i18n;
pub mod messenger;
pub mod ime;
pub mod idle_poll;
pub mod ics;
pub mod bubble;
pub mod looks;
pub mod layout;
pub mod notification_access;
pub mod owned_data;
pub mod pins;
pub mod player_layout;
pub mod quickadd;
pub mod release;
pub mod result_binding;
pub mod removal;
pub mod search;
pub mod settings_display;
pub mod stash;
pub mod switch_capture;
pub mod store;
pub mod tasks;
pub mod toast;
pub mod tray_keys;
pub mod tray_menu;
pub mod usage;

pub use smooth_shapes::{color, geom, rect, Rect};

/// The one place the product name lives.
pub const APP: &str = "Smooth";
