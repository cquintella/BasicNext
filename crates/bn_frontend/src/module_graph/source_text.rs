// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use std::{fs, path::Path, string::FromUtf8Error};

use bn_source::{Position, SourceFile, Span};

use super::ModuleError;
use crate::diagnostic::Diagnostic;

/// The text of `path`, or `None` when the file holds more than
/// `bn_limits::source::SOURCE_BYTES` bytes. The size is checked on the open
/// descriptor and the read is capped one byte past the ceiling, so a file
/// that grows after the check is still refused without buffering it whole.
///
/// # Errors
///
/// The open or read error, or `InvalidData` when the text is not UTF-8.
pub fn read_source_text(path: &Path) -> std::io::Result<Option<String>> {
    use std::io::Read as _;
    let limit = bn_limits::source::SOURCE_BYTES;
    let cap = u64::try_from(limit).unwrap_or(u64::MAX);
    // The open never waits (a FIFO at the path would wait for a writer), and
    // the type is read from the opened handle.
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NONBLOCK);
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            bn_catalog::text("modules", "binding.error.not_a_file"),
        ));
    }
    if metadata.len() > cap {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    file.take(cap.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Ok(None);
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))
}

/// Classifies a decoding failure at its location in the file being read.
/// Other I/O errors keep the calling command's handling.
#[must_use]
pub fn invalid_source_encoding(name: &str, error: &std::io::Error) -> Option<ModuleError> {
    let encoding_error = error.get_ref()?.downcast_ref::<FromUtf8Error>()?;
    let offset = encoding_error.utf8_error().valid_up_to();
    let prefix = std::str::from_utf8(encoding_error.as_bytes().get(..offset)?).ok()?;
    let source = SourceFile::new(name, prefix);
    let position = Position {
        source_id: source.source_id,
        revision: source.revision,
        offset,
        line: prefix.split('\n').count(),
        column: prefix
            .rsplit_once('\n')
            .map_or(prefix, |(_, line)| line)
            .chars()
            .count()
            + 1,
    };
    let diagnostic = Diagnostic::lexical_error(
        bn_catalog::text("frontend", "lexer.encoding.invalid"),
        bn_catalog::text("frontend", "lexer.encoding.expected"),
        Span::new(position, position),
    );
    Some(ModuleError {
        source: Box::new(source),
        diagnostic: Box::new(diagnostic),
    })
}
