use std::{
    collections::{BTreeMap, HashSet},
    fs,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::PathBuf,
    time::Duration,
};

use clap::Parser;
use serde::Deserialize;
use thiserror::Error;

#[derive(Debug, Parser)]
#[command(
    version,
    about = "Home Assistant Wyoming bridge for SenseVoice HTTP API"
)]
pub struct Args {
    #[arg(long, env = "WYOMING_BRIDGE_CONFIG")]
    pub config: Option<PathBuf>,

    #[arg(long, env = "WYOMING_BRIDGE_LISTEN")]
    pub listen: Option<SocketAddr>,

    #[arg(long, env = "SENSEVOICE_BASE_URL")]
    pub sensevoice_base_url: Option<String>,

    #[arg(long, env = "WYOMING_BRIDGE_ADVERTISE_MDNS")]
    pub advertise_mdns: Option<bool>,

    #[arg(long, env = "WYOMING_BRIDGE_SERVICE_NAME")]
    pub service_name: Option<String>,

    #[arg(long, env = "WYOMING_BRIDGE_DEFAULT_VOICE")]
    pub default_voice: Option<String>,

    #[arg(
        long = "http-header",
        env = "SENSEVOICE_HTTP_HEADERS",
        value_delimiter = ';'
    )]
    pub http_headers: Vec<String>,

    #[arg(
        long = "tts-voice",
        env = "WYOMING_BRIDGE_TTS_VOICES",
        value_delimiter = ';'
    )]
    pub tts_voices: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub listen: SocketAddr,
    pub sensevoice_base_url: String,
    pub service_name: String,
    pub advertise_mdns: bool,
    pub mdns_ip: IpAddr,
    pub mdns_hostname: String,
    pub request_timeout: Duration,
    pub poll_interval: Duration,
    pub max_audio_bytes: usize,
    pub max_audio_seconds: f32,
    pub tts_chunk_samples: usize,
    pub http_headers: Vec<HttpHeaderConfig>,
    pub default_voice: Option<String>,
    pub voices: Vec<VoiceConfig>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct HttpHeaderConfig {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct VoiceConfig {
    pub name: String,
    #[serde(default)]
    pub language: Option<String>,
    pub sid: i32,
    #[serde(default = "default_tts_speed")]
    pub speed: f32,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
#[serde(default)]
struct FileConfig {
    listen: Option<SocketAddr>,
    sensevoice_base_url: Option<String>,
    service_name: Option<String>,
    advertise_mdns: Option<bool>,
    mdns_ip: Option<IpAddr>,
    mdns_hostname: Option<String>,
    request_timeout_secs: Option<u64>,
    poll_interval_ms: Option<u64>,
    max_audio_bytes: Option<usize>,
    max_audio_seconds: Option<f32>,
    tts_chunk_samples: Option<usize>,
    http_headers: BTreeMap<String, String>,
    tts: TtsConfig,
}

#[derive(Debug, Deserialize, Default)]
#[serde(default)]
struct TtsConfig {
    default_voice: Option<String>,
    voices: Vec<VoiceConfig>,
}

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("failed to read config file {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("failed to parse config file {path}: {source}")]
    Parse {
        path: PathBuf,
        source: toml::de::Error,
    },
    #[error("invalid config: {0}")]
    Invalid(String),
}

impl Config {
    pub fn load(args: Args) -> Result<Self, ConfigError> {
        let file = match args.config.as_ref() {
            Some(path) => {
                let raw = fs::read_to_string(path).map_err(|source| ConfigError::Read {
                    path: path.clone(),
                    source,
                })?;
                toml::from_str::<FileConfig>(&raw).map_err(|source| ConfigError::Parse {
                    path: path.clone(),
                    source,
                })?
            }
            None => FileConfig::default(),
        };

        let listen = args
            .listen
            .or(file.listen)
            .unwrap_or_else(|| SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 10_300));
        let sensevoice_base_url = trim_base_url(
            args.sensevoice_base_url
                .or(file.sensevoice_base_url)
                .unwrap_or_else(|| "http://127.0.0.1:3000".to_string()),
        );
        let service_name = args
            .service_name
            .or(file.service_name)
            .unwrap_or_else(|| "SenseVoice Wyoming".to_string());
        let advertise_mdns = args.advertise_mdns.or(file.advertise_mdns).unwrap_or(false);
        let mdns_ip = file
            .mdns_ip
            .unwrap_or_else(|| IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)));
        let mdns_hostname = file
            .mdns_hostname
            .unwrap_or_else(|| "sensevoice-wyoming.local.".to_string());
        let request_timeout = Duration::from_secs(file.request_timeout_secs.unwrap_or(120));
        let poll_interval = Duration::from_millis(file.poll_interval_ms.unwrap_or(250));
        let max_audio_bytes = file.max_audio_bytes.unwrap_or(50 * 1024 * 1024);
        let max_audio_seconds = file.max_audio_seconds.unwrap_or(120.0);
        let tts_chunk_samples = file.tts_chunk_samples.unwrap_or(16_000);
        let http_headers = build_http_headers(file.http_headers, args.http_headers)?;
        let default_voice = args.default_voice.or(file.tts.default_voice);
        let mut voices = file.tts.voices;
        voices.extend(parse_raw_voices(args.tts_voices)?);

        validate_voices(&voices, default_voice.as_deref())?;
        if tts_chunk_samples == 0 {
            return Err(ConfigError::Invalid(
                "tts_chunk_samples must be greater than zero".to_string(),
            ));
        }

        Ok(Self {
            listen,
            sensevoice_base_url,
            service_name,
            advertise_mdns,
            mdns_ip,
            mdns_hostname,
            request_timeout,
            poll_interval,
            max_audio_bytes,
            max_audio_seconds,
            tts_chunk_samples,
            http_headers,
            default_voice,
            voices,
        })
    }

    pub fn voice_by_name(&self, name: Option<&str>) -> Option<&VoiceConfig> {
        let selected = name.or(self.default_voice.as_deref())?;
        self.voices.iter().find(|voice| voice.name == selected)
    }

    pub fn voice_by_request(
        &self,
        name: Option<&str>,
        language: Option<&str>,
    ) -> Option<&VoiceConfig> {
        if let Some(voice) = self.voice_by_name(name) {
            return Some(voice);
        }
        if let Some(language) = language {
            if let Some(voice) = self
                .voices
                .iter()
                .find(|voice| voice.language.as_deref() == Some(language))
            {
                return Some(voice);
            }
        }
        self.voice_by_name(None)
    }

    pub fn tts_enabled(&self) -> bool {
        !self.voices.is_empty()
    }

    pub fn with_discovered_voices(
        mut self,
        voices: Vec<VoiceConfig>,
        default_voice: Option<String>,
    ) -> Self {
        if self.voices.is_empty() {
            self.voices = voices;
        }
        if self.default_voice.is_none() {
            self.default_voice = default_voice;
        }
        self
    }
}

fn trim_base_url(mut url: String) -> String {
    while url.ends_with('/') {
        url.pop();
    }
    url
}

fn validate_voices(voices: &[VoiceConfig], default_voice: Option<&str>) -> Result<(), ConfigError> {
    let mut names = HashSet::new();
    for voice in voices {
        if voice.name.trim().is_empty() {
            return Err(ConfigError::Invalid(
                "voice name must not be empty".to_string(),
            ));
        }
        if !names.insert(voice.name.as_str()) {
            return Err(ConfigError::Invalid(format!(
                "duplicate voice name: {}",
                voice.name
            )));
        }
        if voice.sid < 0 {
            return Err(ConfigError::Invalid(format!(
                "voice {} sid must be non-negative",
                voice.name
            )));
        }
        if !(0.5..=2.0).contains(&voice.speed) {
            return Err(ConfigError::Invalid(format!(
                "voice {} speed must be between 0.5 and 2.0",
                voice.name
            )));
        }
    }

    if let Some(default_voice) = default_voice {
        if !names.contains(default_voice) {
            return Err(ConfigError::Invalid(format!(
                "default_voice {default_voice} is not in tts.voices"
            )));
        }
    }

    Ok(())
}

fn build_http_headers(
    mut headers: BTreeMap<String, String>,
    raw_headers: Vec<String>,
) -> Result<Vec<HttpHeaderConfig>, ConfigError> {
    for raw_header in raw_headers {
        let (name, value) = parse_raw_header(&raw_header)?;
        headers.insert(name, value);
    }

    headers
        .into_iter()
        .map(|(name, value)| {
            let name = name.trim().to_string();
            if name.is_empty() {
                return Err(ConfigError::Invalid(
                    "http_headers contains an empty header name".to_string(),
                ));
            }
            if value.is_empty() {
                return Err(ConfigError::Invalid(format!(
                    "http_headers.{name} must not be empty"
                )));
            }
            Ok(HttpHeaderConfig { name, value })
        })
        .collect()
}

fn parse_raw_header(raw: &str) -> Result<(String, String), ConfigError> {
    let Some((name, value)) = raw.split_once(':') else {
        return Err(ConfigError::Invalid(format!(
            "invalid http header {raw:?}; expected 'Name: value'"
        )));
    };
    Ok((name.trim().to_string(), value.trim().to_string()))
}

fn parse_raw_voices(raw_voices: Vec<String>) -> Result<Vec<VoiceConfig>, ConfigError> {
    raw_voices
        .into_iter()
        .map(|raw| {
            let parts = raw.splitn(5, ':').map(str::trim).collect::<Vec<_>>();
            if parts.len() < 3 {
                return Err(ConfigError::Invalid(format!(
                    "invalid TTS voice {raw:?}; expected 'name:language:sid[:speed[:description]]'"
                )));
            }
            let sid = parts[2].parse::<i32>().map_err(|err| {
                ConfigError::Invalid(format!("invalid sid in TTS voice {raw:?}: {err}"))
            })?;
            let speed = parts
                .get(3)
                .filter(|value| !value.is_empty())
                .map(|value| {
                    value.parse::<f32>().map_err(|err| {
                        ConfigError::Invalid(format!("invalid speed in TTS voice {raw:?}: {err}"))
                    })
                })
                .transpose()?
                .unwrap_or_else(default_tts_speed);

            Ok(VoiceConfig {
                name: parts[0].to_string(),
                language: (!parts[1].is_empty()).then(|| parts[1].to_string()),
                sid,
                speed,
                description: parts
                    .get(4)
                    .filter(|value| !value.is_empty())
                    .map(|value| value.to_string()),
            })
        })
        .collect()
}

fn default_tts_speed() -> f32 {
    1.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unknown_default_voice() {
        let voices = vec![VoiceConfig {
            name: "a".to_string(),
            language: None,
            sid: 1,
            speed: 1.0,
            description: None,
        }];

        let err = validate_voices(&voices, Some("b")).unwrap_err();
        assert!(err.to_string().contains("default_voice"));
    }

    #[test]
    fn parses_arbitrary_http_headers() {
        let headers = build_http_headers(
            BTreeMap::from([("X-From-Config".to_string(), "one".to_string())]),
            vec![
                "Authorization: Bearer token".to_string(),
                "X-Custom: two".to_string(),
            ],
        )
        .unwrap();

        assert!(headers.contains(&HttpHeaderConfig {
            name: "Authorization".to_string(),
            value: "Bearer token".to_string(),
        }));
        assert!(headers.contains(&HttpHeaderConfig {
            name: "X-Custom".to_string(),
            value: "two".to_string(),
        }));
        assert!(headers.contains(&HttpHeaderConfig {
            name: "X-From-Config".to_string(),
            value: "one".to_string(),
        }));
    }

    #[test]
    fn parses_tts_voices_from_env_shape() {
        let voices =
            parse_raw_voices(vec!["kokoro-zh:zh:48:1.25:Kokoro Chinese".to_string()]).unwrap();
        assert_eq!(voices[0].name, "kokoro-zh");
        assert_eq!(voices[0].language.as_deref(), Some("zh"));
        assert_eq!(voices[0].sid, 48);
        assert_eq!(voices[0].speed, 1.25);
        assert_eq!(voices[0].description.as_deref(), Some("Kokoro Chinese"));
    }
}
