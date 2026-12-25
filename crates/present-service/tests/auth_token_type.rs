mod common;
use common::keys;
use present_service::auth::{AccountsTokenVerifier, TokenVerifier};
use serde_json::json;

#[tokio::test]
async fn present_verifier_accepts_access_token_and_rejects_same_audience_id_token() {
    let keys = keys();
    let jwks = keys.jwks.clone();
    let router = axum::Router::new().route("/.well-known/jwks.json", axum::routing::get(move || {
        let jwks = jwks.clone(); async move { axum::Json(jwks) }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let issuer = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let client = silicon_accounts_client::AccountsClient::builder().base_url(&issuer)
        .allow_insecure_http(true).build().unwrap();
    let verifier = AccountsTokenVerifier::new(client, "present", &issuer);
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let mut header = jsonwebtoken::Header::new(jsonwebtoken::Algorithm::EdDSA);
    header.kid = Some("test-key".into());
    let mut claims = json!({"iss":issuer,"sub":uuid::Uuid::nil().to_string(),"aud":"present","exp":now+600,"iat":now});
    let id_token = jsonwebtoken::encode(&header, &claims, &keys.encoding).unwrap();
    claims["nbf"] = json!(now); claims["jti"] = json!("test-token");
    claims["mid"] = json!("present:test"); claims["fid"] = json!(uuid::Uuid::nil().to_string());
    let access_token = jsonwebtoken::encode(&header, &claims, &keys.encoding).unwrap();
    assert!(verifier.verify(&access_token).await.is_ok());
    assert!(verifier.verify(&id_token).await.is_err());
    task.abort();
}
