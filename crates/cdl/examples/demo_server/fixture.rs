//! The demo build of "Lantern Keep": the folder that the publish recordings send.
//!
//! [`FILES`] lists the build. A binary file holds pseudo-random bytes from its own seed, so every
//! run writes the same build, and two files with one seed hold the same bytes (the trailer also
//! ships as the intro movie, so it uploads once). The files marked [`Previous::Same`] are unchanged
//! since version 3: the package template names them with their content hash, so they carry over.
//! [`CHANGED_SINCE_PREVIOUS`] holds the version 3 form of the files that the new build changes.

use std::fs::File;
use std::io::{self, Write};
use std::path::Path;

use cdl_publish::identity::{hash_file, integrity_hash};

/// The chunk size of the demo server, the one of the real service.
pub const CHUNK_SIZE: u64 = 10 * 1024 * 1024;

/// What a file of the demo build holds.
#[derive(Debug, Clone, Copy)]
pub enum Content {
    /// `size` pseudo-random bytes from `seed`.
    Random {
        size: u64,
        seed: u64,
    },
    Text(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Plain,
    Executable,
}

/// How a file compares with the file at the same path in version 3.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Previous {
    /// Version 3 stores the same bytes, so the file carries over.
    Same,
    /// The file is new or changed, so the publish uploads it.
    Differs,
}

#[derive(Debug, Clone, Copy)]
pub struct DemoFile {
    pub path: &'static str,
    pub content: Content,
    pub mode: Mode,
    pub previous: Previous,
}

impl DemoFile {
    const fn random(path: &'static str, size: u64, seed: u64) -> Self {
        Self {
            path,
            content: Content::Random { size, seed },
            mode: Mode::Plain,
            previous: Previous::Differs,
        }
    }

    const fn text(path: &'static str, text: &'static str) -> Self {
        Self { path, content: Content::Text(text), mode: Mode::Plain, previous: Previous::Differs }
    }

    const fn executable(self) -> Self {
        Self { mode: Mode::Executable, ..self }
    }

    const fn unchanged(self) -> Self {
        Self { previous: Previous::Same, ..self }
    }
}

/// A file of version 3 that the new build holds unchanged.
#[derive(Debug, Clone)]
pub struct PreviousFile {
    pub path: String,
    pub size: u64,
    pub mode: Mode,
    pub integrity: String,
}

/// A file of version 3 that the new build changes: another size, other bytes.
#[derive(Debug, Clone, Copy)]
pub struct ChangedFile {
    pub path: &'static str,
    pub size: u64,
    pub mode: Mode,
}

pub const FILES: [DemoFile; 9] = [
    DemoFile::random("lantern-keep", 44_782_976, 1).executable(),
    DemoFile::random("data/levels.pak", 61_874_288, 2),
    DemoFile::random("data/textures.pak", 196_421_632, 3).unchanged(),
    DemoFile::random("data/audio.pak", 88_604_160, 4).unchanged(),
    DemoFile::random("data/intro.webm", 19_134_567, 5),
    DemoFile::random("extras/trailer.webm", 19_134_567, 5),
    DemoFile::random("lib/liblantern-physics.so", 6_398_976, 6).unchanged(),
    DemoFile::text("README.txt", README),
    DemoFile::text("LICENSE.txt", LICENSE).unchanged(),
];

pub const CHANGED_SINCE_PREVIOUS: [ChangedFile; 3] = [
    ChangedFile { path: "lantern-keep", size: 43_908_352, mode: Mode::Executable },
    ChangedFile { path: "data/levels.pak", size: 52_118_765, mode: Mode::Plain },
    ChangedFile { path: "README.txt", size: 412, mode: Mode::Plain },
];

const README: &str = "Lantern Keep 0.9 beta\n\
\n\
Start the game with ./lantern-keep. Saves go to ~/.local/share/lantern-keep.\n\
Report bugs in the Northwind Insiders community.\n";

const LICENSE: &str = "Copyright 2026 Northwind Studio.\n\
\n\
You may play this game and share screenshots and videos of it.\n\
You may not sell or redistribute the game files.\n";

pub fn write(folder: &Path) -> io::Result<()> {
    for file in &FILES {
        let path = folder.join(file.path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut output = io::BufWriter::new(File::create(&path)?);
        match file.content {
            Content::Random { size, seed } => write_random(&mut output, size, seed)?,
            Content::Text(text) => output.write_all(text.as_bytes())?,
        }
        output.flush()?;
        if file.mode == Mode::Executable {
            mark_executable(&path)?;
        }
    }
    Ok(())
}

/// The content hash of each unchanged file, as the package template of version 3 names it.
pub fn previous_files(folder: &Path) -> io::Result<Vec<PreviousFile>> {
    FILES
        .iter()
        .filter(|file| file.previous == Previous::Same)
        .map(|file| {
            let path = folder.join(file.path);
            let size = std::fs::metadata(&path)?.len();
            let digests = hash_file(&path, size, CHUNK_SIZE, |_| {})?;
            Ok(PreviousFile {
                path: file.path.to_owned(),
                size,
                mode: file.mode,
                integrity: integrity_hash(&digests, size, CHUNK_SIZE),
            })
        })
        .collect()
}

/// The `SplitMix64` generator: fast, and the same bytes for the same seed on every machine.
fn write_random(output: &mut impl Write, size: u64, seed: u64) -> io::Result<()> {
    const BLOCK: usize = 1024 * 1024;
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let mut block = vec![0_u8; BLOCK];
    let mut left = size;
    while left > 0 {
        for word in block.as_chunks_mut::<8>().0 {
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut mixed = state;
            mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            *word = (mixed ^ (mixed >> 31)).to_le_bytes();
        }
        let take = usize::try_from(left).map_or(BLOCK, |left| left.min(BLOCK));
        output.write_all(&block[..take])?;
        left -= take as u64;
    }
    Ok(())
}

#[cfg(unix)]
fn mark_executable(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
}

/// Windows has no execute bit. The recordings run on Linux, so the bit matters only there.
#[cfg(not(unix))]
#[expect(clippy::unnecessary_wraps, reason = "the signature is the one of the Unix version")]
fn mark_executable(_path: &Path) -> io::Result<()> {
    Ok(())
}
