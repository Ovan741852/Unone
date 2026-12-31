//! How long a sound file plays, read from its own headers: nothing is decoded. The players take WAV, FLAC, Ogg (Vorbis, Opus) and MP3.

/// Seconds, or `None` for a file that is none of these.
pub fn seconds(bytes: &[u8]) -> Option<f64> {
    let long = match bytes.get(..4)? {
        b"RIFF" => wav(bytes)?,
        b"fLaC" => flac(bytes)?,
        b"OggS" => ogg(bytes)?,
        _ => mp3(bytes)?,
    };
    (long.is_finite() && long > 0.0).then_some(long)
}

fn le32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// The size of the samples over the bytes a second takes.
fn wav(bytes: &[u8]) -> Option<f64> {
    let (mut at, mut rate) = (12, None);
    loop {
        let size = le32(bytes, at + 4)? as usize;
        match &bytes[at..at + 4] {
            b"fmt " => rate = Some(f64::from(le32(bytes, at + 16)?)),
            // A stream that was never finished says more than there is.
            b"data" => return Some(size.min(bytes.len() - at - 8) as f64 / rate?),
            _ => {}
        }
        at += 8 + size + (size & 1);
    }
}

/// STREAMINFO is always the first block: 20 bits of rate, and later 36 bits with the number of samples.
fn flac(bytes: &[u8]) -> Option<f64> {
    let rate = be32(bytes, 18)? >> 12;
    let samples = (u64::from(bytes.get(21)? & 15) << 32) | u64::from(be32(bytes, 22)?);
    Some(samples as f64 / f64::from(rate))
}

/// The last page says how many samples there were up to it.
fn ogg(bytes: &[u8]) -> Option<f64> {
    let head = 27 + usize::from(*bytes.get(26)?);
    let packet = bytes.get(head..)?;
    let (rate, skipped) = if packet.starts_with(b"\x01vorbis") {
        (f64::from(le32(packet, 12)?), 0.0)
    } else if packet.starts_with(b"OpusHead") {
        // Opus counts in 48 kHz, whatever was recorded, and starts with samples nobody hears.
        (48_000.0, f64::from(u16::from_le_bytes([*packet.get(10)?, *packet.get(11)?])))
    } else {
        return None;
    };
    let last = bytes.windows(4).rposition(|four| four == b"OggS")?;
    let samples = u64::from_le_bytes(bytes.get(last + 6..last + 14)?.try_into().ok()?);
    Some((samples as f64 - skipped) / rate)
}

/// One frame of an MP3 (MPEG 1, 2 or 2.5, layer III).
struct Frame {
    rate: u32,
    samples: u32,
    size: usize,
    /// Where an encoder's own tag stands, if this frame carries one instead of sound.
    tag: usize,
}

fn frame(bytes: &[u8], at: usize) -> Option<Frame> {
    const FIRST: [u32; 15] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
    const SECOND: [u32; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
    let head = be32(bytes, at)?;
    let (version, layer) = (head >> 19 & 3, head >> 17 & 3);
    if head >> 21 != 0x7ff || version == 1 || layer != 1 {
        return None;
    }
    let first = version == 3;
    let kbits = *if first { &FIRST } else { &SECOND }.get((head >> 12 & 15) as usize)?;
    let rate = [44_100, 48_000, 32_000].get((head >> 10 & 3) as usize)? >> [2, 0, 1, 0][version as usize];
    if kbits == 0 {
        return None;
    }
    let samples = if first { 1152 } else { 576 };
    let mono = head >> 6 & 3 == 3;
    let side = match (first, mono) {
        (true, false) => 32,
        (false, true) => 9,
        _ => 17,
    };
    Some(Frame { rate, samples, size: (samples / 8 * kbits * 1000 / rate + (head >> 9 & 1)) as usize, tag: at + 4 + side })
}

/// All frames together, without the silence that the encoder says it put before and after.
fn mp3(bytes: &[u8]) -> Option<f64> {
    let mut at = 0;
    if bytes.starts_with(b"ID3") {
        at = 10 + bytes.get(6..10)?.iter().fold(0, |size, &b| size << 7 | usize::from(b & 127));
    }
    while frame(bytes, at).is_none_or(|f| frame(bytes, at + f.size).is_none() && at + f.size < bytes.len()) {
        at += 1;
        be32(bytes, at)?;
    }
    let first = frame(bytes, at)?;
    let mut silent = 0;
    if let Some(b"Xing" | b"Info") = bytes.get(first.tag..first.tag + 4) {
        at += first.size;
        silent = padding(bytes, first.tag).unwrap_or(0);
    }
    let mut samples = 0_u32;
    while let Some(next) = frame(bytes, at) {
        samples += next.samples;
        at += next.size;
    }
    Some(f64::from(samples.checked_sub(silent)?) / f64::from(first.rate))
}

/// The samples an encoder added around the sound: 12 bits for those before it and 12 for those after, 21 bytes behind its name.
fn padding(bytes: &[u8], tag: usize) -> Option<u32> {
    let has = bytes.get(tag + 7)?;
    let name = tag + 8 + [(1, 4), (2, 4), (4, 100), (8, 4)].iter().filter(|(bit, _)| has & bit != 0).map(|(_, size)| size).sum::<usize>();
    let both = be32(bytes, name + 20)? & 0xff_ffff;
    bytes[name..name + 4].iter().all(u8::is_ascii_alphabetic).then_some((both >> 12) + (both & 0xfff))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::seconds;

    /// Silence in 16 bits, mono.
    pub(crate) fn wav(rate: u32, samples: u32) -> Vec<u8> {
        let mut out = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
        out.extend(rate.to_le_bytes());
        out.extend((rate * 2).to_le_bytes());
        out.extend([2, 0, 16, 0]);
        // An odd chunk in between, padded to an even place.
        out.extend(b"LIST\x03\0\0\0abc\0data");
        out.extend((samples * 2).to_le_bytes());
        out.resize(out.len() + samples as usize * 2, 0);
        out
    }

    #[test]
    fn a_wav_plays_as_long_as_its_samples() {
        assert_eq!(seconds(&wav(8000, 2000)), Some(0.25));
        assert_eq!(seconds(&wav(8000, 2000)[..1056]), Some(0.0625), "what is there of a file cut short");
        assert_eq!(seconds(&wav(8000, 0)), None);
        assert_eq!(seconds(b"nothing"), None);
        assert_eq!(seconds(b""), None);
    }

    #[test]
    fn a_flac_and_an_ogg_say_it_themselves() {
        let mut flac = b"fLaC\0\0\0\x22".to_vec();
        flac.extend([0; 10]);
        // 44100 Hz in 20 bits, one channel, 16 bits a sample, 88200 samples in 36 bits.
        flac.extend((44_100_u64 << 44 | 15 << 36 | 88_200).to_be_bytes());
        assert_eq!(seconds(&flac), Some(2.0));

        let page = |samples: u64, packet: &[u8]| {
            let mut out = b"OggS\0\0".to_vec();
            out.extend(samples.to_le_bytes());
            out.extend([0; 12]);
            out.extend([1, packet.len() as u8]);
            out.extend(packet);
            out
        };
        let mut vorbis = page(0, b"\x01vorbis\0\0\0\0\x02\x22\x56\0\0");
        vorbis.extend(page(11_025, b"sound"));
        assert_eq!(seconds(&vorbis), Some(0.5));
        let mut opus = page(0, b"OpusHead\x01\x02\x38\x01\x22\x56\0\0");
        opus.extend(page(48_312, b"sound"));
        assert_eq!(seconds(&opus), Some(1.0));
    }

    /// Frames of 64 kbit/s at 22050 Hz, mono: 208 bytes and 576 samples each.
    fn mp3(frames: usize) -> Vec<u8> {
        let mut frame = vec![0xff, 0xf3, 0x80, 0xc0];
        frame.resize(208, 0);
        frame.repeat(frames)
    }

    #[test]
    fn an_mp3_is_its_frames_without_what_the_encoder_added() {
        let near = |bytes: &[u8], samples: f64| {
            let long = seconds(bytes).unwrap();
            assert!((long - samples / 22_050.0).abs() < 1e-9, "{long}");
        };
        near(&mp3(10), 5760.0);
        let mut named = b"ID3\x04\0\0\0\0\x01\x02".to_vec();
        named.resize(10 + 130, 0xff);
        named.extend(mp3(10));
        named.extend(b"TAG and a title");
        near(&named, 5760.0);

        let mut tagged = mp3(11);
        tagged[13..21].copy_from_slice(b"Info\0\0\0\x0f");
        tagged[133..142].copy_from_slice(b"LAME3.100");
        tagged[154..157].copy_from_slice(&[0x24, 0x01, 0x00]);
        near(&tagged, 5760.0 - 576.0 - 256.0);
    }
}
