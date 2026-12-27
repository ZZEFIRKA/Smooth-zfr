//! Presentation rules only. A matching name is never a launch target or proof of identity.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const APPS: &[&str] = &["Telegram", "Discord", "WhatsApp", "Signal", "Slack", "Microsoft Teams", "Viber", "Messenger", "WeChat", "VK Messenger", "Zoom", "Element"];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Preview {
    #[default]
    Message,
    App,
    Off,
}

pub fn incoming_call(title:&str,body:&str)->bool {
    [title, body].iter().any(|line| {
        let line=line.trim().to_lowercase();
        ["incoming call","incoming voice call","incoming video call","входящий звонок","входящий видеозвонок","входящий вызов"].iter()
            .any(|s|line==*s || line.starts_with(&format!("{s}: ")) || line.starts_with(&format!("{s} from ")) || line.starts_with(&format!("{s} от ")))
    })
}
#[test]
fn call_notices_exclude_missed_calls_and_chat_text(){
    assert!(incoming_call("Alice","Incoming video call"));
    assert!(incoming_call("Входящий звонок от Анны",""));
    assert!(!incoming_call("Missed call","Answer my incoming call"));
}
pub fn identify(id: &str, name: &str) -> Option<&'static str> {
    let file = id.rsplit(['\\', '/']).next()?.to_ascii_lowercase();
    let package = file.split_once('!').map_or(file.as_str(), |(family, _)| family);
    let known = match package {
        "telegram.telegramdesktop" | "telegram.exe" | "telegramdesktop" | "telegrammessengerllp.telegramdesktop_t4vj0pshhgkwm" => "Telegram",
        "discord.exe" | "discordcanary.exe" | "discordptb.exe" | "com.squirrel.discord.discord" | "com.squirrel.discordcanary.discordcanary" | "com.squirrel.discordptb.discordptb" => "Discord",
        "whatsapp.exe" | "5319275a.whatsappdesktop_cv1g1gvanyjgm" | "5319275a.whatsappdesktop_beta_cv1g1gvanyjgm" => "WhatsApp",
        "signal.exe" | "org.whispersystems.signal-desktop" | "org.signal.signal-desktop" => "Signal",
        "slack.exe" | "com.squirrel.slack.slack" | "91750d7e.slack_8she8kybcnzg4" => "Slack",
        "ms-teams.exe" | "teams.exe" | "msteams_8wekyb3d8bbwe" | "com.squirrel.teams.teams" => "Microsoft Teams",
        "viber.exe" | "viber.viber" => "Viber",
        "messenger.exe" | "facebook.317180b0bb486_8xx8rvfyw5nnt" => "Messenger",
        "wechat.exe" | "weixin.exe" => "WeChat",
        "vk messenger.exe" | "vk.exe" => "VK Messenger",
        "zoom.exe" | "zoom.us.zoom" => "Zoom",
        "element.exe" | "im.riot.app" => "Element",
        _ => {
            return APPS.iter().copied().find(|app| [id, name.trim()].iter().any(|s| app.eq_ignore_ascii_case(s))).or_else(|| match name.trim().to_ascii_lowercase().as_str() {
                "telegram desktop" => Some("Telegram"),
                "discord canary" | "discord ptb" => Some("Discord"),
                "whatsapp beta" => Some("WhatsApp"),
                "zoom workplace" => Some("Zoom"),
                _ => None,
            });
        }
    };
    Some(known)
}

/// Native attention has no message content; classify only native identity
/// evidence. Conflicting recognized AUMID and executable are not a match.
pub fn attention_app(aumid: &str, exe: &str) -> Option<&'static str> {
    let a = identify(aumid, "");
    let e = identify(exe, "");
    match (a, e) {
        (Some(a), Some(e)) if a != e => None,
        (Some(a), _) | (_, Some(a)) => Some(a),
        _ => None,
    }
}

pub fn mode(rules: &BTreeMap<String, Preview>, id: &str, name: &str) -> Option<(&'static str, Preview)> {
    identify(id, name).map(|app| (app, rules.get(app).copied().unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_and_tray_identities_share_rules() {
        let rules = BTreeMap::from([("Telegram".into(), Preview::App), ("Discord".into(), Preview::Off)]);
        for id in ["Telegram.TelegramDesktop", r"C:\Programs\Telegram.exe", "TelegramMessengerLLP.TelegramDesktop_t4vj0pshhgkwm!App"] {
            assert_eq!(mode(&rules, id, ""), Some(("Telegram", Preview::App)));
        }
        assert_eq!(mode(&rules, "com.squirrel.Discord.Discord", ""), Some(("Discord", Preview::Off)));
        assert_eq!(mode(&rules, "MSTeams_8wekyb3d8bbwe!MSTeams", ""), Some(("Microsoft Teams", Preview::Message)));
        assert_eq!(mode(&rules, "org.whispersystems.signal-desktop", ""), Some(("Signal", Preview::Message)));
        assert_eq!(mode(&rules, "DiscordHelper.exe", "Discord Browser"), None);
        assert_eq!(mode(&rules, "Chrome", "Telegram — Google Chrome"), None);
    }
    #[test]
    fn native_attention_identity_rejects_conflicting_or_unknown_apps() {
        assert_eq!(attention_app("Telegram.TelegramDesktop", r"C:\Programs\Telegram.exe"), Some("Telegram"));
        assert_eq!(attention_app("", r"C:\Programs\Discord.exe"), Some("Discord"));
        assert_eq!(attention_app("Telegram.TelegramDesktop", "Discord.exe"), None);
        assert_eq!(attention_app("Browser", "chrome.exe"), None);
    }
    #[test]
    fn settings_round_trip_and_old_profiles_keep_previews() {
        let mut cfg = crate::config::Config::parse("[alerts]\nin_pill=true\n");
        assert!(cfg.alerts.messengers.is_empty());
        cfg.alerts.messengers.insert("Discord".into(), Preview::App);
        cfg.alerts.messengers.insert("Telegram".into(), Preview::Off);
        assert_eq!(crate::config::Config::parse(&toml::to_string_pretty(&cfg).unwrap()).alerts, cfg.alerts);
    }
}
