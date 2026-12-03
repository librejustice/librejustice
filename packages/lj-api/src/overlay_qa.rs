//! JSON bridge to the overlay's dated, citation-bearing answer interface.
use std::{process::Stdio, time::Duration};

use axum::Json;
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::{io::AsyncWriteExt, process::Command, sync::Semaphore};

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
    let output = child.wait_with_output().await.map_err(|_| failed())?;
    if !output.status.success() {
        return Err(failed());
    }
    let value: Value = serde_json::from_slice(&output.stdout).map_err(|_| failed())?;
    if value["disclaimer_included"] != true
        || !value["text"].is_string()
        || !value["refusal"].is_boolean()
        || !value["citations"].is_array()
    {
        return Err(failed());
    }
    Ok(Json(value))
}
