//! DingTalk OAuth2 v2 adapter (login.dingtalk.com + api.dingtalk.com).

use axum::http::StatusCode;
use serde_json::json;
use url::Url;

use crate::error::{ApiError, ApiResult};
use crate::sso::client::SsoHttpClient;
use crate::sso::{SsoIdentity, SsoProviderConfig};

const DEFAULT_AUTH_BASE: &str = "https://login.dingtalk.com";
const DEFAULT_API_BASE: &str = "https://api.dingtalk.com";

pub fn authorize_url(
    config: &SsoProviderConfig,
    callback_url: &str,
    state: &str,
) -> ApiResult<String> {
    let base = config
        .extra_str("auth_base_url")
        .unwrap_or(DEFAULT_AUTH_BASE)
        .trim_end_matches('/');
    let mut url = Url::parse(&format!("{base}/oauth2/auth"))
        .map_err(|_| ApiError::internal("invalid DingTalk auth_base_url"))?;
    url.query_pairs_mut()
        .append_pair("redirect_uri", callback_url)
        .append_pair("response_type", "code")
        .append_pair("client_id", &config.client_id)
        .append_pair("scope", "openid")
        .append_pair("state", state)
        .append_pair("prompt", "consent");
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

    let token_resp = http
        .post_json(
            &format!("{api_base}/v1.0/oauth2/userAccessToken"),
            &[],
            &json!({
                "clientId": config.client_id,
                "clientSecret": client_secret,
                "code": code,
                "grantType": "authorization_code",
            }),
        )
        .await?;
    if token_resp.status >= 400 {
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "SSO_TOKEN_EXCHANGE_FAILED",
            "DingTalk token exchange was rejected",
        ));
    }
    let token_json = token_resp.json()?;
    let access_token = token_json
        .get("accessToken")
        .and_then(|v| v.as_str())
        .filter(|v| !v.is_empty())
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::BAD_GATEWAY,
                "SSO_TOKEN_EXCHANGE_FAILED",
                "DingTalk token response did not include accessToken",
            )
        })?;

    let profile_resp = http
        .get(
            &format!("{api_base}/v1.0/contact/users/me"),
            &[("x-acs-dingtalk-access-token", access_token)],
        )
        .await?;
    if profile_resp.status >= 400 {
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "SSO_PROFILE_FETCH_FAILED",
            "DingTalk user profile lookup failed",
        ));
    }
    let profile = profile_resp.json()?;
    let open_id = profile
        .get("openId")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|v| !v.is_empty());
    let union_id = profile
        .get("unionId")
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
                "DingTalk profile did not include openId or unionId",
            )
        })?;
    let email = profile
        .get("email")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(|v| v.to_lowercase());
    let display_name = profile
        .get("nick")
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
