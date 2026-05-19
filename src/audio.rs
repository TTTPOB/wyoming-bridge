use std::io::Cursor;

use hound::{SampleFormat, WavReader, WavSpec, WavWriter};
use thiserror::Error;

use crate::wyoming::AudioFormat;

#[derive(Debug, Error)]
pub enum AudioError {
    #[error("only 16-bit PCM audio is supported, got width={0}")]
    UnsupportedWidth(u16),
    #[error("audio format changed during stream")]
    FormatChanged,
    #[error("audio exceeds configured maximum of {0} bytes")]
    TooLarge(usize),
    #[error("audio exceeds configured maximum of {0} seconds")]
    TooLong(f32),
    #[error("invalid WAV: {0}")]
    Wav(#[from] hound::Error),
}

pub fn pcm_to_wav(
    pcm: &[u8],
    format: AudioFormat,
    max_audio_seconds: f32,
) -> Result<Vec<u8>, AudioError> {
    if format.width != 2 {
        return Err(AudioError::UnsupportedWidth(format.width));
    }
    let bytes_per_second = format.rate as f32 * format.channels as f32 * format.width as f32;
    if bytes_per_second > 0.0 && pcm.len() as f32 / bytes_per_second > max_audio_seconds {
        return Err(AudioError::TooLong(max_audio_seconds));
    }
    let spec = WavSpec {
        channels: format.channels,
        sample_rate: format.rate,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = WavWriter::new(&mut cursor, spec)?;
        for chunk in pcm.chunks_exact(2) {
            writer.write_sample(i16::from_le_bytes([chunk[0], chunk[1]]))?;
        }
        writer.finalize()?;
    }
    Ok(cursor.into_inner())
}

pub fn wav_to_pcm(wav: &[u8]) -> Result<(AudioFormat, Vec<u8>), AudioError> {
    let mut reader = WavReader::new(Cursor::new(wav))?;
    let spec = reader.spec();
    if spec.sample_format != SampleFormat::Int || spec.bits_per_sample != 16 {
        return Err(AudioError::UnsupportedWidth(spec.bits_per_sample / 8));
    }
    let mut pcm = Vec::new();
    for sample in reader.samples::<i16>() {
        pcm.extend_from_slice(&sample?.to_le_bytes());
    }
    Ok((
        AudioFormat {
            rate: spec.sample_rate,
            width: 2,
            channels: spec.channels,
        },
        pcm,
    ))
}

pub fn append_audio_chunk(
    target: &mut Vec<u8>,
    chunk_format: AudioFormat,
    expected_format: AudioFormat,
    payload: &[u8],
    max_audio_bytes: usize,
) -> Result<(), AudioError> {
    if chunk_format != expected_format {
        return Err(AudioError::FormatChanged);
    }
    if expected_format.width != 2 {
        return Err(AudioError::UnsupportedWidth(expected_format.width));
    }
    if target.len().saturating_add(payload.len()) > max_audio_bytes {
        return Err(AudioError::TooLarge(max_audio_bytes));
    }
    target.extend_from_slice(payload);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_pcm_as_wav_and_decodes_it() {
        let format = AudioFormat {
            rate: 16_000,
            width: 2,
            channels: 1,
        };
        let pcm = vec![0, 0, 255, 127, 0, 128];
        let wav = pcm_to_wav(&pcm, format, 1.0).unwrap();
        let (decoded_format, decoded_pcm) = wav_to_pcm(&wav).unwrap();
        assert_eq!(decoded_format, format);
        assert_eq!(decoded_pcm, pcm);
    }
}
