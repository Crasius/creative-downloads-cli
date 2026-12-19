//! All terminal output of the tool. Commands never print directly (the workspace denies the print
//! macros elsewhere); they hand a value to [`Output::emit`].
//!
//! - stdout carries the result: a table or fields for people, one JSON document with `--output json`.
//!   Pipelines read stdout, so nothing else goes there.
//! - stderr carries progress and status lines, which `--quiet` silences.

#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "the one module that writes to the terminal"
)]

use std::io::IsTerminal;

use clap::ValueEnum;
use comfy_table::presets::UTF8_FULL_CONDENSED;
use comfy_table::{ContentArrangement, Table};
use serde::Serialize;

use cdl_core::Result;

/// The result format on stdout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Format {
    /// Tables and fields for people.
    Human,
    /// One JSON document per command, for scripts and pipelines.
    Json,
}

/// What a command shows to a person; the JSON form is the serialized value itself.
#[derive(Debug)]
pub enum Human {
    /// Rows under a header.
    Table { headers: Vec<&'static str>, rows: Vec<Vec<String>> },
    /// Label and value pairs.
    Fields(Vec<(&'static str, String)>),
    /// A sentence.
    Text(String),
}

#[derive(Debug, Clone, Copy)]
pub struct Output {
    format: Format,
    quiet: bool,
    stderr_is_terminal: bool,
}

impl Output {
    pub fn new(format: Format, quiet: bool) -> Self {
        Self { format, quiet, stderr_is_terminal: std::io::stderr().is_terminal() }
    }

    /// Whether progress bars make sense: a person watches stderr.
    pub fn shows_progress(self) -> bool {
        !self.quiet && self.stderr_is_terminal
    }

    /// Prints the result of a command.
    pub fn emit<T: Serialize>(self, value: &T, human: impl FnOnce(&T) -> Human) -> Result<()> {
        match self.format {
            Format::Json => {
                let text = serde_json::to_string_pretty(value)?;
                println!("{text}");
            }
            Format::Human => print_human(human(value)),
        }
        Ok(())
    }

    /// A status line on stderr, for example "Signed in as ...".
    pub fn status(self, message: impl AsRef<str>) {
        if !self.quiet {
            eprintln!("{}", message.as_ref());
        }
    }

    /// A warning on stderr; `--quiet` does not hide it.
    #[expect(clippy::unused_self, reason = "commands reach every terminal line through the output")]
    pub fn warn(self, message: impl AsRef<str>) {
        eprintln!("warning: {}", message.as_ref());
    }
}

/// Connects the status lines of `cdl-auth` (sign-in prompts, token rotation) to the terminal.
impl cdl_auth::Reporter for Output {
    fn status(&self, message: &str) {
        Output::status(*self, message);
    }

    fn prompt(&self, message: &str) {
        eprintln!("{message}");
    }

    fn warn(&self, message: &str) {
        Output::warn(*self, message);
    }
}

/// Prints an error that ends the process.
pub fn print_error(message: &str) {
    eprintln!("error: {message}");
}

fn print_human(human: Human) {
    match human {
        Human::Table { headers, rows } => {
            if rows.is_empty() {
                println!("(none)");
                return;
            }
            let mut table = Table::new();
            table
                .load_style(UTF8_FULL_CONDENSED)
                .set_content_arrangement(ContentArrangement::Dynamic);
            table.set_header(headers);
            for row in rows {
                table.add_row(row);
            }
            println!("{table}");
        }
        Human::Fields(fields) => {
            let width = fields.iter().map(|(label, _)| label.len()).max().unwrap_or(0);
            for (label, value) in fields {
                println!("{label:<width$}  {value}");
            }
        }
        Human::Text(text) => println!("{text}"),
    }
}

/// An optional value for a human table cell.
pub fn or_dash<T: ToString>(value: Option<T>) -> String {
    value.map_or_else(|| "-".to_owned(), |value| value.to_string())
}

/// A byte count in binary units, for example `1.5 GiB`.
pub fn bytes(value: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    #[expect(clippy::cast_precision_loss, reason = "a display value with one decimal")]
    let mut amount = value as f64;
    let mut unit = 0;
    while amount >= 1024.0 && unit < UNITS.len() - 1 {
        amount /= 1024.0;
        unit += 1;
    }
    let label = UNITS.get(unit).copied().unwrap_or("B");
    if unit == 0 { format!("{value} B") } else { format!("{amount:.1} {label}") }
}

#[cfg(test)]
mod tests {
    #[test]
    fn formats_binary_units() {
        assert_eq!(super::bytes(512), "512 B");
        assert_eq!(super::bytes(1536), "1.5 KiB");
        assert_eq!(super::bytes(10 * 1024 * 1024), "10.0 MiB");
    }
}
