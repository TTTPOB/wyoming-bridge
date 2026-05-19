use std::time::{Duration, Instant};

use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::multipart;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::time::sleep;

use crate::config::{HttpHeaderConfig, VoiceConfig};

#[derive(Clone)]
pub struct SenseVoiceClient {
    base_url: String,
    http: reqwest::Client,
    request_timeout: Duration,
    poll_interval: Duration,
}

#[derive(Debug, Error)]
pub enum SenseVoiceError {
    #[error("HTTP request failed: {0}")]
    Request(#[from] reqwest::Error),
    #[error("SenseVoice returned {status}: {message}")]
    Api {
        status: reqwest::StatusCode,
        message: String,
    },
    #[error("transcription failed: {0}")]
    JobFailed(String),
    #[error("transcription timed out after {0:?}")]
    Timeout(Duration),
    #[error("SenseVoice returned an invalid response: {0}")]
    InvalidResponse(String),
    #[error("invalid HTTP header {name}: {message}")]
    InvalidHeader { name: String, message: String },
}

#[derive(Debug, Deserialize)]
struct TranscribeAccepted {
    id: String,
}

#[derive(Debug, Deserialize)]
struct JobStatusResponse {
    status: String,
    text: Option<String>,
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct TtsVoicesResponse {
    pub default_sid: i32,
    pub voices: Vec<TtsVoiceResponse>,
}

#[derive(Debug, Deserialize)]
pub struct TtsVoiceResponse {
    pub sid: i32,
    pub name: String,
}

#[derive(Debug, Serialize)]
struct TtsRequest<'a> {
    text: &'a str,
    sid: i32,
    speed: f32,
    format: &'static str,
}

impl SenseVoiceClient {
    pub fn new(
        base_url: String,
        request_timeout: Duration,
        poll_interval: Duration,
        headers: &[HttpHeaderConfig],
    ) -> Result<Self, SenseVoiceError> {
        let http = reqwest::Client::builder()
            .default_headers(build_header_map(headers)?)
            .build()?;
        Ok(Self {
            base_url,
            http,
            request_timeout,
            poll_interval,
        })
    }

    pub async fn transcribe_wav(&self, wav: Vec<u8>) -> Result<String, SenseVoiceError> {
        let form = multipart::Form::new().text("stream", "false").part(
            "file",
            multipart::Part::bytes(wav)
                .file_name("audio.wav")
                .mime_str("audio/wav")?,
        );
        let response = self
            .http
            .post(format!("{}/v1/transcribe", self.base_url))
            .multipart(form)
            .timeout(self.request_timeout)
            .send()
            .await?;
        let accepted: TranscribeAccepted = parse_json_response(response).await?;
        self.poll_job(&accepted.id).await
    }

    pub async fn synthesize_wav(
        &self,
        text: &str,
        voice: &VoiceConfig,
    ) -> Result<Vec<u8>, SenseVoiceError> {
        let request = TtsRequest {
            text,
            sid: voice.sid,
            speed: voice.speed,
            format: "wav",
        };
        let response = self
            .http
            .post(format!("{}/v1/tts", self.base_url))
            .json(&request)
            .timeout(self.request_timeout)
            .send()
            .await?;
        if !response.status().is_success() {
            return Err(api_error(response).await);
        }
        Ok(response.bytes().await?.to_vec())
    }

    pub async fn tts_voices(&self) -> Result<TtsVoicesResponse, SenseVoiceError> {
        let response = self
            .http
            .get(format!("{}/v1/tts/voices", self.base_url))
            .timeout(self.request_timeout)
            .send()
            .await?;
        parse_json_response(response).await
    }

    async fn poll_job(&self, id: &str) -> Result<String, SenseVoiceError> {
        let deadline = Instant::now() + self.request_timeout;
        loop {
            let response = self
                .http
                .get(format!("{}/v1/jobs/{id}", self.base_url))
                .timeout(self.request_timeout)
                .send()
                .await?;
            let status: JobStatusResponse = parse_json_response(response).await?;
            match status.status.as_str() {
                "succeeded" => {
                    return status.text.ok_or_else(|| {
                        SenseVoiceError::InvalidResponse("succeeded job missing text".to_string())
                    });
                }
                "failed" => {
                    return Err(SenseVoiceError::JobFailed(
                        status.error.unwrap_or_else(|| "unknown error".to_string()),
                    ));
                }
                "queued" | "processing" => {}
                other => {
                    return Err(SenseVoiceError::InvalidResponse(format!(
                        "unknown job status: {other}"
                    )));
                }
            }
            if Instant::now() >= deadline {
                return Err(SenseVoiceError::Timeout(self.request_timeout));
            }
            sleep(self.poll_interval).await;
        }
    }
}

fn build_header_map(headers: &[HttpHeaderConfig]) -> Result<HeaderMap, SenseVoiceError> {
    let mut map = HeaderMap::new();
    for header in headers {
        let name = HeaderName::from_bytes(header.name.as_bytes()).map_err(|err| {
            SenseVoiceError::InvalidHeader {
                name: header.name.clone(),
                message: err.to_string(),
            }
        })?;
        let value =
            HeaderValue::from_str(&header.value).map_err(|err| SenseVoiceError::InvalidHeader {
                name: header.name.clone(),
                message: err.to_string(),
            })?;
        map.insert(name, value);
    }
    Ok(map)
}

async fn parse_json_response<T>(response: reqwest::Response) -> Result<T, SenseVoiceError>
where
    T: for<'de> Deserialize<'de>,
{
    if !response.status().is_success() {
        return Err(api_error(response).await);
    }
    Ok(response.json().await?)
}

async fn api_error(response: reqwest::Response) -> SenseVoiceError {
    let status = response.status();
    let message = response
        .text()
        .await
        .unwrap_or_else(|err| format!("failed to read error body: {err}"));
    SenseVoiceError::Api { status, message }
}
