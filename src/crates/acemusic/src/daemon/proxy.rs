//! `--proxy`: serve the page from this program and pass every API call to another service.
use super::{
    api::{Reply, session_path},
    web_files::static_file,
};
use anyhow::Result;
use axum::{Router, body::to_bytes, extract::Request, response::Response};
use serde_json::json;
use std::time::Duration;

pub fn proxy(listener: std::net::TcpListener, upstream: u16) -> Result<i32> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let router = Router::new()
                .fallback(move |request: Request| proxy_request(upstream, request))
                .layer(axum::middleware::map_response(super::guard::secure_headers));
            axum::serve(tokio::net::TcpListener::from_std(listener)?, router)
                .with_graceful_shutdown(async {
                    let _ = tokio::signal::ctrl_c().await;
                })
                .await?;
            Ok(0)
        })
}

async fn proxy_request(upstream: u16, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    if let Some(refused) = super::guard::check(&parts) {
        return refused;
    }
    if let Some(refused) = super::guard::authenticate(&parts) {
        return refused;
    }
    let path = parts.uri.path();
    if parts.method == "GET"
        && let Some((media, bytes)) = static_file(path)
    {
        return Reply {
            status: 200,
            media: media.into(),
            body: bytes.to_vec(),
            file: None,
            remove: false,
            download: None,
        }
        .response()
        .await;
    }
    // The tunnel forwards only these routes; settings and library routes stay local.
    if !matches!(path, "/api/info" | "/api/sessions" | "/api/export/formats")
        && session_path(path).is_none()
    {
        return Reply::http_error(404).response().await;
    }
    if parts
        .headers
        .get("Content-Length")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
        .is_some_and(|length| length > 2_000_000)
    {
        return Reply::http_error(413).response().await;
    }
    let bytes = match to_bytes(body, 2_000_000).await {
        Ok(bytes) => bytes,
        Err(_) => return Reply::http_error(413).response().await,
    };
    let forwarded = tokio::task::spawn_blocking(move || -> Result<Reply> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(30)))
            .build()
            .into();
        let url = format!("http://127.0.0.1:{upstream}{}", parts.uri);
        let authorization = super::guard::bearer();
        let mut response = if parts.method == "GET" {
            let mut request = agent.get(url).header("Content-Type", "application/json");
            if let Some(value) = &authorization {
                request = request.header("Authorization", value);
            }
            request.call()?
        } else {
            let mut request = agent.post(url).header("Content-Type", "application/json");
            if let Some(value) = &authorization {
                request = request.header("Authorization", value);
            }
            request.send(bytes.as_ref())?
        };
        Ok(Reply {
            status: response.status().as_u16(),
            media: response
                .headers()
                .get("Content-Type")
                .and_then(|value| value.to_str().ok())
                .unwrap_or("application/octet-stream")
                .into(),
            body: response
                .body_mut()
                .with_config()
                .limit(u64::MAX)
                .read_to_vec()?,
            file: None,
            remove: false,
            download: None,
        })
    })
    .await;
    match forwarded {
        Ok(Ok(reply)) => reply.response().await,
        _ => {
            let mut reply = Reply::json(json!({"error": "The upstream service is unreachable"}))
                .expect("static JSON response");
            reply.status = 502;
            reply.response().await
        }
    }
}
