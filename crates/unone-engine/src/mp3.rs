//! MP3 encoding of PCM WAV import products (docs/import-pipeline.md): an
//! imported audio asset declared as `.mp3` is stored as LAME VBR MP3, a quarter
//! or less of the FLAC, decodable by every host (Web `decodeAudioData`, the
//! native player's symphonia). The LAME tag records the encoder's delay and
//! padding, so decoders that honour it give back the WAV's length (loops stay
//! seamless). LAME is LGPL-2.0, built from its bundled C sources, and runs only in
//! import tooling (dev-tools), never in a player.

use mp3lame_encoder::{Builder, DualPcm, FlushGap, MonoPcm, Quality, VbrMode};

/// VBR quality (LAME -V): 4 keeps music and speech transparent at about 64 to
/// 96 kbit/s for 22 kHz stereo. Changing it changes every file: bump the import
/// pipeline's MP3 encoding version with it.
const VBR_QUALITY: Quality = Quality::Nice;

fn sample16(sample: i32, bits: u32) -> i16 {
    match bits {
        8 => (sample << 8) as i16,
        16 => sample as i16,
        _ => (sample >> 8) as i16,
    }
}

/// The MP3 stream of a PCM WAV file's samples (mono or stereo).
pub(crate) fn encode_wav(wav: &[u8]) -> Result<Vec<u8>, String> {
    let pcm = crate::flac::read_wav(wav)?;
    let channels = pcm.channels.len();
    if channels > 2 {
        return Err(format!("MP3 holds mono or stereo, not {channels} channels"));
    }
    let samples: Vec<Vec<i16>> = pcm.channels.iter().map(|c| c.iter().map(|&s| sample16(s, pcm.bits)).collect()).collect();
    let fail = |what: &str, e: &dyn std::fmt::Debug| format!("LAME {what}: {e:?}");
    let mut builder = Builder::new().ok_or("LAME could not be initialised")?;
    builder.set_num_channels(channels as u8).map_err(|e| fail("channels", &e))?;
    builder.set_sample_rate(pcm.rate).map_err(|e| fail("sample rate", &e))?;
    builder.set_quality(Quality::NearBest).map_err(|e| fail("quality", &e))?;
    builder.set_vbr_mode(VbrMode::Mtrh).map_err(|e| fail("VBR mode", &e))?;
    builder.set_vbr_quality(VBR_QUALITY).map_err(|e| fail("VBR quality", &e))?;
    builder.set_to_write_vbr_tag(true).map_err(|e| fail("LAME tag", &e))?;
    let mut encoder = builder.build().map_err(|e| fail("set-up", &e))?;
    let frames = samples[0].len();
    let mut out = Vec::with_capacity(mp3lame_encoder::max_required_buffer_size(frames) + 7200);
    // Blocks keep LAME's output bound small.
    const BLOCK: usize = 1 << 16;
    for start in (0..frames).step_by(BLOCK) {
        let end = (start + BLOCK).min(frames);
        out.reserve(mp3lame_encoder::max_required_buffer_size(end - start));
        let written = if channels == 2 {
            encoder.encode_to_vec(DualPcm { left: &samples[0][start..end], right: &samples[1][start..end] }, &mut out)
        } else {
            encoder.encode_to_vec(MonoPcm(&samples[0][start..end]), &mut out)
        };
        written.map_err(|e| fail("encode", &e))?;
    }
    // A whole flush: the last samples padded out to a frame (the no-gap flush keeps them for a next track).
    out.reserve(7200);
    encoder.flush_to_vec::<FlushGap>(&mut out).map_err(|e| fail("flush", &e))?;
    // The stream starts with a frame LAME reserved for its tag (frame count, encoder delay, padding): a valid
    // header over zeros, which would decode as a frame of silence. The tag takes its place, byte for byte (its
    // header can differ in the channel mode extension, known only once the samples are encoded).
    let mut tag = Vec::with_capacity(encoder.lame_tag_size().max(1));
    encoder.lame_tag_encode_to_vec(&mut tag).ok_or("LAME gave no tag")?;
    let at = encoder.id3v2_tag_size();
    if out.len() < at + tag.len() || out[at..at + 3] != tag[..3] || out[at + 4..at + tag.len()].iter().any(|&b| b != 0) {
        return Err("the stream does not start with LAME's reserved tag frame".into());
    }
    out[at..at + tag.len()].copy_from_slice(&tag);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(rate: u32, channels: &[Vec<i16>]) -> Vec<u8> {
        let n = channels.len() as u16;
        let mut data = Vec::new();
        for f in 0..channels[0].len() {
            for c in channels {
                data.extend_from_slice(&c[f].to_le_bytes());
            }
        }
        let mut out = b"RIFF".to_vec();
        out.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&n.to_le_bytes());
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * u32::from(n) * 2).to_le_bytes());
        out.extend_from_slice(&(n * 2).to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&data);
        out
    }

    /// The Info/Xing tag's LAME extension: (encoder delay, padding) in samples.
    fn gapless(mp3: &[u8]) -> Option<(usize, usize)> {
        let at = mp3.windows(4).position(|w| w == b"Info" || w == b"Xing")?;
        let lame = mp3[at..].windows(4).position(|w| w == b"LAME")? + at;
        let b = &mp3[lame + 21..lame + 24];
        Some((((usize::from(b[0]) << 4) | (usize::from(b[1]) >> 4)), (((usize::from(b[1]) & 0xF) << 8) | usize::from(b[2]))))
    }

    #[test]
    fn mp3_streams_carry_their_gapless_tag_and_come_out_deterministic() {
        let n = 50_000;
        let tone: Vec<i16> = (0..n).map(|i| (9000.0 * (i as f64 * 0.05).sin()) as i16).collect();
        let other: Vec<i16> = tone.iter().map(|&s| s / 3).collect();
        for (rate, channels) in
            [(22050, vec![tone.clone(), other.clone()]), (22050, vec![tone.clone()]), (44100, vec![other.clone(), tone.clone()])]
        {
            let source = wav(rate, &channels);
            let mp3 = encode_wav(&source).unwrap();
            assert_eq!(mp3[0], 0xFF, "the stream starts with a frame, no ID3");
            // One tag, in the first frame; the frame after it holds audio, not the reserved zeros.
            assert_eq!(mp3.windows(4).filter(|w| *w == b"Info" || *w == b"Xing").count(), 1);
            let first = mp3.windows(4).position(|w| w == b"LAME").unwrap();
            let next = (first..mp3.len() - 1).find(|&i| mp3[i] == 0xFF && mp3[i + 1] & 0xE0 == 0xE0).unwrap();
            assert!(mp3[next + 4..next + 40].iter().any(|&b| b != 0), "no silent frame after the tag");
            assert!(mp3.len() * 4 < source.len(), "{} bytes from {}", mp3.len(), source.len());
            let (delay, padding) = gapless(&mp3).expect("a LAME tag with delay and padding");
            assert!(delay > 0 && delay < 3000 && padding < 3000, "delay {delay}, padding {padding}");
            assert_eq!(encode_wav(&source).unwrap(), mp3, "the same samples give the same bytes");
        }
        assert!(encode_wav(&wav(22050, &[tone.clone(), tone.clone(), tone])).unwrap_err().contains("mono or stereo"));
    }
}
