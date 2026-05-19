# systemd Service Examples

This directory contains an example service for the Wyoming bridge only. The SenseVoice HTTP API is expected to run somewhere else and is configured with `SENSEVOICE_BASE_URL`.

## Files

- `sensevoice-wyoming-bridge.service`: example systemd unit with `DynamicUser=yes`
- `wyoming-bridge.env.example`: example environment file for `/etc/wyoming-bridge.env`

## Install

```sh
sudo install -m 0644 docs/systemd-services/sensevoice-wyoming-bridge.service /etc/systemd/system/sensevoice-wyoming-bridge.service
sudo install -m 0600 docs/systemd-services/wyoming-bridge.env.example /etc/wyoming-bridge.env
sudo systemctl daemon-reload
sudo systemctl enable --now sensevoice-wyoming-bridge.service
```

Edit `/etc/wyoming-bridge.env` before starting the service.

The bridge does not need speaker or audio device permissions. Home Assistant handles playback; this service only receives Wyoming requests, calls the SenseVoice HTTP API, and returns audio bytes.

## Environment

By default, the bridge discovers TTS voices from `GET /v1/tts/voices` on the configured SenseVoice HTTP API. To pin or override the list manually, `WYOMING_BRIDGE_TTS_VOICES` accepts one or more voices separated by semicolons:

```text
name:language:sid[:speed[:description]]
```

`SENSEVOICE_HTTP_HEADERS` accepts arbitrary HTTP headers separated by semicolons:

```text
Header-Name: value;Another-Header: value
```
