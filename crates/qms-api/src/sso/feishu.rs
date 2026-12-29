//! Feishu / Lark OAuth2 adapter (open.feishu.cn or open.larksuite.com via extra_config).

use axum::http::StatusCode;
use serde_json::json;
use url::Url;

use crate::error::{ApiError, ApiResult};
use crate::sso::client::SsoHttpClient;
use crate::sso::{SsoIdentity, SsoProviderConfig};

const DEFAULT_API_BASE: &str = "https://open.feishu.cn";

pub fn authorize_url(
    config: &SsoProviderConfig,
    callback_url: &str,
    state: &str,
) -> ApiResult<String> {
    let base = config
        .extra_str("api_base_url")
        .unwrap_or(DEFAULT_API_BASE)
        .trim_end_matches('/');
    let mut url = Url::parse(&format!("{base}/open-apis/authen/v1/authorize"))
        .map_err(|_| ApiError::internal("invalid Feishu api_base_url"))?;
    url.query_pairs_mut()
        .append_pair("app_id", &config.client_id)
        .append_pair("redirect_uri", callback_url)
        .append_pair("state", state);
    Ok(url.to_string())
}

pub async fn exchange_code(
    http: &dyn SsoHttpClient,
    config: &SsoProviderConfig,
    client_secret: &str,
    code: &str,
) -> ApiResult<SsoIdentity> {
    let api_base = config
        .extra_str("api_base_url")
        .unwrap_or(DEFAULT_API_BASE)
        .trim_end_matches('/');

    // Step 1: internal app_access_token
    let app_token_resp = http
        .post_json(
            &format!("{api_base}/open-apis/auth/v3/app_access_token/internal"),
            &[],
            &json!({
                "app_id": config.client_id,
                "app_secret": client_secret,
            }),
        )
        .await?;
    if app_token_resp.status >= 400 {
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "SSO_TOKEN_EXCHANGE_FAILED",
            "Feishu app_access_token request failed",
        ));
    }
    let app_token_json = app_token_resp.json()?;
    if app_token_json
        .get("code")
        .and_then(|v| v.as_i64())
        .unwrap_or(0)
        != 0
    {
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "SSO_TOKEN_EXCHANGE_FAILED",
            "Feishu rejected app credentials",
        ));
    }
    let app_access_token = app_token_json
        .get("app_access_token")
        .and_then(|v| v.as_str())
        .filter(|v| !v.is_empty())
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::BAD_GATEWAY,
                "SSO_TOKEN_EXCHANGE_FAILED",
                "Feishu response missing app_access_token",
            )
        })?;

    // Step 2: exchange authorization code for user access token
    let app_bearer = format!("Bearer {app_access_token}");
    let oidc_resp = http
        .post_json(
            &format!("{api_base}/open-apis/authen/v1/oidc/access_token"),
            &[("Authorization", app_bearer.as_str())],
            &json!({
                "grant_type": "authorization_code",
                "code": code,
            }),
        )
        .await?;
    if oidc_resp.status >= 400 {
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "SSO_TOKEN_EXCHANGE_FAILED",
            "Feishu oidc/access_token exchange failed",
        ));
    }
    let oidc_json = oidc_resp.json()?;
    if oidc_json.get("code").and_then(|v| v.as_i64()).unwrap_or(0) != 0 {
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "SSO_TOKEN_EXCHANGE_FAILED",
            "Feishu rejected authorization code",
        ));
    }
    let user_access_token = oidc_json
        .pointer("/data/access_token")
        .and_then(|v| v.as_str())
        .filter(|v| !v.is_empty())
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::BAD_GATEWAY,
                "SSO_TOKEN_EXCHANGE_FAILED",
                "Feishu oidc response missing data.access_token",
            )
        })?;

    // Step 3: fetch user profile
    let user_bearer = format!("Bearer {user_access_token}");
    let profile_resp = http
        .get(
            &format!("{api_base}/open-apis/authen/v1/user_info"),
            &[("Authorization", user_bearer.as_str())],
        )
        .await?;
    if profile_resp.status >= 400 {
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "SSO_PROFILE_FETCH_FAILED",
            "Feishu user_info lookup failed",
        ));
    }
    let profile_json = profile_resp.json()?;
    if profile_json
        .get("code")
        .and_then(|v| v.as_i64())
        .unwrap_or(0)
        != 0
    {
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "SSO_PROFILE_FETCH_FAILED",
            "Feishu user_info returned an error",
        ));
    }
    let data = profile_json.get("data").unwrap_or(&profile_json);
    let open_id = data
        .get("open_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|v| !v.is_empty());
    let union_id = data
        .get("union_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string);
    let subject = open_id
        .map(str::to_string)
        .or_else(|| union_id.clone())
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::BAD_GATEWAY,
                "SSO_IDENTITY_INCOMPLETE",
                "Feishu user_info did not include open_id or union_id",
            )
        })?;
    let email = data
        .get("enterprise_email")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(|v| v.to_lowercase());
    let display_name = data
        .get("name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string);

    Ok(SsoIdentity {
        external_subject: subject,
        external_union_id: union_id,
        email,
        display_name,
    })
}
