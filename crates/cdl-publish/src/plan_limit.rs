//! The 402 answer of a plan limit, as a message that names the reason, the file and the limit.
//!
//! The server checks the limits of the plan of the owner at the first write of a row (the
//! largest file against the per-file limit, the bytes of the row against the storage) and again
//! at each file commit. It answers 402 with `planLimitReason` and the numbers of the refusal.
//! The refusal keeps HTTP 402, so the exit code stays 7.

use cdl_core::{ApiFailure, CliError};
use serde_json::{Map, Value};

/// The status of a plan limit refusal.
pub const STATUS: u16 = 402;

const MAX_FILE_SIZE: &str = "max-file-size";
const STORAGE_QUOTA: &str = "storage-quota";

/// The size of the refused file in a `max-file-size` answer.
pub fn file_size(failure: &ApiFailure) -> Option<u64> {
    number(&failure.extensions, "fileSizeBytes")
}

/// Rewrites the detail of a 402 answer. `download` names the row; `file` is the file whose size
/// the answer names, when the caller knows it.
pub fn explain(failure: ApiFailure, download: &str, file: Option<&str>) -> CliError {
    let numbers = &failure.extensions;
    let bytes = |name: &str| number(numbers, name).map_or_else(|| "?".to_owned(), human_bytes);
    let detail = match failure.reason.as_deref() {
        Some(MAX_FILE_SIZE) => {
            let subject = file.map_or_else(
                || format!("A file in '{download}'"),
                |path| format!("'{path}' in '{download}'"),
            );
            format!(
                "{subject} has {}, and your plan takes files of up to {}. Upgrade the plan or \
                 leave the file out",
                bytes("fileSizeBytes"),
                bytes("limitBytes")
            )
        }
        Some(STORAGE_QUOTA) => format!(
            "'{download}' needs {}, and {} of the {} storage of your plan are in use. Free \
             storage or upgrade the plan",
            bytes("neededBytes"),
            bytes("usedBytes"),
            bytes("limitBytes")
        ),
        _ => format!("'{download}': {}", failure.detail),
    };
    CliError::Api(Box::new(ApiFailure { detail, ..failure }))
}

fn number(extensions: &Map<String, Value>, name: &str) -> Option<u64> {
    extensions.get(name).and_then(Value::as_u64)
}

/// `1.5 GiB`, or the plain count below 1 KiB.
fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KiB", "MiB", "GiB", "TiB"];
    if bytes < 1024 {
        return format!("{bytes} bytes");
    }
    #[expect(clippy::cast_precision_loss, reason = "one decimal of a size needs no exact value")]
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refusal(body: Value) -> ApiFailure {
        let Value::Object(extensions) = body else { panic!("an object") };
        let reason = extensions.get("planLimitReason").and_then(Value::as_str).map(str::to_owned);
        ApiFailure {
            status: STATUS,
            method: "PUT".to_owned(),
            path: "/content/v1/creations/x/package-plans/y/downloads/z".to_owned(),
            detail: "This file is larger than your current plan allows.".to_owned(),
            reason,
            extensions,
        }
    }

    #[test]
    fn names_the_file_the_size_and_the_limit_of_a_refused_file() {
        let failure = refusal(serde_json::json!({
            "planLimitReason": "max-file-size", "limitBytes": 104_857_600_u64,
            "fileSizeBytes": 3_221_225_472_u64
        }));
        assert_eq!(file_size(&failure), Some(3_221_225_472));
        let error = explain(failure, "Game [Windows x64]", Some("data/big.pak"));
        assert_eq!(error.exit_code(), 7);
        let text = error.to_string();
        assert!(text.contains("'data/big.pak' in 'Game [Windows x64]' has 3.0 GiB"), "{text}");
        assert!(text.contains("files of up to 100.0 MiB"), "{text}");
        assert!(text.ends_with("[max-file-size]"), "{text}");
    }

    #[test]
    fn names_the_download_and_the_storage_of_a_full_plan() {
        let failure = refusal(serde_json::json!({
            "planLimitReason": "storage-quota", "usedBytes": 900, "neededBytes": 2048,
            "limitBytes": 1024
        }));
        let text = explain(failure, "Soundtrack", None).to_string();
        assert!(text.contains("'Soundtrack' needs 2.0 KiB"), "{text}");
        assert!(text.contains("900 bytes of the 1.0 KiB storage"), "{text}");
        assert!(text.ends_with("[storage-quota]"), "{text}");
    }
}
