//! Finds the latest Tivicraft APK in the public releases repository on GitHub, so the administrator can make it
//! the server's app update without downloading and uploading it by hand. Only the public API is used: no token.
//! The downloaded file goes through the same checks as an uploaded one (`apk::read`, the package name).

use serde_json::Value;
use std::io::Read;
use std::time::Duration;

/// The repository the app is published to (see the README), unless `CHANNELBOARD_RELEASE_REPO` says otherwise.
pub const DEFAULT_REPO: &str = "dansmits/tivicraft-releases";
/// The release file's name, which every release keeps so the public download link never changes.
pub const ASSET: &str = "tivicraft.apk";
/// How often the server looks for a new release on its own. Only the release's details are read; nothing is
/// downloaded until the administrator asks.
pub const CHECK_EVERY: Duration = Duration::from_secs(6 * 3600);
const AGENT: &str = concat!("channelboard-server/", env!("CARGO_PKG_VERSION"));

/// The newest release and its APK, as GitHub lists them.
#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub tag: String,
    pub published: String,
    pub page: String,
    pub url: String,
    pub size: u64,
    /// The file's SHA-256 in hex, when GitHub gives one (releases from mid-2025 on).
    pub sha256: Option<String>,
}

impl Release {
    pub fn to_json(&self) -> Value {
        serde_json::json!({"tag": self.tag, "published": self.published, "page": self.page, "size": self.size, "sha256": self.sha256})
    }
}

/// `owner/name`, letters, digits, `-`, `_` and `.` only, so it can't change the API address it's put in.
pub fn valid_repo(repo: &str) -> bool {
    let mut parts = repo.split('/');
    let ok = |p: Option<&str>| p.is_some_and(|p| !p.is_empty() && p != "." && p != ".." && p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)));
    ok(parts.next()) && ok(parts.next()) && parts.next().is_none()
}

/// Reads GitHub's answer for a repository's latest release and picks the APK named `asset`.
pub fn parse_latest(text: &str, asset: &str) -> Result<Release, String> {
    let v: Value = serde_json::from_str(text).map_err(|_| "GitHub's answer can't be read".to_string())?;
    if v.get("draft").and_then(Value::as_bool) == Some(true) || v.get("prerelease").and_then(Value::as_bool) == Some(true) {
        return Err("the latest release is a draft or pre-release".into());
    }
    let tag = v.get("tag_name").and_then(Value::as_str).ok_or("GitHub's answer has no release")?.to_string();
    let file = v
        .get("assets")
        .and_then(Value::as_array)
        .and_then(|a| a.iter().find(|f| f.get("name").and_then(Value::as_str) == Some(asset)))
        .ok_or_else(|| format!("release {tag} has no {asset}"))?;
    let url = file.get("browser_download_url").and_then(Value::as_str).unwrap_or("").to_string();
    if !url.starts_with("https://github.com/") {
        return Err(format!("release {tag}'s {asset} isn't on github.com"));
    }
    let sha256 = file
        .get("digest")
        .and_then(Value::as_str)
        .and_then(|d| d.strip_prefix("sha256:"))
        .filter(|h| h.len() == 64 && h.chars().all(|c| c.is_ascii_hexdigit()))
        .map(str::to_ascii_lowercase);
    Ok(Release {
        published: v.get("published_at").and_then(Value::as_str).unwrap_or("").to_string(),
        page: v.get("html_url").and_then(Value::as_str).unwrap_or("").to_string(),
        size: file.get("size").and_then(Value::as_u64).unwrap_or(0),
        tag,
        url,
        sha256,
    })
}

/// What to do with a downloaded release, given the version code of the APK the server holds now.
#[derive(Debug, PartialEq)]
pub enum Decision {
    /// Newer than the server's (or the server has none): take it.
    Take,
    /// The same version: nothing to change.
    Same,
    /// Older than the server's: only if the administrator confirms.
    Older,
}

pub fn decide(held: Option<i64>, release: i64, confirmed: bool) -> Decision {
    match held {
        Some(h) if release == h => Decision::Same,
        Some(h) if release < h && !confirmed => Decision::Older,
        _ => Decision::Take,
    }
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().user_agent(AGENT).timeout_connect(Duration::from_secs(15)).timeout_read(Duration::from_secs(60)).build()
}

fn http_error(e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(404, _) => "GitHub has no release there".into(),
        ureq::Error::Status(403, _) | ureq::Error::Status(429, _) => "GitHub is refusing for now (too many requests); try again later".into(),
        ureq::Error::Status(code, _) => format!("GitHub answered {code}"),
        ureq::Error::Transport(t) => format!("can't reach GitHub: {t}"),
    }
}

/// Asks GitHub for the repository's latest release. Blocking: call it off the async threads.
pub fn fetch_latest(repo: &str) -> Result<Release, String> {
    if !valid_repo(repo) {
        return Err(format!("{repo:?} isn't a GitHub repository name (owner/name)"));
    }
    let text = agent()
        .get(&format!("https://api.github.com/repos/{repo}/releases/latest"))
        .set("accept", "application/vnd.github+json")
        .call()
        .map_err(http_error)?
        .into_string()
        .map_err(|e| format!("GitHub's answer broke off: {e}"))?;
    parse_latest(&text, ASSET)
}

/// Downloads the release's APK, refusing more than `max` bytes. Blocking.
pub fn download(release: &Release, max: usize) -> Result<Vec<u8>, String> {
    if release.size as usize > max {
        return Err("the release's APK is too big for an app".into());
    }
    let reply = agent().get(&release.url).call().map_err(http_error)?;
    let mut bytes = Vec::with_capacity(release.size as usize);
    reply.into_reader().take(max as u64 + 1).read_to_end(&mut bytes).map_err(|e| format!("the download broke off: {e}"))?;
    if bytes.len() > max {
        return Err("the release's APK is too big for an app".into());
    }
    if release.size > 0 && bytes.len() as u64 != release.size {
        return Err("the download broke off".into());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANSWER: &str = r#"{
        "html_url": "https://github.com/dansmits/tivicraft-releases/releases/tag/v2026.12.03",
        "tag_name": "v2026.12.03", "draft": false, "prerelease": false,
        "published_at": "2026-12-03T22:10:05Z",
        "assets": [
            {"name": "notes.txt", "size": 10, "browser_download_url": "https://github.com/dansmits/tivicraft-releases/releases/download/v2026.12.03/notes.txt"},
            {"name": "tivicraft.apk", "size": 41234567,
             "digest": "sha256:ABCDEF0123456789abcdef0123456789abcdef0123456789abcdef0123456789",
             "browser_download_url": "https://github.com/dansmits/tivicraft-releases/releases/download/v2026.12.03/tivicraft.apk"}
        ]
    }"#;

    #[test]
    fn the_apk_is_picked_from_the_latest_release() {
        let r = parse_latest(ANSWER, ASSET).unwrap();
        assert_eq!(r.tag, "v2026.12.03");
        assert_eq!(r.published, "2026-12-03T22:10:05Z");
        assert_eq!(r.size, 41234567);
        assert!(r.url.ends_with("/v2026.12.03/tivicraft.apk"));
        assert_eq!(r.sha256.as_deref(), Some("abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789"));
    }

    #[test]
    fn a_release_without_the_apk_or_with_odd_details_is_refused() {
        assert!(parse_latest(ANSWER, "other.apk").unwrap_err().contains("has no other.apk"));
        assert!(parse_latest("not json", ASSET).is_err());
        assert!(parse_latest(r#"{"message": "Not Found"}"#, ASSET).is_err());
        let draft = ANSWER.replace(r#""draft": false"#, r#""draft": true"#);
        assert!(parse_latest(&draft, ASSET).is_err());
        let elsewhere = ANSWER.replace("https://github.com/dansmits/tivicraft-releases/releases/download/v2026.12.03/tivicraft.apk", "https://example.com/tivicraft.apk");
        assert!(parse_latest(&elsewhere, ASSET).is_err());
        // A release from before GitHub gave digests still works, without one.
        let old = ANSWER.replace(r#""digest": "sha256:ABCDEF0123456789abcdef0123456789abcdef0123456789abcdef0123456789","#, "");
        assert_eq!(parse_latest(&old, ASSET).unwrap().sha256, None);
    }

    #[test]
    fn only_plain_repository_names_are_used() {
        assert!(valid_repo(DEFAULT_REPO));
        assert!(valid_repo("a-b/c_d.e"));
        for bad in ["", "owner", "owner/", "/name", "a/b/c", "a/..", "a/b?x=1", "a/b#c", "a b/c"] {
            assert!(!valid_repo(bad), "{bad}");
        }
    }

    #[test]
    fn an_older_release_needs_confirming() {
        assert_eq!(decide(None, 5, false), Decision::Take);
        assert_eq!(decide(Some(4), 5, false), Decision::Take);
        assert_eq!(decide(Some(5), 5, false), Decision::Same);
        assert_eq!(decide(Some(5), 5, true), Decision::Same);
        assert_eq!(decide(Some(6), 5, false), Decision::Older);
        assert_eq!(decide(Some(6), 5, true), Decision::Take);
    }
}

#[cfg(test)]
mod live {
    /// Looks at the real repository (`cargo test live_release -- --ignored`). Reads the release's details only.
    #[test]
    #[ignore]
    fn live_release() {
        let r = super::fetch_latest(super::DEFAULT_REPO).unwrap();
        eprintln!("{r:?}");
        assert!(r.size > 1_000_000);
    }
}
