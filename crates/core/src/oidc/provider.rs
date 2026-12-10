//! Provider access: discovery, bounded JSON fetches and ID token validation.
use super::{
    claims::Claims,
    config::{Config, endpoint, issuers_match},
    error::{Error, deny, invalid, unavailable},
    types::{Discovery, Oidc},
};
use axum::http::StatusCode;
use jsonwebtoken::{Algorithm, DecodingKey, Validation, jwk::JwkSet};
use serde::de::DeserializeOwned;

pub(super) const SUPPORTED_ALGS: &[Algorithm] = &[
    Algorithm::RS256,
    Algorithm::RS384,
    Algorithm::RS512,
    Algorithm::ES256,
    Algorithm::ES384,
    Algorithm::EdDSA,
];

impl Oidc {
    pub(super) fn config(&self) -> Result<&Config, Error> {
        self.config
            .as_ref()
            .ok_or_else(|| deny(StatusCode::NOT_FOUND, "oidc_disabled"))
    }

    /// Fetches one bounded JSON document from the provider. Every failure is
    /// `oidc_provider_unavailable` for the client, but its real cause (stage,
    /// host, transport error or HTTP status and OAuth error code) goes to the
    /// server log: no URL query, code, token or secret is ever written there.
    pub(super) async fn json<T: DeserializeOwned>(
        &self,
        stage: &'static str,
        request: reqwest::RequestBuilder,
    ) -> Result<T, Error> {
        let fail = |cause: String| {
            crate::server_log::record_level(
                crate::server_log::Level::Warning,
                format!("OIDC {stage}: {cause}"),
            );
            unavailable()
        };
        let mut response = request.send().await.map_err(|e| fail(transport(&e)))?;
        let status = response.status();
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|e| fail(transport(&e)))? {
            if body.len() + chunk.len() > 262144 {
                return Err(fail("response larger than 256 KiB".into()));
            }
            body.extend_from_slice(&chunk);
        }
        if !status.is_success() {
            return Err(fail(format!(
                "{} answered HTTP {}{}",
                host(response.url()),
                status.as_u16(),
                oauth_error(&body)
            )));
        }
        serde_json::from_slice(&body)
            .map_err(|_| fail(format!("{} answered invalid JSON", host(response.url()))))
    }

    pub(super) async fn discover(&self) -> Result<Discovery, Error> {
        let c = self.config()?;
        let d: Discovery = self
            .json(
                "discovery",
                self.http.get(format!(
                    "{}/.well-known/openid-configuration",
                    c.issuer.trim_end_matches('/')
                )),
            )
            .await?;

        if !issuers_match(&d.issuer, &c.issuer) {
            return Err(refused(
                "the issuer in the discovery document differs from MEDIA_OIDC_ISSUER",
            ));
        }

        let has_supported_alg = d
            .id_token_signing_alg_values_supported
            .iter()
            .any(|a| SUPPORTED_ALGS.iter().any(|sa| format!("{sa:?}") == *a));
        if !has_supported_alg {
            return Err(refused("no supported ID token signing algorithm"));
        }

        let issuer_url = endpoint(&c.issuer)?;
        let mut check_endpoints = vec![&d.authorization_endpoint, &d.token_endpoint, &d.jwks_uri];
        if let Some(ref ese) = d.end_session_endpoint {
            check_endpoints.push(ese);
        }

        for raw in check_endpoints {
            let ep = endpoint(raw)?;
            // Endpoints must share origin or be a valid secure endpoint
            if ep.origin() != issuer_url.origin() {
                return Err(refused(
                    "an endpoint is not on the issuer's origin (scheme, host and port)",
                ));
            }
        }
        Ok(d)
    }

    pub(super) async fn claims(
        &self,
        d: &Discovery,
        token: &str,
        nonce: &str,
    ) -> Result<Claims, Error> {
        let c = self.config()?;
        let h = jsonwebtoken::decode_header(token).map_err(|_| invalid())?;

        // Strict rejection of alg "none" or unsupported algorithms
        if !SUPPORTED_ALGS.contains(&h.alg) {
            return Err(invalid());
        }

        let kid = h.kid.ok_or_else(invalid)?;
        // Fresh JWKS on each callback: rotation is immediate, no stale-key acceptance.
        let keys: JwkSet = self.json("jwks", self.http.get(&d.jwks_uri)).await?;
        let jwk = keys.find(&kid).ok_or_else(invalid)?;
        let key = DecodingKey::try_from(jwk).map_err(|_| invalid())?;
        let mut validation = Validation::new(h.alg);
        validation.set_issuer(&[&c.issuer, c.issuer.trim_end_matches('/')]);
        validation.set_audience(&[&c.client_id]);
        validation.set_required_spec_claims(&["exp", "iss", "aud", "sub", "iat"]);
        validation.leeway = 0;
        validation.validate_nbf = true;
        let claims = jsonwebtoken::decode::<Claims>(token, &key, &validation)
            .map_err(|_| invalid())?
            .claims;
        let now = jsonwebtoken::get_current_timestamp();
        if claims.nonce != nonce
            || claims.sub.is_empty()
            || claims.sub.len() > 255
            || claims.iat > now + 30
            || claims.exp <= now
            || claims.azp.as_ref().is_some_and(|v| v != &c.client_id)
            || (claims.aud.as_array().is_some_and(|a| a.len() > 1)
                && claims.azp.as_deref() != Some(&c.client_id))
        {
            return Err(invalid());
        }
        Ok(claims)
    }
}

/// A discovery document Aether will not trust, with the reason in the log.
fn refused(reason: &str) -> Error {
    crate::server_log::record_level(
        crate::server_log::Level::Warning,
        format!("OIDC discovery: {reason}"),
    );
    invalid()
}

/// Host (and port) of a provider URL: never its path or query.
fn host(url: &url::Url) -> String {
    match (url.host_str(), url.port()) {
        (Some(h), Some(p)) => format!("{h}:{p}"),
        (Some(h), None) => h.to_owned(),
        _ => "provider".to_owned(),
    }
}

/// Why the request never got an answer, without the URL reqwest would print.
fn transport(e: &reqwest::Error) -> String {
    let at = e.url().map(host).unwrap_or_else(|| "provider".into());
    let kind = if e.is_timeout() {
        "timed out"
    } else if e.is_connect() {
        "connection failed (DNS, refused, TLS or unreachable)"
    } else if e.is_body() || e.is_decode() {
        "interrupted response"
    } else {
        "request failed"
    };
    let mut cause = String::new();
    let mut source = std::error::Error::source(e);
    while let Some(inner) = source {
        cause = inner.to_string();
        source = inner.source();
    }
    let cause: String = cause.chars().take(160).collect();
    if cause.is_empty() {
        format!("{at}: {kind}")
    } else {
        format!("{at}: {kind}: {cause}")
    }
}

/// The OAuth `error` code of a refusal (`invalid_client`, `invalid_grant`…),
/// a fixed vocabulary of the specification: safe to log, unlike the rest.
fn oauth_error(body: &[u8]) -> String {
    serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v["error"].as_str().map(str::to_owned))
        .filter(|c| c.len() <= 64 && c.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
        .map(|c| format!(" ({c})"))
        .unwrap_or_default()
}
