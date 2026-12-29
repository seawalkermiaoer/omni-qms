//! WeCom (Enterprise WeChat) CorpApp SSO adapter with in-memory access_token cache.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use url::Url;
use uuid::Uuid;

use crate::error::{ApiError, ApiResult};
use crate::sso::client::SsoHttpClient;
use crate::sso::{SsoIdentity, SsoProviderConfig};

const DEFAULT_AUTH_BASE: &str = "https://login.work.weixin.qq.com";
const DEFAULT_API_BASE: &str = "https://qyapi.weixin.qq.com";

type TokenCacheKey = (Uuid, String, String, String);
type CachedToken = (String, Instant);

#[derive(Default)]
pub struct WeComTokenCache {
    entries: Mutex<HashMap<TokenCacheKey, CachedToken>>,
}

impl WeComTokenCache {
    pub fn get(
        &self,
        tenant_id: Uuid,
        corp_id: &str,
        agent_id: &str,
        secret: &str,
    ) -> Option<String> {
        let guard = self.entries.lock().ok()?;
        let (token, expires_at) = guard.get(&(
            tenant_id,
            corp_id.to_string(),
            agent_id.to_string(),
            crate::auth::hash_token(secret),
        ))?;
        if *expires_at > Instant::now() {
            Some(token.clone())
        } else {
            None
        }
    }

    pub fn put(
        &self,
        tenant_id: Uuid,
        corp_id: &str,
        agent_id: &str,
        secret: &str,
        token: String,
        ttl_secs: u64,
    ) {
        if let Ok(mut guard) = self.entries.lock() {
            // Refresh 120 seconds ahead of expiry so in-flight requests do not race.
            let safe_ttl = ttl_secs.saturating_sub(120);
            guard.insert(
                (
                    tenant_id,
                    corp_id.to_string(),
                    agent_id.to_string(),
                    crate::auth::hash_token(secret),
                ),
                (token, Instant::now() + Duration::from_secs(safe_ttl)),
            );
        }
    }
}

pub fn authorize_url(
    config: &SsoProviderConfig,
    callback_url: &str,
    state: &str,
) -> ApiResult<String> {
    let corp_id = config
        .corp_id
        .as_deref()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or(&config.client_id);
    let agent_id = config
        .agent_id
        .as_deref()
        .filter(|v| !v.trim().is_empty())
        .ok_or_else(|| {
            ApiError::unprocessable("SSO_CONFIG_INCOMPLETE", "WeCom SSO requires agent_id")
        })?;
    let base = config
        .extra_str("auth_base_url")
        .unwrap_or(DEFAULT_AUTH_BASE)
        .trim_end_matches('/');
    let mut url = Url::parse(&format!("{base}/wwlogin/sso/login"))
        .map_err(|_| ApiError::internal("invalid WeCom auth_base_url"))?;
    url.query_pairs_mut()
        .append_pair("login_type", "CorpApp")
        .append_pair("appid", corp_id)
        .append_pair("agentid", agent_id)
        .append_pair("redirect_uri", callback_url)
        .append_pair("state", state);
    Ok(url.to_string())
}

pub async fn exchange_code(
    http: &dyn SsoHttpClient,
    cache: &WeComTokenCache,
    config: &SsoProviderConfig,
    client_secret: &str,
    code: &str,
) -> ApiResult<SsoIdentity> {
    let corp_id = config
        .corp_id
        .as_deref()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or(&config.client_id);
    let agent_id = config.agent_id.as_deref().unwrap_or_default();
    let api_base = config
        .extra_str("api_base_url")
        .unwrap_or(DEFAULT_API_BASE)
        .trim_end_matches('/');

    let access_token = match cache.get(config.tenant_id, corp_id, agent_id, client_secret) {
        Some(token) => token,
        None => {
            let mut token_url = Url::parse(&format!("{api_base}/cgi-bin/gettoken"))
                .map_err(|_| ApiError::internal("invalid WeCom api_base_url"))?;
            token_url
                .query_pairs_mut()
                .append_pair("corpid", corp_id)
                .append_pair("corpsecret", client_secret);
            let resp = http.get(token_url.as_str(), &[]).await?;
            if resp.status >= 400 {
                return Err(ApiError::new(
                    StatusCode::BAD_GATEWAY,
                    "SSO_TOKEN_EXCHANGE_FAILED",
                    "WeCom gettoken failed",
                ));
            }
            let body = resp.json()?;
            if body.get("errcode").and_then(|v| v.as_i64()).unwrap_or(0) != 0 {
                return Err(ApiError::new(
                    StatusCode::BAD_GATEWAY,
                    "SSO_TOKEN_EXCHANGE_FAILED",
                    "WeCom rejected corp credentials",
                ));
            }
            let token = body
                .get("access_token")
                .and_then(|v| v.as_str())
                .filter(|v| !v.is_empty())
                .ok_or_else(|| {
                    ApiError::new(
                        StatusCode::BAD_GATEWAY,
                        "SSO_TOKEN_EXCHANGE_FAILED",
                        "WeCom gettoken missing access_token",
                    )
                })?
                .to_string();
            let expires_in = body
                .get("expires_in")
                .and_then(|v| v.as_u64())
                .unwrap_or(7200);
            cache.put(
                config.tenant_id,
                corp_id,
                agent_id,
                client_secret,
                token.clone(),
                expires_in,
            );
            token
        }
    };

    // Resolve code -> userid
    let mut info_url = Url::parse(&format!("{api_base}/cgi-bin/auth/getuserinfo"))
        .map_err(|_| ApiError::internal("invalid WeCom api_base_url"))?;
    info_url
        .query_pairs_mut()
        .append_pair("access_token", &access_token)
        .append_pair("code", code);
    let info_resp = http.get(info_url.as_str(), &[]).await?;
    if info_resp.status >= 400 {
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "SSO_PROFILE_FETCH_FAILED",
            "WeCom getuserinfo failed",
        ));
    }
    let info_json = info_resp.json()?;
    if info_json
        .get("errcode")
        .and_then(|v| v.as_i64())
        .unwrap_or(0)
        != 0
    {
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "SSO_PROFILE_FETCH_FAILED",
            "WeCom rejected authorization code",
        ));
    }
    let userid = info_json
        .get("userid")
        .or_else(|| info_json.get("UserId"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::BAD_GATEWAY,
                "SSO_IDENTITY_INCOMPLETE",
                "WeCom getuserinfo did not return a corporate userid",
            )
        })?
        .to_string();

    // Optional detail lookup for email & name; fail-soft if user/get omits email.
    let mut detail_url = Url::parse(&format!("{api_base}/cgi-bin/user/get"))
        .map_err(|_| ApiError::internal("invalid WeCom api_base_url"))?;
    detail_url
        .query_pairs_mut()
        .append_pair("access_token", &access_token)
        .append_pair("userid", &userid);
    let (email, display_name) = match http.get(detail_url.as_str(), &[]).await {
        Ok(resp) if resp.status < 400 => match resp.json() {
            Ok(detail) if detail.get("errcode").and_then(|v| v.as_i64()).unwrap_or(0) == 0 => {
                let email = detail
                    .get("biz_mail")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(|v| v.to_lowercase());
                let name = detail
                    .get("name")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(str::to_string);
                (email, name)
            }
            _ => (None, None),
        },
        _ => (None, None),
    };

    Ok(SsoIdentity {
        external_subject: userid,
        external_union_id: None,
        email,
        display_name,
    })
}
