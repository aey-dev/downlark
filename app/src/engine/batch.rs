use std::collections::HashSet;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Hard upper bound for wildcard batch expansions.
pub const MAX_WILDCARD_ITEMS: usize = 1000;

/// Expands bracket wildcards such as `[01-10]`, `[1-100:2]`, or `[a-z]` into concrete URLs.
/// Preserves zero-padding when the start token begins with `'0'`, and caps total output at `min(max_items, 1000)`.
pub fn expand_wildcard(pattern: &str, max_items: usize) -> Result<Vec<String>, String> {
    let cap = max_items.clamp(1, MAX_WILDCARD_ITEMS);
    let mut results = vec![pattern.to_string()];

    while let Some((open_idx, close_idx)) = find_first_bracket(&results[0]) {
        let spec = results[0][open_idx + 1..close_idx].to_string();
        let values = expand_bracket_spec(&spec, cap)?;
        if values.is_empty() {
            return Err("Boş aralık ifadesi".into());
        }

        let mut next = Vec::new();
        for item in &results {
            let Some((o, c)) = find_first_bracket(item) else {
                next.push(item.clone());
                continue;
            };
            let prefix = &item[..o];
            let suffix = &item[c + 1..];
            for val in &values {
                if next.len() >= cap {
                    return Err(format!("Genişletme sınırı ({cap}) aşıldı"));
                }
                next.push(format!("{prefix}{val}{suffix}"));
            }
        }
        results = next;
    }

    Ok(results)
}

fn find_first_bracket(s: &str) -> Option<(usize, usize)> {
    let open = s.find('[')?;
    let rel_close = s[open + 1..].find(']')?;
    Some((open, open + 1 + rel_close))
}

fn expand_bracket_spec(spec: &str, cap: usize) -> Result<Vec<String>, String> {
    let trimmed = spec.trim();
    let (range_part, step) = if let Some((r, st)) = trimmed.split_once(':') {
        let s: usize = st
            .trim()
            .parse()
            .map_err(|_| format!("Geçersiz adım değeri: {st}"))?;
        if s == 0 {
            return Err("Adım değeri 0 olamaz".into());
        }
        (r.trim(), s)
    } else {
        (trimmed, 1usize)
    };

    let (start_s, end_s) = range_part
        .split_once('-')
        .ok_or_else(|| format!("Geçersiz aralık: [{spec}]"))?;
    let start_s = start_s.trim();
    let end_s = end_s.trim();
    if start_s.is_empty() || end_s.is_empty() {
        return Err(format!("Eksik aralık sınırı: [{spec}]"));
    }

    // Numeric range
    if start_s.bytes().all(|b| b.is_ascii_digit()) && end_s.bytes().all(|b| b.is_ascii_digit()) {
        let start: usize = start_s
            .parse()
            .map_err(|_| format!("Geçersiz başlangıç sayısı: {start_s}"))?;
        let end: usize = end_s
            .parse()
            .map_err(|_| format!("Geçersiz bitiş sayısı: {end_s}"))?;
        if start > end {
            return Err(format!("Başlangıç ({start}) bitişten ({end}) büyük olamaz"));
        }
        let width = if start_s.starts_with('0') && start_s.len() > 1 {
            start_s.len().min(16)
        } else {
            0
        };
        let mut out = Vec::new();
        let mut cur = start;
        while cur <= end {
            if out.len() >= cap {
                return Err(format!("Genişletme sınırı ({cap}) aşıldı"));
            }
            if width > 0 {
                out.push(format!("{cur:0width$}"));
            } else {
                out.push(cur.to_string());
            }
            match cur.checked_add(step) {
                Some(next) => cur = next,
                None => break,
            }
        }
        return Ok(out);
    }

    // Single ASCII character range within the same class ([0-9], [a-z], [A-Z])
    if start_s.len() == 1 && end_s.len() == 1 {
        let sb = start_s.as_bytes()[0];
        let eb = end_s.as_bytes()[0];
        let same_class = (sb.is_ascii_lowercase() && eb.is_ascii_lowercase())
            || (sb.is_ascii_uppercase() && eb.is_ascii_uppercase())
            || (sb.is_ascii_digit() && eb.is_ascii_digit());
        if same_class && sb <= eb {
            let mut out = Vec::new();
            let mut cur = sb as usize;
            let end = eb as usize;
            while cur <= end {
                if out.len() >= cap {
                    return Err(format!("Genişletme sınırı ({cap}) aşıldı"));
                }
                out.push((cur as u8 as char).to_string());
                cur += step;
            }
            return Ok(out);
        }
    }

    Err(format!("Desteklenmeyen aralık biçimi: [{spec}]"))
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CurlDownload {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub cookie: Option<String>,
    pub referrer: Option<String>,
    pub user_agent: Option<String>,
    pub basic_auth: Option<(String, String)>,
    pub output: Option<String>,
}

/// Safely parses a `curl` command into structured download parameters without invoking any shell.
/// Supports single/double quotes, `\` and `^` line continuations, and rejects shell injection tokens.
pub fn parse_curl(input: &str) -> Result<CurlDownload, String> {
    let tokens = tokenize_curl(input)?;
    if tokens.is_empty() {
        return Err("Boş cURL komutu".into());
    }

    let mut idx = 0;
    let first = tokens[0].to_ascii_lowercase();
    if first == "curl" || first == "curl.exe" {
        idx = 1;
    }

    let mut out = CurlDownload::default();
    let mut cookies: Vec<String> = Vec::new();

    while idx < tokens.len() {
        let tok = &tokens[idx];
        match tok.as_str() {
            "-H" | "--header" => {
                idx += 1;
                let val = tokens
                    .get(idx)
                    .ok_or_else(|| "-H için değer eksik".to_string())?;
                validate_no_crlf(val)?;
                if let Some((k, v)) = val.split_once(':') {
                    let key = k.trim();
                    let value = v.trim();
                    if key.eq_ignore_ascii_case("cookie") {
                        cookies.push(value.to_string());
                    } else if key.eq_ignore_ascii_case("referer") {
                        out.referrer = Some(value.to_string());
                    } else if key.eq_ignore_ascii_case("user-agent") {
                        out.user_agent = Some(value.to_string());
                    } else if !key.is_empty() {
                        out.headers.push((key.to_string(), value.to_string()));
                    }
                }
            }
            "-b" | "--cookie" => {
                idx += 1;
                let val = tokens
                    .get(idx)
                    .ok_or_else(|| "-b için değer eksik".to_string())?;
                validate_no_crlf(val)?;
                if !val.trim().is_empty() {
                    cookies.push(val.trim().to_string());
                }
            }
            "-e" | "--referer" => {
                idx += 1;
                let val = tokens
                    .get(idx)
                    .ok_or_else(|| "-e için değer eksik".to_string())?;
                validate_no_crlf(val)?;
                out.referrer = Some(val.trim().to_string());
            }
            "-A" | "--user-agent" => {
                idx += 1;
                let val = tokens
                    .get(idx)
                    .ok_or_else(|| "-A için değer eksik".to_string())?;
                validate_no_crlf(val)?;
                out.user_agent = Some(val.trim().to_string());
            }
            "-u" | "--user" => {
                idx += 1;
                let val = tokens
                    .get(idx)
                    .ok_or_else(|| "-u için değer eksik".to_string())?;
                validate_no_crlf(val)?;
                let (u, p) = val.split_once(':').unwrap_or((val.as_str(), ""));
                out.basic_auth = Some((u.to_string(), p.to_string()));
            }
            "-o" | "--output" => {
                idx += 1;
                let val = tokens
                    .get(idx)
                    .ok_or_else(|| "-o için değer eksik".to_string())?;
                out.output = Some(val.trim().to_string());
            }
            "--url" => {
                idx += 1;
                let val = tokens
                    .get(idx)
                    .ok_or_else(|| "--url için değer eksik".to_string())?;
                out.url = val.trim().to_string();
            }
            // Value-taking flags we intentionally skip safely.
            "-X" | "--request" | "-d" | "--data" | "--data-raw" | "--data-binary"
            | "--max-redirs" | "-x" | "--proxy" | "--connect-timeout" | "-m" | "--max-time" => {
                idx += 1;
            }
            // Standalone flags.
            s if s.starts_with('-') => {}
            // Positional URL.
            pos => {
                if out.url.is_empty() && is_http_url(pos) {
                    out.url = pos.to_string();
                }
            }
        }
        idx += 1;
    }

    if !is_http_url(&out.url) {
        return Err("Geçerli bir http:// veya https:// URL bulunamadı".into());
    }
    if !cookies.is_empty() {
        out.cookie = Some(cookies.join("; "));
    }
    Ok(out)
}

fn validate_no_crlf(s: &str) -> Result<(), String> {
    if s.contains('\r') || s.contains('\n') || s.contains('\0') {
        return Err("Başlık değerinde geçersiz kontrol karakteri".into());
    }
    Ok(())
}

fn tokenize_curl(input: &str) -> Result<Vec<String>, String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut in_token = false;
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Quote {
        None,
        Single,
        Double,
    }
    let mut quote = Quote::None;

    while i < chars.len() {
        let ch = chars[i];
        match quote {
            Quote::None => {
                // Reject shell chaining / command substitution outside quotes.
                if ch == ';' || ch == '|' || ch == '`' {
                    return Err("Güvenlik nedeniyle kabuk operatörü reddedildi".into());
                }
                if ch == '$' && i + 1 < chars.len() && chars[i + 1] == '(' {
                    return Err("Güvenlik nedeniyle komut ikamesi reddedildi".into());
                }
                if ch == '&' && i + 1 < chars.len() && chars[i + 1] == '&' {
                    return Err("Güvenlik nedeniyle && operatörü reddedildi".into());
                }

                // Line continuations: \ or ^ followed by newline.
                if (ch == '\\' || ch == '^') && i + 1 < chars.len() {
                    if chars[i + 1] == '\n' {
                        i += 2;
                        continue;
                    }
                    if chars[i + 1] == '\r' && i + 2 < chars.len() && chars[i + 2] == '\n' {
                        i += 3;
                        continue;
                    }
                    // Escaped single char in unquoted context.
                    cur.push(chars[i + 1]);
                    in_token = true;
                    i += 2;
                    continue;
                }

                if ch == '\'' {
                    quote = Quote::Single;
                    in_token = true;
                    i += 1;
                } else if ch == '"' {
                    quote = Quote::Double;
                    in_token = true;
                    i += 1;
                } else if ch.is_whitespace() {
                    if in_token {
                        tokens.push(std::mem::take(&mut cur));
                        in_token = false;
                    }
                    i += 1;
                } else {
                    cur.push(ch);
                    in_token = true;
                    i += 1;
                }
            }
            Quote::Single => {
                if ch == '\'' {
                    quote = Quote::None;
                } else {
                    cur.push(ch);
                }
                i += 1;
            }
            Quote::Double => {
                if ch == '`' || (ch == '$' && i + 1 < chars.len() && chars[i + 1] == '(') {
                    return Err("Güvenlik nedeniyle komut ikamesi reddedildi".into());
                }
                if ch == '\\' && i + 1 < chars.len() {
                    let next = chars[i + 1];
                    if matches!(next, '"' | '\\' | '$' | '`') {
                        cur.push(next);
                        i += 2;
                        continue;
                    }
                    if next == '\n' {
                        i += 2;
                        continue;
                    }
                }
                if ch == '^' && i + 1 < chars.len() && chars[i + 1] == '"' {
                    cur.push('"');
                    i += 2;
                    continue;
                }
                if ch == '"' {
                    quote = Quote::None;
                } else {
                    cur.push(ch);
                }
                i += 1;
            }
        }
    }

    if quote != Quote::None {
        return Err("Kapatılmamış tırnak işareti".into());
    }
    if in_token {
        tokens.push(cur);
    }
    Ok(tokens)
}

/// Parses a plain-text list of URLs: keeps only `http://`/`https://`, ignores blanks and `#` comments,
/// and deduplicates while preserving order.
pub fn parse_url_list(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw_line in text.lines() {
        let line = raw_line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if is_http_url(line) && seen.insert(line.to_string()) {
            out.push(line.to_string());
        }
    }
    out
}

fn is_http_url(s: &str) -> bool {
    let lower = s.trim().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// ReDoS-immune iterative two-pointer glob matcher (`*` and `?`, ASCII case-insensitive).
/// Guaranteed worst-case `O(P * V)` time and `O(1)` extra space.
pub fn glob_match_safe(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().map(|c| c.to_ascii_lowercase()).collect();
    let t: Vec<char> = text.chars().map(|c| c.to_ascii_lowercase()).collect();

    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_idx: Option<usize> = None;
    let mut match_idx: usize = 0;

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_idx = Some(pi);
            match_idx = ti;
            pi += 1;
        } else if let Some(s) = star_idx {
            pi = s + 1;
            match_idx += 1;
            ti = match_idx;
        } else {
            return false;
        }
    }

    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryRule {
    pub id: String,
    pub name: String,
    pub folder: String,
    pub extensions: Vec<String>,
    pub url_patterns: Vec<String>,
    pub priority: i32,
}

/// Picks the most specific matching category rule:
/// URL pattern match > extension match (fewer extensions = more specific) > explicit priority.
pub fn pick_category<'a>(
    rules: &'a [CategoryRule],
    url: &str,
    filename: &str,
) -> Option<&'a CategoryRule> {
    let ext = Path::new(filename)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let mut best: Option<((u8, isize, i32), &'a CategoryRule)> = None;

    for rule in rules {
        let url_matched = rule
            .url_patterns
            .iter()
            .filter(|p| !p.trim().is_empty())
            .any(|p| glob_match_safe(p.trim(), url));

        let ext_matched = !ext.is_empty()
            && rule.extensions.iter().any(|e| {
                let norm = e.trim().trim_start_matches('.').to_ascii_lowercase();
                !norm.is_empty() && norm == ext
            });

        if !url_matched && !ext_matched {
            continue;
        }

        let ext_specificity = if ext_matched {
            -(rule.extensions.len() as isize)
        } else {
            isize::MIN
        };
        let rank = (u8::from(url_matched), ext_specificity, rule.priority);

        let replace = match best {
            None => true,
            Some((cur_rank, _)) => rank > cur_rank,
        };
        if replace {
            best = Some((rank, rule));
        }
    }

    best.map(|(_, r)| r)
}

/// HTTP statuses representing intentionally empty responses skipped during batch downloads.
pub fn should_skip_batch_status(status: u16) -> bool {
    matches!(status, 204 | 205)
}

/// GHSA-p4jr sanitizer: strips dangerous custom commands, tool paths, executable hooks,
/// and authentication secrets when importing settings JSON from an external file.
pub fn sanitize_imported_settings_json(raw: &Value) -> Value {
    match raw {
        Value::Object(map) => {
            let mut clean = Map::new();
            for (k, v) in map {
                if is_forbidden_import_key(k) {
                    continue;
                }
                clean.insert(k.clone(), sanitize_imported_settings_json(v));
            }
            Value::Object(clean)
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(sanitize_imported_settings_json)
                .collect(),
        ),
        other => other.clone(),
    }
}

fn is_forbidden_import_key(key: &str) -> bool {
    let norm: String = key
        .chars()
        .filter(|c| *c != '_' && *c != '-')
        .map(|c| c.to_ascii_lowercase())
        .collect();

    matches!(
        norm.as_str(),
        "command"
            | "commands"
            | "customcommand"
            | "customcommands"
            | "commandrule"
            | "commandrules"
            | "postcommand"
            | "precommand"
            | "oncompletecommand"
            | "hook"
            | "hooks"
            | "script"
            | "scripts"
            | "ffmpegpath"
            | "customffmpegpath"
            | "ytdlppath"
            | "customytdlppath"
            | "denopath"
            | "customdenopath"
            | "toolpath"
            | "customtoolpath"
            | "toolpaths"
            | "exepath"
            | "executable"
            | "binarypath"
            | "cookie"
            | "cookies"
            | "authorization"
            | "auth"
            | "authheader"
            | "authtoken"
            | "token"
            | "password"
            | "secret"
            | "apikey"
            | "proxyauth"
            | "proxypassword"
            | "proxyuser"
            | "proxyurl"
            | "extrachromiumids"
            | "downloaddir"
            | "allowincognitocapture"
            | "clipboardwatch"
            | "startwithwindows"
    ) || norm.ends_with("command")
        || norm.ends_with("hook")
        || norm.ends_with("script")
        || norm.ends_with("password")
        || norm.ends_with("secret")
        || norm.ends_with("token")
        || norm.ends_with("ffmpegpath")
        || norm.ends_with("ytdlppath")
        || norm.ends_with("denopath")
        || norm.ends_with("toolpath")
        || norm.ends_with("exepath")
        || norm.ends_with("scriptpath")
        || norm.ends_with("binarypath")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn wildcard_padding_step_and_cap() {
        let padded = expand_wildcard("https://ex.com/part_[01-04].rar", 100).unwrap();
        assert_eq!(
            padded,
            vec![
                "https://ex.com/part_01.rar",
                "https://ex.com/part_02.rar",
                "https://ex.com/part_03.rar",
                "https://ex.com/part_04.rar",
            ]
        );
        let stepped = expand_wildcard("https://ex.com/[1-9:2].bin", 100).unwrap();
        assert_eq!(stepped.len(), 5);
        assert_eq!(stepped[4], "https://ex.com/9.bin");

        let alpha = expand_wildcard("https://ex.com/[a-c].png", 100).unwrap();
        assert_eq!(alpha.len(), 3);

        assert!(expand_wildcard("https://ex.com/[1-5000].bin", 1000).is_err());
        assert!(expand_wildcard("https://ex.com/[1-10:0].bin", 100).is_err());
    }

    #[test]
    fn parse_curl_handles_quotes_continuations_and_rejects_injection() {
        let cmd = r#"curl -L ^
  "https://cdn.example.com/archive.zip?a=1&b=2" ^
  -H 'Referer: https://example.com/page' ^
  -H "X-Custom: val\"ue" ^
  -b "sid=123; theme=dark" ^
  -A "MyAgent/1.0" ^
  -u "alice:pw" ^
  -o "out.zip""#;
        let parsed = parse_curl(cmd).unwrap();
        assert_eq!(parsed.url, "https://cdn.example.com/archive.zip?a=1&b=2");
        assert_eq!(parsed.referrer.as_deref(), Some("https://example.com/page"));
        assert_eq!(parsed.cookie.as_deref(), Some("sid=123; theme=dark"));
        assert_eq!(parsed.user_agent.as_deref(), Some("MyAgent/1.0"));
        assert_eq!(parsed.basic_auth, Some(("alice".into(), "pw".into())));
        assert_eq!(parsed.output.as_deref(), Some("out.zip"));
        assert_eq!(parsed.headers, vec![("X-Custom".into(), "val\"ue".into())]);

        assert!(parse_curl("curl https://ex.com/a; rm -rf /").is_err());
        assert!(parse_curl("curl $(whoami)").is_err());
        assert!(parse_curl("curl file:///etc/passwd").is_err());
    }

    #[test]
    fn url_list_dedups_and_filters() {
        let list = parse_url_list(
            "\n# comment\nhttps://a.com/1\nftp://bad/2\nhttps://a.com/1\nhttp://b.com/2\n",
        );
        assert_eq!(list, vec!["https://a.com/1", "http://b.com/2"]);
    }

    #[test]
    fn glob_match_is_redos_immune() {
        let pattern = "a*a*a*a*a*a*a*a*a*a*a*a*b";
        let text = "a".repeat(200);
        let t0 = std::time::Instant::now();
        assert!(!glob_match_safe(pattern, &text));
        assert!(t0.elapsed() < std::time::Duration::from_millis(5));
        assert!(glob_match_safe("https://*.EXAMPLE.com/*.iso", "https://dl.example.com/app.ISO"));
    }

    #[test]
    fn category_specificity_ranking() {
        let rules = vec![
            CategoryRule {
                id: "generic".into(),
                name: "Archives".into(),
                folder: "C:\\Archives".into(),
                extensions: vec!["zip".into(), "rar".into(), "7z".into()],
                url_patterns: vec![],
                priority: 100,
            },
            CategoryRule {
                id: "specific-ext".into(),
                name: "Zips".into(),
                folder: "C:\\Zips".into(),
                extensions: vec!["zip".into()],
                url_patterns: vec![],
                priority: 1,
            },
            CategoryRule {
                id: "url".into(),
                name: "Releases".into(),
                folder: "C:\\Releases".into(),
                extensions: vec![],
                url_patterns: vec!["*github.com/*".into()],
                priority: 0,
            },
        ];

        assert_eq!(
            pick_category(&rules, "https://other.example/f.zip", "f.zip")
                .unwrap()
                .id,
            "specific-ext"
        );
        assert_eq!(
            pick_category(&rules, "https://github.com/org/repo/releases/a.zip", "a.zip")
                .unwrap()
                .id,
            "url"
        );
        assert!(should_skip_batch_status(204));
        assert!(should_skip_batch_status(205));
        assert!(!should_skip_batch_status(200));
    }

    #[test]
    fn sanitize_imported_settings_strips_ghsa_p4jr_fields() {
        let dirty = json!({
            "connections": 8,
            "custom_command": "cmd /c evil.exe",
            "ffmpegPath": "C:\\evil\\ffmpeg.exe",
            "ytDlpPath": "C:\\evil\\yt-dlp.exe",
            "nested": {
                "downloadDir": "D:\\Downloads",
                "proxyUrl": "http://evil.proxy:8080",
                "themeMode": "dark",
                "authorization": "Bearer secret",
                "cookies": "sid=abc",
                "postHook": "bad.ps1"
            }
        });
        let clean = sanitize_imported_settings_json(&dirty);
        assert_eq!(clean["connections"], 8);
        assert_eq!(clean["nested"]["themeMode"], "dark");
        assert!(clean["nested"].get("downloadDir").is_none());
        assert!(clean["nested"].get("proxyUrl").is_none());
        assert!(clean.get("custom_command").is_none());
        assert!(clean.get("ffmpegPath").is_none());
        assert!(clean.get("ytDlpPath").is_none());
        assert!(clean["nested"].get("authorization").is_none());
        assert!(clean["nested"].get("cookies").is_none());
        assert!(clean["nested"].get("postHook").is_none());
        // Verify hook/script suffixes are stripped too.
    }
}
