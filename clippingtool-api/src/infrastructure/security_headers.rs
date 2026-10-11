//! Security headers middleware.
//!
//! Adds hardened HTTP response headers to every API response to defend against
//! common browser-based attacks (clickjacking, MIME-sniffing, information leakage).
//!
//! Mount this as the outermost layer so headers are present on every response
//! including error responses produced by inner layers.
//!
//! Security implications of each header:
//! - `HSTS` — forces HTTPS for 2 years, preventing SSL stripping attacks.
//! - `X-Content-Type-Options` — prevents browsers from MIME-sniffing responses
//!    away from the declared Content-Type, blocking content injection attacks.
//! - `X-Frame-Options` — prevents this API from being framed (clickjacking).
//! - `Referrer-Policy` — limits what URL the browser sends in the Referer header,
//!    reducing information leakage to third parties.
//! - `Permissions-Policy` — explicitly opts out of sensor APIs that this API
//!    never uses, limiting attack surface if a response is ever rendered.
//! - `CSP` — for a pure JSON API, restricting everything to `default-src 'none'`
//!    ensures browsers never execute any content from API responses.

use axum::{
    body::Body,
    http::{header, Request, Response},
    middleware::Next,
};

/// Axum middleware function — inject security headers into every response.
pub async fn security_headers_middleware(
    req: Request<Body>,
    next: Next,
) -> Response<Body> {
    let mut response = next.run(req).await;
    let headers = response.headers_mut();

    // Force HTTPS for 2 years (63072000 seconds), include all subdomains, allow
    // browser preload-list submission.
    headers.insert(
        header::STRICT_TRANSPORT_SECURITY,
        "max-age=63072000; includeSubDomains; preload"
            .parse()
            .expect("static HSTS header value is valid"),
    );

    // Prevent MIME-type sniffing.
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        "nosniff".parse().expect("static header value is valid"),
    );

    // Prevent this API from being embedded in a frame.
    headers.insert(
        header::X_FRAME_OPTIONS,
        "DENY".parse().expect("static header value is valid"),
    );

    // Send only origin on same-origin; no Referer on cross-origin downgrades.
    headers.insert(
        header::REFERRER_POLICY,
        "strict-origin-when-cross-origin"
            .parse()
            .expect("static header value is valid"),
    );

    // Opt out of sensor APIs this API never uses.
    headers.insert(
        "permissions-policy"
            .parse::<header::HeaderName>()
            .expect("valid header name"),
        "camera=(), microphone=(), geolocation=()"
            .parse()
            .expect("static header value is valid"),
    );

    // For a pure JSON API: block all content loading.
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        "default-src 'none'"
            .parse()
            .expect("static CSP header value is valid"),
    );

    response
}
