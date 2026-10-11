//! Security helper utilities used across the API.
//!
//! This module provides shared security primitives that don't belong to a
//! single domain module.

/// Validate that a redirect URL is safe to redirect the user to.
///
/// ## Open redirect prevention
/// An open redirect vulnerability lets attackers craft URLs that, after a
/// legitimate action (sign-in, email confirmation), forward the user to an
/// attacker-controlled site. We prevent this by:
///
/// 1. Requiring the redirect URL to be an absolute URL (no relative paths —
///    those could be used to navigate within the app, but callers should pass
///    full URLs for post-auth flows).
/// 2. Checking the URL's `scheme://host` prefix against `allowed_origins`.
///    Only origins from `ALLOWED_REDIRECT_ORIGINS` (populated from config at
///    startup) are acceptable.
///
/// ## Usage
/// ```ignore
/// use crate::infrastructure::security::validate_redirect_url;
///
/// let allowed = &state.config.allowed_redirect_origins;
/// let safe_url = validate_redirect_url(
///     "https://app.clippingtool.com/dashboard",
///     allowed,
/// )?;
/// ```
///
/// Returns the original URL string on success so callers can use it directly.
/// Returns an error message string on failure — callers should map this to
/// `AppError::Validation(msg)`.
pub fn validate_redirect_url<'a>(
    redirect_url: &'a str,
    allowed_origins: &[String],
) -> Result<&'a str, String> {
    // Must be a non-empty string
    let trimmed = redirect_url.trim();
    if trimmed.is_empty() {
        return Err("redirect_url must not be empty".to_string());
    }

    // Must be an absolute URL (starts with a scheme)
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return Err(format!(
            "redirect_url must be an absolute URL starting with https:// (got: '{}')",
            safe_log_url(trimmed)
        ));
    }

    // In production, only allow https://
    // http:// redirect URLs are only tolerated when an explicitly allowed origin
    // includes http:// (e.g. localhost in dev).
    // We don't hard-reject http:// here — the allowlist check is authoritative.

    // Extract the origin (scheme + host + optional port) from the redirect URL.
    // We do this without a full URL parser to avoid an extra dependency.
    let redirect_origin = extract_origin(trimmed);

    // Check against allowlist
    let is_allowed = allowed_origins
        .iter()
        .any(|allowed| redirect_origin == allowed.trim_end_matches('/'));

    if !is_allowed {
        return Err(format!(
            "redirect_url origin '{}' is not in the allowed origins list",
            redirect_origin
        ));
    }

    Ok(trimmed)
}

/// Extract the scheme + host + optional port from a URL.
/// E.g. `"https://app.clippingtool.com/dashboard?foo=bar"` → `"https://app.clippingtool.com"`
///
/// This avoids a full URL parsing dependency. If the URL has no path separator
/// after the host, the entire string (minus trailing slash) is treated as the origin.
fn extract_origin(url: &str) -> &str {
    // Skip the scheme ("https://")
    let after_scheme = url
        .find("://")
        .map(|i| &url[i + 3..])
        .unwrap_or(url);

    // Find the first "/" after the host (which starts the path)
    let host_end = after_scheme.find('/').unwrap_or(after_scheme.len());
    let host_and_port = &after_scheme[..host_end];

    // Reconstruct the origin with the scheme prefix
    let scheme_end = url.find("://").unwrap_or(0);
    let scheme = &url[..scheme_end + 3]; // "https://"

    // SAFETY: scheme + host_and_port is always a prefix of url
    &url[..scheme.len() + host_and_port.len()]
}

/// Produce a shortened, logged version of a URL for error messages.
/// Never log query parameters (they may contain tokens).
fn safe_log_url(url: &str) -> &str {
    // Truncate at the query string or fragment
    let safe_end = url.find('?').or_else(|| url.find('#')).unwrap_or(url.len());
    let truncated = &url[..safe_end];
    // Cap at 100 chars in logs
    if truncated.len() > 100 {
        &truncated[..100]
    } else {
        truncated
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn origins() -> Vec<String> {
        vec![
            "https://app.clippingtool.com".to_string(),
            "https://staging.clippingtool.com".to_string(),
            "http://localhost:5173".to_string(),
        ]
    }

    #[test]
    fn allows_valid_origin() {
        assert!(validate_redirect_url("https://app.clippingtool.com/dashboard", &origins()).is_ok());
        assert!(validate_redirect_url("https://staging.clippingtool.com/clips", &origins()).is_ok());
        assert!(validate_redirect_url("http://localhost:5173/login", &origins()).is_ok());
    }

    #[test]
    fn blocks_non_allowlisted_origin() {
        assert!(validate_redirect_url("https://evil.com/steal", &origins()).is_err());
        assert!(validate_redirect_url("https://clippingtool.com.evil.com/", &origins()).is_err());
    }

    #[test]
    fn blocks_relative_url() {
        assert!(validate_redirect_url("/dashboard", &origins()).is_err());
        assert!(validate_redirect_url("dashboard", &origins()).is_err());
    }

    #[test]
    fn blocks_empty_url() {
        assert!(validate_redirect_url("", &origins()).is_err());
        assert!(validate_redirect_url("   ", &origins()).is_err());
    }

    #[test]
    fn allows_url_with_path_and_query() {
        // Query params are fine — origin check happens on scheme+host only
        let url = "https://app.clippingtool.com/after-login?next=%2Fdashboard";
        assert!(validate_redirect_url(url, &origins()).is_ok());
    }

    #[test]
    fn extract_origin_works() {
        assert_eq!(extract_origin("https://app.clippingtool.com/foo"), "https://app.clippingtool.com");
        assert_eq!(extract_origin("https://app.clippingtool.com"), "https://app.clippingtool.com");
        assert_eq!(extract_origin("http://localhost:5173/bar"), "http://localhost:5173");
    }
}
