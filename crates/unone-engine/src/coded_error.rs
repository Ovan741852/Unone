//! An error that names its diagnostic code. It reads exactly as the
//! `CODE: detail` (or bare `CODE`) text it stands for, and a caller that
//! sorts failures by code reads [`CodedError::code`] instead of parsing that text.
use std::{borrow::Cow, fmt};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodedError {
    code: Cow<'static, str>,
    text: String,
}

impl CodedError {
    /// Reads `CODE: detail`.
    pub fn new(code: impl Into<Cow<'static, str>>, detail: impl fmt::Display) -> Self {
        let code = code.into();
        let text = format!("{code}: {detail}");
        Self { code, text }
    }

    /// Reads just `CODE`.
    pub fn bare(code: impl Into<Cow<'static, str>>) -> Self {
        let code = code.into();
        Self { text: code.to_string(), code }
    }

    /// Reads `text`: what an error with this code says once a caller adds to
    /// it, such as the file it was about.
    pub fn with_text(code: impl Into<Cow<'static, str>>, text: impl Into<String>) -> Self {
        Self { code: code.into(), text: text.into() }
    }

    pub fn code(&self) -> &str {
        &self.code
    }
}

impl fmt::Display for CodedError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.text)
    }
}

impl std::error::Error for CodedError {}

/// Hosts that report errors as text keep the same text.
impl From<CodedError> for String {
    fn from(error: CodedError) -> Self {
        error.text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_reads_as_the_coded_text_it_stands_for() {
        let error = CodedError::new("STARTUP_BACKGROUND_INVALID", "startup.background must be a #rrggbb colour: teal");
        assert_eq!(error.code(), "STARTUP_BACKGROUND_INVALID");
        assert_eq!(error.to_string(), "STARTUP_BACKGROUND_INVALID: startup.background must be a #rrggbb colour: teal");
        assert_eq!(String::from(error), "STARTUP_BACKGROUND_INVALID: startup.background must be a #rrggbb colour: teal");
        let bare = CodedError::bare(String::from("SDK_DUPLICATE_PATH"));
        assert_eq!((bare.code(), bare.to_string().as_str()), ("SDK_DUPLICATE_PATH", "SDK_DUPLICATE_PATH"));
        let told = CodedError::with_text("UI_FONT_INVALID", "UI_FONT_INVALID: the font cannot be parsed (font a.ttf)");
        assert_eq!(
            (told.code(), told.to_string().as_str()),
            ("UI_FONT_INVALID", "UI_FONT_INVALID: the font cannot be parsed (font a.ttf)")
        );
    }
}
