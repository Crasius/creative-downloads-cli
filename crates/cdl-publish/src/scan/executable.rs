//! Which files the published archive marks executable (mode 0755 in Linux and Mac ZIP entries).
//!
//! On Unix the mode bit decides: a file with any execute bit is executable. Windows has no such
//! bit, so there the tool applies the rule of the Studio's browser upload:
//! `.sh` and `.command` scripts, and files without an extension or with a native-binary extension
//! whose first 4 KiB carry an ELF, Mach-O or PE header. A Windows CI that publishes a Linux build
//! therefore keeps the execute bit of its ELF binaries.

use std::fs::Metadata;
use std::path::Path;

pub fn is_executable(path: &Path, relative: &str, metadata: &Metadata) -> bool {
    mode_bit(metadata).unwrap_or_else(|| header_rule(path, relative, metadata))
}

#[cfg(unix)]
#[expect(
    clippy::unnecessary_wraps,
    reason = "one signature for both platforms; Windows has no bit"
)]
fn mode_bit(metadata: &Metadata) -> Option<bool> {
    use std::os::unix::fs::PermissionsExt;
    Some(metadata.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn mode_bit(_metadata: &Metadata) -> Option<bool> {
    None
}

const HEADER_BYTES: u64 = 4096;
const HEADER_EXTENSIONS: [&str; 8] =
    ["exe", "so", "dylib", "bin", "x86_64", "x86", "aarch64", "arm64"];
const SCRIPT_EXTENSIONS: [&str; 2] = ["sh", "command"];

fn header_rule(path: &Path, relative: &str, metadata: &Metadata) -> bool {
    let extension = extension_of(relative);
    if SCRIPT_EXTENSIONS.contains(&extension.as_str()) {
        return true;
    }
    let is_candidate = extension.is_empty() || HEADER_EXTENSIONS.contains(&extension.as_str());
    is_candidate
        && metadata.len() > 0
        && read_head(path).is_some_and(|head| has_native_header(&head))
}

fn extension_of(relative: &str) -> String {
    let name = relative.rsplit('/').next().unwrap_or(relative);
    match name.rfind('.') {
        Some(dot) if dot > 0 && dot + 1 < name.len() => name[dot + 1..].to_ascii_lowercase(),
        _ => String::new(),
    }
}

fn read_head(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    let mut head = Vec::with_capacity(4096);
    file.take(HEADER_BYTES).read_to_end(&mut head).ok()?;
    Some(head)
}

/// ELF, Mach-O (both byte orders, 32 and 64 bit, universal) or a DOS stub that points at a PE header.
pub fn has_native_header(head: &[u8]) -> bool {
    if head.len() > 20 && head.starts_with(b"\x7fELF") {
        return true;
    }
    if let Some(magic) = read_u32(head, 0) {
        let is_mach_o = matches!(
            magic,
            0xfeed_face | 0xfeed_facf | 0xcefa_edfe | 0xcffa_edfe | 0xbeba_feca | 0xcafe_babe
        );
        if is_mach_o && head.len() >= 8 {
            return true;
        }
    }
    if head.len() <= 0x40 || !head.starts_with(b"MZ") {
        return false;
    }
    let Some(offset) = read_u32(head, 0x3c).and_then(|value| usize::try_from(value).ok()) else {
        return false;
    };
    offset > 0
        && offset.checked_add(6).is_some_and(|end| end < head.len())
        && head.get(offset..offset + 4) == Some(b"PE\0\0".as_slice())
}

fn read_u32(bytes: &[u8], at: usize) -> Option<u32> {
    let slice = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(slice.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_elf_mach_o_and_pe_headers() {
        let mut elf = b"\x7fELF".to_vec();
        elf.resize(64, 0);
        assert!(has_native_header(&elf));

        let mut mach_o = 0xfeed_facf_u32.to_le_bytes().to_vec();
        mach_o.resize(64, 0);
        assert!(has_native_header(&mach_o));

        let mut pe = vec![0_u8; 0x100];
        pe[0] = b'M';
        pe[1] = b'Z';
        pe[0x3c..0x40].copy_from_slice(&0x80_u32.to_le_bytes());
        pe[0x80..0x84].copy_from_slice(b"PE\0\0");
        assert!(has_native_header(&pe));
    }

    #[test]
    fn ignores_text_and_short_files() {
        assert!(!has_native_header(b"#!/bin/sh\necho hello\n"));
        assert!(!has_native_header(b"\x7fELF"));
        let mut dos_without_pe = vec![0_u8; 0x100];
        dos_without_pe[0] = b'M';
        dos_without_pe[1] = b'Z';
        dos_without_pe[0x3c..0x40].copy_from_slice(&0xf0_u32.to_le_bytes());
        assert!(!has_native_header(&dos_without_pe));
    }

    #[test]
    fn reads_the_extension_of_the_file_name() {
        assert_eq!(extension_of("bin/Run.SH"), "sh");
        assert_eq!(extension_of("bin/.profile"), "");
        assert_eq!(extension_of("lib.so"), "so");
        assert_eq!(extension_of("archive."), "");
    }
}
