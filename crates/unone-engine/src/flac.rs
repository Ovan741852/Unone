//! Lossless FLAC encoding of PCM WAV import products (docs/import-pipeline.md):
//! an imported audio asset declared as `.flac` is stored compressed, about half
//! the WAV's size, and decodes to the same samples in every host (Web
//! `decodeAudioData`, the native player's symphonia). Fixed predictors of order
//! 0..4 with partitioned Rice residuals, the cheapest stereo decorrelation per
//! block, constant blocks as one sample (RFC 9639).

const BLOCK: usize = 4096;
const MAX_PARTITION_ORDER: u32 = 8;

struct Bits {
    bytes: Vec<u8>,
    acc: u64,
    used: u32,
}

impl Bits {
    fn new() -> Self {
        Self { bytes: Vec::new(), acc: 0, used: 0 }
    }
    fn put(&mut self, value: u64, count: u32) {
        debug_assert!(count <= 32);
        if count == 0 {
            return;
        }
        self.acc = (self.acc << count) | (value & ((1u64 << count) - 1));
        self.used += count;
        while self.used >= 8 {
            self.used -= 8;
            self.bytes.push((self.acc >> self.used) as u8);
        }
        self.acc &= (1u64 << self.used) - 1;
    }
    fn signed(&mut self, value: i64, count: u32) {
        self.put(value as u64, count);
    }
    fn unary(&mut self, zeros: u64) {
        let mut left = zeros;
        while left >= 32 {
            self.put(0, 32);
            left -= 32;
        }
        self.put(1, left as u32 + 1);
    }
    fn align(&mut self) {
        if self.used > 0 {
            self.put(0, 8 - self.used);
        }
    }
}

fn crc8(bytes: &[u8]) -> u8 {
    let mut crc = 0u8;
    for &b in bytes {
        crc ^= b;
        for _ in 0..8 {
            crc = if crc & 0x80 != 0 { (crc << 1) ^ 0x07 } else { crc << 1 };
        }
    }
    crc
}

fn crc16(bytes: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &b in bytes {
        crc ^= u16::from(b) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 { (crc << 1) ^ 0x8005 } else { crc << 1 };
        }
    }
    crc
}

/// PCM samples of a RIFF WAVE file, as signed integers by channel.
pub(crate) struct Pcm {
    pub(crate) rate: u32,
    pub(crate) bits: u32,
    pub(crate) channels: Vec<Vec<i32>>,
}

pub(crate) fn read_wav(wav: &[u8]) -> Result<Pcm, String> {
    let u16le = |at: usize| u16::from_le_bytes([wav[at], wav[at + 1]]);
    let u32le = |at: usize| u32::from_le_bytes([wav[at], wav[at + 1], wav[at + 2], wav[at + 3]]);
    if wav.len() < 12 || &wav[0..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        return Err("a .flac import product must be a RIFF WAVE file of PCM samples".into());
    }
    let (mut format, mut data) = (None, None);
    let mut at = 12;
    while at + 8 <= wav.len() {
        let size = u32le(at + 4) as usize;
        let body = at + 8;
        let end = body.checked_add(size).filter(|&end| end <= wav.len()).unwrap_or(wav.len());
        match &wav[at..at + 4] {
            b"fmt " if end - body >= 16 => format = Some(body),
            b"data" => data = Some(&wav[body..end]),
            _ => {}
        }
        at = end + (size & 1);
    }
    let (format, data) = (format.ok_or("the WAVE file has no fmt chunk")?, data.ok_or("the WAVE file has no data chunk")?);
    let tag = u16le(format);
    let channels = usize::from(u16le(format + 2));
    let rate = u32le(format + 4);
    let bits = u32::from(u16le(format + 14));
    // 0xFFFE (extensible) is PCM when its subformat GUID starts with 1.
    let pcm = tag == 1 || (tag == 0xFFFE && format + 26 <= wav.len() && u16le(format + 24) == 1);
    if !pcm || !matches!(bits, 8 | 16 | 24) || !(1..=8).contains(&channels) || rate == 0 || rate > 655_350 {
        return Err(format!(
            "unsupported WAVE format (tag {tag:#x}, {channels} channels, {bits} bits, {rate} Hz): PCM 8, 16 or 24 bits, 1 to 8 channels"
        ));
    }
    let width = bits as usize / 8;
    let frames = data.len() / (width * channels);
    let mut out = vec![Vec::with_capacity(frames); channels];
    for frame in 0..frames {
        for (c, channel) in out.iter_mut().enumerate() {
            let at = (frame * channels + c) * width;
            channel.push(match bits {
                8 => i32::from(data[at]) - 128,
                16 => i32::from(i16::from_le_bytes([data[at], data[at + 1]])),
                _ => (i32::from_le_bytes([0, data[at], data[at + 1], data[at + 2]])) >> 8,
            });
        }
    }
    Ok(Pcm { rate, bits, channels: out })
}

fn zigzag(r: i64) -> u64 {
    ((r << 1) ^ (r >> 63)) as u64
}

/// Residuals of the fixed predictor of `order` (samples from `order` on).
fn residuals(x: &[i32], order: usize) -> Vec<i64> {
    (order..x.len())
        .map(|n| {
            let s = |k: usize| i64::from(x[n - k]);
            match order {
                0 => s(0),
                1 => s(0) - s(1),
                2 => s(0) - 2 * s(1) + s(2),
                3 => s(0) - 3 * s(1) + 3 * s(2) - s(3),
                _ => s(0) - 4 * s(1) + 6 * s(2) - 4 * s(3) + s(4),
            }
        })
        .collect()
}

/// The cheapest partitioning of residuals: (partition order, Rice parameters, bits).
fn partition(res: &[i64], order: usize, block: usize) -> (u32, Vec<u32>, u64) {
    let mut best: Option<(u32, Vec<u32>, u64)> = None;
    let mut max = 0;
    while max < MAX_PARTITION_ORDER && block.is_multiple_of(2 << max) && (block >> (max + 1)) > order {
        max += 1;
    }
    for p in 0..=max {
        let parts = 1usize << p;
        let size = block >> p;
        let mut params = Vec::with_capacity(parts);
        let mut bits = 0u64;
        let mut start = 0;
        for i in 0..parts {
            let n = if i == 0 { size - order } else { size };
            let slice = &res[start..start + n];
            start += n;
            let sum: u64 = slice.iter().map(|&r| zigzag(r)).sum();
            let mean = if n > 0 { sum / n as u64 } else { 0 };
            let guess = if mean == 0 { 0 } else { 63 - mean.leading_zeros() };
            let mut chosen = (0u32, u64::MAX);
            for k in guess.saturating_sub(1)..=(guess + 1).min(30) {
                let cost: u64 = slice.iter().map(|&r| (zigzag(r) >> k) + 1 + u64::from(k)).sum();
                if cost < chosen.1 {
                    chosen = (k, cost);
                }
            }
            params.push(chosen.0);
            bits += chosen.1 + 5;
        }
        if best.as_ref().is_none_or(|b| bits < b.2) {
            best = Some((p, params, bits));
        }
    }
    best.expect("partition order 0 always fits")
}

/// One channel's cheapest subframe: (bits, writer).
enum Subframe {
    Constant(i32),
    Verbatim,
    Fixed { order: usize, res: Vec<i64>, p: u32, params: Vec<u32> },
}

fn plan(x: &[i32], bps: u32) -> (u64, Subframe) {
    if x.iter().all(|&s| s == x[0]) {
        return (8 + u64::from(bps), Subframe::Constant(x[0]));
    }
    let mut best = (8 + u64::from(bps) * x.len() as u64, Subframe::Verbatim);
    for order in 0..=4.min(x.len() - 1) {
        let res = residuals(x, order);
        let (p, params, bits) = partition(&res, order, x.len());
        let total = 8 + u64::from(bps) * order as u64 + 6 + bits;
        if total < best.0 {
            best = (total, Subframe::Fixed { order, res, p, params });
        }
    }
    best
}

fn write_subframe(out: &mut Bits, x: &[i32], bps: u32, sub: &Subframe) {
    match sub {
        Subframe::Constant(v) => {
            out.put(0, 8);
            out.signed(i64::from(*v), bps);
        }
        Subframe::Verbatim => {
            out.put(0b0000_0010, 8);
            for &s in x {
                out.signed(i64::from(s), bps);
            }
        }
        Subframe::Fixed { order, res, p, params } => {
            out.put(0b0001_0000 | (*order as u64) << 1, 8);
            for &s in &x[..*order] {
                out.signed(i64::from(s), bps);
            }
            let wide = params.iter().any(|&k| k > 14);
            out.put(u64::from(wide), 2);
            out.put(u64::from(*p), 4);
            let size = x.len() >> p;
            let mut start = 0;
            for (i, &k) in params.iter().enumerate() {
                let n = if i == 0 { size - order } else { size };
                out.put(u64::from(k), if wide { 5 } else { 4 });
                for &r in &res[start..start + n] {
                    let u = zigzag(r);
                    out.unary(u >> k);
                    out.put(u & ((1u64 << k) - 1), k);
                }
                start += n;
            }
        }
    }
}

fn utf8_number(out: &mut Vec<u8>, n: u64) {
    if n < 0x80 {
        out.push(n as u8);
        return;
    }
    let mut extra = 1;
    while n >= 1u64 << (5 * extra + 6) {
        extra += 1;
    }
    out.push(((0xFF00u32 >> (extra + 1)) as u8) | (n >> (6 * extra)) as u8);
    for i in (0..extra).rev() {
        out.push(0x80 | ((n >> (6 * i)) & 0x3F) as u8);
    }
}

/// The FLAC stream of a PCM WAV file's samples.
pub(crate) fn encode_wav(wav: &[u8]) -> Result<Vec<u8>, String> {
    let pcm = read_wav(wav)?;
    let total = pcm.channels[0].len();
    let rate_code: u8 = match pcm.rate {
        88200 => 1,
        176400 => 2,
        192000 => 3,
        8000 => 4,
        16000 => 5,
        22050 => 6,
        24000 => 7,
        32000 => 8,
        44100 => 9,
        48000 => 10,
        96000 => 11,
        _ => 0,
    };
    let size_code: u8 = match pcm.bits {
        8 => 1,
        16 => 4,
        _ => 6,
    };
    let mut frames = Vec::new();
    let (mut min_frame, mut max_frame) = (u32::MAX, 0u32);
    for (number, start) in (0..total).step_by(BLOCK).enumerate() {
        let n = BLOCK.min(total - start);
        let block: Vec<&[i32]> = pcm.channels.iter().map(|c| &c[start..start + n]).collect();
        let frame = encode_frame(&block, number as u64, pcm.bits, (rate_code, size_code));
        min_frame = min_frame.min(frame.len() as u32);
        max_frame = max_frame.max(frame.len() as u32);
        frames.extend_from_slice(&frame);
    }
    if total == 0 {
        min_frame = 0;
    }
    let mut out = b"fLaC".to_vec();
    // STREAMINFO, the last metadata block; MD5 left zero (not computed).
    out.extend_from_slice(&[0x80, 0, 0, 34]);
    out.extend_from_slice(&stream_info(&pcm, (min_frame, max_frame)));
    out.extend_from_slice(&frames);
    Ok(out)
}

/// One frame: the header, a subframe per channel, and the CRC-16.
fn encode_frame(block: &[&[i32]], number: u64, bps: u32, (rate_code, size_code): (u8, u8)) -> Vec<u8> {
    let n = block[0].len();
    let (assignment, subframes) = channel_subframes(block, bps);
    let mut header = vec![0xFF, 0xF8];
    let (size_bits, size_tail): (u8, Option<u16>) = if n == BLOCK { (0b1100, None) } else { (0b0111, Some((n - 1) as u16)) };
    header.push(size_bits << 4 | rate_code);
    header.push(assignment << 4 | size_code << 1);
    utf8_number(&mut header, number);
    if let Some(tail) = size_tail {
        header.extend_from_slice(&tail.to_be_bytes());
    }
    header.push(crc8(&header));
    let mut bits = Bits::new();
    for &b in &header {
        bits.put(u64::from(b), 8);
    }
    for (samples, width, sub) in &subframes {
        write_subframe(&mut bits, samples, *width, sub);
    }
    bits.align();
    let mut frame = bits.bytes;
    let crc = crc16(&frame);
    frame.extend_from_slice(&crc.to_be_bytes());
    frame
}

/// The channel assignment and each channel's samples, width and plan.
/// Stereo: the cheapest of independent, left/side, side/right and mid/side.
fn channel_subframes(block: &[&[i32]], bps: u32) -> (u8, Vec<(Vec<i32>, u32, Subframe)>) {
    if block.len() != 2 {
        return ((block.len() - 1) as u8, block.iter().map(|c| (c.to_vec(), bps, plan(c, bps).1)).collect());
    }
    let (l, r) = (block[0], block[1]);
    let side: Vec<i32> = l.iter().zip(r).map(|(&a, &b)| a - b).collect();
    let mid: Vec<i32> = l.iter().zip(r).map(|(&a, &b)| (a + b) >> 1).collect();
    let pl = plan(l, bps);
    let pr = plan(r, bps);
    let ps = plan(&side, bps + 1);
    let pm = plan(&mid, bps);
    let costs = [pl.0 + pr.0, pl.0 + ps.0, ps.0 + pr.0, pm.0 + ps.0];
    let pick = (0..4).min_by_key(|&i| costs[i]).expect("four choices");
    match pick {
        0 => (1, vec![(l.to_vec(), bps, pl.1), (r.to_vec(), bps, pr.1)]),
        1 => (8, vec![(l.to_vec(), bps, pl.1), (side, bps + 1, ps.1)]),
        2 => (9, vec![(side, bps + 1, ps.1), (r.to_vec(), bps, pr.1)]),
        _ => (10, vec![(mid, bps, pm.1), (side, bps + 1, ps.1)]),
    }
}

/// The STREAMINFO block's body.
fn stream_info(pcm: &Pcm, (min_frame, max_frame): (u32, u32)) -> Vec<u8> {
    let total = pcm.channels[0].len();
    // Every block but the last is BLOCK samples long, the last no longer.
    let mut info = Bits::new();
    info.put(BLOCK as u64, 16);
    info.put(BLOCK as u64, 16);
    info.put(u64::from(min_frame), 24);
    info.put(u64::from(max_frame), 24);
    info.put(u64::from(pcm.rate), 20);
    info.put(pcm.channels.len() as u64 - 1, 3);
    info.put(u64::from(pcm.bits) - 1, 5);
    info.put(total as u64 >> 32, 4);
    info.put(total as u64 & 0xFFFF_FFFF, 32);
    for _ in 0..4 {
        info.put(0, 32);
    }
    info.bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A WAVE file of interleaved samples, with an extra chunk before the data.
    fn wav(rate: u32, bits: u16, channels: &[Vec<i32>]) -> Vec<u8> {
        let frames = channels[0].len();
        let width = usize::from(bits / 8);
        let mut data = Vec::new();
        for f in 0..frames {
            for c in channels {
                let s = c[f];
                match bits {
                    8 => data.push((s + 128) as u8),
                    16 => data.extend_from_slice(&(s as i16).to_le_bytes()),
                    _ => data.extend_from_slice(&s.to_le_bytes()[..3]),
                }
            }
        }
        let n = channels.len() as u16;
        let mut out = b"RIFF".to_vec();
        out.extend_from_slice(&(48 + data.len() as u32).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&n.to_le_bytes());
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * u32::from(n) * width as u32).to_le_bytes());
        out.extend_from_slice(&(n * width as u16).to_le_bytes());
        out.extend_from_slice(&bits.to_le_bytes());
        out.extend_from_slice(b"LIST");
        out.extend_from_slice(&4u32.to_le_bytes());
        out.extend_from_slice(b"abcd");
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&data);
        out
    }

    struct Reader<'a> {
        bytes: &'a [u8],
        bit: usize,
    }
    impl Reader<'_> {
        fn get(&mut self, n: u32) -> u64 {
            let mut v = 0;
            for _ in 0..n {
                v = (v << 1) | u64::from((self.bytes[self.bit / 8] >> (7 - self.bit % 8)) & 1);
                self.bit += 1;
            }
            v
        }
        fn signed(&mut self, n: u32) -> i64 {
            let v = self.get(n);
            ((v << (64 - n)) as i64) >> (64 - n)
        }
        fn unary(&mut self) -> u64 {
            let mut q = 0;
            while self.get(1) == 0 {
                q += 1;
            }
            q
        }
    }

    /// The samples of a stream this encoder writes, checking every CRC (RFC 9639's decoding, the parts used).
    fn decode(flac: &[u8]) -> (u32, u32, Vec<Vec<i32>>) {
        assert_eq!(&flac[..4], b"fLaC");
        assert_eq!(flac[4], 0x80);
        let mut r = Reader { bytes: &flac[8..42], bit: 0 };
        r.get(16);
        r.get(16);
        r.get(24);
        r.get(24);
        let rate = r.get(20) as u32;
        let channels = r.get(3) as usize + 1;
        let bps = r.get(5) as u32 + 1;
        let total = r.get(36) as usize;
        let mut out = vec![Vec::new(); channels];
        let mut at = 42;
        let mut number = 0;
        while out[0].len() < total {
            let mut r = Reader { bytes: &flac[at..], bit: 0 };
            assert_eq!(r.get(16), 0xFFF8);
            let size_code = r.get(4);
            r.get(4);
            let assignment = r.get(4);
            r.get(3);
            assert_eq!(r.get(1), 0);
            let first = r.get(8);
            let extra = (first as u8).leading_ones().saturating_sub(1);
            let mut frame = first & (0x7F >> extra);
            for _ in 0..extra {
                frame = (frame << 6) | (r.get(8) & 0x3F);
            }
            assert_eq!(frame, number);
            let n = match size_code {
                0b1100 => 4096,
                0b0111 => r.get(16) as usize + 1,
                other => panic!("block size code {other}"),
            };
            let header_len = r.bit / 8;
            assert_eq!(r.get(8) as u8, crc8(&flac[at..at + header_len]));
            let widths: Vec<u32> = (0..channels)
                .map(|c| match (assignment, c) {
                    (8, 1) | (9, 0) | (10, 1) => bps + 1,
                    _ => bps,
                })
                .collect();
            let mut subs = Vec::new();
            for &w in &widths {
                assert_eq!(r.get(1), 0);
                let kind = r.get(6);
                assert_eq!(r.get(1), 0);
                let mut x: Vec<i64> = Vec::with_capacity(n);
                if kind == 0 {
                    let v = r.signed(w);
                    x.resize(n, v);
                } else if kind == 1 {
                    for _ in 0..n {
                        x.push(r.signed(w));
                    }
                } else {
                    assert_eq!(kind & 0b11_1000, 0b00_1000);
                    let order = (kind & 7) as usize;
                    for _ in 0..order {
                        x.push(r.signed(w));
                    }
                    let wide = r.get(2) == 1;
                    let p = r.get(4) as u32;
                    let mut res = Vec::new();
                    for i in 0..1usize << p {
                        let k = r.get(if wide { 5 } else { 4 }) as u32;
                        let count = if i == 0 { (n >> p) - order } else { n >> p };
                        for _ in 0..count {
                            let u = (r.unary() << k) | r.get(k);
                            res.push(((u >> 1) as i64) ^ -((u & 1) as i64));
                        }
                    }
                    for e in res {
                        let m = x.len();
                        let s = |k: usize| x[m - k];
                        let p = match order {
                            0 => 0,
                            1 => s(1),
                            2 => 2 * s(1) - s(2),
                            3 => 3 * s(1) - 3 * s(2) + s(3),
                            _ => 4 * s(1) - 6 * s(2) + 4 * s(3) - s(4),
                        };
                        x.push(p + e);
                    }
                }
                subs.push(x);
            }
            if !r.bit.is_multiple_of(8) {
                r.get(8 - (r.bit % 8) as u32);
            }
            let end = r.bit / 8;
            let crc = u16::from_be_bytes([flac[at + end], flac[at + end + 1]]);
            assert_eq!(crc, crc16(&flac[at..at + end]));
            for i in 0..n {
                let samples: Vec<i64> = match assignment {
                    8 => vec![subs[0][i], subs[0][i] - subs[1][i]],
                    9 => vec![subs[1][i] + subs[0][i], subs[1][i]],
                    10 => {
                        let m = (subs[0][i] << 1) | (subs[1][i] & 1);
                        vec![(m + subs[1][i]) >> 1, (m - subs[1][i]) >> 1]
                    }
                    _ => subs.iter().map(|s| s[i]).collect(),
                };
                for (c, v) in samples.into_iter().enumerate() {
                    out[c].push(v as i32);
                }
            }
            at += end + 2;
            number += 1;
        }
        assert_eq!(at, flac.len());
        (rate, bps, out)
    }

    fn noise(seed: &mut u32) -> i32 {
        *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (*seed >> 16) as i32 - 32768
    }

    #[test]
    fn flac_streams_decode_to_the_wav_samples() {
        let mut seed = 7;
        let n = 10_000;
        let sine: Vec<i32> = (0..n).map(|i| (12_000.0 * (i as f64 * 0.031).sin()) as i32).collect();
        let near: Vec<i32> = sine.iter().map(|&s| s + noise(&mut seed) / 512).collect();
        let loud: Vec<i32> = (0..n).map(|_| noise(&mut seed)).collect();
        let quiet = vec![-3; n];
        let cases: Vec<(u32, u16, Vec<Vec<i32>>)> = vec![
            (22050, 16, vec![sine.clone(), near.clone()]),
            (44100, 16, vec![loud.clone(), loud.iter().map(|&s| -s.max(-32767)).collect()]),
            (22050, 16, vec![quiet.clone(), quiet.clone()]),
            (11025, 8, vec![sine.iter().map(|&s| s / 256).collect()]),
            (48000, 24, vec![sine.iter().map(|&s| s * 200).collect(), near.iter().map(|&s| s * -150).collect()]),
            (16000, 16, vec![vec![5, -9, 1200, -32768, 32767]]),
            (8000, 16, vec![sine[..4096].to_vec(), sine[..4096].to_vec(), loud[..4096].to_vec()]),
        ];
        for (rate, bits, channels) in cases {
            let source = wav(rate, bits, &channels);
            let flac = encode_wav(&source).unwrap();
            let (r, b, decoded) = decode(&flac);
            assert_eq!((r, b), (rate, u32::from(bits)));
            assert_eq!(decoded, channels, "{rate} Hz {bits} bits {} channels", channels.len());
        }
        // Smooth stereo comes out well under half the WAV; a silent block is one sample.
        let smooth = wav(22050, 16, &[sine.clone(), near.clone()]);
        assert!(encode_wav(&smooth).unwrap().len() * 2 < smooth.len());
        let silent = wav(22050, 16, &[quiet.clone(), quiet]);
        assert!(encode_wav(&silent).unwrap().len() < 200);
    }

    #[test]
    fn flac_rejects_what_is_not_pcm_wav() {
        assert!(encode_wav(b"not a wave file").is_err());
        let mut float = wav(22050, 16, &[vec![1, 2, 3]]);
        float[20] = 3;
        assert!(encode_wav(&float).unwrap_err().contains("unsupported WAVE format"));
    }
}
