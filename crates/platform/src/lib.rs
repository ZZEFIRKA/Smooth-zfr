//! Everything the shell asks of Windows, one module per feature.
//!
//! Slow or blocking calls run on worker threads and report back through a `Post` closure.
//! Nothing here knows about the interface.
pub mod agents;
pub mod apps;
pub mod audio;
pub mod clipboard;
pub mod desktop_index;
pub mod discord_owner;
mod counters;
pub mod gpu;
pub mod elevated_input;
pub mod files;
pub mod image;
pub mod keys;
pub mod media;
pub mod net;
pub mod notify;
pub mod ocr;
pub mod power;
pub mod radio_battery;
pub mod recent_labels;
pub mod privacy;
pub mod sqlite;
pub mod shell_trace;
pub mod secondary_calendar;
pub mod stats;
pub mod system_tools;
pub mod taskbar;
pub mod tray;
pub mod util;
pub mod wallpaper;
pub mod web;
pub mod wins;
mod window_cache;

use std::sync::Arc;

/// How a worker thread reports back.
pub type Post<T> = Arc<dyn Fn(T) + Send + Sync>;

pub use windows::core::{Error, Result};
