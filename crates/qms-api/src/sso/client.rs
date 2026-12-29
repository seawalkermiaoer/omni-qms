//! Outbound HTTP abstraction for enterprise SSO providers so tests can run
//! completely offline with deterministic mock responses.

use async_trait::async_trait;
use serde_json::Value;

use crate::error::{ApiError, ApiResult};

/// A minimal HTTP response returned by [`SsoHttpClient`].
#[derive(Clone, Debug)]
pub struct HttpResponse {
    pub status: u16,
    pub body: String,
}

impl HttpResponse {
    pub fn json(&self) -> ApiResult<Value> {
        serde_json::from_str(&self.body).map_err(|error| {
            ApiError::new(
                axum::http::StatusCode::BAD_GATEWAY,
                "SSO_UPSTREAM_INVALID_JSON",
                format!("SSO provider returned invalid JSON: {error}"),
            )
        })
    }
}

#[async_trait]
pub trait SsoHttpClient: Send + Sync {
    async fn get(&self, url: &str, headers: &[(&str, &str)]) -> ApiResult<HttpResponse>;
    async fn post_json(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        body: &Value,
    ) -> ApiResult<HttpResponse>;
}

/// Default production HTTP client backed by `reqwest` + `rustls-tls`.
pub struct ReqwestSsoClient {
    client: reqwest::Client,
}

impl ReqwestSsoClient {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .connect_timeout(std::time::Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("reqwest SSO client must initialize");
        Self { client }
    }
}

impl Default for ReqwestSsoClient {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl SsoHttpClient for ReqwestSsoClient {
    async fn get(&self, url: &str, headers: &[(&str, &str)]) -> ApiResult<HttpResponse> {
        let mut req = self.client.get(url);
        for (name, value) in headers {
            req = req.header(*name, *value);
        }
        let resp = req.send().await.map_err(|error| {
            ApiError::new(
                axum::http::StatusCode::BAD_GATEWAY,
                "SSO_UPSTREAM_UNREACHABLE",
                format!("SSO provider request failed: {}", error.without_url()),
            )
        })?;
        let status = resp.status().as_u16();
        let body = resp.text().await.map_err(|error| {
            ApiError::new(
                axum::http::StatusCode::BAD_GATEWAY,
                "SSO_UPSTREAM_READ_FAILED",
                format!("failed reading SSO provider response: {error}"),
            )
        })?;
        Ok(HttpResponse { status, body })
    }

    async fn post_json(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        body: &Value,
    ) -> ApiResult<HttpResponse> {
        let mut req = self.client.post(url).json(body);
        for (name, value) in headers {
            req = req.header(*name, *value);
        }
        let resp = req.send().await.map_err(|error| {
            ApiError::new(
                axum::http::StatusCode::BAD_GATEWAY,
                "SSO_UPSTREAM_UNREACHABLE",
                format!("SSO provider request failed: {}", error.without_url()),
            )
        })?;
        let status = resp.status().as_u16();
        let body = resp.text().await.map_err(|error| {
            ApiError::new(
                axum::http::StatusCode::BAD_GATEWAY,
                "SSO_UPSTREAM_READ_FAILED",
                format!("failed reading SSO provider response: {error}"),
            )
        })?;
        Ok(HttpResponse { status, body })
    }
}
