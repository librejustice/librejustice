//! JSON bridge to the overlay's dated, citation-bearing answer interface.
use std::{process::Stdio, time::Duration};

use axum::Json;
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::Semaphore,
};

use crate::error::ApiError;

static CAPACITY: Semaphore = Semaphore::const_new(4);

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Question {
    question: String,
    jurisdiction: Option<String>,
    as_of: Option<String>,
}

impl Question {
    fn validate(&self) -> Result<(), ApiError> {
        if self.question.trim().is_empty() || self.question.len() > 16384 {
            return Err(ApiError::BadRequest("invalid question".into()));
        }
        if !matches!(
            self.jurisdiction.as_deref(),
            None | Some(
                "br.federal" | "br.sp.estadual" | "br.sp.municipal.sao_paulo" | "br.federal.cvm"
            )
        ) {
            return Err(ApiError::BadRequest("unknown jurisdiction".into()));
        }
        if let Some(raw) = &self.as_of {
            if !NaiveDate::parse_from_str(raw, "%Y-%m-%d").is_ok_and(|day| {
                day.to_string() == *raw && raw.len() == 10 && !raw.starts_with("0000")
            }) {
                return Err(ApiError::BadRequest("invalid as_of date".into()));
            }
        }
        Ok(())
    }
}

pub(crate) async fn answer(Json(request): Json<Question>) -> Result<Json<Value>, ApiError> {
    request.validate()?;
    let _permit = CAPACITY
        .try_acquire()
        .map_err(|_| ApiError::TooManyRequests)?;
    let input = serde_json::to_vec(&request).map_err(|e| ApiError::Internal(e.to_string()))?;
    tokio::time::timeout(Duration::from_secs(30), ask_loader(input))
        .await
        .map_err(|_| ApiError::Unavailable("overlay answer timed out".into()))?
}

async fn ask_loader(input: Vec<u8>) -> Result<Json<Value>, ApiError> {
    let mut child = Command::new("python3")
        .args(["-m", "overlay.loader"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| ApiError::Unavailable("overlay loader unavailable".into()))?;
    let mut stdin = child.stdin.take().expect("piped stdin");
    let failed = || ApiError::BadGateway("overlay loader failed".into());
    stdin.write_all(&input).await.map_err(|_| failed())?;
    drop(stdin);
    const MAX_REPLY: u64 = 4 * 1024 * 1024;
    let mut output = Vec::new();
    let size = child
        .stdout
        .take()
        .expect("piped stdout")
        .take(MAX_REPLY + 1)
        .read_to_end(&mut output)
        .await
        .map_err(|_| failed())?;
    if size as u64 > MAX_REPLY || !child.wait().await.map_err(|_| failed())?.success() {
        return Err(failed());
    }
    let value: Value = serde_json::from_slice(&output).map_err(|_| failed())?;
    if value["disclaimer_included"] != true
        || !matches!(value["lang"].as_str(), Some("pt" | "pt-BR"))
        || value["text"].as_str().is_none_or(|s| s.trim().is_empty())
        || !value["quotes"].is_array()
        || !value["citation_details"].is_array()
        || !value["refusal"].is_boolean()
        || !value["citations"].is_array()
    {
        return Err(failed());
    }
    Ok(Json(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn rejects_invalid_requests_before_starting_the_loader() {
        for payload in [
            serde_json::json!({"question":" "}),
            serde_json::json!({"question":"Q", "as_of":"2023-02-29"}),
            serde_json::json!({"question":"Q", "as_of":"2024-2-9"}),
            serde_json::json!({"question":"Q", "jurisdiction":"br.rj.estadual"}),
        ] {
            let request = serde_json::from_value(payload).unwrap();
            assert!(matches!(
                answer(Json(request)).await,
                Err(ApiError::BadRequest(_))
            ));
        }
    }

    #[tokio::test]
    #[ignore = "requires the separately installed overlay.loader Python module"]
    async fn real_loader_returns_portuguese_refusal() {
        use axum::{
            body::{to_bytes, Body},
            http::{Request, StatusCode},
        };
        use tower::ServiceExt;
        let settings = crate::config::Settings::from_env().unwrap();
        let pool = lj_pg::db::build_pool("postgresql://localhost/test", 1).unwrap();
        let state = crate::state::AppState::build(std::sync::Arc::new(settings), pool);
        let router = crate::routes::build_router(state, false);
        let request = Request::post("/api/overlay/answer")
            .header("content-type", "application/json")
            .body(Body::from(
                serde_json::json!({
                    "question": "Devo processar meu vizinho hoje?", "as_of": "2024-02-29"
                })
                .to_string(),
            ))
            .unwrap();
        let response = router.oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 16384).await.unwrap();
        let reply: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(reply["lang"], "pt-BR");
        assert_eq!(reply["refusal"], true);
    }
}
