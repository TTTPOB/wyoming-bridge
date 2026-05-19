use std::sync::Arc;

use thiserror::Error;
use tokio::{
    io::{BufReader, ReadHalf, WriteHalf},
    net::{TcpListener, TcpStream},
};
use tracing::{debug, error, info, warn};

use crate::{
    audio::{AudioError, append_audio_chunk, pcm_to_wav, wav_to_pcm},
    config::Config,
    sensevoice::{SenseVoiceClient, SenseVoiceError},
    wyoming::{
        self, AudioFormat, Event, ProtocolError, audio_chunk_event, audio_start_event,
        audio_stop_event, error_event, info_event, parse_audio_format, read_event,
        synthesize_text_and_voice, transcript_event, write_event,
    },
};

#[derive(Clone)]
pub struct AppState {
    config: Arc<Config>,
    sensevoice: SenseVoiceClient,
}

#[derive(Debug, Error)]
pub enum ServerError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Error)]
enum HandlerError {
    #[error(transparent)]
    Protocol(#[from] ProtocolError),
    #[error(transparent)]
    Audio(#[from] AudioError),
    #[error(transparent)]
    SenseVoice(#[from] SenseVoiceError),
    #[error("unexpected event {0}")]
    UnexpectedEvent(String),
    #[error("TTS is not configured")]
    TtsDisabled,
    #[error("unknown voice {0}")]
    UnknownVoice(String),
}

impl AppState {
    pub async fn new(config: Config) -> Result<Self, SenseVoiceError> {
        let sensevoice = SenseVoiceClient::new(
            config.sensevoice_base_url.clone(),
            config.request_timeout,
            config.poll_interval,
            &config.http_headers,
        )?;
        let config = if config.voices.is_empty() {
            match sensevoice.tts_voices().await {
                Ok(tts_voices) => {
                    let default_voice = tts_voices
                        .voices
                        .iter()
                        .find(|voice| voice.sid == tts_voices.default_sid)
                        .map(|voice| voice.name.clone());
                    let voices = tts_voices
                        .voices
                        .into_iter()
                        .map(|voice| crate::config::VoiceConfig {
                            name: voice.name.clone(),
                            language: voice_language(&voice.name),
                            sid: voice.sid,
                            speed: 1.0,
                            description: Some(voice.name),
                        })
                        .collect();
                    config.with_discovered_voices(voices, default_voice)
                }
                Err(err) => {
                    warn!(error = %err, "failed to discover TTS voices; TTS will be disabled");
                    config
                }
            }
        } else {
            config
        };
        Ok(Self {
            config: Arc::new(config),
            sensevoice,
        })
    }
}

fn voice_language(name: &str) -> Option<String> {
    let prefix = name.split_once('_')?.0;
    match prefix.chars().next()? {
        'z' => Some("zh".to_string()),
        'a' | 'b' => Some("en".to_string()),
        language => Some(language.to_string()),
    }
}

pub async fn serve(state: AppState) -> Result<(), ServerError> {
    let listener = TcpListener::bind(state.config.listen).await?;
    info!(addr = %state.config.listen, "Wyoming bridge listening");

    loop {
        let (stream, peer) = listener.accept().await?;
        let state = state.clone();
        tokio::spawn(async move {
            debug!(%peer, "client connected");
            if let Err(err) = handle_connection(stream, state).await {
                debug!(%peer, error = %err, "client disconnected");
            }
        });
    }
}

async fn handle_connection(stream: TcpStream, state: AppState) -> Result<(), HandlerError> {
    let (read, mut write) = tokio::io::split(stream);
    let mut reader = BufReader::new(read);

    loop {
        let event = match read_event(&mut reader).await {
            Ok(event) => event,
            Err(ProtocolError::Closed) => return Ok(()),
            Err(err) => return Err(err.into()),
        };

        let result = match event.event_type.as_str() {
            "describe" => write_event(
                &mut write,
                &info_event(&state.config.service_name, &state.config.voices),
            )
            .await
            .map_err(HandlerError::from),
            "transcribe" => handle_transcribe(&mut reader, &mut write, &state).await,
            "synthesize" => handle_synthesize(event, &mut write, &state).await,
            other => Err(HandlerError::UnexpectedEvent(other.to_string())),
        };

        if let Err(err) = result {
            warn!(error = %err, "request failed");
            write_event(&mut write, &error_event(err)).await?;
        }
    }
}

async fn handle_transcribe(
    reader: &mut BufReader<ReadHalf<TcpStream>>,
    write: &mut WriteHalf<TcpStream>,
    state: &AppState,
) -> Result<(), HandlerError> {
    let start = read_event(reader).await?;
    if start.event_type != "audio-start" {
        return Err(HandlerError::UnexpectedEvent(start.event_type));
    }
    let format = parse_audio_format(&start)?;
    if format.width != 2 {
        return Err(AudioError::UnsupportedWidth(format.width).into());
    }

    let mut pcm = Vec::new();
    loop {
        let event = read_event(reader).await?;
        match event.event_type.as_str() {
            "audio-chunk" => {
                let chunk_format = parse_audio_format(&event).unwrap_or(format);
                append_audio_chunk(
                    &mut pcm,
                    chunk_format,
                    format,
                    &event.payload,
                    state.config.max_audio_bytes,
                )?;
            }
            "audio-stop" => break,
            other => return Err(HandlerError::UnexpectedEvent(other.to_string())),
        }
    }

    let wav = pcm_to_wav(&pcm, format, state.config.max_audio_seconds)?;
    let text = state.sensevoice.transcribe_wav(wav).await?;
    write_event(write, &transcript_event(text)).await?;
    Ok(())
}

async fn handle_synthesize(
    event: Event,
    write: &mut WriteHalf<TcpStream>,
    state: &AppState,
) -> Result<(), HandlerError> {
    if !state.config.tts_enabled() {
        return Err(HandlerError::TtsDisabled);
    }
    let (text, requested_voice, requested_language) = synthesize_text_and_voice(&event)?;
    let voice = state
        .config
        .voice_by_request(requested_voice.as_deref(), requested_language.as_deref())
        .ok_or_else(|| {
            HandlerError::UnknownVoice(
                requested_voice.unwrap_or_else(|| "<default voice missing>".to_string()),
            )
        })?;
    let wav = state.sensevoice.synthesize_wav(&text, voice).await?;
    let (format, pcm) = wav_to_pcm(&wav)?;
    write_audio(write, format, &pcm, state.config.tts_chunk_samples).await?;
    Ok(())
}

async fn write_audio(
    write: &mut WriteHalf<TcpStream>,
    format: AudioFormat,
    pcm: &[u8],
    chunk_samples: usize,
) -> Result<(), ProtocolError> {
    write_event(write, &audio_start_event(format)).await?;
    let chunk_bytes = chunk_samples * format.channels as usize * format.width as usize;
    for chunk in pcm.chunks(chunk_bytes.max(1)) {
        write_event(write, &audio_chunk_event(format, chunk.to_vec())).await?;
    }
    write_event(write, &audio_stop_event()).await?;
    Ok(())
}

#[allow(dead_code)]
fn _assert_wyoming_module_used(_: &wyoming::Event) {}
