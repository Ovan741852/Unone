//! The native host's side of the error policy (docs/player-export.md#runtime-errors).
//! The engine recovers as the package's `error_policy` allows; this chooses
//! when that policy applies and makes every recovery visible: a rate-limited
//! `UNONE_PLAYER_RECOVERED` warning on stderr (logcat on Android) and the
//! report's `recovered_errors`.
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use unone_engine::{ErrorPolicy, RecoveredErrors};

const WARN_INTERVAL: Duration = Duration::from_secs(5);

/// Interactive play runs the package's policy, like the production Web player.
/// Tool runs (replay, headless, measurement, capture) stay strict so they stop
/// at the first error; `--error-policy package|strict` overrides either way.
/// A package without a policy (an older export) is strict.
pub(crate) fn resolve(requested: Option<&str>, tool_run: bool, presentation: &Value) -> Result<(Option<ErrorPolicy>, &'static str), String> {
    let (use_package, source) = match requested {
        Some("package") => (true, "flag"),
        Some("strict") => (false, "flag"),
        Some(other) => return Err(format!("NATIVE_ERROR_POLICY_INVALID: --error-policy expects package or strict, got {other}")),
        None if tool_run => (false, "tool_run"),
        None => (true, "package"),
    };
    if !use_package { return Ok((None, source)); }
    let Some(declared) = presentation.get("error_policy") else { return Ok((None, "package_missing")) };
    let policy: ErrorPolicy = serde_json::from_value(declared.clone())
        .map_err(|e| format!("NATIVE_ERROR_POLICY_INVALID: presentation.json error_policy: {e}"))?;
    policy.validate()?;
    Ok(((!policy.is_strict()).then_some(policy), source))
}

/// UI pictures a game went on without. Interactive play under a lenient
/// policy leaves out the one picture that cannot be drawn, as the Web hosts
/// do; under the strict policy the error stops the run.
#[derive(Debug, Default)]
pub(crate) struct LeftOut {
    pub(crate) lenient: bool,
    seen: std::sync::Mutex<PictureErrors>,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub(crate) struct PictureErrors {
    pub(crate) picture_errors: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) last_picture_error: Option<String>,
}

impl LeftOut {
    /// The value, or None for a picture to leave out.
    pub(crate) fn take<T>(&self, drawn: Result<T, String>) -> Result<Option<T>, String> {
        match drawn {
            Ok(value) => Ok(Some(value)),
            Err(error) if self.lenient => {
                let mut seen = self.seen.lock().unwrap_or_else(|held| held.into_inner());
                seen.picture_errors += 1;
                seen.last_picture_error = Some(error);
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }
    pub(crate) fn errors(&self) -> PictureErrors {
        self.seen.lock().unwrap_or_else(|held| held.into_inner()).clone()
    }
}

/// What a host is told the game went on from: the runtime's errors and the
/// pictures left out, or None while there are none.
pub(crate) fn all(recovered: Option<&RecoveredErrors>, pictures: &PictureErrors) -> Option<Value> {
    let recovered = recovered.filter(|recovered| !recovered.is_empty());
    if recovered.is_none() && pictures.picture_errors == 0 { return None; }
    let mut value = json!(recovered.cloned().unwrap_or_default());
    if pictures.picture_errors > 0 {
        value["picture_errors"] = json!(pictures.picture_errors);
        value["last_picture_error"] = json!(pictures.last_picture_error);
    }
    Some(value)
}

pub(crate) fn report(policy: Option<&ErrorPolicy>, source: &str, recovered: Option<Value>) -> Value {
    json!({"policy": policy.map_or(json!("strict"), |p| json!(p)), "source": source, "recovered_errors": recovered})
}

pub(crate) fn declaration() -> Value {
    json!({"configured_by":"player.presentation.json:error_policy, written into content/presentation.json by game export",
        "interactive":"package policy","tool_runs":"strict (replay, headless, --frames, --seconds, --capture-dir)",
        "override":"--error-policy package|strict","missing_policy":"strict",
        "warning_prefix":"UNONE_PLAYER_RECOVERED ","report":"error_policy {policy, source, recovered_errors}"})
}

/// Turns the snapshot's cumulative counters into at most one warning per kind
/// every five seconds, counting what it skipped.
#[derive(Default)]
pub(crate) struct RecoveryLog {
    seen: [u64; 4],
    last_warn: [Option<Instant>; 4],
    skipped: [u64; 4],
}

impl RecoveryLog {
    pub(crate) fn observe(&mut self, recovered: Option<&RecoveredErrors>, pictures: &PictureErrors, now: Instant) -> Vec<String> {
        let counts = [recovered.map_or(0, |r| r.ui_rejections), recovered.map_or(0, |r| r.script_errors), pictures.picture_errors,
            recovered.map_or(0, |r| r.ui_repairs)];
        let mut lines = Vec::new();
        for kind in 0..4 {
            let added = counts[kind].saturating_sub(self.seen[kind]);
            self.seen[kind] = counts[kind];
            if added == 0 { continue; }
            if self.last_warn[kind].is_some_and(|at| now.duration_since(at) < WARN_INTERVAL) {
                self.skipped[kind] += added;
                continue;
            }
            let more = self.skipped[kind] + added - 1;
            self.skipped[kind] = 0;
            self.last_warn[kind] = Some(now);
            let (label, record) = match kind {
                0 => ("UI publish over capacity; kept the previous screen", json!(recovered.map(|r| &r.last_ui_rejection))),
                1 => ("Game.update error; skipped the rest of that update", json!(recovered.map(|r| &r.last_script_error))),
                3 => ("UI node cannot be drawn as written; mended it or left it out", json!(recovered.map(|r| &r.last_ui_repair))),
                _ => ("UI picture cannot be drawn; left it out", json!(pictures.last_picture_error)),
            };
            let more = if more > 0 { format!(" (+{more} more)") } else { String::new() };
            lines.push(format!("UNONE_PLAYER_RECOVERED {label}{more}: {record}"));
        }
        lines
    }
}

pub(crate) fn warn(line: &str) {
    eprintln!("{line}");
    #[cfg(target_os = "android")]
    unsafe {
        unsafe extern "C" {
            fn __android_log_write(priority: i32, tag: *const std::ffi::c_char, text: *const std::ffi::c_char) -> i32;
        }
        if let Ok(text) = std::ffi::CString::new(line.chars().take(800).collect::<String>()) {
            __android_log_write(5, c"UnoneNativePlayer".as_ptr(), text.as_ptr());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn presentation(policy: Value) -> Value { json!({"bloom": false, "error_policy": policy}) }
    const RELEASE: &str = r#"{"ui_capacity":"keep_previous","script_errors":"continue","max_consecutive_script_errors":60}"#;

    #[test]
    fn interactive_play_runs_the_package_policy_and_tool_runs_stay_strict() {
        let release: Value = serde_json::from_str(RELEASE).unwrap();
        let package = presentation(release.clone());
        let (policy, source) = resolve(None, false, &package).unwrap();
        assert_eq!((serde_json::to_value(policy.unwrap()).unwrap(), source), (release.clone(), "package"));
        assert_eq!(resolve(None, true, &package).unwrap(), (None, "tool_run"));
        assert_eq!(resolve(Some("package"), true, &package).unwrap().1, "flag");
        assert!(resolve(Some("package"), true, &package).unwrap().0.is_some());
        assert_eq!(resolve(Some("strict"), false, &package).unwrap(), (None, "flag"));
        assert_eq!(resolve(None, false, &json!({})).unwrap(), (None, "package_missing"), "an older export stays strict");
        let strict = presentation(json!({"ui_capacity":"fail","script_errors":"fail"}));
        assert_eq!(resolve(None, false, &strict).unwrap().0, None);
        assert!(resolve(Some("lenient"), false, &package).unwrap_err().contains("NATIVE_ERROR_POLICY_INVALID"));
        for bad in [json!({"ui_capacity":"truncate"}), json!({"max_consecutive_script_errors":0}), json!("continue")] {
            assert!(resolve(None, false, &presentation(bad)).unwrap_err().contains("ERROR_POLICY_INVALID"));
        }
    }

    #[test]
    fn warnings_are_rate_limited_per_kind_and_count_what_they_skipped() {
        let mut log = RecoveryLog::default();
        let (start, none) = (Instant::now(), PictureErrors::default());
        let record = |ui: u64, script: u64| RecoveredErrors { ui_rejections: ui, script_errors: script, ..Default::default() };
        assert!(log.observe(None, &none, start).is_empty());
        let first = log.observe(Some(&record(1, 0)), &none, start);
        assert_eq!(first.len(), 1);
        assert!(first[0].starts_with("UNONE_PLAYER_RECOVERED UI publish over capacity; kept the previous screen: "));
        for n in 2..=10 { assert!(log.observe(Some(&record(n, 0)), &none, start + Duration::from_millis(n * 100)).is_empty()); }
        let both = log.observe(Some(&record(11, 1)), &none, start + Duration::from_secs(6));
        assert_eq!(both.len(), 2);
        assert!(both[0].contains("(+9 more)"), "{}", both[0]);
        assert!(both[1].starts_with("UNONE_PLAYER_RECOVERED Game.update error; skipped the rest of that update: "));
        assert!(log.observe(Some(&record(11, 1)), &none, start + Duration::from_secs(20)).is_empty(), "no new recovery, no warning");
        let bad = PictureErrors { picture_errors: 3, last_picture_error: Some("UI_IMAGE_UNAVAILABLE: x".into()) };
        assert_eq!(log.observe(None, &bad, start + Duration::from_secs(21)),
            ["UNONE_PLAYER_RECOVERED UI picture cannot be drawn; left it out (+2 more): \"UI_IMAGE_UNAVAILABLE: x\""]);
    }

    #[test]
    fn a_bad_picture_is_an_error_or_left_out_and_told() {
        let mut left_out = LeftOut::default();
        assert_eq!(left_out.take::<()>(Err("BAD".into())), Err("BAD".into()));
        assert_eq!(all(None, &left_out.errors()), None);
        left_out.lenient = true;
        assert_eq!((left_out.take(Ok(1)), left_out.take::<u8>(Err("BAD".into()))), (Ok(Some(1)), Ok(None)));
        let told = all(None, &left_out.errors()).unwrap();
        assert_eq!((&told["picture_errors"], &told["last_picture_error"], &told["script_errors"]), (&json!(1), &json!("BAD"), &json!(0)));
        let script = RecoveredErrors { script_errors: 2, ..Default::default() };
        assert_eq!(all(Some(&script), &PictureErrors::default()), Some(json!(script)), "as before while no picture is bad");
    }
}
