//! Reads an uploaded APK just far enough to know which app and version it is: its package name and version
//! code from `AndroidManifest.xml`. An APK is a zip file, and the manifest in it is Android's binary XML.
//! This trusts nothing in the file: every offset is checked, and anything odd gives an error.

pub struct ApkInfo {
    pub package: String,
    pub version_code: i64,
    pub version_name: String,
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// The uncompressed bytes of one file in a zip, found through the zip's central directory.
fn zip_file(zip: &[u8], wanted: &str) -> Result<Vec<u8>, String> {
    const END: u32 = 0x0605_4b50;
    const CENTRAL: u32 = 0x0201_4b50;
    const LOCAL: u32 = 0x0403_4b50;
    // The end record sits in the last 22 bytes plus a comment of up to 64 KB.
    let earliest = zip.len().saturating_sub(22 + 65_535);
    let end = (earliest..zip.len().saturating_sub(21)).rev().find(|&i| u32_at(zip, i) == Some(END)).ok_or("not an APK (no zip directory)")?;
    let count = u16_at(zip, end + 10).ok_or("damaged zip")? as usize;
    let mut at = u32_at(zip, end + 16).ok_or("damaged zip")? as usize;
    for _ in 0..count {
        if u32_at(zip, at) != Some(CENTRAL) {
            return Err("damaged zip".into());
        }
        let method = u16_at(zip, at + 10).ok_or("damaged zip")?;
        let compressed = u32_at(zip, at + 20).ok_or("damaged zip")? as usize;
        let size = u32_at(zip, at + 24).ok_or("damaged zip")? as usize;
        let name_len = u16_at(zip, at + 28).ok_or("damaged zip")? as usize;
        let extra_len = u16_at(zip, at + 30).ok_or("damaged zip")? as usize;
        let comment_len = u16_at(zip, at + 32).ok_or("damaged zip")? as usize;
        let local = u32_at(zip, at + 42).ok_or("damaged zip")? as usize;
        let name = zip.get(at + 46..at + 46 + name_len).ok_or("damaged zip")?;
        if name == wanted.as_bytes() {
            if u32_at(zip, local) != Some(LOCAL) {
                return Err("damaged zip".into());
            }
            let start = local + 30 + u16_at(zip, local + 26).ok_or("damaged zip")? as usize + u16_at(zip, local + 28).ok_or("damaged zip")? as usize;
            let data = zip.get(start..start + compressed).ok_or("damaged zip")?;
            if size > 16 * 1024 * 1024 {
                return Err("the manifest is too big".into());
            }
            return match method {
                0 => Ok(data.to_vec()),
                8 => miniz_oxide::inflate::decompress_to_vec_with_limit(data, size.max(1)).map_err(|_| "damaged zip".to_string()),
                _ => Err("unknown zip compression".into()),
            };
        }
        at += 46 + name_len + extra_len + comment_len;
    }
    Err(format!("not an APK (no {wanted})"))
}

/// The strings of a binary XML string pool chunk that starts at `chunk`.
fn string_pool(x: &[u8], chunk: usize) -> Option<Vec<String>> {
    let count = u32_at(x, chunk + 8)? as usize;
    let utf8 = u32_at(x, chunk + 16)? & (1 << 8) != 0;
    let strings_start = chunk + u32_at(x, chunk + 20)? as usize;
    let header = u16_at(x, chunk + 2)? as usize;
    if count > 100_000 {
        return None;
    }
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let mut at = strings_start + u32_at(x, chunk + header + i * 4)? as usize;
        let text = if utf8 {
            // Two lengths, each one or two bytes: in UTF-16 units, then in bytes.
            let skip = |at: &mut usize| -> Option<usize> {
                let first = *x.get(*at)? as usize;
                *at += 1;
                if first & 0x80 != 0 {
                    let second = *x.get(*at)? as usize;
                    *at += 1;
                    return Some(((first & 0x7f) << 8) | second);
                }
                Some(first)
            };
            skip(&mut at)?;
            let len = skip(&mut at)?;
            String::from_utf8_lossy(x.get(at..at + len)?).into_owned()
        } else {
            let mut len = u16_at(x, at)? as usize;
            at += 2;
            if len & 0x8000 != 0 {
                len = ((len & 0x7fff) << 16) | u16_at(x, at)? as usize;
                at += 2;
            }
            let units: Vec<u16> = (0..len).map(|k| u16_at(x, at + k * 2)).collect::<Option<_>>()?;
            String::from_utf16_lossy(&units)
        };
        out.push(text);
    }
    Some(out)
}

/// The package name, version code and version name from a binary `AndroidManifest.xml`.
fn manifest(x: &[u8]) -> Option<ApkInfo> {
    const STRING_POOL: u16 = 0x0001;
    const START_ELEMENT: u16 = 0x0102;
    const TYPE_STRING: u8 = 0x03;
    if u16_at(x, 0)? != 0x0003 {
        return None;
    }
    let mut strings: Vec<String> = Vec::new();
    let mut at = u16_at(x, 2)? as usize;
    while at + 8 <= x.len() {
        let kind = u16_at(x, at)?;
        let size = u32_at(x, at + 4)? as usize;
        if size < 8 {
            return None;
        }
        if kind == STRING_POOL {
            strings = string_pool(x, at)?;
        } else if kind == START_ELEMENT {
            let name = strings.get(u32_at(x, at + 20)? as usize)?;
            if name == "manifest" {
                let attr_start = at + 16 + u16_at(x, at + 24)? as usize;
                let attr_size = u16_at(x, at + 26)? as usize;
                let attr_count = u16_at(x, at + 28)? as usize;
                let mut info = ApkInfo { package: String::new(), version_code: 0, version_name: String::new() };
                for i in 0..attr_count {
                    let a = attr_start + i * attr_size;
                    let attr_name = strings.get(u32_at(x, a + 4)? as usize).map(String::as_str).unwrap_or("");
                    let raw = u32_at(x, a + 8)?;
                    let data_type = *x.get(a + 15)?;
                    let data = u32_at(x, a + 16)?;
                    let text = || if raw != u32::MAX { strings.get(raw as usize).cloned() } else if data_type == TYPE_STRING { strings.get(data as usize).cloned() } else { None };
                    match attr_name {
                        "package" => info.package = text().unwrap_or_default(),
                        "versionCode" => info.version_code = data as i64,
                        "versionName" => info.version_name = text().unwrap_or_default(),
                        _ => {}
                    }
                }
                return Some(info);
            }
        }
        at += size;
    }
    None
}

pub fn read(apk: &[u8]) -> Result<ApkInfo, String> {
    let xml = zip_file(apk, "AndroidManifest.xml")?;
    let info = manifest(&xml).ok_or("the APK's manifest can't be read")?;
    if info.package.is_empty() || info.version_code <= 0 {
        return Err("the APK has no package name or version".into());
    }
    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rubbish_is_refused() {
        assert!(read(b"").is_err());
        assert!(read(&[0u8; 100]).is_err());
        assert!(read(b"PK\x05\x06\0\0\0\0\xff\xff\xff\xff\0\0\0\0\xff\xff\xff\xff\0\0").is_err());
    }

    /// Reads the APK this computer last built, when there is one.
    #[test]
    fn reads_the_built_apk() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../android/build/outputs/apk/debug/channelboard-tv-debug.apk");
        let Ok(bytes) = std::fs::read(path) else { return };
        let info = read(&bytes).unwrap();
        assert_eq!(info.package, "app.channelboard.tv");
        assert!(info.version_code >= 1);
        assert!(!info.version_name.is_empty());
        eprintln!("{} {} {}", info.package, info.version_code, info.version_name);
    }
}
