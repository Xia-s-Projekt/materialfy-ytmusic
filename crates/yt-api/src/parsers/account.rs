//! Account menu & session-expiry parser (`account/account_menu`).

use serde_json::Value;

use crate::artwork::pick_best_thumbnail;
use crate::parsers::item::run_text;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AccountProfile {
    pub name: String,
    pub email: String,
    pub handle: String,
    pub avatar: String,
}

/// True when `responseContext` explicitly reports the session is logged out
/// (matching Metrolist's `isYouTubeLoggedOut`).
pub fn is_logged_out(response: &Value) -> bool {
    if let Some(flag) = response
        .pointer("/responseContext/mainAppWebResponseContext/loggedOut")
        .and_then(Value::as_bool)
    {
        return flag;
    }
    if let Some(params) = response
        .pointer("/responseContext/serviceTrackingParams")
        .and_then(Value::as_array)
    {
        for svc in params {
            if svc.get("service").and_then(Value::as_str) == Some("GFEEDBACK") {
                if let Some(kvs) = svc.get("params").and_then(Value::as_array) {
                    for kv in kvs {
                        if kv.get("key").and_then(Value::as_str) == Some("logged_in")
                            && kv.get("value").and_then(Value::as_str) == Some("0")
                        {
                            return true;
                        }
                    }
                }
            }
        }
    }
    false
}

fn find_key<'a>(node: &'a Value, target: &str) -> Option<&'a Value> {
    match node {
        Value::Object(map) => {
            if let Some(v) = map.get(target) {
                return Some(v);
            }
            for v in map.values() {
                if let Some(found) = find_key(v, target) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(arr) => {
            for v in arr {
                if let Some(found) = find_key(v, target) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

/// Extract active account profile from `account/account_menu` response.
pub fn parse_account_menu(response: &Value) -> Option<AccountProfile> {
    let header = find_key(response, "activeAccountHeaderRenderer")?;
    let name = header.get("accountName").map(run_text).unwrap_or_default();
    if name.is_empty() {
        return None;
    }
    let email = header.get("email").map(run_text).unwrap_or_default();
    let handle = header.get("channelHandle").map(run_text).unwrap_or_default();
    let avatar = header
        .pointer("/accountPhoto/thumbnails")
        .and_then(Value::as_array)
        .map(|t| pick_best_thumbnail(t, 256))
        .unwrap_or_default();
    Some(AccountProfile {
        name,
        email,
        handle,
        avatar,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn detects_logged_out_response_context() {
        assert!(is_logged_out(&json!({
            "responseContext": { "mainAppWebResponseContext": { "loggedOut": true } }
        })));
        assert!(!is_logged_out(&json!({
            "responseContext": { "mainAppWebResponseContext": { "loggedOut": false } }
        })));
        assert!(is_logged_out(&json!({
            "responseContext": { "serviceTrackingParams": [{ "service": "GFEEDBACK", "params": [{"key": "logged_in", "value": "0"}] }] }
        })));
    }

    #[test]
    fn parses_active_account_header() {
        let resp = json!({
            "actions": [{ "openPopupAction": { "popup": { "multiPageMenuRenderer": { "header": {
                "activeAccountHeaderRenderer": {
                    "accountName": { "runs": [{ "text": "Ryan" }] },
                    "email": { "runs": [{ "text": "ryan@example.com" }] },
                    "channelHandle": { "runs": [{ "text": "@ryan" }] },
                    "accountPhoto": { "thumbnails": [{ "url": "https://yt3.ggpht.com/a=s88-c-k-c0x00ffffff-no-rj", "width": 88, "height": 88 }] }
                }
            } } } } }]
        });
        let p = parse_account_menu(&resp).expect("profile");
        assert_eq!(p.name, "Ryan");
        assert_eq!(p.email, "ryan@example.com");
        assert_eq!(p.handle, "@ryan");
        assert_eq!(p.avatar, "https://yt3.ggpht.com/a=s256-c-k-c0x00ffffff-no-rj");
    }
}
