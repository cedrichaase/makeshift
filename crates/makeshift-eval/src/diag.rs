//! Evaluation diagnostics (spec §14): a primary span, a plain message, and
//! optionally a label, secondary spans and a help line.

use makeshift_syntax::TextRange;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Diagnostic {
    pub level: Level,
    pub message: String,
    pub range: TextRange,
    pub label: Option<String>,
    pub help: Option<String>,
    pub secondary: Vec<(TextRange, String)>,
    /// Further explanation printed before the help, one entry per note
    /// (an entry may span lines).
    pub notes: Vec<String>,
}

impl Diagnostic {
    pub fn error(message: impl Into<String>, range: TextRange) -> Self {
        Diagnostic {
            level: Level::Error,
            message: message.into(),
            range,
            label: None,
            help: None,
            secondary: Vec::new(),
            notes: Vec::new(),
        }
    }

    pub fn warning(message: impl Into<String>, range: TextRange) -> Self {
        Diagnostic {
            level: Level::Warning,
            ..Diagnostic::error(message, range)
        }
    }

    pub fn with_label(mut self, l: impl Into<String>) -> Self {
        self.label = Some(l.into());
        self
    }

    pub fn with_help(mut self, h: impl Into<String>) -> Self {
        self.help = Some(h.into());
        self
    }

    pub fn with_note(mut self, n: impl Into<String>) -> Self {
        self.notes.push(n.into());
        self
    }

    pub fn with_secondary(mut self, range: TextRange, msg: impl Into<String>) -> Self {
        self.secondary.push((range, msg.into()));
        self
    }

    pub fn is_error(&self) -> bool {
        self.level == Level::Error
    }
}

impl std::fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)?;
        if let Some(l) = &self.label {
            write!(f, " ({l})")?;
        }
        Ok(())
    }
}

/// An error ends its top-level statement (the evaluator then goes on with
/// the next one, `Evaluator::run`); warnings are collected.
pub type EResult<T> = Result<T, Box<Diagnostic>>;

pub fn err<T>(message: impl Into<String>, range: TextRange) -> EResult<T> {
    Err(Box::new(Diagnostic::error(message, range)))
}
