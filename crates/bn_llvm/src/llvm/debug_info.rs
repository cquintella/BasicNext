// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Source-level debug information for `bnc -g`: the request type, the span
//! markers `emit_function` records in the module, and the metadata table
//! whose nodes the module attaches as `!dbg` when it renders
//! (`LlvmModule::render_debug`).

use std::{collections::BTreeMap, path::PathBuf};

use bn_source::{SourceId, Span};

use crate::ir::{DebugFormat, DebugMetadata, DebugScopes, LlvmModule, MdRef};

/// The toolchain that wrote a module: the `.ll` header comment and the
/// debug compile unit name it.
pub(crate) const PRODUCER: &str = concat!("Basic Next ", env!("CARGO_PKG_VERSION"));

/// What `bnc -g` asks the backend to describe.
#[derive(Clone, Debug)]
pub struct DebugInfo {
    /// Absolute path of every loaded source, by the id its spans carry.
    pub sources: BTreeMap<SourceId, PathBuf>,
    /// The entry file; it names the compile unit.
    pub entry: SourceId,
    pub optimized: bool,
    pub format: DebugFormat,
}

impl DebugInfo {
    /// `CodeView` for Windows executables (the MSVC linker writes a PDB),
    /// DWARF 4 on every other host.
    #[must_use]
    pub const fn format_for() -> DebugFormat {
        if cfg!(windows) {
            DebugFormat::CodeView
        } else {
            DebugFormat::Dwarf(4)
        }
    }
}

/// Marks the function that opens next as `name`, declared at `span`.
pub(crate) fn mark_function(text: &mut LlvmModule, span: Span, name: &str) {
    let line = u32::try_from(span.start().line).unwrap_or(0);
    text.mark_function(span.start().source_id.0, line, name);
}

/// Marks the instructions lowered from `span`. Spans from another file or
/// without a line keep the previous location.
pub(crate) fn mark_location(text: &mut LlvmModule, span: Span, function: Span) {
    if span.start().line == 0 || span.start().source_id != function.start().source_id {
        return;
    }
    let line = u32::try_from(span.start().line).unwrap_or(0);
    let column = u32::try_from(span.start().column).unwrap_or(0);
    text.mark_location(line, column);
}

fn split_path(path: &std::path::Path) -> (String, String) {
    let filename = path
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    let directory = path
        .parent()
        .map_or_else(String::new, |dir| dir.to_string_lossy().into_owned());
    (filename, directory)
}

/// The metadata table of one module, with the sources its spans name.
struct Scopes<'a> {
    table: DebugMetadata,
    info: &'a DebugInfo,
    entry: PathBuf,
}

impl DebugScopes for Scopes<'_> {
    fn subprogram(&mut self, source: u64, line: u32, name: &str) -> MdRef {
        let path = self
            .info
            .sources
            .get(&SourceId(source))
            .unwrap_or(&self.entry);
        let (filename, directory) = split_path(path);
        let file = self.table.file(&filename, &directory);
        self.table.subprogram(name, file, line)
    }

    fn location(&mut self, line: u32, column: u32, scope: MdRef) -> MdRef {
        self.table.location(line, column, scope)
    }
}

/// The module's text with its `!dbg` attachments and the metadata after it.
pub(crate) fn attach_debug_info(text: &LlvmModule, info: &DebugInfo) -> String {
    let entry = info.sources.get(&info.entry).cloned().unwrap_or_default();
    let (filename, directory) = split_path(&entry);
    let table = DebugMetadata::new(&filename, &directory, PRODUCER, info.optimized, info.format);
    let mut scopes = Scopes { table, info, entry };
    let mut out = text.render_debug(&mut scopes);
    out.push_str(&scopes.table.to_string());
    out
}

#[cfg(test)]
#[path = "debug_info_tests.rs"]
mod tests;
