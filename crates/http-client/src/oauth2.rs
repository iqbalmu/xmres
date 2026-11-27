//! OAuth 2.0 token acquisition, PKCE S256, loopback callback, refresh, and in-memory caching.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use xmres_core::{AuthConfig, OAuth2GrantType};

#[derive(Debug, Clone)]
pub struct CachedOAuthToken {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_at: Option<Instant>,
}

impl CachedOAuthToken {
    fn is_valid(&self) -> bool {
        match self.expires_at {
            Some(exp) => exp > Instant::now() + Duration::from_secs(30),
            None => true,
        }
    }
}

pub type OAuthTokenCache = HashMap<String, CachedOAuthToken>;

/// Resolves an `AuthConfig::OAuth2` into a `Bearer` token (fetching/refreshing/caching as needed).
pub async fn resolve_oauth2_token(
    client: &reqwest::Client,
    cache: &tokio::sync::Mutex<OAuthTokenCache>,
    auth: &AuthConfig,
    cancel: &CancellationToken,
) -> Result<Option<String>, String> {
    let AuthConfig::OAuth2 {
        grant_type,
        token_url,
        auth_url,
        client_id,
        client_secret,
        scope,
        refresh_token,
        access_token,
        use_pkce,
    } = auth
    else {
        return Ok(None);
    };

    if let Some(tok) = access_token
        && !tok.trim().is_empty()
    {
        return Ok(Some(tok.clone()));
    }

    if token_url.trim().is_empty() {
        return Err("OAuth 2.0 token_url is empty".to_string());
    }

    let cache_key = format!(
        "{:?}|{}|{}|{}",
        grant_type,
        token_url.trim(),
        client_id.trim(),
        scope.as_deref().unwrap_or("")
    );

    let mut cached_refresh: Option<String> = refresh_token.clone().filter(|s| !s.trim().is_empty());
    {
        let guard = cache.lock().await;
        if let Some(entry) = guard.get(&cache_key) {
            if entry.is_valid() {
                return Ok(Some(entry.access_token.clone()));
            }
            if cached_refresh.is_none() {
                cached_refresh = entry.refresh_token.clone();
            }
        }
    }

    if let Some(rt) = &cached_refresh {
        match request_refresh_token(client, token_url, client_id, client_secret, rt, scope.as_deref()).await {
            Ok(tok) => {
                let access = tok.access_token.clone();
                cache.lock().await.insert(cache_key, tok);
                return Ok(Some(access));
            }
            Err(_) if *grant_type == OAuth2GrantType::ClientCredentials => {
                // Fall back to fresh client_credentials grant if refresh fails.
            }
            Err(e) => return Err(e),
        }
    }

    let new_token = match grant_type {
        OAuth2GrantType::ClientCredentials => {
            request_client_credentials(client, token_url, client_id, client_secret, scope.as_deref()).await?
        }
        OAuth2GrantType::AuthorizationCode => {
            let auth_endpoint = auth_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "OAuth 2.0 authorization_code requires `auth_url`".to_string())?;
            request_authorization_code(
                client,
                auth_endpoint,
                token_url,
                client_id,
                client_secret,
                scope.as_deref(),
                *use_pkce,
                cancel,
            )
            .await?
        }
    };

    let access = new_token.access_token.clone();
    cache.lock().await.insert(cache_key, new_token);
    Ok(Some(access))
}

async fn request_client_credentials(
    client: &reqwest::Client,
    token_url: &str,
    client_id: &str,
    client_secret: &str,
    scope: Option<&str>,
) -> Result<CachedOAuthToken, String> {
    let mut params = vec![
        ("grant_type", "client_credentials"),
        ("client_id", client_id),
        ("client_secret", client_secret),
    ];
    if let Some(sc) = scope.filter(|s| !s.trim().is_empty()) {
        params.push(("scope", sc));
    }
    post_token_form(client, token_url, &params).await
}

async fn request_refresh_token(
    client: &reqwest::Client,
    token_url: &str,
    client_id: &str,
    client_secret: &str,
    refresh_token: &str,
    scope: Option<&str>,
) -> Result<CachedOAuthToken, String> {
    let mut params = vec![
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh_token),
        ("client_id", client_id),
    ];
    if !client_secret.is_empty() {
        params.push(("client_secret", client_secret));
    }
    if let Some(sc) = scope.filter(|s| !s.trim().is_empty()) {
        params.push(("scope", sc));
    }
    post_token_form(client, token_url, &params).await
}

#[allow(clippy::too_many_arguments)]
async fn request_authorization_code(
    client: &reqwest::Client,
    auth_url: &str,
    token_url: &str,
    client_id: &str,
    client_secret: &str,
    scope: Option<&str>,
    use_pkce: bool,
    cancel: &CancellationToken,
) -> Result<CachedOAuthToken, String> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("failed binding OAuth2 loopback callback: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("failed reading loopback port: {e}"))?
        .port();
    let redirect_uri = format!("http://127.0.0.1:{port}/callback");
    let state = Uuid::new_v4().simple().to_string();
    let code_verifier = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());

    let mut url = reqwest::Url::parse(auth_url)
        .map_err(|e| format!("invalid OAuth 2.0 auth_url `{auth_url}`: {e}"))?;
    {
        let mut qp = url.query_pairs_mut();
        qp.append_pair("response_type", "code");
        qp.append_pair("client_id", client_id);
        qp.append_pair("redirect_uri", &redirect_uri);
        qp.append_pair("state", &state);
        if let Some(sc) = scope.filter(|s| !s.trim().is_empty()) {
            qp.append_pair("scope", sc);
        }
        if use_pkce {
            let challenge = pkce_s256_challenge(&code_verifier);
            qp.append_pair("code_challenge", &challenge);
            qp.append_pair("code_challenge_method", "S256");
        }
    }

    let auth_link = url.to_string();
    eprintln!("OAuth 2.0 authorization required. Open this URL in your browser:\n  {auth_link}");
    try_open_browser(&auth_link);

    let code = tokio::select! {
        _ = cancel.cancelled() => {
            return Err("OAuth 2.0 authorization cancelled".to_string());
        }
        res = tokio::time::timeout(Duration::from_secs(120), accept_oauth_callback(listener, &state)) => {
            res.map_err(|_| "OAuth 2.0 authorization timed out after 120s".to_string())??
        }
    };

    let mut params = vec![
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("redirect_uri", redirect_uri.as_str()),
        ("client_id", client_id),
    ];
    if !client_secret.is_empty() {
        params.push(("client_secret", client_secret));
    }
    if use_pkce {
        params.push(("code_verifier", code_verifier.as_str()));
    }
    post_token_form(client, token_url, &params).await
}

async fn accept_oauth_callback(listener: TcpListener, expected_state: &str) -> Result<String, String> {
    let (mut stream, _) = listener
        .accept()
        .await
        .map_err(|e| format!("OAuth 2.0 callback accept error: {e}"))?;
    let mut buf = vec![0u8; 4096];
    let n = stream
        .read(&mut buf)
        .await
        .map_err(|e| format!("OAuth 2.0 callback read error: {e}"))?;
    let req_str = String::from_utf8_lossy(&buf[..n]);
    let target = req_str
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .unwrap_or("/");

    let full_url = format!("http://127.0.0.1{target}");
    let parsed = reqwest::Url::parse(&full_url)
        .map_err(|e| format!("invalid OAuth 2.0 callback URL: {e}"))?;

    let mut code = None;
    let mut got_state = None;
    let mut err_param = None;
    for (k, v) in parsed.query_pairs() {
        match k.as_ref() {
            "code" => code = Some(v.into_owned()),
            "state" => got_state = Some(v.into_owned()),
            "error" => err_param = Some(v.into_owned()),
            _ => {}
        }
    }

    let ok = err_param.is_none()
        && code.is_some()
        && got_state.as_deref() == Some(expected_state);
    let body = if ok {
        "<html><body><h3>Authorization complete. You may close this window and return to xmres.</h3></body></html>"
    } else {
        "<html><body><h3>Authorization failed or state mismatch.</h3></body></html>"
    };
    let resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    let _ = stream.write_all(resp.as_bytes()).await;

    if let Some(err) = err_param {
        return Err(format!("OAuth 2.0 provider error: {err}"));
    }
    if got_state.as_deref() != Some(expected_state) {
        return Err("OAuth 2.0 callback state mismatch".to_string());
    }
    code.ok_or_else(|| "OAuth 2.0 callback missing `code` parameter".to_string())
}

async fn post_token_form(
    client: &reqwest::Client,
    token_url: &str,
    params: &[(&str, &str)],
) -> Result<CachedOAuthToken, String> {
    let resp = client
        .post(token_url)
        .form(params)
        .send()
        .await
        .map_err(|e| format!("OAuth 2.0 token request failed: {e}"))?;
    let status = resp.status();
    let body = resp
        .text()
        .await
        .map_err(|e| format!("failed reading OAuth 2.0 token response: {e}"))?;
    if !status.is_success() {
        return Err(format!("OAuth 2.0 token endpoint returned {status}: {body}"));
    }
    let json: serde_json::Value = serde_json::from_str(&body)
        .map_err(|e| format!("invalid OAuth 2.0 token JSON: {e}"))?;
    let access_token = json
        .get("access_token")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .ok_or_else(|| "OAuth 2.0 response missing `access_token`".to_string())?;
    let refresh_token = json
        .get("refresh_token")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let expires_at = json
        .get("expires_in")
        .and_then(|v| v.as_u64())
        .map(|secs| Instant::now() + Duration::from_secs(secs));

    Ok(CachedOAuthToken {
        access_token,
        refresh_token,
        expires_at,
    })
}

fn try_open_browser(url: &str) {
    #[cfg(target_os = "macos")]
    let cmd = ("open", url);
    #[cfg(target_os = "windows")]
    let cmd = ("cmd", url);
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let cmd = ("xdg-open", url);

    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new(cmd.0)
        .args(["/C", "start", "", cmd.1])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    #[cfg(not(target_os = "windows"))]
    let _ = std::process::Command::new(cmd.0)
        .arg(cmd.1)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

/// Computes RFC 7636 PKCE `S256` code challenge (`BASE64URL-ENCODE(SHA256(verifier))`).
pub fn pkce_s256_challenge(verifier: &str) -> String {
    let digest = sha256(verifier.as_bytes());
    base64url_no_pad(&digest)
}

fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

fn base64url_no_pad(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3f) as usize] as char);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::Mutex;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[test]
    fn pkce_s256_matches_rfc7636_vector() {
        // RFC 7636 Appendix B test vector
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let expected = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
        assert_eq!(pkce_s256_challenge(verifier), expected);
    }

    #[tokio::test]
    async fn client_credentials_fetches_and_caches_token() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/oauth/token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "access_token": "tok-cc-123",
                "expires_in": 3600
            })))
            .expect(1)
            .mount(&server)
            .await;

        let client = reqwest::Client::new();
        let cache = Mutex::new(HashMap::new());
        let auth = AuthConfig::OAuth2 {
            grant_type: OAuth2GrantType::ClientCredentials,
            token_url: format!("{}/oauth/token", server.uri()),
            auth_url: None,
            client_id: "cid".into(),
            client_secret: "csec".into(),
            scope: Some("read".into()),
            refresh_token: None,
            access_token: None,
            use_pkce: false,
        };

        let cancel = CancellationToken::new();
        let t1 = resolve_oauth2_token(&client, &cache, &auth, &cancel)
            .await
            .unwrap();
        let t2 = resolve_oauth2_token(&client, &cache, &auth, &cancel)
            .await
            .unwrap();
        assert_eq!(t1.as_deref(), Some("tok-cc-123"));
        assert_eq!(t2.as_deref(), Some("tok-cc-123"));
    }

    #[tokio::test]
    async fn refresh_token_flow_fetches_new_access_token() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/oauth/token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "access_token": "tok-refreshed-456",
                "expires_in": 3600
            })))
            .expect(1)
            .mount(&server)
            .await;

        let client = reqwest::Client::new();
        let cache = Mutex::new(HashMap::new());
        let auth = AuthConfig::OAuth2 {
            grant_type: OAuth2GrantType::AuthorizationCode,
            token_url: format!("{}/oauth/token", server.uri()),
            auth_url: Some("https://example.com/auth".into()),
            client_id: "cid".into(),
            client_secret: "".into(),
            scope: None,
            refresh_token: Some("rt-999".into()),
            access_token: None,
            use_pkce: true,
        };

        let tok = resolve_oauth2_token(&client, &cache, &auth, &CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(tok.as_deref(), Some("tok-refreshed-456"));
    }
}
