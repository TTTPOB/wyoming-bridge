use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use thiserror::Error;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::config::VoiceConfig;

#[derive(Debug, Clone)]
pub struct Event {
    pub event_type: String,
    pub data: Option<Value>,
    pub payload: Vec<u8>,
}

#[derive(Debug, Deserialize)]
struct Header {
    #[serde(rename = "type")]
    event_type: String,
    #[serde(default)]
    data: Option<Value>,
    #[serde(default)]
    data_length: Option<usize>,
    #[serde(default)]
    payload_length: Option<usize>,
}

#[derive(Debug, Serialize)]
struct OutHeader<'a> {
    #[serde(rename = "type")]
    event_type: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<&'a Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    data_length: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    payload_length: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioFormat {
    pub rate: u32,
    pub width: u16,
    pub channels: u16,
}

#[derive(Debug, Error)]
pub enum ProtocolError {
    #[error("connection closed")]
    Closed,
    #[error("invalid event header: {0}")]
    InvalidHeader(#[from] serde_json::Error),
    #[error("invalid event data: {0}")]
    InvalidData(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

impl Event {
    pub fn new(event_type: impl Into<String>) -> Self {
        Self {
            event_type: event_type.into(),
            data: None,
            payload: Vec::new(),
        }
    }

    pub fn with_data(event_type: impl Into<String>, data: Value) -> Self {
        Self {
            event_type: event_type.into(),
            data: Some(data),
            payload: Vec::new(),
        }
    }

    pub fn with_payload(event_type: impl Into<String>, data: Value, payload: Vec<u8>) -> Self {
        Self {
            event_type: event_type.into(),
            data: Some(data),
            payload,
        }
    }
}

pub async fn read_event<R>(reader: &mut R) -> Result<Event, ProtocolError>
where
    R: AsyncBufRead + Unpin,
{
    let mut line = String::new();
    let read = reader.read_line(&mut line).await?;
    if read == 0 {
        return Err(ProtocolError::Closed);
    }

    while line.ends_with('\n') || line.ends_with('\r') {
        line.pop();
    }

    let header: Header = serde_json::from_str(&line)?;
    let mut data_bytes = vec![0; header.data_length.unwrap_or(0)];
    if !data_bytes.is_empty() {
        reader.read_exact(&mut data_bytes).await?;
    }
    let mut payload = vec![0; header.payload_length.unwrap_or(0)];
    if !payload.is_empty() {
        reader.read_exact(&mut payload).await?;
    }

    let data = if !data_bytes.is_empty() {
        Some(serde_json::from_slice(&data_bytes)?)
    } else {
        header.data
    };

    Ok(Event {
        event_type: header.event_type,
        data,
        payload,
    })
}

pub async fn write_event<W>(writer: &mut W, event: &Event) -> Result<(), ProtocolError>
where
    W: AsyncWrite + Unpin,
{
    let data_bytes = match event.data.as_ref() {
        Some(data) => Some(serde_json::to_vec(data)?),
        None => None,
    };
    let header = OutHeader {
        event_type: &event.event_type,
        data: None,
        data_length: data_bytes.as_ref().map(Vec::len),
        payload_length: (!event.payload.is_empty()).then_some(event.payload.len()),
    };
    let header = serde_json::to_vec(&header)?;
    writer.write_all(&header).await?;
    writer.write_all(b"\n").await?;
    if let Some(data) = data_bytes {
        writer.write_all(&data).await?;
    }
    if !event.payload.is_empty() {
        writer.write_all(&event.payload).await?;
    }
    writer.flush().await?;
    Ok(())
}

pub fn info_event(service_name: &str, voices: &[VoiceConfig]) -> Event {
    let tts_voices: Vec<Value> = voices
        .iter()
        .map(|voice| {
            serde_json::json!({
                "name": voice.name,
                "attribution": {
                    "name": "SenseVoice HTTP API",
                    "url": "https://github.com"
                },
                "installed": true,
                "description": voice.description.as_deref().unwrap_or(&voice.name),
                "version": env!("CARGO_PKG_VERSION"),
                "languages": [voice.language.as_deref().unwrap_or("zh")],
                "speakers": [
                    {
                        "name": voice.sid.to_string()
                    }
                ]
            })
        })
        .collect();

    let mut data = Map::new();
    data.insert("name".to_string(), Value::String(service_name.to_string()));
    data.insert(
        "version".to_string(),
        Value::String(env!("CARGO_PKG_VERSION").to_string()),
    );
    data.insert(
        "asr".to_string(),
        serde_json::json!([
            {
                "name": "SenseVoice",
                "attribution": {
                    "name": "SenseVoice HTTP API",
                    "url": "https://github.com"
                },
                "installed": true,
                "description": "SenseVoice HTTP API speech-to-text",
                "version": env!("CARGO_PKG_VERSION"),
                "models": [
                    {
                        "name": "SenseVoice",
                        "attribution": {
                            "name": "SenseVoice HTTP API",
                            "url": "https://github.com"
                        },
                        "installed": true,
                        "description": "SenseVoice HTTP API speech-to-text",
                        "version": env!("CARGO_PKG_VERSION"),
                        "languages": ["zh", "en"]
                    }
                ],
                "supports_transcript_streaming": false
            }
        ]),
    );

    if !tts_voices.is_empty() {
        data.insert(
            "tts".to_string(),
            serde_json::json!([
                {
                    "name": "SenseVoice TTS",
                    "attribution": {
                        "name": "SenseVoice HTTP API",
                        "url": "https://github.com"
                    },
                    "installed": true,
                    "description": "SenseVoice HTTP API text-to-speech",
                    "version": env!("CARGO_PKG_VERSION"),
                    "voices": tts_voices,
                    "supports_synthesize_streaming": false
                }
            ]),
        );
    }

    Event::with_data("info", Value::Object(data))
}

pub fn error_event(message: impl fmt::Display) -> Event {
    Event::with_data("error", serde_json::json!({ "text": message.to_string() }))
}

pub fn transcript_event(text: String) -> Event {
    Event::with_data("transcript", serde_json::json!({ "text": text }))
}

pub fn audio_start_event(format: AudioFormat) -> Event {
    Event::with_data(
        "audio-start",
        serde_json::json!({
            "rate": format.rate,
            "width": format.width,
            "channels": format.channels
        }),
    )
}

pub fn audio_chunk_event(format: AudioFormat, payload: Vec<u8>) -> Event {
    Event::with_payload(
        "audio-chunk",
        serde_json::json!({
            "rate": format.rate,
            "width": format.width,
            "channels": format.channels
        }),
        payload,
    )
}

pub fn audio_stop_event() -> Event {
    Event::new("audio-stop")
}

pub fn parse_audio_format(event: &Event) -> Result<AudioFormat, ProtocolError> {
    let Some(data) = event.data.as_ref() else {
        return Err(ProtocolError::InvalidData(format!(
            "{} missing audio format data",
            event.event_type
        )));
    };
    let rate = required_u64(data, "rate")? as u32;
    let width = required_u64(data, "width")? as u16;
    let channels = required_u64(data, "channels")? as u16;
    Ok(AudioFormat {
        rate,
        width,
        channels,
    })
}

pub fn synthesize_text_and_voice(
    event: &Event,
) -> Result<(String, Option<String>, Option<String>), ProtocolError> {
    let Some(data) = event.data.as_ref() else {
        return Err(ProtocolError::InvalidData(
            "synthesize missing data".to_string(),
        ));
    };
    let text = data
        .get("text")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtocolError::InvalidData("synthesize missing text".to_string()))?
        .to_string();
    let voice = data
        .get("voice")
        .and_then(|voice| voice.get("name").or_else(|| voice.get("speaker")))
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let language = data
        .get("voice")
        .and_then(|voice| voice.get("language"))
        .and_then(|language| language.get("code").or_else(|| language.get("name")))
        .and_then(Value::as_str)
        .or_else(|| data.get("language").and_then(Value::as_str))
        .map(ToString::to_string);
    Ok((text, voice, language))
}

fn required_u64(data: &Value, key: &str) -> Result<u64, ProtocolError> {
    data.get(key)
        .and_then(Value::as_u64)
        .ok_or_else(|| ProtocolError::InvalidData(format!("audio format missing {key}")))
}

#[cfg(test)]
mod tests {
    use tokio::io::BufReader;

    use super::*;

    #[tokio::test]
    async fn round_trips_payload_event() {
        let mut bytes = Vec::new();
        let event = audio_chunk_event(
            AudioFormat {
                rate: 16_000,
                width: 2,
                channels: 1,
            },
            vec![1, 2, 3, 4],
        );
        write_event(&mut bytes, &event).await.unwrap();

        let mut reader = BufReader::new(bytes.as_slice());
        let parsed = read_event(&mut reader).await.unwrap();
        assert_eq!(parsed.event_type, "audio-chunk");
        assert_eq!(parsed.payload, vec![1, 2, 3, 4]);
        assert_eq!(parse_audio_format(&parsed).unwrap().rate, 16_000);
    }
}
