// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `HOST.FileSystem` semantics (language/0.6/host.md, "File system"): one
//! implementation for the interpreter provider and the native C ABI. Every
//! failure is a [`FileError`] that both callers turn into the same BN
//! `Error`; that includes a path the execution policy denies (0.6.md,
//! "`HOST.FileSystem` execution policy": "A denied operation returns `Error`").

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;

use bn_core_fs::FsEntryPolicy as _;

use super::file_error::FsOperation;
pub use super::file_error::{Failure, FileError};
use super::policy::FsPolicy;
use super::secure_fs::OpenMode;

pub fn get_current_directory(policy: &FsPolicy) -> Result<String, FileError> {
    bn_core_fs::get_current_directory(policy)
        .map_err(|failure| FileError::on_process(FsOperation::GetCurrentDirectory, failure.into()))
}

pub fn set_current_directory(policy: &FsPolicy, path: &Path) -> Result<(), FileError> {
    bn_core_fs::set_current_directory(policy, path).map_err(|failure| {
        FileError::on_path(
            FsOperation::SetCurrentDirectory,
            &text(path),
            None,
            failure.into(),
        )
    })
}

pub fn create_directory(policy: &FsPolicy, path: &Path) -> Result<(), FileError> {
    bn_core_fs::create_directory(policy, path).map_err(|failure| {
        FileError::on_path(
            FsOperation::CreateDirectory,
            &text(path),
            None,
            failure.into(),
        )
    })
}

/// `FS.OpenNew(path)`: one owner-only file, open for writing.
///
/// # Errors
///
/// As [`create_directory`].
pub fn open_new(policy: &FsPolicy, path: &Path) -> Result<OpenFile, FileError> {
    let file = bn_core_fs::open_new(policy, path).map_err(|failure| {
        FileError::on_path(FsOperation::OpenNew, &text(path), None, failure.into())
    })?;
    Ok(OpenFile {
        file: Some(file),
        path: Some(text(path)),
        writable: true,
        family: None,
        buffer: Vec::new(),
        buffer_pos: 0,
    })
}

pub fn remove_directory(policy: &FsPolicy, path: &Path) -> Result<(), FileError> {
    bn_core_fs::remove_directory(policy, path).map_err(|failure| {
        FileError::on_path(
            FsOperation::RemoveDirectory,
            &text(path),
            None,
            failure.into(),
        )
    })
}

pub fn is_directory(policy: &FsPolicy, path: &Path) -> Result<bool, FileError> {
    bn_core_fs::is_directory(policy, path).map_err(|failure| {
        FileError::on_path(FsOperation::IsDirectory, &text(path), None, failure.into())
    })
}

pub fn copy(policy: &FsPolicy, source: &Path, destination: &Path) -> Result<(), FileError> {
    bn_core_fs::copy(policy, source, destination).map_err(|failure| {
        FileError::on_pair(
            FsOperation::Copy,
            &text(source),
            &text(destination),
            failure.into(),
        )
    })
}

pub fn move_entry(policy: &FsPolicy, source: &Path, destination: &Path) -> Result<(), FileError> {
    bn_core_fs::move_entry(policy, source, destination).map_err(|failure| {
        FileError::on_pair(
            FsOperation::Move,
            &text(source),
            &text(destination),
            failure.into(),
        )
    })
}

/// Text or binary use (host.md: the first successful method picks it).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Family {
    Text,
    Binary,
}

/// An `FS.File`: open, or closed (`NEW FS.File()`, or after `Close`).
#[derive(Debug, Default)]
pub struct OpenFile {
    file: Option<File>,
    path: Option<String>,
    writable: bool,
    family: Option<Family>,
    buffer: Vec<u8>,
    buffer_pos: usize,
}

/// Classifies a failed open or remove. A path outside the policy is a
/// denial with the policy's reason; an allowed directory is
/// [`Failure::Directory`] (Windows reports opening one as access denied);
/// anything else is the OS error.
fn failure(policy: &FsPolicy, path: &Path, write: bool, error: io::Error) -> Failure {
    if error.kind() != io::ErrorKind::PermissionDenied {
        Failure::Io(error)
    } else if !policy.allows_path(path, write) {
        Failure::PolicyDenied(policy.denial_reason(write))
    } else if path.is_dir() {
        Failure::Directory
    } else {
        Failure::Io(error)
    }
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// The open mode for `FS.READ` (0), `FS.WRITE` (1), or `FS.APPEND` (2).
///
/// # Errors
///
/// `FS.INVALID_ARGUMENT` for any other value.
pub fn open_mode(path: &Path, mode: i128) -> Result<OpenMode, FileError> {
    match mode {
        0 => Ok(OpenMode::Read),
        1 => Ok(OpenMode::Write),
        2 => Ok(OpenMode::Append),
        _ => Err(FileError::on_path(
            FsOperation::Open,
            &text(path),
            None,
            Failure::UnknownMode(mode),
        )),
    }
}

/// `FS.Open(path, mode)`.
///
/// # Errors
///
/// Policy denial, a directory, or the open failure.
pub fn open(policy: &FsPolicy, path: &Path, mode: OpenMode) -> Result<OpenFile, FileError> {
    let write = mode != OpenMode::Read;
    let fail = |failure| FileError::on_path(FsOperation::Open, &text(path), Some(mode), failure);
    let file = policy
        .open(path, mode)
        .map_err(|error| fail(failure(policy, path, write, error)))?;
    if file.metadata().is_ok_and(|meta| meta.is_dir()) {
        return Err(fail(Failure::Directory));
    }
    Ok(OpenFile {
        file: Some(file),
        path: Some(text(path)),
        writable: write,
        family: None,
        buffer: Vec::new(),
        buffer_pos: 0,
    })
}

/// `FS.Exists(path)`: a regular file is `TRUE`; missing or a directory is
/// `FALSE`.
///
/// # Errors
///
/// Policy denial or another I/O failure.
pub fn exists(policy: &FsPolicy, path: &Path) -> Result<bool, FileError> {
    match policy.open(path, OpenMode::Read) {
        Ok(file) => Ok(file.metadata().is_ok_and(|meta| meta.is_file())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => match failure(policy, path, false, error) {
            Failure::Directory => Ok(false),
            failure => Err(FileError::on_path(
                FsOperation::Exists,
                &text(path),
                None,
                failure,
            )),
        },
    }
}

/// `FS.DeleteFile(path)`; a missing path is an error.
///
/// # Errors
///
/// Policy denial or the remove failure.
pub fn delete_file(policy: &FsPolicy, path: &Path) -> Result<(), FileError> {
    policy.remove_file(path).map_err(|error| {
        FileError::on_path(
            FsOperation::DeleteFile,
            &text(path),
            None,
            failure(policy, path, true, error),
        )
    })
}

impl OpenFile {
    fn error(&self, operation: FsOperation, failure: Failure) -> FileError {
        FileError::on_file(operation, self.path.as_deref(), failure)
    }

    /// The file for `family` use, to write when `writing`.
    fn file_for(&mut self, family: Family, writing: bool) -> Result<&mut File, Failure> {
        let Some(file) = self.file.as_mut() else {
            return Err(Failure::Closed);
        };
        match self.family {
            Some(current) if current != family => Err(Failure::WrongFamily {
                binary_in_use: current == Family::Binary,
            }),
            _ if writing != self.writable => Err(Failure::WrongMode { writing }),
            _ => Ok(file),
        }
    }

    /// `Close()`: flushes a file opened for writing and releases the handle,
    /// even when the flush fails. A closed file closes successfully. Nothing
    /// is flushed for a read-only handle (Windows rejects `FlushFileBuffers`
    /// on one).
    ///
    /// # Errors
    ///
    /// The flush failure.
    pub fn close(&mut self) -> Result<(), FileError> {
        self.family = None;
        self.buffer.clear();
        self.buffer_pos = 0;
        let Some(file) = self.file.take() else {
            return Ok(());
        };
        if !self.writable {
            return Ok(());
        }
        file.sync_all()
            .map_err(|error| self.error(FsOperation::Close, Failure::Io(error)))
    }

    /// `ReadLine()`: one line without `\n` or `\r\n`; `None` is `EOF`.
    ///
    /// # Errors
    ///
    /// Closed, binary use, I/O failure, or invalid UTF-8.
    pub fn read_line(&mut self) -> Result<Option<String>, FileError> {
        self.read_line_bytes()
            .map_err(|failure| self.error(FsOperation::ReadLine, failure))
    }

    fn read_line_bytes(&mut self) -> Result<Option<String>, Failure> {
        self.file_for(Family::Text, false)?;
        let mut bytes = Vec::new();
        let mut read_any = false;

        loop {
            if self.buffer_pos < self.buffer.len() {
                read_any = true;
                let available = &self.buffer[self.buffer_pos..];
                if let Some(pos) = available.iter().position(|&b| b == b'\n') {
                    bytes.extend_from_slice(&available[..pos]);
                    self.buffer_pos += pos + 1;
                    break;
                }
                bytes.extend_from_slice(available);
                self.buffer_pos = self.buffer.len();
            }

            // Buffer is exhausted; read another 8KB chunk.
            self.buffer.resize(8192, 0);
            let Some(file) = self.file.as_mut() else {
                return Err(Failure::Closed);
            };
            let n = file.read(&mut self.buffer)?;
            self.buffer.truncate(n);
            self.buffer_pos = 0;
            if n == 0 {
                break;
            }
        }

        if !read_any {
            self.family = Some(Family::Text);
            return Ok(None);
        }
        if bytes.last() == Some(&b'\r') {
            bytes.pop();
        }
        let line = String::from_utf8(bytes).map_err(Failure::InvalidUtf8)?;
        self.family = Some(Family::Text);
        Ok(Some(line))
    }

    /// `ReadAll()`: the remaining text.
    ///
    /// # Errors
    ///
    /// Closed, binary use, I/O failure, or invalid UTF-8.
    pub fn read_all(&mut self) -> Result<String, FileError> {
        self.read_all_text()
            .map_err(|failure| self.error(FsOperation::ReadAll, failure))
    }

    #[expect(
        clippy::verbose_file_reads,
        reason = "the file comes from the policy-checked opener; std::fs::read would bypass the filesystem policy and is a disallowed method"
    )]
    fn read_all_text(&mut self) -> Result<String, Failure> {
        self.file_for(Family::Text, false)?;
        let mut bytes = Vec::new();
        if self.buffer_pos < self.buffer.len() {
            bytes.extend_from_slice(&self.buffer[self.buffer_pos..]);
            self.buffer_pos = self.buffer.len();
        }
        let Some(file) = self.file.as_mut() else {
            return Err(Failure::Closed);
        };
        file.read_to_end(&mut bytes)?;
        let text = String::from_utf8(bytes).map_err(Failure::InvalidUtf8)?;
        self.family = Some(Family::Text);
        Ok(text)
    }

    /// `Write(text)`, or `WriteLine(text)` when `line` adds one `\n`.
    ///
    /// # Errors
    ///
    /// Closed, binary use, or I/O failure.
    pub fn write(&mut self, text: &str, line: bool) -> Result<(), FileError> {
        let operation = if line {
            FsOperation::WriteLine
        } else {
            FsOperation::Write
        };
        self.write_text(text, line)
            .map_err(|failure| self.error(operation, failure))
    }

    fn write_text(&mut self, text: &str, line: bool) -> Result<(), Failure> {
        let file = self.file_for(Family::Text, true)?;
        file.write_all(text.as_bytes())?;
        if line {
            file.write_all(b"\n")?;
        }
        self.family = Some(Family::Text);
        Ok(())
    }

    /// `ReadBytes(buffer)`: fills `buffer`; `None` is `EOF`.
    ///
    /// # Errors
    ///
    /// Closed, text use, or I/O failure.
    pub fn read_bytes(&mut self, buffer: &mut [u8]) -> Result<Option<usize>, FileError> {
        self.read_into(buffer)
            .map_err(|failure| self.error(FsOperation::ReadBytes, failure))
    }

    fn read_into(&mut self, buffer: &mut [u8]) -> Result<Option<usize>, Failure> {
        let file = self.file_for(Family::Binary, false)?;
        let count = file.read(buffer)?;
        self.family = Some(Family::Binary);
        Ok((count > 0).then_some(count))
    }

    /// `WriteBytes(buffer, count)` once the caller has checked `count`.
    ///
    /// # Errors
    ///
    /// Closed, text use, or I/O failure.
    pub fn write_bytes(&mut self, bytes: &[u8]) -> Result<(), FileError> {
        self.write_from(bytes)
            .map_err(|failure| self.error(FsOperation::WriteBytes, failure))
    }

    fn write_from(&mut self, bytes: &[u8]) -> Result<(), Failure> {
        let file = self.file_for(Family::Binary, true)?;
        file.write_all(bytes)?;
        self.family = Some(Family::Binary);
        Ok(())
    }
}

#[cfg(test)]
#[path = "file_tests.rs"]
mod tests;
