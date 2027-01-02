//! Kiểm tra phiên bản mới, phân tích JSON từ GitHub Releases và xác thực gói tải về.

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DEFAULT_UPDATE_REPO: &str = "khoadev99/ChupNhanh";
pub const MIN_PE_BYTES: usize = 65_536;
pub const MAX_DOWNLOAD_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub version: String,
    pub tag: String,
    pub download_url: String,
    pub html_url: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum UpdateState {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(ReleaseInfo),
    Downloading {
        version: String,
        percent: u8,
    },
    Installing {
        version: String,
    },
    Error(String),
}

/// Phân tích chuỗi phiên bản kiểu `v0.6.0`, `0.6.1-beta` hoặc `0.7` thành `(major, minor, patch)`.
pub fn parse_version(s: &str) -> Option<(u32, u32, u32)> {
    let trimmed = s.trim();
    let no_prefix = trimmed.strip_prefix(['v', 'V']).unwrap_or(trimmed);
    let core = no_prefix.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major: u32 = parts.next()?.parse().ok()?;
    let minor: u32 = parts.next()?.parse().ok()?;
    let patch: u32 = match parts.next() {
        Some(p) => p.parse().ok()?,
        None => 0,
    };
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

pub fn is_newer(remote: &str, current: &str) -> bool {
    match (parse_version(remote), parse_version(current)) {
        (Some(r), Some(c)) => r > c,
        _ => false,
    }
}

/// Chuẩn hoá tên kho GitHub dạng `owner/repo`, từ chối ký tự lạ hoặc path traversal.
pub fn normalize_repo(repo: &str) -> Option<String> {
    let trimmed = repo.trim().trim_matches('/');
    let (owner, name) = trimmed.split_once('/')?;
    if name.contains('/') {
        return None;
    }
    let valid_part = |part: &str| {
        !part.is_empty()
            && !part.contains("..")
            && part.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    };
    if valid_part(owner) && valid_part(name) {
        Some(format!("{owner}/{name}"))
    } else {
        None
    }
}

pub fn latest_release_api_url(repo: &str) -> Option<String> {
    let normalized = normalize_repo(repo)?;
    Some(format!("https://api.github.com/repos/{normalized}/releases/latest"))
}

pub fn release_page_url(repo: &str) -> String {
    let normalized = normalize_repo(repo).unwrap_or_else(|| DEFAULT_UPDATE_REPO.to_string());
    format!("https://github.com/{normalized}/releases/latest")
}

/// Tách URL `https://host[:port]/path?query` để đưa vào WinHTTP.
pub fn split_https_url(url: &str) -> Option<(String, u16, String)> {
    let rest = url.strip_prefix("https://")?;
    if rest.bytes().any(|b| b <= 0x20 || b == 0x7F) {
        return None;
    }
    let rest = rest.split('#').next().unwrap_or(rest);
    let (authority, path_part) = match rest.find(['/', '?']) {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => {
            let port: u16 = p.parse().ok()?;
            if port == 0 {
                return None;
            }
            (h, port)
        }
        None => (authority, 443),
    };
    if host.is_empty() || host.contains(':') {
        return None;
    }
    let path = if path_part.is_empty() {
        "/".to_string()
    } else if path_part.starts_with('?') {
        format!("/{path_part}")
    } else {
        path_part.to_string()
    };
    Some((host.to_string(), port, path))
}

/// Chỉ cho phép tải gói cập nhật từ HTTPS trên tên miền chính thức của GitHub.
pub fn validate_download_url(url: &str) -> bool {
    let Some((host, _, _)) = split_https_url(url) else {
        return false;
    };
    let lower = host.to_ascii_lowercase();
    lower == "github.com" || lower.ends_with(".github.com") || lower.ends_with(".githubusercontent.com")
}

/// Kiểm tra sơ bộ file thực thi Windows PE (`MZ` + chữ ký `PE\0\0` tại `e_lfanew`).
pub fn is_valid_pe(bytes: &[u8]) -> bool {
    if bytes.len() < MIN_PE_BYTES || !bytes.starts_with(b"MZ") {
        return false;
    }
    let e_lfanew = u32::from_le_bytes([bytes[60], bytes[61], bytes[62], bytes[63]]) as usize;
    e_lfanew
        .checked_add(4)
        .is_some_and(|end| end <= bytes.len())
        && &bytes[e_lfanew..e_lfanew + 4] == b"PE\0\0"
}

// ---------- Bộ đọc JSON tối giản có nhận biết độ sâu (không phụ thuộc serde) ----------

const MAX_JSON_DEPTH: usize = 64;

struct JsonReader<'a> {
    s: &'a str,
    pos: usize,
}

impl<'a> JsonReader<'a> {
    fn new(s: &'a str) -> Self {
        JsonReader { s: s.trim_start_matches('\u{FEFF}'), pos: 0 }
    }

    fn skip_ws(&mut self) {
        let bytes = self.s.as_bytes();
        while self.pos < bytes.len() && matches!(bytes[self.pos], b' ' | b'\t' | b'\r' | b'\n') {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.s.as_bytes().get(self.pos).copied()
    }

    fn eat(&mut self, expected: u8) -> bool {
        self.skip_ws();
        if self.peek() == Some(expected) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn parse_hex4(&mut self) -> Option<u16> {
        let slice = self.s.get(self.pos..self.pos + 4)?;
        if !slice.is_ascii() {
            return None;
        }
        let v = u16::from_str_radix(slice, 16).ok()?;
        self.pos += 4;
        Some(v)
    }

    fn parse_string(&mut self) -> Option<String> {
        self.skip_ws();
        if self.peek()? != b'"' {
            return None;
        }
        self.pos += 1;
        let mut out = String::new();
        while self.pos < self.s.len() {
            let ch = self.s[self.pos..].chars().next()?;
            self.pos += ch.len_utf8();
            match ch {
                '"' => return Some(out),
                '\\' => {
                    let esc = self.s[self.pos..].chars().next()?;
                    self.pos += esc.len_utf8();
                    match esc {
                        '"' => out.push('"'),
                        '\\' => out.push('\\'),
                        '/' => out.push('/'),
                        'b' => out.push('\u{0008}'),
                        'f' => out.push('\u{000C}'),
                        'n' => out.push('\n'),
                        'r' => out.push('\r'),
                        't' => out.push('\t'),
                        'u' => {
                            let code = self.parse_hex4()?;
                            if (0xD800..0xDC00).contains(&code) {
                                if !self.s[self.pos..].starts_with("\\u") {
                                    return None;
                                }
                                self.pos += 2;
                                let low = self.parse_hex4()?;
                                if !(0xDC00..0xE000).contains(&low) {
                                    return None;
                                }
                                let combined = 0x10000
                                    + (((code as u32 - 0xD800) << 10) | (low as u32 - 0xDC00));
                                out.push(char::from_u32(combined)?);
                            } else {
                                out.push(char::from_u32(code as u32)?);
                            }
                        }
                        _ => return None,
                    }
                }
                c if (c as u32) < 0x20 => return None,
                c => out.push(c),
            }
        }
        None
    }

    fn skip_literal(&mut self, lit: &str) -> Option<()> {
        if self.s[self.pos..].starts_with(lit) {
            self.pos += lit.len();
            Some(())
        } else {
            None
        }
    }

    fn skip_number(&mut self) -> Option<()> {
        let bytes = self.s.as_bytes();
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        let digits_start = self.pos;
        while self.pos < bytes.len() && bytes[self.pos].is_ascii_digit() {
            self.pos += 1;
        }
        if self.pos == digits_start {
            return None;
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            let frac_start = self.pos;
            while self.pos < bytes.len() && bytes[self.pos].is_ascii_digit() {
                self.pos += 1;
            }
            if self.pos == frac_start {
                return None;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            let exp_start = self.pos;
            while self.pos < bytes.len() && bytes[self.pos].is_ascii_digit() {
                self.pos += 1;
            }
            if self.pos == exp_start {
                return None;
            }
        }
        (self.pos > start).then_some(())
    }

    fn skip_value(&mut self, depth: usize) -> Option<()> {
        if depth > MAX_JSON_DEPTH {
            return None;
        }
        self.skip_ws();
        match self.peek()? {
            b'"' => {
                self.parse_string()?;
                Some(())
            }
            b'{' => {
                self.pos += 1;
                if self.eat(b'}') {
                    return Some(());
                }
                loop {
                    self.parse_string()?;
                    if !self.eat(b':') {
                        return None;
                    }
                    self.skip_value(depth + 1)?;
                    if self.eat(b',') {
                        continue;
                    }
                    return self.eat(b'}').then_some(());
                }
            }
            b'[' => {
                self.pos += 1;
                if self.eat(b']') {
                    return Some(());
                }
                loop {
                    self.skip_value(depth + 1)?;
                    if self.eat(b',') {
                        continue;
                    }
                    return self.eat(b']').then_some(());
                }
            }
            b't' => self.skip_literal("true"),
            b'f' => self.skip_literal("false"),
            b'n' => self.skip_literal("null"),
            b'-' | b'0'..=b'9' => self.skip_number(),
            _ => None,
        }
    }

    fn parse_asset_object(&mut self, depth: usize) -> Option<(Option<String>, Option<String>)> {
        if depth > MAX_JSON_DEPTH || !self.eat(b'{') {
            return None;
        }
        if self.eat(b'}') {
            return Some((None, None));
        }
        let mut name = None;
        let mut download_url = None;
        loop {
            let key = self.parse_string()?;
            if !self.eat(b':') {
                return None;
            }
            self.skip_ws();
            match key.as_str() {
                "name" if self.peek() == Some(b'"') => {
                    name = Some(self.parse_string()?);
                }
                "browser_download_url" if self.peek() == Some(b'"') => {
                    download_url = Some(self.parse_string()?);
                }
                _ => self.skip_value(depth + 1)?,
            }
            if self.eat(b',') {
                continue;
            }
            return self.eat(b'}').then_some((name, download_url));
        }
    }

    fn parse_assets_array(&mut self, depth: usize) -> Option<Vec<(String, String)>> {
        if depth > MAX_JSON_DEPTH || !self.eat(b'[') {
            return None;
        }
        let mut assets = Vec::new();
        if self.eat(b']') {
            return Some(assets);
        }
        loop {
            self.skip_ws();
            if self.peek() == Some(b'{') {
                let (name, url) = self.parse_asset_object(depth + 1)?;
                if let (Some(n), Some(u)) = (name, url) {
                    assets.push((n, u));
                }
            } else {
                self.skip_value(depth + 1)?;
            }
            if self.eat(b',') {
                continue;
            }
            return self.eat(b']').then_some(assets);
        }
    }
}

/// Phân tích JSON của `/repos/<owner>/<repo>/releases/latest`.
/// Chỉ đọc khoá cấp cao nhất và khoá trực tiếp trong mỗi phần tử `assets[]`,
/// tránh nhầm với `author.html_url` hoặc `assets[].uploader.name`.
pub fn parse_github_release(json: &str) -> Option<ReleaseInfo> {
    let mut r = JsonReader::new(json);
    if !r.eat(b'{') {
        return None;
    }
    let mut tag_name: Option<String> = None;
    let mut html_url: Option<String> = None;
    let mut assets: Vec<(String, String)> = Vec::new();

    if !r.eat(b'}') {
        loop {
            let key = r.parse_string()?;
            if !r.eat(b':') {
                return None;
            }
            r.skip_ws();
            match key.as_str() {
                "tag_name" if r.peek() == Some(b'"') => {
                    tag_name = Some(r.parse_string()?);
                }
                "html_url" if r.peek() == Some(b'"') => {
                    html_url = Some(r.parse_string()?);
                }
                "assets" if r.peek() == Some(b'[') => {
                    assets = r.parse_assets_array(1)?;
                }
                _ => r.skip_value(1)?,
            }
            if r.eat(b',') {
                continue;
            }
            if !r.eat(b'}') {
                return None;
            }
            break;
        }
    }

    let tag = tag_name?;
    let version = tag.trim().trim_start_matches(['v', 'V']).to_string();
    parse_version(&version)?;

    let mut fallback_exe: Option<String> = None;
    let mut preferred_exe: Option<String> = None;
    for (name, url) in assets {
        if !name.to_ascii_lowercase().ends_with(".exe") || !validate_download_url(&url) {
            continue;
        }
        if name.eq_ignore_ascii_case("ChupNhanh.exe") {
            preferred_exe = Some(url);
            break;
        }
        if fallback_exe.is_none() {
            fallback_exe = Some(url);
        }
    }
    let download_url = preferred_exe.or(fallback_exe)?;
    let html_url = html_url.filter(|u| validate_download_url(u)).unwrap_or_default();

    Some(ReleaseInfo { version, tag, download_url, html_url })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_parsing_and_comparison() {
        assert_eq!(parse_version("v0.6.0"), Some((0, 6, 0)));
        assert_eq!(parse_version("V1.2.3-beta+1"), Some((1, 2, 3)));
        assert_eq!(parse_version("0.7"), Some((0, 7, 0)));
        assert_eq!(parse_version("abc"), None);
        assert_eq!(parse_version("1.2.3.4"), None);
        assert_eq!(parse_version(""), None);

        assert!(!is_newer("v0.6.0", "0.6.0"));
        assert!(is_newer("v0.7.0", "0.6.0"));
        assert!(is_newer("0.6.1", "0.6.0"));
        assert!(is_newer("0.10.0", "0.6.0"));
        assert!(!is_newer("0.5.9", "0.6.0"));
        assert!(is_newer("0.7", "0.6.0"));
        assert!(!is_newer("invalid", "0.6.0"));
    }

    #[test]
    fn repo_normalization_and_urls() {
        assert_eq!(normalize_repo("khoadev99/ChupNhanh"), Some("khoadev99/ChupNhanh".into()));
        assert_eq!(normalize_repo(" /khoadev99/ChupNhanh/ "), Some("khoadev99/ChupNhanh".into()));
        assert_eq!(normalize_repo("a/b/c"), None);
        assert_eq!(normalize_repo("a/b?x=1"), None);
        assert_eq!(normalize_repo("../x"), None);
        assert_eq!(normalize_repo("owner/.."), None);
        assert_eq!(normalize_repo(""), None);
        assert_eq!(
            latest_release_api_url("khoadev99/ChupNhanh"),
            Some("https://api.github.com/repos/khoadev99/ChupNhanh/releases/latest".into())
        );
        assert_eq!(
            release_page_url("bad"),
            "https://github.com/khoadev99/ChupNhanh/releases/latest"
        );
    }

    #[test]
    fn url_validation_and_splitting() {
        assert!(validate_download_url(
            "https://github.com/khoadev99/ChupNhanh/releases/download/v0.6.0/ChupNhanh.exe"
        ));
        assert!(validate_download_url(
            "https://release-assets.githubusercontent.com/123?sig=abc"
        ));
        assert!(validate_download_url("https://objects.githubusercontent.com/asset/bin"));
        assert_eq!(
            split_https_url("https://api.github.com:8443/repos/a/b?per_page=1"),
            Some(("api.github.com".into(), 8443, "/repos/a/b?per_page=1".into()))
        );
        assert_eq!(
            split_https_url("https://github.com"),
            Some(("github.com".into(), 443, "/".into()))
        );
        assert!(!validate_download_url("http://github.com/a/b/ChupNhanh.exe"));
        assert!(!validate_download_url("https://github.com.evil.com/ChupNhanh.exe"));
        assert!(!validate_download_url("https://user@github.com/ChupNhanh.exe"));
        assert!(!validate_download_url("https://github.com/foo bar.exe"));
    }

    #[test]
    fn pe_validation() {
        let mut pe = vec![0u8; MIN_PE_BYTES];
        pe[0] = b'M';
        pe[1] = b'Z';
        pe[60..64].copy_from_slice(&0x80u32.to_le_bytes());
        pe[0x80..0x84].copy_from_slice(b"PE\0\0");
        assert!(is_valid_pe(&pe));

        assert!(!is_valid_pe(&pe[..1024]));
        assert!(!is_valid_pe(b"<html>404 Not Found</html>"));

        let mut bad_offset = pe.clone();
        bad_offset[60..64].copy_from_slice(&0xFFFF_FFF0u32.to_le_bytes());
        assert!(!is_valid_pe(&bad_offset));
    }

    #[test]
    fn parse_realistic_github_release_json() {
        let json = r#"{
            "url": "https://api.github.com/repos/khoadev99/ChupNhanh/releases/123",
            "author": {
                "login": "khoadev99",
                "html_url": "https://github.com/khoadev99"
            },
            "tag_name": "v0.7.0",
            "name": "Ch\u1ee5p Nhanh v0.7.0",
            "draft": false,
            "prerelease": false,
            "html_url": "https://github.com/khoadev99/ChupNhanh/releases/tag/v0.7.0",
            "assets": [
                {
                    "uploader": {
                        "name": "evil.exe",
                        "browser_download_url": "https://github.com/evil/bad.exe"
                    },
                    "name": "ChupNhanh_source.zip",
                    "browser_download_url": "https://github.com/khoadev99/ChupNhanh/releases/download/v0.7.0/ChupNhanh_source.zip"
                },
                {
                    "uploader": {
                        "login": "khoadev99",
                        "name": "unrelated.exe"
                    },
                    "name": "ChupNhanh-helper.exe",
                    "browser_download_url": "https://github.com/khoadev99/ChupNhanh/releases/download/v0.7.0/ChupNhanh-helper.exe"
                },
                {
                    "uploader": {
                        "login": "khoadev99",
                        "name": "evil.exe"
                    },
                    "name": "ChupNhanh.exe",
                    "browser_download_url": "https://github.com/khoadev99/ChupNhanh/releases/download/v0.7.0/ChupNhanh.exe"
                }
            ]
        }"#;
        let info = parse_github_release(json).expect("valid release payload");
        assert_eq!(info.version, "0.7.0");
        assert_eq!(info.tag, "v0.7.0");
        assert_eq!(
            info.html_url,
            "https://github.com/khoadev99/ChupNhanh/releases/tag/v0.7.0"
        );
        assert_eq!(
            info.download_url,
            "https://github.com/khoadev99/ChupNhanh/releases/download/v0.7.0/ChupNhanh.exe"
        );
    }

    #[test]
    fn parse_github_release_rejects_untrusted_url_and_missing_exe() {
        let untrusted = r#"{
            "tag_name": "v0.10.0",
            "html_url": "https://github.com/khoadev99/ChupNhanh/releases/tag/v0.10.0",
            "assets": [
                {
                    "name": "ChupNhanh.exe",
                    "browser_download_url": "https://evil.example.com/ChupNhanh.exe"
                }
            ]
        }"#;
        assert!(parse_github_release(untrusted).is_none());

        let no_exe = r#"{
            "tag_name": "v0.10.0",
            "html_url": "https://github.com/khoadev99/ChupNhanh/releases/tag/v0.10.0",
            "assets": [
                {
                    "name": "ChupNhanh_source.zip",
                    "browser_download_url": "https://github.com/khoadev99/ChupNhanh/releases/download/v0.10.0/ChupNhanh_source.zip"
                }
            ]
        }"#;
        assert!(parse_github_release(no_exe).is_none());
    }
}
