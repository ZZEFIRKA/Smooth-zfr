//! Where pictures come from. A key is an app id, a path, or one of these prefixes.
use smooth_platform::image::Pixels;
use smooth_platform::{apps, image};
use std::sync::atomic::{AtomicI32, Ordering::Relaxed};

#[path="icon_choice.rs"]
mod choice;
pub(crate) use choice::{app_icon_with_choice,chosen_local_key};

/// Pixels of an app icon; depends on how fine the screens are.
pub static SIZE: AtomicI32 = AtomicI32::new(64);

/// Pictures that came with notifications.
pub const FACE: &str = "face:";
/// Current Windows account photo; there is no filename or account-specific path in this key.
pub const ACCOUNT: &str = "account-photo:";

/// Pictures to look at closely: only a few of them are kept.
pub const BIG: &str = "big:";
pub const BROWSER: &str = "browser-icon:";

/// Only the provider's public artwork path, never an arbitrary URL,
/// bearer, query, redirect target, local path, or playlist dependency.
pub const SPOTIFY_ART: &str = "spotify-current-art:";
pub fn spotify_art_key(url: &str) -> Option<String> {
    let path = [
        "https://i.scdn.co/image/",
        "https://image-cdn-ak.spotifycdn.com/image/",
        "https://image-cdn-fa.spotifycdn.com/image/",
    ].into_iter().find_map(|prefix| url.strip_prefix(prefix))?;
    if path.is_empty() || path.len() > 256 || !path.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')) {
        return None;
    }
    Some(format!("{SPOTIFY_ART}{url}"))
}

#[test]
fn current_spotify_art_is_bound_to_a_public_cdn_object() {
    assert!(spotify_art_key("https://i.scdn.co/image/ab67616d00001e02a").is_some());
    for url in [
        "http://i.scdn.co/image/a", "https://i.scdn.co.evil.example/image/a",
        "https://i.scdn.co@evil.example/image/a", "https://i.scdn.co/image/a?private=1",
        "https://i.scdn.co/image/a#part", "https://i.scdn.co/image/../a",
        "https://i.scdn.co/image/%2fa", "https://i.scdn.co/image/",
    ] { assert!(spotify_art_key(url).is_none(), "{url}"); }
}

/// Slow; runs on a worker thread.
pub fn load(key: &str) -> Option<Pixels> {
    if let Some(url) = key.strip_prefix(SPOTIFY_ART) {
        if spotify_art_key(url).as_deref() != Some(key) { return None; }
        // A nonempty header keeps WinHTTP redirect policy at NEVER;
        // authorization is deliberately not attached to public CDN artwork.
        let bytes = smooth_platform::web::request(url, 4 * 1024 * 1024, |_| {}, "GET", "Accept: image/*\r\n", "").ok()?;
        return image::decode_bounded_scaled(&bytes, 128, 8_000_000).ok();
    }
    if let Some(exe) = key.strip_prefix(BROWSER) {
        return apps::browser_icon(exe, SIZE.load(Relaxed));
    }
    if key == ACCOUNT {
        return image::account_picture();
    }
    if ["https://i.scdn.co/", "https://mosaic.scdn.co/", "https://image-cdn-ak.spotifycdn.com/", "https://image-cdn-fa.spotifycdn.com/"].iter().any(|p| key.starts_with(p)) {
        let bytes = smooth_platform::web::fetch(key, 4 * 1024 * 1024, |_| {}).ok()?;
        return image::decode(&bytes, 96).ok();
    }
    if let Some(p) = key.strip_prefix("preview:") {
        return apps::preview(p, 256);
    }
    if let Some(p) = key.strip_prefix(BIG) {
        return image::load(p, crate::jobs::BIG).ok().or_else(|| apps::preview(p, 256));
    }
    if let Some(p) = key.strip_prefix("wall:") {
        return image::load(p, 280).ok();
    }
    if let Some(p) = key.strip_prefix(FACE) {
        return image::load(p, 128).ok();
    }
    if key.starts_with("tray:") || key.is_empty() {
        return None;
    }
    let ext = std::path::Path::new(key).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    // An icon chosen by the user.
    if key.contains(":\\") && ["png", "jpg", "jpeg", "ico", "webp", "bmp"].contains(&ext.as_str()) {
        return image::load(key, 96).ok();
    }
    apps::icon(key, SIZE.load(Relaxed)).or_else(|| apps::sender_icon(key))
}
