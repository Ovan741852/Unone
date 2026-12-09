//! Turning outcomes into golden lines: rendering, hashing, normalizing.
use super::*;

/// Builds the golden text; tracebacks are interned by hash.
pub(super) struct Recorder {
    pub(super) lines: Vec<String>,
    pub(super) tracebacks: BTreeMap<String, String>,
}

impl Recorder {
    pub(super) fn new() -> Self {
        Recorder { lines: Vec::new(), tracebacks: BTreeMap::new() }
    }

    pub(super) fn line(&mut self, line: String) {
        self.lines.push(line);
    }

    /// `ok (...)` or `err <type> "<message>" tb#<hash>`, then the log.
    pub(super) fn result(&mut self, result: &DriverResult) -> String {
        let mut text = if result.ok {
            format!("ok {}", inline(&normalize(&result.ret)))
        } else {
            let err = normalize(&result.err);
            let (message, traceback) = match err.find("\nstack traceback:") {
                Some(at) => (&err[..at], Some(&err[at + 1..])),
                None => (err.as_str(), None),
            };
            let mut text = format!("err {} {}", result.errtype, inline(&quote(message)));
            if let Some(traceback) = traceback {
                let id = short_hash(traceback, 8);
                if let Some(existing) = self.tracebacks.insert(id.clone(), traceback.to_string()) {
                    assert_eq!(existing, traceback, "traceback hash collision on {id}");
                }
                text.push_str(&format!(" tb#{id}"));
            }
            text
        };
        if !result.log.is_empty() {
            let log: Vec<String> = result.log.iter().map(|entry| normalize(entry)).collect();
            text.push_str(&format!(" | log {}", inline(&log.join(" "))));
        }
        text
    }

    pub(super) fn outcome(&mut self, head: String, outcome: &Outcome, baseline: &str) {
        let mut line = head;
        line.push_str(" -> ");
        match &outcome.result {
            Some(result) => {
                let text = self.result(result);
                line.push_str(&text);
            }
            None => line.push_str("no result"),
        }
        if let Some(digest) = outcome.digest.as_deref().filter(|digest| *digest != baseline) {
            line.push_str(&format!(" | state {}", state(digest)));
        }
        if let Some(save) = &outcome.save {
            line.push_str(&format!(" | save {}", inline(&normalize(save))));
        }
        if !outcome.trace.is_empty() {
            line.push_str(&format!(" | trace {}", inline(&normalize(&outcome.trace.join(" ")))));
        }
        if outcome.rollback_blocked {
            line.push_str(" | rollback blocked, fresh runtime");
        }
        if let Some(error) = &outcome.tick_error {
            line.push_str(&format!(" | tick failed {}", inline(&quote(&normalize(error)))));
        }
        self.lines.push(line);
    }

    pub(super) fn finish(self) -> String {
        let mut text = self.lines.join("\n");
        text.push_str(&format!("\n## tracebacks ({})\n", self.tracebacks.len()));
        for (id, traceback) in &self.tracebacks {
            text.push_str(&format!("tb#{id} {}\n", quote(traceback)));
        }
        text
    }
}

/// The first 12 hex digits of an observation digest.
pub(super) fn state(digest: &str) -> &str {
    &digest["sha256:".len()..][..12]
}

pub(super) fn short_hash(text: &str, chars: usize) -> String {
    let digest = Sha256::digest(text.as_bytes());
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    hex[..chars].to_string()
}

/// One-line, escaped, double-quoted text.
pub(super) fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c.is_control() => out.push_str(&format!("\\u{{{:x}}}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Replace pointer-like hex (`0x00000123abcd`, mlua's `Ref(0x...)`, Luau's
/// `table: 0x...`) with a placeholder: addresses differ between runs.
pub(super) fn normalize(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'0' && matches!(bytes.get(i + 1), Some(b'x' | b'X')) {
            let digits = bytes[i + 2..].iter().take_while(|b| b.is_ascii_hexdigit()).count();
            if digits >= 6 {
                out.push_str("0xADDR");
                i += 2 + digits;
                continue;
            }
        }
        let c = text[i..].chars().next().unwrap();
        out.push(c);
        i += c.len_utf8();
    }
    out
}

/// Long renders keep a readable prefix plus their length and hash.
pub(super) fn inline(text: &str) -> String {
    if text.len() <= MAX_INLINE {
        return text.to_string();
    }
    let mut cut = 200;
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}... <{} bytes sha256:{}>", &text[..cut], text.len(), short_hash(text, 16))
}
