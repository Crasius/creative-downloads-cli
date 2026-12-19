//! A Markdown source of a rich-text field (a post body, an about page): its text, the folder that
//! its image paths start from, and the name that messages use for it.

use std::io::Read as _;
use std::path::{Path, PathBuf};

use cdl_core::{CliError, Result};

#[derive(Debug)]
pub struct MarkdownSource {
    pub text: String,
    /// The folder of the file, or the working folder for stdin.
    pub base: PathBuf,
    /// The file name as given, or `stdin`.
    pub label: String,
}

impl MarkdownSource {
    /// Names the source in a conversion error, which starts with the line.
    pub fn locate(&self, error: CliError) -> CliError {
        match error {
            CliError::Input(message) => CliError::Input(format!("{}: {message}", self.label)),
            other => other,
        }
    }
}

/// Reads a Markdown source: a file, stdin, or nothing.
pub async fn read(file: Option<&Path>, stdin: bool) -> Result<Option<MarkdownSource>> {
    if let Some(file) = file {
        let text = tokio::fs::read_to_string(file)
            .await
            .map_err(|error| CliError::Input(format!("cannot read {}: {error}", file.display())))?;
        // A file in the working folder has an empty parent, so its images keep the path as written.
        let base = file.parent().map(Path::to_path_buf).unwrap_or_default();
        return Ok(Some(MarkdownSource { text, base, label: file.display().to_string() }));
    }
    if stdin {
        // A blocking read on the blocking pool: the workspace tokio has no `io-std` feature.
        let text = tokio::task::spawn_blocking(|| {
            let mut text = String::new();
            std::io::stdin().read_to_string(&mut text).map(|_| text)
        })
        .await
        .map_err(|error| CliError::Input(format!("cannot read stdin: {error}")))??;
        return Ok(Some(MarkdownSource { text, base: PathBuf::new(), label: "stdin".to_owned() }));
    }
    Ok(None)
}
