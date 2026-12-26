use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use parking_lot::Mutex;
use sha2::{Digest as Sha2Digest, Sha256};

use super::checksum::md5_hex;

/// Identifies an HTTP/proxy authentication protection space.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AuthScope {
    pub proxy: bool,
    pub host: String,
    pub port: u16,
    pub realm: String,
}

impl AuthScope {
    pub fn new(proxy: bool, host: impl Into<String>, port: u16, realm: impl Into<String>) -> Self {
        Self {
            proxy,
            host: host.into().trim().to_ascii_lowercase(),
            port,
            realm: realm.into(),
        }
    }
}

/// RAM-only store for `Authorization` headers keyed by download ID.
/// Values are intentionally never persisted to SQLite and are redacted in `Debug`.
#[derive(Default)]
pub struct SensitiveHeaders {
    inner: Mutex<HashMap<String, String>>,
    cookies: Mutex<HashMap<String, String>>,
    final_cookies: Mutex<HashMap<String, String>>,
    proxy_auth: Mutex<HashMap<String, String>>,
    credentials: Mutex<HashMap<String, (String, String)>>,
    proxy_credentials: Mutex<HashMap<String, (String, String)>>,
    custom_headers: Mutex<HashMap<String, Vec<(String, String)>>>,
}

impl fmt::Debug for SensitiveHeaders {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let len = self.inner.lock().len();
        f.debug_struct("SensitiveHeaders")
            .field("entries", &len)
            .finish()
    }
}

impl SensitiveHeaders {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(&self, download_id: impl Into<String>, authorization: impl Into<String>) {
        let val = authorization.into();
        if val.trim().is_empty() {
            return;
        }
        self.inner.lock().insert(download_id.into(), val);
    }

    pub fn get(&self, download_id: &str) -> Option<String> {
        self.inner.lock().get(download_id).cloned()
    }

    pub fn remove(&self, download_id: &str) -> Option<String> {
        self.cookies.lock().remove(download_id);
        self.final_cookies.lock().remove(download_id);
        self.proxy_auth.lock().remove(download_id);
        self.credentials.lock().remove(download_id);
        self.proxy_credentials.lock().remove(download_id);
        self.custom_headers.lock().remove(download_id);
        self.inner.lock().remove(download_id)
    }

    pub fn set_credentials(&self, download_id: impl Into<String>, user: String, pass: String, is_proxy: bool) {
        if is_proxy {
            self.proxy_credentials.lock().insert(download_id.into(), (user, pass));
        } else {
            self.credentials.lock().insert(download_id.into(), (user, pass));
        }
    }

    pub fn get_credentials(&self, download_id: &str, is_proxy: bool) -> Option<(String, String)> {
        if is_proxy {
            self.proxy_credentials.lock().get(download_id).cloned()
        } else {
            self.credentials.lock().get(download_id).cloned()
        }
    }

    pub fn set_cookies(&self, download_id: impl Into<String>, cookie_header: impl Into<String>) {
        let val = cookie_header.into();
        if val.trim().is_empty() {
            return;
        }
        self.cookies.lock().insert(download_id.into(), val);
    }

    pub fn get_cookies(&self, download_id: &str) -> Option<String> {
        self.cookies.lock().get(download_id).cloned()
    }

    pub fn set_final_cookies(&self, download_id: impl Into<String>, cookie_header: impl Into<String>) {
        let val = cookie_header.into();
        if val.trim().is_empty() {
            return;
        }
        self.final_cookies.lock().insert(download_id.into(), val);
    }

    pub fn get_final_cookies(&self, download_id: &str) -> Option<String> {
        self.final_cookies.lock().get(download_id).cloned()
    }

    pub fn set_proxy_auth(&self, download_id: impl Into<String>, auth_header: impl Into<String>) {
        let val = auth_header.into();
        if val.trim().is_empty() {
            return;
        }
        self.proxy_auth.lock().insert(download_id.into(), val);
    }

    pub fn get_proxy_auth(&self, download_id: &str) -> Option<String> {
        self.proxy_auth.lock().get(download_id).cloned()
    }

    pub fn set_custom_headers(&self, download_id: impl Into<String>, headers: Vec<(String, String)>) {
        if headers.is_empty() {
            return;
        }
        self.custom_headers.lock().insert(download_id.into(), headers);
    }

    pub fn get_custom_headers(&self, download_id: &str) -> Vec<(String, String)> {
        self.custom_headers.lock().get(download_id).cloned().unwrap_or_default()
    }

    pub fn clear(&self) {
        self.inner.lock().clear();
        self.cookies.lock().clear();
        self.final_cookies.lock().clear();
        self.proxy_auth.lock().clear();
        self.credentials.lock().clear();
        self.proxy_credentials.lock().clear();
        self.custom_headers.lock().clear();
    }

    pub fn len(&self) -> usize {
        self.inner.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.inner.lock().is_empty()
    }
}

/// Encodes HTTP Basic credentials into an `Authorization` header value.
pub fn basic_auth_header(username: &str, password: &str) -> String {
    let raw = format!("{username}:{password}");
    format!("Basic {}", BASE64_STANDARD.encode(raw.as_bytes()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DigestAlgorithm {
    Md5,
    Md5Sess,
    Sha256,
    Sha256Sess,
}

impl DigestAlgorithm {
    fn as_str(self) -> &'static str {
        match self {
            DigestAlgorithm::Md5 => "MD5",
            DigestAlgorithm::Md5Sess => "MD5-sess",
            DigestAlgorithm::Sha256 => "SHA-256",
            DigestAlgorithm::Sha256Sess => "SHA-256-sess",
        }
    }

    fn hash_hex(self, data: &str) -> String {
        match self {
            DigestAlgorithm::Md5 | DigestAlgorithm::Md5Sess => md5_hex(data.as_bytes()),
            DigestAlgorithm::Sha256 | DigestAlgorithm::Sha256Sess => {
                hex::encode(Sha256::digest(data.as_bytes()))
            }
        }
    }

    fn is_sess(self) -> bool {
        matches!(self, DigestAlgorithm::Md5Sess | DigestAlgorithm::Sha256Sess)
    }
}

/// Parsed RFC 7616 HTTP Digest challenge (`WWW-Authenticate` / `Proxy-Authenticate`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DigestChallenge {
    pub realm: String,
    pub nonce: String,
    pub opaque: Option<String>,
    pub algorithm: DigestAlgorithm,
    pub qop_auth: bool,
    pub stale: bool,
}

impl DigestChallenge {
    pub fn parse(header_value: &str) -> Option<Self> {
        let trimmed = header_value.trim();
        let rest = if trimmed.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("digest ")) {
            trimmed[7..].trim()
        } else {
            return None;
        };

        let params = parse_auth_params(rest);
        let realm = params.get("realm")?.clone();
        let nonce = params.get("nonce")?.clone();
        let opaque = params.get("opaque").cloned();
        let algorithm = match params
            .get("algorithm")
            .map(|s| s.to_ascii_uppercase())
            .as_deref()
        {
            None | Some("MD5") => DigestAlgorithm::Md5,
            Some("MD5-SESS") => DigestAlgorithm::Md5Sess,
            Some("SHA-256") => DigestAlgorithm::Sha256,
            Some("SHA-256-SESS") => DigestAlgorithm::Sha256Sess,
            Some(_) => return None,
        };
        let qop_auth = params
            .get("qop")
            .map(|q| {
                q.split(',')
                    .any(|tok| tok.trim().eq_ignore_ascii_case("auth"))
            })
            .unwrap_or(false);
        let stale = params
            .get("stale")
            .map(|s| s.eq_ignore_ascii_case("true"))
            .unwrap_or(false);

        Some(Self {
            realm,
            nonce,
            opaque,
            algorithm,
            qop_auth,
            stale,
        })
    }

    /// Builds an RFC 7616 `Authorization: Digest ...` header value.
    pub fn build_header(
        &self,
        username: &str,
        password: &str,
        method: &str,
        uri: &str,
        nc: u32,
        cnonce_override: Option<&str>,
    ) -> String {
        let cnonce = cnonce_override
            .map(str::to_string)
            .unwrap_or_else(|| format!("{:016x}", fastrand::u64(..)));
        let nc_hex = format!("{:08x}", nc.max(1));

        let mut ha1 = self
            .algorithm
            .hash_hex(&format!("{username}:{}:{password}", self.realm));
        if self.algorithm.is_sess() {
            ha1 = self
                .algorithm
                .hash_hex(&format!("{ha1}:{}:{cnonce}", self.nonce));
        }

        let ha2 = self.algorithm.hash_hex(&format!("{method}:{uri}"));
        let response = if self.qop_auth {
            self.algorithm.hash_hex(&format!(
                "{ha1}:{}:{nc_hex}:{cnonce}:auth:{ha2}",
                self.nonce
            ))
        } else {
            self.algorithm
                .hash_hex(&format!("{ha1}:{}:{ha2}", self.nonce))
        };

        let mut out = format!(
            "Digest username=\"{}\", realm=\"{}\", nonce=\"{}\", uri=\"{}\", response=\"{}\", algorithm={}",
            escape_quoted(username),
            escape_quoted(&self.realm),
            escape_quoted(&self.nonce),
            escape_quoted(uri),
            response,
            self.algorithm.as_str(),
        );
        if self.qop_auth {
            out.push_str(&format!(", qop=auth, nc={nc_hex}, cnonce=\"{}\"", escape_quoted(&cnonce)));
        }
        if let Some(opaque) = &self.opaque {
            out.push_str(&format!(", opaque=\"{}\"", escape_quoted(opaque)));
        }
        out
    }
}

fn parse_auth_params(input: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut chars = input.char_indices().peekable();
    while let Some((_, ch)) = chars.peek().copied() {
        if ch.is_ascii_whitespace() || ch == ',' {
            chars.next();
            continue;
        }
        let mut key = String::new();
        while let Some((_, c)) = chars.peek().copied() {
            if c == '=' || c == ',' || c.is_ascii_whitespace() {
                break;
            }
            key.push(c);
            chars.next();
        }
        while let Some((_, c)) = chars.peek().copied() {
            if c.is_ascii_whitespace() {
                chars.next();
            } else {
                break;
            }
        }
        if chars.peek().map(|(_, c)| *c) != Some('=') {
            for (_, c) in chars.by_ref() {
                if c == ',' {
                    break;
                }
            }
            continue;
        }
        chars.next(); // consume '='
        while let Some((_, c)) = chars.peek().copied() {
            if c.is_ascii_whitespace() {
                chars.next();
            } else {
                break;
            }
        }
        let val = if chars.peek().map(|(_, c)| *c) == Some('"') {
            chars.next();
            let mut s = String::new();
            while let Some((_, c)) = chars.next() {
                if c == '\\' {
                    if let Some((_, esc)) = chars.next() {
                        s.push(esc);
                    }
                } else if c == '"' {
                    break;
                } else {
                    s.push(c);
                }
            }
            s
        } else {
            let mut s = String::new();
            while let Some((_, c)) = chars.peek().copied() {
                if c == ',' || c.is_ascii_whitespace() {
                    break;
                }
                s.push(c);
                chars.next();
            }
            s
        };
        if !key.is_empty() {
            map.insert(key.to_ascii_lowercase(), val);
        }
    }
    map
}

fn escape_quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if ch == '\\' || ch == '"' {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

#[derive(Clone)]
pub struct CachedCredential {
    pub username: String,
    pub password: String,
}

impl fmt::Debug for CachedCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CachedCredential")
            .field("username", &self.username)
            .field("password", &"<redacted>")
            .finish()
    }
}

#[derive(Default)]
struct ScopeSlot {
    credential: Option<CachedCredential>,
    cancelled: bool,
}

/// Serializes concurrent segment auth prompts per `AuthScope` so N segments prompt the user only once.
#[derive(Default)]
pub struct AuthCoordinator {
    locks: Mutex<HashMap<AuthScope, Arc<tokio::sync::Mutex<ScopeSlot>>>>,
}

impl AuthCoordinator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cached(&self, scope: &AuthScope) -> Option<CachedCredential> {
        let slot = self.locks.lock().get(scope).cloned()?;
        let guard = slot.try_lock().ok()?;
        guard.credential.clone()
    }

    pub fn clear_scope(&self, scope: &AuthScope) {
        self.locks.lock().remove(scope);
    }

    /// Acquires the scope mutex and runs `prompt` only if no credential or cancellation is cached.
    pub async fn resolve_or_prompt<F, Fut>(
        &self,
        scope: &AuthScope,
        force_reprompt: bool,
        prompt: F,
    ) -> Option<CachedCredential>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Option<CachedCredential>>,
    {
        let slot = {
            let mut map = self.locks.lock();
            map.entry(scope.clone())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(ScopeSlot::default())))
                .clone()
        };

        let mut guard = slot.lock().await;
        if !force_reprompt {
            if let Some(cred) = guard.credential.clone() {
                return Some(cred);
            }
            if guard.cancelled {
                return None;
            }
        }

        match prompt().await {
            Some(cred) => {
                guard.credential = Some(cred.clone());
                guard.cancelled = false;
                Some(cred)
            }
            None => {
                guard.credential = None;
                guard.cancelled = true;
                None
            }
        }
    }
}

/// Protects sensitive bytes (e.g., transient cookies/tokens) using Windows DPAPI.
#[cfg(windows)]
pub fn dpapi_protect(data: &[u8]) -> Option<Vec<u8>> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{
        CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let len = u32::try_from(data.len()).ok()?;
    let input = CRYPT_INTEGER_BLOB {
        cbData: len,
        pbData: data.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptProtectData(
            &input,
            PCWSTR::null(),
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
        .ok()?;
        let slice = std::slice::from_raw_parts(output.pbData, output.cbData as usize);
        let protected = slice.to_vec();
        let _ = LocalFree(Some(HLOCAL(output.pbData as *mut core::ffi::c_void)));
        Some(protected)
    }
}

/// Unprotects bytes previously sealed with `dpapi_protect`.
#[cfg(windows)]
pub fn dpapi_unprotect(data: &[u8]) -> Option<Vec<u8>> {
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{
        CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let len = u32::try_from(data.len()).ok()?;
    let input = CRYPT_INTEGER_BLOB {
        cbData: len,
        pbData: data.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptUnprotectData(
            &input,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
        .ok()?;
        let slice = std::slice::from_raw_parts(output.pbData, output.cbData as usize);
        let plain = slice.to_vec();
        let _ = LocalFree(Some(HLOCAL(output.pbData as *mut core::ffi::c_void)));
        Some(plain)
    }
}

#[cfg(not(windows))]
pub fn dpapi_protect(data: &[u8]) -> Option<Vec<u8>> {
    Some(BASE64_STANDARD.encode(data).into_bytes())
}

#[cfg(not(windows))]
pub fn dpapi_unprotect(data: &[u8]) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(data).ok()?;
    BASE64_STANDARD.decode(text).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn basic_and_sensitive_headers() {
        assert_eq!(basic_auth_header("user", "pass"), "Basic dXNlcjpwYXNz");

        let store = SensitiveHeaders::new();
        store.set("dl-1", "Bearer super-secret-token");
        let dbg = format!("{store:?}");
        assert!(!dbg.contains("super-secret-token"));
        assert_eq!(
            store.get("dl-1").as_deref(),
            Some("Bearer super-secret-token")
        );
        store.remove("dl-1");
        assert!(store.is_empty());
    }

    #[test]
    fn digest_challenge_parse_and_build_rfc7616() {
        let raw = "Digest realm=\"testrealm@host.com\", qop=\"auth,auth-int\", nonce=\"dcd98b7102dd2f0e8b11d0f600bfb0c093\", opaque=\"5ccc069c403ebaf9f0171e9517f40e41\", algorithm=MD5";
        let ch = DigestChallenge::parse(raw).unwrap();
        assert_eq!(ch.realm, "testrealm@host.com");
        assert_eq!(ch.algorithm, DigestAlgorithm::Md5);
        assert!(ch.qop_auth);
        let hdr = ch.build_header(
            "Mufasa",
            "Circle Of Life",
            "GET",
            "/dir/index.html",
            1,
            Some("0a4f113b"),
        );
        // Official RFC 2617 / RFC 7616 MD5 response vector:
        assert!(hdr.contains("response=\"6629fae49393a05397450978507c4ef1\""));
        assert!(hdr.contains("opaque=\"5ccc069c403ebaf9f0171e9517f40e41\""));

        let sha_raw = "Digest realm=\"api\", nonce=\"abc\", qop=\"auth\", algorithm=SHA-256";
        let ch2 = DigestChallenge::parse(sha_raw).unwrap();
        assert_eq!(ch2.algorithm, DigestAlgorithm::Sha256);
        let hdr2 = ch2.build_header("alice", "secret", "GET", "/file.bin", 2, Some("11223344"));
        assert!(hdr2.contains("algorithm=SHA-256"));
        assert!(hdr2.contains("nc=00000002"));
    }

    #[tokio::test]
    async fn coordinator_serializes_concurrent_prompts() {
        let coord = Arc::new(AuthCoordinator::new());
        let scope = AuthScope::new(false, "example.com", 443, "Protected");
        let calls = Arc::new(AtomicUsize::new(0));

        let mut tasks = Vec::new();
        for _ in 0..8 {
            let c = coord.clone();
            let s = scope.clone();
            let calls = calls.clone();
            tasks.push(tokio::spawn(async move {
                c.resolve_or_prompt(&s, false, || async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                    Some(CachedCredential {
                        username: "u".into(),
                        password: "p".into(),
                    })
                })
                .await
            }));
        }

        for t in tasks {
            let res = t.await.unwrap().unwrap();
            assert_eq!(res.username, "u");
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn dpapi_round_trip() {
        let secret = b"session=xyz123; secure=1";
        let sealed = dpapi_protect(secret).expect("dpapi protect");
        let plain = dpapi_unprotect(&sealed).expect("dpapi unprotect");
        assert_eq!(plain, secret);
    }
}
