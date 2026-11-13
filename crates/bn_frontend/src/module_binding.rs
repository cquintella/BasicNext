// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The binding descriptor a standard library module ships beside its `.bn`
//! (`BNWeb.bn` → `BNWeb.binding`). It is read here, once per loaded
//! module, so `bni` and `bnc` see the same table wherever they found the
//! module. The file is input: it is read only when it is a regular file, and
//! never past `MAX_BINDING_BYTES`.

use std::fs::{self, OpenOptions};
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use bn_ir::binding::{BindingError, BindingErrorReason, BindingTable, MAX_BINDING_BYTES};

/// The extension of a descriptor, beside the module's `.bn`.
const BINDING_EXTENSION: &str = "binding";

/// A descriptor that exists but cannot be used: its path and why.
#[derive(Debug)]
pub(crate) struct DescriptorFailure {
    pub path: PathBuf,
    pub detail: String,
}

/// The descriptor beside `module`, if the library ships one.
/// Whether an entry stands where the descriptor of `module` would be (a
/// link counts: [`read_descriptor`] refuses it with a diagnostic).
pub(crate) fn has_descriptor(module: &Path) -> bool {
    fs::symlink_metadata(module.with_extension(BINDING_EXTENSION)).is_ok()
}

///
/// # Errors
///
/// A descriptor that is not a regular file, cannot be read, is larger than
/// `MAX_BINDING_BYTES`, is not UTF-8, or does not follow the format.
pub(crate) fn read_descriptor(
    module: &Path,
) -> Result<Option<Arc<BindingTable>>, DescriptorFailure> {
    let path = module.with_extension(BINDING_EXTENSION);
    let failure = |detail: String| DescriptorFailure {
        path: path.clone(),
        detail,
    };
    // Absent only when no entry is there: a link to nothing is a descriptor
    // that cannot be read.
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(failure(error.to_string())),
        Ok(_) => {}
    }
    // Checked before opening for a plain message; the open checks again.
    match fs::metadata(&path) {
        Err(error) => return Err(failure(error.to_string())),
        Ok(metadata) if !metadata.is_file() => {
            return Err(failure(not_a_file()));
        }
        Ok(_) => {}
    }
    let text = bounded_text(&path).map_err(failure)?;
    let table = BindingTable::parse(&text).map_err(|error| failure(error.to_string()))?;
    if let Some(needed) = table.abi
        && needed > bn_abi::ABI_VERSION
    {
        let needed_text = needed.to_string();
        let host_text = bn_abi::ABI_VERSION.to_string();
        return Err(failure(bn_catalog::fill(
            "modules",
            "binding.error.abi_too_new",
            &[("needed", &needed_text), ("host", &host_text)],
        )));
    }
    Ok(Some(Arc::new(table)))
}

fn not_a_file() -> String {
    bn_catalog::text("modules", "binding.error.not_a_file").to_owned()
}

/// The file's text, read to at most one byte past the ceiling.
fn bounded_text(path: &Path) -> Result<String, String> {
    // The open never waits (a FIFO swapped in after the path check would
    // wait for a writer), and the type is read from the opened handle, so no
    // swap makes it read a FIFO or a device. A regular file reads the same
    // with `O_NONBLOCK`.
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NONBLOCK);
    let file = options.open(path).map_err(|error| error.to_string())?;
    let is_file = file
        .metadata()
        .map_err(|error| error.to_string())?
        .is_file();
    if !is_file {
        return Err(not_a_file());
    }
    let ceiling = u64::try_from(MAX_BINDING_BYTES)
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    let mut bytes = Vec::new();
    file.take(ceiling)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() > MAX_BINDING_BYTES {
        let error = BindingError {
            line: 0,
            reason: BindingErrorReason::TooLarge { bytes: bytes.len() },
        };
        return Err(error.to_string());
    }
    String::from_utf8(bytes)
        .map_err(|_| bn_catalog::text("modules", "binding.error.not_utf8").to_owned())
}

#[cfg(all(test, unix))]
#[path = "module_binding_tests.rs"]
mod tests;
