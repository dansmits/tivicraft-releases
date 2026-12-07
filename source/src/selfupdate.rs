//! Settings > About > Check for updates: finds a newer version of the app and installs it.
//!
//! A TV joined to a management server asks that server for the app it holds (`/api/v1/app/info`), so the
//! administrator decides which version managed TVs get; when the server holds none, or isn't managed, the TV asks
//! GitHub for the latest release in the public releases repository. Either way the file is checked against the
//! size and SHA-256 it was announced with before Android's installer gets it, and Android only installs an update
//! signed with the same key as the app already there.

use crate::admin;
use crate::model::ManagedState;
use crate::util;
use channelboard_proto::AppInfo;
use serde_json::Value;

/// The public repository the app's releases are published to.
pub const RELEASE_REPO: &str = "dansmits/tivicraft-releases";
const APK: &str = "tivicraft.apk";
/// Published beside the APK from 2026-12-06: `{"version_code": …, "version_name": "…"}`.
const VERSION_FILE: &str = "version.json";

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Server,
    /// A GitHub release's APK, at this address.
    Release { url: String },
}

/// A version that can be installed, and where it comes from.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub source: Source,
    pub info: AppInfo,
}

impl Offer {
    pub fn from_text(&self) -> &'static str {
        match self.source {
            Source::Server => "from the management server",
            Source::Release { .. } => "from GitHub",
        }
    }
}

/// The version on offer: the management server's when managed and it holds one, otherwise GitHub's latest release.
pub fn check(managed: Option<&ManagedState>) -> Result<Offer, String> {
    if let Some(state) = managed {
        if let Some(info) = admin::server_app(state)? {
            return Ok(Offer { source: Source::Server, info });
        }
    }
    let release = util::get_json(&format!("https://api.github.com/repos/{RELEASE_REPO}/releases/latest"), &[("Accept", "application/vnd.github+json")])
        .map_err(|e| if e.contains("404") { "no release has been published yet".to_string() } else { e })?;
    parse_release(&release, |url| util::get_json(url, &[]).ok()).ok_or_else(|| "the latest release can't be read".to_string())
}

/// Reads GitHub's answer for a release: its APK's address, size and SHA-256 (GitHub's `digest`), and the version
/// from `version.json` beside it or, for releases before that file, the "Version code" line in the notes.
pub fn parse_release(release: &Value, fetch: impl Fn(&str) -> Option<Value>) -> Option<Offer> {
    let assets = release.get("assets")?.as_array()?;
    let named = |name: &str| assets.iter().find(|a| a.get("name").and_then(Value::as_str) == Some(name));
    let apk = named(APK)?;
    let url = apk.get("browser_download_url")?.as_str()?.to_string();
    if !url.starts_with(&format!("https://github.com/{RELEASE_REPO}/releases/download/")) {
        return None;
    }
    let size = apk.get("size")?.as_u64().filter(|s| *s > 0)?;
    let notes = release.get("body").and_then(Value::as_str).unwrap_or("");
    let version = named(VERSION_FILE).and_then(|v| v.get("browser_download_url")?.as_str()).and_then(&fetch);
    let version_code = version
        .as_ref()
        .and_then(|v| v.get("version_code")?.as_i64())
        .or_else(|| number_after(notes, "Version code "))
        .filter(|c| *c > 0)?;
    let version_name = version
        .as_ref()
        .and_then(|v| v.get("version_name")?.as_str().map(String::from))
        .or_else(|| quoted_after(notes, "The version shown on the TV is "))
        .unwrap_or_else(|| release.get("tag_name").and_then(Value::as_str).unwrap_or("").trim_start_matches('v').to_string());
    let sha256 = apk
        .get("digest")
        .and_then(Value::as_str)
        .and_then(|d| d.strip_prefix("sha256:"))
        .map(String::from)
        .or_else(|| text_between(notes, "SHA-256: `", "`"))
        .filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))?;
    Some(Offer { source: Source::Release { url }, info: AppInfo { version_code, version_name, size, sha256: sha256.to_ascii_lowercase() } })
}

fn number_after(text: &str, label: &str) -> Option<i64> {
    let rest = &text[text.find(label)? + label.len()..];
    rest.chars().take_while(char::is_ascii_digit).collect::<String>().parse().ok()
}

fn quoted_after(text: &str, label: &str) -> Option<String> {
    text_between(&text[text.find(label)? + label.len()..], "\"", "\"")
}

fn text_between(text: &str, start: &str, end: &str) -> Option<String> {
    let rest = &text[text.find(start)? + start.len()..];
    Some(rest[..rest.find(end)?].to_string())
}

/// Downloads the offered version into this app's folder, checked. Gives the file's path.
pub fn download(offer: &Offer, managed: Option<&ManagedState>) -> Result<String, String> {
    match (&offer.source, managed) {
        (Source::Server, Some(state)) => admin::download_update(state, offer.info.size, &offer.info.sha256),
        (Source::Release { url }, _) => admin::download_checked(url, &[], offer.info.size, &offer.info.sha256),
        (Source::Server, None) => Err("this TV is no longer managed".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn release(body: &str, with_version_file: bool) -> Value {
        let mut assets = vec![json!({"name": "tivicraft.apk", "size": 25973076,
            "digest": "sha256:2810FEA709F1E1C42CCDAB9EBEAE0A689DB0DC633DA64D0F00F2392F67CF1E21",
            "browser_download_url": "https://github.com/dansmits/tivicraft-releases/releases/download/v2026.12.06-4/tivicraft.apk"})];
        if with_version_file {
            assets.push(json!({"name": "version.json", "size": 60,
                "browser_download_url": "https://github.com/dansmits/tivicraft-releases/releases/download/v2026.12.06-4/version.json"}));
        }
        json!({"tag_name": "v2026.12.06-4", "body": body, "assets": assets})
    }

    #[test]
    fn a_release_reads_from_its_version_file_or_its_notes() {
        let notes = "- Version code 1015341. The version shown on the TV is \"2026.12.06 21:21\".\n- SHA-256: `abc`";
        let offer = parse_release(&release(notes, false), |_| None).unwrap();
        assert_eq!(offer.info.version_code, 1015341);
        assert_eq!(offer.info.version_name, "2026.12.06 21:21");
        assert_eq!(offer.info.size, 25973076);
        assert_eq!(offer.info.sha256, "2810fea709f1e1c42ccdab9ebeae0a689db0dc633da64d0f00f2392f67cf1e21");
        assert!(matches!(offer.source, Source::Release { ref url } if url.ends_with("/v2026.12.06-4/tivicraft.apk")));

        let file = |url: &str| url.ends_with("/version.json").then(|| json!({"version_code": 1015400, "version_name": "2026.12.07 09:00"}));
        let offer = parse_release(&release("", true), file).unwrap();
        assert_eq!((offer.info.version_code, offer.info.version_name.as_str()), (1015400, "2026.12.07 09:00"));
    }

    #[test]
    fn a_release_without_what_is_needed_is_refused() {
        // No version anywhere.
        assert!(parse_release(&release("Just notes", false), |_| None).is_none());
        // An APK somewhere other than this repository's releases.
        let mut other = release("Version code 5", false);
        other["assets"][0]["browser_download_url"] = json!("https://example.com/tivicraft.apk");
        assert!(parse_release(&other, |_| None).is_none());
        // No checksum.
        let mut bare = release("Version code 5", false);
        bare["assets"][0]["digest"] = Value::Null;
        assert!(parse_release(&bare, |_| None).is_none());
        let with_notes_sum = format!("Version code 5\nSHA-256: `{}`", "a".repeat(64));
        assert_eq!(parse_release(&{ bare["body"] = json!(with_notes_sum); bare }, |_| None).unwrap().info.sha256, "a".repeat(64));
    }
}
