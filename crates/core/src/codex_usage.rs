//! Pure, opt-in integration prototype for the Codex app-server account usage response.
//! No account request, process, credential, transport, or runtime caller lives here.
use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::Value;
use std::fmt;

pub const MAX_FRAME_BYTES: usize = 128 * 1024;
pub const MAX_AGE_SECONDS: i64 = 600;
const MAX_WINDOW_MINUTES: i64 = 366 * 24 * 60;
const MAX_UNIX_SECONDS: i64 = 253_402_300_799;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParseError {
    TooLarge,
    InvalidObservationTime,
    InvalidResponse,
    WrongRequest,
    ServerError,
    UnsupportedBucket,
}

/// Nullable fields are preserved; neither the plan length nor remaining credit is guessed.
#[derive(Clone, Copy, Debug, PartialEq)]
struct RollingWindow {
    used_percent: Option<f32>,
    duration_minutes: Option<i64>,
    resets_at: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Primary,
    Secondary,
}

/// One response from the active Codex CLI account. This is not Dot's usage quota.
/// Identity stays private, in memory only, for refusing comparisons across accounts.
#[derive(Clone, PartialEq)]
pub struct AccountUsage {
    seen: i64,
    primary: Option<RollingWindow>,
    secondary: Option<RollingWindow>,
    permission: Option<bool>,
    account_id: Option<String>,
}
impl fmt::Debug for AccountUsage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccountUsage").field("seen", &self.seen).field("primary", &self.primary).field("secondary", &self.secondary).field("permission", &self.permission).finish_non_exhaustive()
    }
}
impl AccountUsage {
    pub fn observed_at(&self) -> i64 {
        self.seen
    }
    pub fn same_known_account(&self, other: &Self) -> bool {
        self.account_id.as_ref().zip(other.account_id.as_ref()).is_some_and(|(a, b)| a == b)
    }
    pub fn fresh(&self, now: i64) -> bool {
        now >= self.seen && now.saturating_sub(self.seen) < MAX_AGE_SECONDS
    }
    pub fn measured(&self, slot: Slot, now: i64) -> Option<f32> {
        if !self.fresh(now) {
            return None;
        }
        let window = match slot {
            Slot::Primary => self.primary,
            Slot::Secondary => self.secondary,
        }?;
        window.duration_minutes?;
        (now < window.resets_at?).then_some(window.used_percent?)
    }
    /// Backend permission is independent of numerical usage. Crossing any reported
    /// reset boundary expires this observation; it never changes false to true.
    pub fn ordinary_usage_allowed(&self, now: i64) -> Option<bool> {
        if !self.fresh(now) || [self.primary, self.secondary].into_iter().flatten().any(|w| w.resets_at.is_some_and(|at| now >= at)) {
            return None;
        }
        self.permission
    }
}

/// Unlike Value's permissive map decoder, an account response cannot contain
/// conflicting duplicate keys (including differently escaped spellings).
struct Unique(Value);
impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Strict;
        impl<'de> Visitor<'de> for Strict {
            type Value = Unique;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("unambiguous JSON")
            }
            fn visit_bool<E: de::Error>(self, v: bool) -> Result<Unique, E> {
                Ok(Unique(Value::Bool(v)))
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Unique, E> {
                serde_json::Number::from_f64(v).map(|n| Unique(n.into())).ok_or_else(|| E::custom("invalid number"))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_string<E: de::Error>(self, v: String) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_unit<E: de::Error>(self) -> Result<Unique, E> {
                Ok(Unique(Value::Null))
            }
            fn visit_none<E: de::Error>(self) -> Result<Unique, E> {
                Ok(Unique(Value::Null))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Unique, A::Error> {
                let mut out = vec![];
                while let Some(Unique(v)) = a.next_element()? {
                    out.push(v);
                }
                Ok(Unique(Value::Array(out)))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Unique, A::Error> {
                let mut out = serde_json::Map::new();
                while let Some((k, Unique(v))) = a.next_entry::<String, Unique>()? {
                    if out.insert(k, v).is_some() {
                        return Err(de::Error::custom("duplicate JSON key"));
                    }
                }
                Ok(Unique(Value::Object(out)))
            }
        }
        d.deserialize_any(Strict)
    }
}

fn window(v: Option<&Value>, seen: i64) -> Option<RollingWindow> {
    let v = v?.as_object()?;
    let used_percent = v.get("usedPercent").and_then(Value::as_f64).filter(|n| n.is_finite() && (0.0..=100.0).contains(n)).map(|n| n as f32);
    let duration_minutes = v.get("windowDurationMins").and_then(Value::as_i64).filter(|n| (1..=MAX_WINDOW_MINUTES).contains(n));
    let resets_at = v
        .get("resetsAt")
        .and_then(Value::as_i64)
        .filter(|n| (1..=MAX_UNIX_SECONDS).contains(n))
        // Reject wildly inconsistent units/reset boundaries, e.g. milliseconds
        // declared as seconds, without altering the received percentage.
        .filter(|n| duration_minutes.is_none_or(|mins| *n <= seen.saturating_add(mins * 60 + 300)));
    Some(RollingWindow { used_percent, duration_minutes, resets_at })
}

/// Decode exactly one bounded response to our own account/rateLimits/read request.
/// Supports the historical single bucket and current keyed Codex bucket. A present
/// keyed map is authoritative; do not substitute another model/provider or stale view.
/// `seen` is the UTC receive time recorded by an eventual bounded transport.
pub fn parse_rate_limits(frame: &str, request: u64, seen: i64) -> Result<AccountUsage, ParseError> {
    if frame.len() > MAX_FRAME_BYTES {
        return Err(ParseError::TooLarge);
    }
    if !(1..=MAX_UNIX_SECONDS).contains(&seen) {
        return Err(ParseError::InvalidObservationTime);
    }
    let Unique(response) = serde_json::from_str(frame).map_err(|_| ParseError::InvalidResponse)?;
    let response = response.as_object().ok_or(ParseError::InvalidResponse)?;
    if response.get("id").and_then(Value::as_u64) != Some(request) {
        return Err(ParseError::WrongRequest);
    }
    if response.contains_key("method") || response.get("jsonrpc").is_some_and(|v| v.as_str() != Some("2.0")) {
        return Err(ParseError::InvalidResponse);
    }
    if response.contains_key("error") {
        return Err(ParseError::ServerError);
    }
    let result = response.get("result").and_then(Value::as_object).ok_or(ParseError::InvalidResponse)?;
    let snapshot = match result.get("rateLimitsByLimitId") {
        None | Some(Value::Null) => result.get("rateLimits"),
        Some(Value::Object(buckets)) => buckets.get("codex"),
        _ => return Err(ParseError::InvalidResponse),
    }
    .and_then(Value::as_object)
    .ok_or(ParseError::UnsupportedBucket)?;
    if snapshot.get("limitId").is_some_and(|v| !v.is_null() && v.as_str() != Some("codex")) {
        return Err(ParseError::UnsupportedBucket);
    }
    let primary = window(snapshot.get("primary"), seen);
    let secondary = window(snapshot.get("secondary"), seen);
    if primary.is_none() && secondary.is_none() {
        return Err(ParseError::UnsupportedBucket);
    }
    let account_id = result.get("accountId").and_then(Value::as_str).filter(|s| !s.is_empty() && s.len() <= 256 && s.bytes().all(|b| b.is_ascii_graphic())).map(str::to_owned);
    Ok(AccountUsage { seen, primary, secondary, account_id, permission: result.get("ordinaryUsageAllowed").and_then(Value::as_bool) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    const SEEN: i64 = 2_000_000_000;
    fn rolling(used: Value) -> Value {
        json!({"usedPercent":used,"windowDurationMins":300,"resetsAt":SEEN+300})
    }
    fn snapshot(id: Value, primary: Value) -> Value {
        json!({"limitId":id,"primary":primary,"secondary":{"usedPercent":40,"windowDurationMins":10080,"resetsAt":SEEN+5000}})
    }
    fn response(result: Value) -> String {
        json!({"id":2,"result":result}).to_string()
    }
    fn parse(result: Value) -> Result<AccountUsage, ParseError> {
        parse_rate_limits(&response(result), 2, SEEN)
    }

    #[test]
    fn historical_single_bucket_keeps_server_observed_values_but_not_permission_inference() {
        let a = parse(json!({"rateLimits":snapshot(Value::Null,rolling(json!(12.5)))})).unwrap();
        assert_eq!(a.measured(Slot::Primary, SEEN), Some(12.5));
        assert_eq!(a.measured(Slot::Secondary, SEEN), Some(40.0));
        assert_eq!(a.ordinary_usage_allowed(SEEN), None);
        assert!(!a.same_known_account(&a));
    }
    #[test]
    fn current_bucket_is_authoritative_and_permission_is_not_a_percentage() {
        let a = parse(json!({"ordinaryUsageAllowed":false,"accountId":"fixture-account-one",
            "rateLimits":snapshot(json!("other"),rolling(json!(99))),
            "rateLimitsByLimitId":{"other":snapshot(json!("other"),rolling(json!(100))),"codex":snapshot(json!("codex"),rolling(json!(0)))}}))
        .unwrap();
        assert_eq!(a.measured(Slot::Primary, SEEN), Some(0.0));
        assert_eq!(a.ordinary_usage_allowed(SEEN), Some(false));
        assert_eq!(a.ordinary_usage_allowed(SEEN + 300), None);
        assert_eq!(a.measured(Slot::Primary, SEEN + 300), None);
        assert_eq!(a.measured(Slot::Secondary, SEEN + 300), Some(40.0));
        assert_eq!(a.measured(Slot::Secondary, SEEN + MAX_AGE_SECONDS), None);
        assert_eq!(a.measured(Slot::Secondary, SEEN - 1), None);
        assert!(!format!("{a:?}").contains("fixture-account-one"));
        let b = parse(json!({"ordinaryUsageAllowed":true,"accountId":"fixture-account-two","rateLimits":snapshot(json!("codex"),rolling(json!(100)))})).unwrap();
        assert_eq!(b.ordinary_usage_allowed(SEEN), Some(true));
        assert!(!a.same_known_account(&b));
        assert!(a.same_known_account(&a));
    }
    #[test]
    fn absent_or_invalid_values_are_unknown_and_independent_windows_survive() {
        for primary in [
            Value::Null,
            json!({}),
            rolling(json!("0")),
            rolling(json!(-1)),
            rolling(json!(101)),
            json!({"usedPercent":12,"windowDurationMins":300,"resetsAt":null}),
            json!({"usedPercent":12,"windowDurationMins":null,"resetsAt":SEEN+10}),
            json!({"usedPercent":12,"windowDurationMins":300,"resetsAt":SEEN*1000}),
            json!({"usedPercent":12,"windowDurationMins":300,"resetsAt":SEEN+100000}),
        ] {
            let a = parse(json!({"ordinaryUsageAllowed":null,"rateLimits":snapshot(json!("codex"),primary)})).unwrap();
            assert_eq!(a.measured(Slot::Primary, SEEN), None);
            assert_eq!(a.measured(Slot::Secondary, SEEN), Some(40.0));
            assert_eq!(a.ordinary_usage_allowed(SEEN), None);
        }
    }
    #[test]
    fn no_fallback_to_other_metering_or_spend_only_gateway() {
        let good = snapshot(json!("codex"), rolling(json!(23)));
        for result in [
            json!({"rateLimits":good,"rateLimitsByLimitId":{"other":snapshot(json!("other"),rolling(json!(3)))}}),
            json!({"rateLimits":good,"rateLimitsByLimitId":{}}),
            json!({"rateLimits":snapshot(json!("other"),rolling(json!(3)))}),
            json!({"rateLimitsByLimitId":{"codex":snapshot(json!("other"),rolling(json!(3)))}}),
            json!({"rateLimits":{"limitId":"codex","primary":null,"secondary":null,"individualLimit":{"used":"3","limit":"10","unit":"usd"}}}),
        ] {
            assert_eq!(parse(result), Err(ParseError::UnsupportedBucket));
        }
    }
    #[test]
    fn ambiguous_duplicate_keys_are_rejected_before_any_data_is_used() {
        for frame in [
            r#"{"id":7,"\u0069d":2,"result":{"rateLimits":{"primary":{}}}}"#,
            r#"{"id":2,"result":{"ordinaryUsageAllowed":false,"ordinaryUsageAllowed":true,"rateLimits":{"primary":{}}}}"#,
            r#"{"id":2,"result":{"rateLimitsByLimitId":{"codex":{"primary":{}},"codex":{"primary":{}}}}}"#,
            r#"{"id":2,"result":{"rateLimits":{"primary":{"usedPercent":100,"usedPercent":0}}}}"#,
        ] {
            assert_eq!(parse_rate_limits(frame, 2, SEEN), Err(ParseError::InvalidResponse));
        }
    }
    #[test]
    fn only_our_successful_bounded_response_is_accepted() {
        let f = response(json!({"rateLimits":snapshot(json!("codex"),rolling(json!(12)))}));
        assert_eq!(parse_rate_limits(&f, 7, SEEN), Err(ParseError::WrongRequest));
        assert_eq!(parse_rate_limits(r#"{"method":"account/rateLimits/updated","params":{}}"#, 2, SEEN), Err(ParseError::WrongRequest));
        assert_eq!(parse_rate_limits(r#"{"id":2,"error":{"code":-32600}}"#, 2, SEEN), Err(ParseError::ServerError));
        assert_eq!(parse_rate_limits(&format!("{f}\n{f}"), 2, SEEN), Err(ParseError::InvalidResponse));
        assert_eq!(parse_rate_limits(&f, 2, 0), Err(ParseError::InvalidObservationTime));
        assert_eq!(parse_rate_limits(&" ".repeat(MAX_FRAME_BYTES + 1), 2, SEEN), Err(ParseError::TooLarge));
    }
}
