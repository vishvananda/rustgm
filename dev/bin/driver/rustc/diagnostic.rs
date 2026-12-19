//! rustc's diagnostic formats for invocations without a course mode.
//!
//! Every diagnostic is written to standard error in the format the command
//! line selects: rustc's human text (`error[E0554]: …` and ` --> path:line:col`
//! over the source line and a caret line), its one-line short text, or one
//! JSON message object per line, whose `rendered` text Cargo relays. A
//! position names the file as the crate opened it, which is the name rustc
//! gives it. The wording is `RustGM`'s; a code is given only where the
//! diagnostic itself names one.
use std::fmt::Write as _;
use std::io::{IsTerminal, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use super::command::{Command, Input};
use super::session::STDIN;
use crate::driver::source_graph::WarningSink;
use crate::names;

/// `--error-format`.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Format {
    #[default]
    Human,
    Short,
    Json,
}

/// The diagnostic options of one command line.
#[derive(Clone, Copy, Default)]
pub(super) struct Settings {
    pub(super) format: Format,
    // `--json=diagnostic-short`: JSON objects render the short text.
    pub(super) short_rendering: bool,
    // `--json=diagnostic-rendered-ansi`: JSON objects render with colours.
    pub(super) ansi_rendering: bool,
    pub(super) color: Color,
}

/// `--color`.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Color {
    #[default]
    Auto,
    Always,
    Never,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Level {
    Error,
    Warning,
}

impl Level {
    fn name(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
        }
    }

    // rustc's colours: bright red for errors, yellow for warnings.
    fn style(self) -> &'static str {
        match self {
            Self::Error => "\x1b[1m\x1b[91m",
            Self::Warning => "\x1b[1m\x1b[33m",
        }
    }
}

const BOLD: &str = "\x1b[1m";
const BLUE: &str = "\x1b[1m\x1b[94m";
const RESET: &str = "\x1b[0m";

/// A diagnostic's code: an error code such as `E0554`, or a lint's name.
struct Code {
    name: String,
    // Error codes appear in the header and the `--explain` note; lint names
    // only in the JSON object.
    error: bool,
}

/// The primary span: one line of one file.
struct Span {
    file_name: String,
    byte_start: usize,
    byte_end: usize,
    line: usize,
    column_start: usize,
    column_end: usize,
    text: String,
}

struct Diagnostic {
    level: Level,
    code: Option<Code>,
    message: String,
    span: Option<Span>,
}

impl Diagnostic {
    fn plain(level: Level, message: String) -> Self {
        Self {
            level,
            code: None,
            message,
            span: None,
        }
    }
}

/// Writes one command line's diagnostics and counts them for rustc's
/// closing summary.
pub(super) struct Emitter {
    settings: Settings,
    // The crate root as given; once it is read, standard input when it is
    // the root, and the crate's name, which the root may declare.
    root: Option<PathBuf>,
    stdin: OnceLock<Vec<u8>>,
    crate_name: OnceLock<String>,
    errors: AtomicUsize,
    warnings: AtomicUsize,
    codes: Mutex<Vec<String>>,
}

impl Emitter {
    /// rustc's human format, for errors found before the command line
    /// chose another.
    pub(super) fn early() -> Self {
        Self::with(Settings::default(), None)
    }

    pub(super) fn new(command: &Command) -> Self {
        let root = match &command.input {
            Some(Input::File(path)) => Some(path.clone()),
            Some(Input::Stdin) => Some(PathBuf::from(STDIN)),
            None => None,
        };
        Self::with(command.diagnostics, root)
    }

    fn with(settings: Settings, root: Option<PathBuf>) -> Self {
        Self {
            settings,
            root,
            stdin: OnceLock::new(),
            crate_name: OnceLock::new(),
            errors: AtomicUsize::new(0),
            warnings: AtomicUsize::new(0),
            codes: Mutex::new(Vec::new()),
        }
    }

    /// What reading the crate root settled: standard input, for positions
    /// in it, and the crate's name, which tells its errors from others'.
    pub(super) fn read_input(&self, command: &Command) {
        if let Some(bytes) = &command.stdin {
            let _ = self.stdin.set(bytes.clone());
        }
        if let Ok(name) = command.crate_name() {
            let _ = self.crate_name.set(name);
        }
    }

    /// An error with no source position, such as a usage error.
    pub(super) fn error(&self, message: &str) {
        self.emit(&Diagnostic::plain(Level::Error, message.into()));
    }

    /// A warning with no source position.
    pub(super) fn warning(&self, message: &str) {
        self.emit(&Diagnostic::plain(Level::Warning, message.into()));
    }

    /// An error at a position in the source of crate `crate_name`.
    pub(super) fn source_error(
        &self,
        message: &str,
        position: Option<names::SourcePosition<'_>>,
        crate_name: Option<&str>,
    ) {
        let (code, message) = error_code(message);
        self.emit(&Diagnostic {
            level: Level::Error,
            code: code.map(|name| Code {
                name: name.into(),
                error: true,
            }),
            message: message.into(),
            span: position.and_then(|position| self.locate(position, crate_name)),
        });
    }

    /// rustc's closing summary: the number of errors and warnings, and
    /// where to read about each error code.
    pub(super) fn summary(&self) {
        let errors = self.errors.load(Ordering::Relaxed);
        let warnings = self.warnings.load(Ordering::Relaxed);
        let warned = match warnings {
            0 => None,
            1 => Some("1 warning emitted".to_owned()),
            count => Some(format!("{count} warnings emitted")),
        };
        if errors == 0 {
            if let Some(warned) = warned {
                write(&self.render(&Diagnostic::plain(Level::Warning, warned)));
            }
            return;
        }
        let plural = if errors == 1 { "" } else { "s" };
        let mut message = format!("aborting due to {errors} previous error{plural}");
        if let Some(warned) = warned {
            message.push_str("; ");
            message.push_str(&warned);
        }
        write(&self.render(&Diagnostic::plain(Level::Error, message)));
        let codes = self
            .codes
            .lock()
            .map(|codes| codes.clone())
            .unwrap_or_default();
        if let Some(first) = codes.first()
            && !self.short()
        {
            let mut note = String::new();
            if codes.len() > 1 {
                let _ = writeln!(
                    note,
                    "Some errors have detailed explanations: {}.",
                    codes.join(", ")
                );
                let _ = write!(
                    note,
                    "For more information about an error, try `rustc --explain {first}`."
                );
            } else {
                let _ = write!(
                    note,
                    "For more information about this error, try `rustc --explain {first}`."
                );
            }
            write(&self.failure_note(&note));
        }
    }

    /// rustc's last line, `level: failure-note`, which carries no count.
    fn failure_note(&self, note: &str) -> String {
        let rendered = if self.color() {
            format!("{BOLD}{note}{RESET}\n")
        } else {
            format!("{note}\n")
        };
        if self.settings.format == Format::Json {
            format!(
                "{{\"$message_type\":\"diagnostic\",\"message\":{},\"code\":null,\
                 \"level\":\"failure-note\",\"spans\":[],\"children\":[],\"rendered\":{}}}\n",
                json_string(note),
                json_string(&rendered)
            )
        } else {
            rendered
        }
    }

    /// The diagnostic as this command line writes it.
    fn render(&self, diagnostic: &Diagnostic) -> String {
        let rendered = if self.short() {
            render_short(diagnostic)
        } else {
            render_human(diagnostic, self.color())
        };
        if self.settings.format == Format::Json {
            json_object(diagnostic, &rendered)
        } else {
            rendered
        }
    }

    fn short(&self) -> bool {
        match self.settings.format {
            Format::Short => true,
            Format::Json => self.settings.short_rendering,
            Format::Human => false,
        }
    }

    fn color(&self) -> bool {
        match self.settings.format {
            Format::Json => self.settings.ansi_rendering,
            Format::Human | Format::Short => match self.settings.color {
                Color::Always => true,
                Color::Never => false,
                Color::Auto => std::io::stderr().is_terminal(),
            },
        }
    }

    fn emit(&self, diagnostic: &Diagnostic) {
        match diagnostic.level {
            Level::Error => self.errors.fetch_add(1, Ordering::Relaxed),
            Level::Warning => self.warnings.fetch_add(1, Ordering::Relaxed),
        };
        if let Some(code) = diagnostic.code.as_ref().filter(|code| code.error)
            && let Ok(mut codes) = self.codes.lock()
            && !codes.contains(&code.name)
        {
            codes.push(code.name.clone());
            codes.sort();
        }
        write(&self.render(diagnostic));
    }

    /// The span at `position`: its file is the path the crate opened it by,
    /// or the crate root given on the command line for the root file.
    fn locate(
        &self,
        position: names::SourcePosition<'_>,
        crate_name: Option<&str>,
    ) -> Option<Span> {
        let root_crate =
            crate_name.is_none() || crate_name == self.crate_name.get().map(String::as_str);
        let path: &Path = match position.path {
            Some(path) => path,
            None if position.file == 0 && root_crate => self.root.as_deref()?,
            None => return None,
        };
        let bytes = if path == Path::new(STDIN) {
            self.stdin.get()?.clone()
        } else {
            std::fs::read(path).ok()?
        };
        // The compiler's own reading: newlines normalized as it lexed them.
        let source = crate::source::Source::from_bytes(bytes).ok()?;
        let text = source.text();
        let offset = usize::try_from(position.offset).ok()?.min(text.len());
        let offset = (0..=offset).rev().find(|&at| text.is_char_boundary(at))?;
        let line_start = text[..offset].rfind('\n').map_or(0, |at| at + 1);
        let line_end = text[offset..]
            .find('\n')
            .map_or(text.len(), |at| offset + at);
        let length = token_length(&text[offset..line_end]);
        let column_start = text[line_start..offset].chars().count() + 1;
        Some(Span {
            file_name: path.to_string_lossy().into_owned(),
            byte_start: offset,
            byte_end: offset + length,
            line: text[..offset].matches('\n').count() + 1,
            column_start,
            column_end: column_start + text[offset..offset + length].chars().count(),
            text: text[line_start..line_end].to_owned(),
        })
    }
}

impl WarningSink for Emitter {
    fn warn(&self, warnings: &[names::Warning]) -> std::io::Result<()> {
        for warning in warnings {
            let diagnostic = warning.diagnostic();
            self.emit(&Diagnostic {
                level: Level::Warning,
                code: Some(Code {
                    name: warning.code().name().into(),
                    error: false,
                }),
                message: diagnostic.message().into(),
                span: diagnostic
                    .source_position()
                    .and_then(|position| self.locate(position, None)),
            });
        }
        Ok(())
    }
}

fn write(text: &str) {
    // A diagnostic that cannot be written has nowhere else to go.
    let _ = std::io::stderr().lock().write_all(text.as_bytes());
}

/// A message that begins with an error code, `E0554: …`, carries it.
fn error_code(message: &str) -> (Option<&str>, &str) {
    match message.split_once(": ") {
        Some((code, rest))
            if code.len() == 5
                && code.starts_with('E')
                && code[1..].bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            (Some(code), rest)
        }
        _ => (None, message),
    }
}

/// The length of the token that begins `text`: a word, a string literal or
/// one character, which is what the caret line underlines.
fn token_length(text: &str) -> usize {
    let mut characters = text.char_indices();
    let Some((_, first)) = characters.next() else {
        return 0;
    };
    if first.is_alphanumeric() || first == '_' {
        return characters
            .find(|(_, letter)| !(letter.is_alphanumeric() || *letter == '_'))
            .map_or(text.len(), |(at, _)| at);
    }
    if first == '"' {
        let mut escaped = false;
        for (at, letter) in characters {
            match letter {
                '\\' if !escaped => escaped = true,
                '"' if !escaped => return at + 1,
                _ => escaped = false,
            }
        }
        return text.len();
    }
    first.len_utf8()
}

fn header(diagnostic: &Diagnostic, color: bool) -> String {
    let mut label = diagnostic.level.name().to_owned();
    if let Some(code) = diagnostic.code.as_ref().filter(|code| code.error) {
        let _ = write!(label, "[{}]", code.name);
    }
    if color {
        format!(
            "{}{label}{RESET}{BOLD}: {}{RESET}",
            diagnostic.level.style(),
            diagnostic.message
        )
    } else {
        format!("{label}: {}", diagnostic.message)
    }
}

/// rustc's human text: the header, then the primary span's file and the
/// line it covers, underlined; a blank line ends it.
fn render_human(diagnostic: &Diagnostic, color: bool) -> String {
    let mut out = header(diagnostic, color);
    out.push('\n');
    if let Some(span) = &diagnostic.span {
        let number = span.line.to_string();
        let pad = " ".repeat(number.len());
        let (blue, caret, reset) = if color {
            (BLUE, diagnostic.level.style(), RESET)
        } else {
            ("", "", "")
        };
        // Tabs display as four spaces, as rustc shows them.
        let shown = span.text.replace('\t', "    ");
        let before: usize = span
            .text
            .chars()
            .take(span.column_start - 1)
            .map(|letter| if letter == '\t' { 4 } else { 1 })
            .sum();
        let carets = "^".repeat((span.column_end - span.column_start).max(1));
        let _ = writeln!(
            out,
            "{pad}{blue}--> {reset}{}:{}:{}",
            span.file_name, span.line, span.column_start
        );
        let _ = writeln!(out, "{pad} {blue}|{reset}");
        let _ = writeln!(out, "{blue}{number}{reset} {blue}|{reset} {shown}");
        let _ = writeln!(
            out,
            "{pad} {blue}|{reset} {}{caret}{carets}{reset}",
            " ".repeat(before)
        );
    }
    out.push('\n');
    out
}

/// rustc's short text: `path:line:col: level: message`.
fn render_short(diagnostic: &Diagnostic) -> String {
    let header = header(diagnostic, false);
    match &diagnostic.span {
        Some(span) => format!(
            "{}:{}:{}: {header}\n",
            span.file_name, span.line, span.column_start
        ),
        None => format!("{header}\n"),
    }
}

/// One rustc message object, on one line.
fn json_object(diagnostic: &Diagnostic, rendered: &str) -> String {
    let code = diagnostic.code.as_ref().map_or_else(
        || "null".to_owned(),
        |code| {
            format!(
                "{{\"code\":{},\"explanation\":null}}",
                json_string(&code.name)
            )
        },
    );
    let spans = diagnostic.span.as_ref().map_or_else(String::new, |span| {
        format!(
            "{{\"file_name\":{},\"byte_start\":{},\"byte_end\":{},\"line_start\":{line},\
             \"line_end\":{line},\"column_start\":{},\"column_end\":{},\"is_primary\":true,\
             \"text\":[{{\"text\":{},\"highlight_start\":{},\"highlight_end\":{}}}],\
             \"label\":null,\"suggested_replacement\":null,\"suggestion_applicability\":null,\
             \"expansion\":null}}",
            json_string(&span.file_name),
            span.byte_start,
            span.byte_end,
            span.column_start,
            span.column_end,
            json_string(&span.text),
            span.column_start,
            span.column_end,
            line = span.line,
        )
    });
    format!(
        "{{\"$message_type\":\"diagnostic\",\"message\":{},\"code\":{code},\"level\":\"{}\",\
         \"spans\":[{spans}],\"children\":[],\"rendered\":{}}}\n",
        json_string(&diagnostic.message),
        diagnostic.level.name(),
        json_string(rendered)
    )
}

pub(super) fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            control if u32::from(control) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(control));
            }
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::{
        Code, Diagnostic, Level, Span, error_code, render_human, render_short, token_length,
    };

    fn mismatch() -> Diagnostic {
        Diagnostic {
            level: Level::Error,
            code: Some(Code {
                name: "E0308".into(),
                error: true,
            }),
            message: "mismatched types".into(),
            span: Some(Span {
                file_name: "te.rs".into(),
                byte_start: 28,
                byte_end: 32,
                line: 2,
                column_start: 5,
                column_end: 9,
                text: "    \"no\"".into(),
            }),
        }
    }

    #[test]
    fn human_and_short_text_follow_rustc() {
        assert_eq!(
            render_human(&mismatch(), false),
            "error[E0308]: mismatched types\n --> te.rs:2:5\n  |\n2 |     \"no\"\n  |     ^^^^\n\n"
        );
        assert_eq!(
            render_short(&mismatch()),
            "te.rs:2:5: error[E0308]: mismatched types\n"
        );
        let mut tabbed = mismatch();
        if let Some(span) = &mut tabbed.span {
            span.text = "\tlet x: u32 = \"a\";".into();
            span.line = 11;
            span.column_start = 15;
            span.column_end = 18;
        }
        assert_eq!(
            render_human(&tabbed, false),
            "error[E0308]: mismatched types\n  --> te.rs:11:15\n   |\n11 |     let x: u32 = \"a\";\n   |                  ^^^\n\n"
        );
    }

    #[test]
    fn codes_and_carets_come_from_the_diagnostic() {
        assert_eq!(
            error_code("E0554: `#![feature]` may not be used"),
            (Some("E0554"), "`#![feature]` may not be used")
        );
        assert_eq!(
            error_code("mismatched types: x"),
            (None, "mismatched types: x")
        );
        assert_eq!(token_length("\"a\\\"b\" + 1"), 6);
        assert_eq!(token_length("value + 1"), 5);
        assert_eq!(token_length("+ 1"), 1);
        assert_eq!(token_length(""), 0);
    }
}
