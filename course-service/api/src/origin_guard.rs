//! 同源写入保护（CSRF 纵深防御）。
//!
//! 本项目登录态放在 `Authorization: Bearer`，不是 Cookie，传统 CSRF 影响有限；
//! 但仍拒绝第三方站点发起的写请求，避免登录 CSRF、浏览器自动携带凭据的边界情况，
//! 也顺手挡住跨站表单直接打接口。
//!
//! 规则：
//! - 只检查 `/api` 下的非 GET/HEAD/OPTIONS 请求；
//! - `Sec-Fetch-Site: cross-site` 直接 403；
//! - 有 `Origin` 时，Origin 的 host:port 必须与本请求 `Host` 一致；
//! - 没有 Origin 但有 `Referer` 时，同样校验；
//! - 两者都没有（curl / Agent Bridge / 服务间调用）放行，不影响非浏览器客户端。

use axum::http::{header, Method, Request, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

pub async fn guard(req: Request<axum::body::Body>, next: Next) -> Response {
    if !is_api_write(req.uri().path(), req.method()) {
        return next.run(req).await;
    }
    if req
        .headers()
        .get("sec-fetch-site")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.eq_ignore_ascii_case("cross-site"))
        .unwrap_or(false)
    {
        return forbidden();
    }
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let origin = req
        .headers()
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok());
    let referer = req
        .headers()
        .get(header::REFERER)
        .and_then(|v| v.to_str().ok());
    let candidate = origin.or(referer);
    if let Some(url) = candidate {
        if !same_origin(url, host) {
            return forbidden();
        }
    }
    next.run(req).await
}

fn is_api_write(path: &str, method: &Method) -> bool {
    (path == "/api"
        || path.starts_with("/api/")
        || path == "/oj-api"
        || path.starts_with("/oj-api/"))
        && !(*method == Method::GET || *method == Method::HEAD || *method == Method::OPTIONS)
}

fn same_origin(url: &str, host: &str) -> bool {
    if host.trim().is_empty() {
        return false;
    }
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return false;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.eq_ignore_ascii_case("null") || authority.is_empty() {
        return false;
    }
    let expected = host.trim().to_ascii_lowercase();
    let actual = authority.to_ascii_lowercase();
    if actual == expected {
        return true;
    }
    strip_default_port(&actual, &scheme) == strip_default_port(&expected, &scheme)
}

fn strip_default_port(authority: &str, scheme: &str) -> String {
    let default = if scheme == "https" { ":443" } else { ":80" };
    authority
        .strip_suffix(default)
        .unwrap_or(authority)
        .to_string()
}

fn forbidden() -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(json!({
            "error": "跨站请求已被拒绝",
            "code": "cross_site_blocked"
        })),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_same_origin_with_or_without_default_port() {
        assert!(same_origin("http://127.0.0.1:9000", "127.0.0.1:9000"));
        assert!(same_origin("https://example.com", "example.com"));
        assert!(same_origin("https://example.com:443", "example.com"));
        assert!(same_origin("http://example.com:80", "example.com:80"));
    }

    #[test]
    fn rejects_cross_site_and_null_origin() {
        assert!(!same_origin("https://evil.example", "example.com"));
        assert!(!same_origin("null", "example.com"));
        assert!(!same_origin("http://example.com", "example.com:9001"));
        assert!(!same_origin("file://example.com", "example.com"));
    }

    #[test]
    fn only_api_writes_are_guarded() {
        assert!(is_api_write("/api/auth/login", &Method::POST));
        assert!(!is_api_write("/api/courses", &Method::GET));
        assert!(is_api_write("/oj-api/submissions", &Method::POST));
        assert!(!is_api_write("/student", &Method::POST));
    }
}
