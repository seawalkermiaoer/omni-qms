//! Enterprise SSO provider abstraction for DingTalk, Feishu/Lark and WeCom.

pub mod client;
pub mod dingtalk;
pub mod feishu;
pub mod wecom;

use serde_json::Value;
use uuid::Uuid;

use crate::error::{ApiError, ApiResult};
use crate::sso::client::SsoHttpClient;
use crate::sso::wecom::WeComTokenCache;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SsoProviderKind {
    DingTalk,
    Feishu,
    WeCom,
}

impl SsoProviderKind {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "DINGTALK" => Some(Self::DingTalk),
            "FEISHU" | "LARK" => Some(Self::Feishu),
            "WECOM" | "WEWORK" => Some(Self::WeCom),
            _ => None,
        }
    }

    pub fn as_db_str(self) -> &'static str {
        match self {
            Self::DingTalk => "DINGTALK",
            Self::Feishu => "FEISHU",
            Self::WeCom => "WECOM",
        }
    }

    pub fn as_path_slug(self) -> &'static str {
        match self {
            Self::DingTalk => "dingtalk",
            Self::Feishu => "feishu",
            Self::WeCom => "wecom",
        }
    }

    pub fn default_display_name(self) -> &'static str {
        match self {
            Self::DingTalk => "钉钉",
            Self::Feishu => "飞书",
            Self::WeCom => "企业微信",
        }
    }
}

/// Non-secret provider configuration resolved from PostgreSQL.
#[derive(Clone, Debug)]
pub struct SsoProviderConfig {
    pub tenant_id: Uuid,
    pub kind: SsoProviderKind,
    pub client_id: String,
    pub corp_id: Option<String>,
    pub agent_id: Option<String>,
    pub extra_config: Value,
}

impl SsoProviderConfig {
    pub fn extra_str(&self, key: &str) -> Option<&str> {
        self.extra_config
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|v| !v.is_empty())
    }
}

/// Verified external user identity returned by a provider adapter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SsoIdentity {
    pub external_subject: String,
    pub external_union_id: Option<String>,
    pub email: Option<String>,
    pub display_name: Option<String>,
}

/// Computes the canonical OAuth2 callback URL for a provider.
pub fn callback_url(public_base_url: &str, kind: SsoProviderKind) -> String {
    format!(
        "{}/api/v1/auth/sso/{}/callback",
        public_base_url.trim_end_matches('/'),
        kind.as_path_slug()
    )
}

pub fn build_authorize_url(
    config: &SsoProviderConfig,
    callback: &str,
    state: &str,
) -> ApiResult<String> {
    validate_provider_extra(config.kind, &config.extra_config)?;
    match config.kind {
        SsoProviderKind::DingTalk => dingtalk::authorize_url(config, callback, state),
        SsoProviderKind::Feishu => feishu::authorize_url(config, callback, state),
        SsoProviderKind::WeCom => wecom::authorize_url(config, callback, state),
    }
}

pub async fn exchange_code(
    http: &dyn SsoHttpClient,
    wecom_cache: &WeComTokenCache,
    config: &SsoProviderConfig,
    client_secret: &str,
    code: &str,
) -> ApiResult<SsoIdentity> {
    validate_provider_extra(config.kind, &config.extra_config)?;
    if code.trim().is_empty() {
        return Err(ApiError::bad_request(
            "SSO_CODE_MISSING",
            "authorization code is required",
        ));
    }
    match config.kind {
        SsoProviderKind::DingTalk => {
            dingtalk::exchange_code(http, config, client_secret, code).await
        }
        SsoProviderKind::Feishu => feishu::exchange_code(http, config, client_secret, code).await,
        SsoProviderKind::WeCom => {
            wecom::exchange_code(http, wecom_cache, config, client_secret, code).await
        }
    }
}

pub fn validate_provider_extra(kind: SsoProviderKind, extra: &Value) -> ApiResult<()> {
    if extra.is_null() {
        return Ok(());
    }
    let object = extra
        .as_object()
        .ok_or_else(|| ApiError::validation("extra_config must be an object"))?;
    for (key, value) in object {
        if kind != SsoProviderKind::Feishu
            || key != "api_base_url"
            || !matches!(
                value.as_str(),
                Some("https://open.feishu.cn" | "https://open.larksuite.com")
            )
        {
            return Err(ApiError::validation(
                "only official Feishu/Lark api_base_url values are supported",
            ));
        }
    }
    Ok(())
}

/// Sanitizes an optional post-login redirect path to prevent open redirects.
pub fn sanitize_redirect_path(raw: Option<&str>) -> String {
    match raw.map(str::trim) {
        Some(path) if path.starts_with('/') && !path.starts_with("//") && !path.contains('\\') => {
            path.to_string()
        }
        _ => "/".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_endpoints_cannot_redirect_secrets_to_arbitrary_hosts() {
        for base in [
            "http://127.0.0.1",
            "https://example.test",
            "https://open.feishu.cn.attacker.test",
            "https://open.feishu.cn/path",
        ] {
            assert!(validate_provider_extra(
                SsoProviderKind::Feishu,
                &serde_json::json!({"api_base_url": base})
            )
            .is_err());
        }
        assert!(validate_provider_extra(
            SsoProviderKind::Feishu,
            &serde_json::json!({"api_base_url":"https://open.larksuite.com"})
        )
        .is_ok());
        assert!(validate_provider_extra(
            SsoProviderKind::WeCom,
            &serde_json::json!({"api_base_url":"https://open.larksuite.com"})
        )
        .is_err());
    }

    #[test]
    fn wecom_cache_is_invalidated_by_secret_rotation_and_never_extends_expiry() {
        let cache = WeComTokenCache::default();
        cache.put(
            Uuid::nil(),
            "corp",
            "agent",
            "old-secret",
            "mock-token".into(),
            7200,
        );
        assert_eq!(
            cache.get(Uuid::nil(), "corp", "agent", "old-secret"),
            Some("mock-token".into())
        );
        assert_eq!(cache.get(Uuid::nil(), "corp", "agent", "new-secret"), None);
        cache.put(
            Uuid::nil(),
            "corp",
            "agent",
            "new-secret",
            "expiring-token".into(),
            30,
        );
        assert_eq!(cache.get(Uuid::nil(), "corp", "agent", "new-secret"), None);
    }

    #[test]
    fn provider_parsing_and_callback_url() {
        assert_eq!(
            SsoProviderKind::parse("dingtalk"),
            Some(SsoProviderKind::DingTalk)
        );
        assert_eq!(
            SsoProviderKind::parse("FEISHU"),
            Some(SsoProviderKind::Feishu)
        );
        assert_eq!(
            SsoProviderKind::parse("lark"),
            Some(SsoProviderKind::Feishu)
        );
        assert_eq!(
            SsoProviderKind::parse("wecom"),
            Some(SsoProviderKind::WeCom)
        );
        assert_eq!(SsoProviderKind::parse("okta"), None);
        assert_eq!(
            callback_url("https://qms.example.com/", SsoProviderKind::DingTalk),
            "https://qms.example.com/api/v1/auth/sso/dingtalk/callback"
        );
    }

    #[test]
    fn authorize_urls_for_all_three_providers() {
        let ding = SsoProviderConfig {
            tenant_id: Uuid::nil(),
            kind: SsoProviderKind::DingTalk,
            client_id: "ding-app".into(),
            corp_id: None,
            agent_id: None,
            extra_config: Value::Null,
        };
        let u = build_authorize_url(
            &ding,
            "https://qms.local/api/v1/auth/sso/dingtalk/callback",
            "st1",
        )
        .unwrap();
        assert!(u.starts_with("https://login.dingtalk.com/oauth2/auth?"));
        assert!(u.contains("client_id=ding-app"));
        assert!(u.contains("state=st1"));

        let feishu = SsoProviderConfig {
            tenant_id: Uuid::nil(),
            kind: SsoProviderKind::Feishu,
            client_id: "cli_123".into(),
            corp_id: None,
            agent_id: None,
            extra_config: Value::Null,
        };
        let u = build_authorize_url(
            &feishu,
            "https://qms.local/api/v1/auth/sso/feishu/callback",
            "st2",
        )
        .unwrap();
        assert!(u.starts_with("https://open.feishu.cn/open-apis/authen/v1/authorize?"));
        assert!(u.contains("app_id=cli_123"));

        let wecom = SsoProviderConfig {
            tenant_id: Uuid::nil(),
            kind: SsoProviderKind::WeCom,
            client_id: "ww_corp".into(),
            corp_id: Some("ww_corp".into()),
            agent_id: Some("1000002".into()),
            extra_config: Value::Null,
        };
        let u = build_authorize_url(
            &wecom,
            "https://qms.local/api/v1/auth/sso/wecom/callback",
            "st3",
        )
        .unwrap();
        assert!(u.starts_with("https://login.work.weixin.qq.com/wwlogin/sso/login?"));
        assert!(u.contains("appid=ww_corp"));
        assert!(u.contains("agentid=1000002"));
    }

    #[test]
    fn sanitize_redirect_rejects_external_urls() {
        assert_eq!(sanitize_redirect_path(Some("/events")), "/events");
        assert_eq!(sanitize_redirect_path(Some("//evil.com")), "/");
        assert_eq!(sanitize_redirect_path(Some("https://evil.com")), "/");
        assert_eq!(sanitize_redirect_path(None), "/");
    }
}
