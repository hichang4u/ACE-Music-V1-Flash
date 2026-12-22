//! Keeps web pages in the user's browser away from the local API.
//!
//! The service has no login because it listens on the loopback address only. A web page can
//! still reach it: through DNS rebinding (its own name resolving to 127.0.0.1, which makes the
//! API same-origin to it) or through cross-site requests that change state without reading the
//! reply. The first is refused by accepting only loopback names in `Host`; the second by
//! refusing state-changing requests whose `Origin` is not the service itself.
use std::{net::IpAddr, sync::OnceLock};

/// Extra `Host` names to accept, for a reverse proxy that passes its own name through.
pub const ALLOWED_HOSTS: &str = "ACEMUSIC_ALLOWED_HOSTS";

/// Origins of the desktop app's own pages, which are not web pages a browser can open.
const DESKTOP_ORIGINS: [&str; 3] = [
    "tauri://localhost",
    "http://tauri.localhost",
    "https://tauri.localhost",
];

fn allowed_hosts() -> &'static [String] {
    static HOSTS: OnceLock<Vec<String>> = OnceLock::new();
    HOSTS.get_or_init(|| {
        std::env::var(ALLOWED_HOSTS)
            .unwrap_or_default()
            .split(',')
            .map(|name| name.trim().to_ascii_lowercase())
            .filter(|name| !name.is_empty())
            .collect()
    })
}

/// The name part of a `Host` value: `[::1]:23765` gives `[::1]`, `localhost:23765` gives `localhost`.
fn host_name(host: &str) -> &str {
    if host.starts_with('[') {
        return host.find(']').map_or(host, |end| &host[..=end]);
    }
    host.rsplit_once(':').map_or(host, |(name, _)| name)
}

fn loopback(name: &str) -> bool {
    if name.eq_ignore_ascii_case("localhost") {
        return true;
    }
    let address = name.trim_start_matches('[').trim_end_matches(']');
    address.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// A 403 reply for a request that must not reach the API, or `None` to let it through.
pub fn check(parts: &axum::http::request::Parts) -> Option<axum::response::Response> {
    use axum::response::IntoResponse;
    let header = |name| {
        parts
            .headers
            .get(name)
            .map(|value| value.to_str().unwrap_or(""))
    };
    // HTTP/1.1 carries the name in Host; an absolute request target carries it in the URI.
    let host =
        header(axum::http::header::HOST).or_else(|| parts.uri.authority().map(|a| a.as_str()));
    let error = refuse_with(
        parts.method.as_str(),
        host,
        header(axum::http::header::ORIGIN),
        allowed_hosts(),
    )?;
    Some(
        (
            axum::http::StatusCode::FORBIDDEN,
            axum::Json(serde_json::json!({"error": error})),
        )
            .into_response(),
    )
}

fn refuse_with(
    method: &str,
    host: Option<&str>,
    origin: Option<&str>,
    extra: &[String],
) -> Option<&'static str> {
    let Some(host) = host.map(str::trim).filter(|host| !host.is_empty()) else {
        return Some("Host header required");
    };
    let name = host_name(host);
    if !loopback(name)
        && !extra
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(name))
    {
        return Some("Host not allowed");
    }
    if matches!(method, "GET" | "HEAD" | "OPTIONS") {
        return None;
    }
    let Some(origin) = origin else {
        // Command line clients, scripts and same-origin GET-style requests send no Origin.
        return None;
    };
    let origin = origin.trim().trim_end_matches('/');
    let own = origin.split_once("://").is_some_and(|(scheme, authority)| {
        matches!(scheme, "http" | "https") && authority.eq_ignore_ascii_case(host)
    });
    if own || DESKTOP_ORIGINS.contains(&origin) {
        None
    } else {
        Some("Cross-origin request refused")
    }
}

/// The cookie a browser keeps the API token in after opening the page with `?token=`.
const COOKIE: &str = "acemusic_token";

fn api_token() -> Option<&'static str> {
    static TOKEN: OnceLock<Option<String>> = OnceLock::new();
    // The service refuses to start with a malformed token, so an error here cannot be seen.
    TOKEN
        .get_or_init(|| acemusic::address::api_token().ok().flatten())
        .as_deref()
}

/// Compare without stopping at the first differing byte.
fn same(given: &str, token: &str) -> bool {
    given.len() == token.len()
        && given
            .bytes()
            .zip(token.bytes())
            .fold(0u8, |differ, (a, b)| differ | (a ^ b))
            == 0
}

/// `Authorization` value for this service's own requests to another acemusic service.
pub fn bearer() -> Option<String> {
    api_token().map(|token| format!("Bearer {token}"))
}

/// Headers on every reply: no type sniffing, no framing by other sites, no referrer.
/// The policy leaves scripts and styles alone; it only forbids framing, plugins and `<base>`.
pub async fn secure_headers(mut response: axum::response::Response) -> axum::response::Response {
    use axum::http::{HeaderValue, header};
    let headers = response.headers_mut();
    for (name, value) in [
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::X_FRAME_OPTIONS, "DENY"),
        (header::REFERRER_POLICY, "no-referrer"),
        (
            header::CONTENT_SECURITY_POLICY,
            "frame-ancestors 'none'; object-src 'none'; base-uri 'self'",
        ),
    ] {
        headers
            .entry(name)
            .or_insert(HeaderValue::from_static(value));
    }
    response
}

/// With `ACEMUSIC_API_TOKEN` set, a reply for a request that lacks the token, or `None`.
pub fn authenticate(parts: &axum::http::request::Parts) -> Option<axum::response::Response> {
    authenticate_with(api_token()?, parts)
}

fn authenticate_with(
    token: &str,
    parts: &axum::http::request::Parts,
) -> Option<axum::response::Response> {
    use axum::{http::StatusCode, response::IntoResponse};
    let refused = || {
        Some(
            (
                StatusCode::UNAUTHORIZED,
                axum::Json(serde_json::json!({"error":
                    "This service requires its API token: send it as `Authorization: Bearer <token>` \
                     (the command line does so from ACEMUSIC_API_TOKEN), or open the page once with ?token=<token>"})),
            )
                .into_response(),
        )
    };
    // `?token=` on any page or API address: keep the token in a cookie and drop it from the
    // address, so it stays out of the history and of links copied from the page.
    let query: Vec<(String, String)> =
        url::form_urlencoded::parse(parts.uri.query().unwrap_or("").as_bytes())
            .into_owned()
            .collect();
    if let Some((_, given)) = query.iter().find(|(name, _)| name == "token") {
        if !same(given, token) {
            return refused();
        }
        let rest: Vec<_> = query.iter().filter(|(name, _)| name != "token").collect();
        let mut location = parts.uri.path().to_string();
        if !rest.is_empty() {
            location.push('?');
            location.push_str(
                &url::form_urlencoded::Serializer::new(String::new())
                    .extend_pairs(rest)
                    .finish(),
            );
        }
        return Some(
            (
                StatusCode::SEE_OTHER,
                [
                    (axum::http::header::LOCATION, location),
                    (
                        axum::http::header::SET_COOKIE,
                        format!("{COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict"),
                    ),
                ],
            )
                .into_response(),
        );
    }
    // The page's own files hold nothing private; `/api/identity` lets a client recognise the
    // service before it has a token.
    let path = parts.uri.path();
    if !path.starts_with("/api/") || path == "/api/identity" {
        return None;
    }
    let header = |name| {
        parts
            .headers
            .get_all(name)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .collect::<Vec<_>>()
    };
    let bearer = header(axum::http::header::AUTHORIZATION)
        .into_iter()
        .filter_map(|value| value.strip_prefix("Bearer "))
        .any(|given| same(given.trim(), token));
    let cookie = header(axum::http::header::COOKIE)
        .into_iter()
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .any(|(name, given)| name == COOKIE && same(given, token));
    if bearer || cookie { None } else { refused() }
}

#[cfg(test)]
mod tests {
    use super::{authenticate_with, refuse_with};

    fn check(method: &str, host: Option<&str>, origin: Option<&str>) -> bool {
        refuse_with(method, host, origin, &[]).is_none()
    }

    #[test]
    fn accepts_loopback_hosts() {
        for host in [
            "127.0.0.1:23765",
            "127.0.0.1",
            "localhost:23765",
            "LOCALHOST:9000",
            "[::1]:23765",
            "[::1]",
            "127.0.0.2:23765",
        ] {
            assert!(check("GET", Some(host), None), "{host}");
            assert!(check("POST", Some(host), None), "{host}");
        }
    }

    #[test]
    fn refuses_other_hosts() {
        for host in [
            "evil.example:23765",
            "evil.example",
            "127.0.0.1.evil.example:23765",
            "localhost.evil.example",
            "192.168.1.5:23765",
            "[::2]:23765",
            "",
        ] {
            assert!(!check("GET", Some(host), None), "{host}");
        }
        assert!(!check("GET", None, None));
    }

    #[test]
    fn extra_hosts_are_opt_in() {
        let extra = ["music.example".to_string()];
        assert!(refuse_with("GET", Some("music.example"), None, &extra).is_none());
        assert!(refuse_with("GET", Some("Music.Example:8443"), None, &extra).is_none());
        assert!(refuse_with("GET", Some("other.example"), None, &extra).is_some());
        assert!(
            refuse_with(
                "POST",
                Some("music.example"),
                Some("https://music.example"),
                &extra
            )
            .is_none()
        );
    }

    #[test]
    fn state_changes_need_own_origin() {
        let host = Some("127.0.0.1:23765");
        assert!(check("POST", host, Some("http://127.0.0.1:23765")));
        assert!(check("POST", host, Some("http://127.0.0.1:23765/")));
        assert!(check(
            "POST",
            Some("localhost:9000"),
            Some("http://localhost:9000")
        ));
        assert!(check(
            "POST",
            Some("[::1]:23765"),
            Some("http://[::1]:23765")
        ));
        for origin in DESKTOP {
            assert!(check("POST", host, Some(origin)), "{origin}");
        }
        for origin in [
            "https://evil.example",
            "http://localhost:23765",
            "http://127.0.0.1:8080",
            "http://127.0.0.1:23765.evil.example",
            "null",
            "file://",
            "",
        ] {
            for method in ["POST", "PUT", "PATCH", "DELETE"] {
                assert!(!check(method, host, Some(origin)), "{method} {origin}");
            }
        }
    }

    const DESKTOP: [&str; 3] = super::DESKTOP_ORIGINS;

    #[test]
    fn reads_ignore_origin() {
        // Browsers keep cross-origin replies from the page; only the Host check applies.
        assert!(check(
            "GET",
            Some("127.0.0.1:23765"),
            Some("https://evil.example")
        ));
        assert!(!check(
            "GET",
            Some("evil.example"),
            Some("https://evil.example")
        ));
    }

    const TOKEN: &str = "a-long-enough-token_123";

    fn status(uri: &str, headers: &[(&str, &str)]) -> Option<u16> {
        let mut request = axum::http::Request::builder().uri(uri);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let (parts, ()) = request.body(()).unwrap().into_parts();
        authenticate_with(TOKEN, &parts).map(|reply| reply.status().as_u16())
    }

    #[test]
    fn the_api_needs_the_token() {
        assert_eq!(status("/api/info", &[]), Some(401));
        assert_eq!(status("/api/sessions/abc/wav", &[]), Some(401));
        let bearer = format!("Bearer {TOKEN}");
        assert_eq!(status("/api/info", &[("Authorization", &bearer)]), None);
        assert_eq!(
            status(
                "/api/info",
                &[("Authorization", "Bearer a-long-enough-token_124")]
            ),
            Some(401)
        );
        assert_eq!(status("/api/info", &[("Authorization", TOKEN)]), Some(401));
        let cookie = format!("theme=dark; acemusic_token={TOKEN}");
        assert_eq!(status("/api/info", &[("Cookie", &cookie)]), None);
        assert_eq!(
            status("/api/info", &[("Cookie", "acemusic_token=wrong")]),
            Some(401)
        );
    }

    #[test]
    fn page_files_and_identity_stay_open() {
        assert_eq!(status("/", &[]), None);
        assert_eq!(status("/app.js", &[]), None);
        assert_eq!(status("/api/identity", &[]), None);
    }

    #[test]
    fn a_token_in_the_address_becomes_a_cookie() {
        let mut request = axum::http::Request::builder().uri(format!("/?lang=ko&token={TOKEN}"));
        request = request.header("Host", "127.0.0.1");
        let (parts, ()) = request.body(()).unwrap().into_parts();
        let reply = authenticate_with(TOKEN, &parts).expect("a redirect");
        assert_eq!(reply.status().as_u16(), 303);
        assert_eq!(reply.headers()["location"], "/?lang=ko");
        let cookie = reply.headers()["set-cookie"].to_str().unwrap();
        assert!(
            cookie.starts_with(&format!("acemusic_token={TOKEN};")),
            "{cookie}"
        );
        assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"));
        assert_eq!(status("/?token=wrong", &[]), Some(401));
    }
}
