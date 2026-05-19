# SenseVoice Wyoming Bridge

Rust bridge that exposes `../sensevoice-http-api` to Home Assistant through the Wyoming Protocol.

## Run

Start the SenseVoice HTTP API first. For TTS, it must be running with `SV_ENABLE_TTS=true` and a valid `SV_TTS_MODEL_DIR`.

```sh
cargo run -- --config config.example.toml
```

Then add the Home Assistant Wyoming Protocol integration with host `127.0.0.1` and port `10300`, or set `advertise_mdns = true` in the config for optional discovery.

## Configuration

The bridge keeps the HTTP API as an external sidecar and calls:

- `POST /v1/transcribe` and `GET /v1/jobs/{id}` for STT
- `POST /v1/tts` for TTS

Arbitrary HTTP headers can be appended to every SenseVoice request in config:

```toml
[http_headers]
Authorization = "Bearer token"
CF-Access-Client-Id = "client-id"
CF-Access-Client-Secret = "client-secret"
```

They can also be supplied from the command line or environment:

```sh
cargo run -- \
  --config config.example.toml \
  --http-header 'Authorization: Bearer token' \
  --http-header 'X-Custom: value'

SENSEVOICE_HTTP_HEADERS='Authorization: Bearer token;X-Custom: value' \
  cargo run -- --config config.example.toml
```

TTS voices are discovered from `GET /v1/tts/voices` when the HTTP API exposes it. You can still override or pin them with explicit mappings from Home Assistant voice names to the HTTP API `sid` and `speed` values:

```toml
[tts]
default_voice = "kokoro-zh"

[[tts.voices]]
name = "kokoro-zh"
language = "zh"
sid = 48
speed = 1.0
description = "Kokoro Chinese"
```

If no voices are configured, STT is still advertised and TTS is disabled.

## systemd

Example bridge-only systemd files are in `docs/systemd-services/`. The service uses `DynamicUser=yes` and environment variables; it does not need access to local speaker devices.
