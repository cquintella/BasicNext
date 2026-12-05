// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! REPL history controller supporting ephemeral error-entry recall.
//!
//! History retains only successful submissions permanently, while retaining
//! the most recent submission (whether successful or erroneous) as the immediate
//! first entry when recalling history backwards ([Up] key).

use std::{borrow::Cow, path::Path};

use rustyline::{
    Config, Result,
    history::{FileHistory, History, SearchDirection, SearchResult},
};

/// Custom history manager that ensures the immediate previous submission is always
/// accessible on the first history recall, while only successful submissions are
/// retained in the long-term history.
pub struct BnrHistory {
    inner: FileHistory,
    transient_last: Option<String>,
}

impl std::fmt::Debug for BnrHistory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BnrHistory")
            .field("inner_len", &self.inner.len())
            .field("transient_last", &self.transient_last)
            .finish_non_exhaustive()
    }
}

impl Default for BnrHistory {
    fn default() -> Self {
        Self::new()
    }
}

impl BnrHistory {
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: FileHistory::new(),
            transient_last: None,
        }
    }

    #[must_use]
    pub fn with_config(config: Config) -> Self {
        Self {
            inner: FileHistory::with_config(config),
            transient_last: None,
        }
    }

    /// Records a successful command execution, clearing any transient error entry
    /// and persisting the line into the permanent history.
    ///
    /// # Errors
    /// Returns an error if the underlying history backend fails to append the entry.
    pub fn record_success(&mut self, line: &str) -> Result<bool> {
        self.transient_last = None;
        self.inner.add(line)
    }

    /// Records an erroneous command execution as the transient last entry,
    /// without appending it to the permanent history of successful commands.
    pub fn record_failure(&mut self, line: &str) {
        let trimmed = line.trim_end();
        if !trimmed.is_empty() {
            self.transient_last = Some(trimmed.to_string());
        }
    }

    #[must_use]
    pub fn transient_last(&self) -> Option<&str> {
        self.transient_last.as_deref()
    }
}

impl History for BnrHistory {
    fn get(&self, index: usize, dir: SearchDirection) -> Result<Option<SearchResult<'_>>> {
        let inner_len = self.inner.len();
        if index == inner_len {
            return Ok(self
                .transient_last
                .as_deref()
                .map(|transient| SearchResult {
                    entry: Cow::Borrowed(transient),
                    idx: index,
                    pos: 0,
                }));
        }
        if index < inner_len {
            self.inner.get(index, dir)
        } else {
            Ok(None)
        }
    }

    fn add(&mut self, line: &str) -> Result<bool> {
        self.record_success(line)
    }

    fn add_owned(&mut self, line: String) -> Result<bool> {
        self.transient_last = None;
        self.inner.add_owned(line)
    }

    fn len(&self) -> usize {
        self.inner.len() + usize::from(self.transient_last.is_some())
    }

    fn is_empty(&self) -> bool {
        self.inner.is_empty() && self.transient_last.is_none()
    }

    fn set_max_len(&mut self, len: usize) -> Result<()> {
        self.inner.set_max_len(len)
    }

    fn ignore_dups(&mut self, yes: bool) -> Result<()> {
        self.inner.ignore_dups(yes)
    }

    fn ignore_space(&mut self, yes: bool) {
        self.inner.ignore_space(yes);
    }

    fn save(&mut self, path: &Path) -> Result<()> {
        self.inner.save(path)
    }

    fn append(&mut self, path: &Path) -> Result<()> {
        self.inner.append(path)
    }

    fn load(&mut self, path: &Path) -> Result<()> {
        self.transient_last = None;
        self.inner.load(path)
    }

    fn clear(&mut self) -> Result<()> {
        self.transient_last = None;
        self.inner.clear()
    }

    fn search(
        &self,
        term: &str,
        start: usize,
        dir: SearchDirection,
    ) -> Result<Option<SearchResult<'_>>> {
        if term.is_empty() || start >= self.len() {
            return Ok(None);
        }
        let inner_len = self.inner.len();
        match dir {
            SearchDirection::Reverse => {
                let transient_pos = if start == inner_len {
                    self.transient_last.as_deref().and_then(|t| t.find(term))
                } else {
                    None
                };
                if let Some(pos) = transient_pos {
                    let transient = self.transient_last.as_deref().unwrap_or_default();
                    return Ok(Some(SearchResult {
                        entry: Cow::Borrowed(transient),
                        idx: inner_len,
                        pos,
                    }));
                }
                if inner_len > 0 {
                    let search_start = start.min(inner_len - 1);
                    self.inner
                        .search(term, search_start, SearchDirection::Reverse)
                } else {
                    Ok(None)
                }
            }
            SearchDirection::Forward => {
                if start < inner_len {
                    let res = self.inner.search(term, start, SearchDirection::Forward)?;
                    if res.is_some() {
                        return Ok(res);
                    }
                }
                if let Some(pos) = self.transient_last.as_deref().and_then(|t| t.find(term)) {
                    let transient = self.transient_last.as_deref().unwrap_or_default();
                    return Ok(Some(SearchResult {
                        entry: Cow::Borrowed(transient),
                        idx: inner_len,
                        pos,
                    }));
                }
                Ok(None)
            }
        }
    }

    fn starts_with(
        &self,
        term: &str,
        start: usize,
        dir: SearchDirection,
    ) -> Result<Option<SearchResult<'_>>> {
        if term.is_empty() || start >= self.len() {
            return Ok(None);
        }
        let inner_len = self.inner.len();
        match dir {
            SearchDirection::Reverse => {
                if start == inner_len
                    && self
                        .transient_last
                        .as_deref()
                        .is_some_and(|t| t.starts_with(term))
                {
                    let transient = self.transient_last.as_deref().unwrap_or_default();
                    return Ok(Some(SearchResult {
                        entry: Cow::Borrowed(transient),
                        idx: inner_len,
                        pos: term.len(),
                    }));
                }
                if inner_len > 0 {
                    let search_start = start.min(inner_len - 1);
                    self.inner
                        .starts_with(term, search_start, SearchDirection::Reverse)
                } else {
                    Ok(None)
                }
            }
            SearchDirection::Forward => {
                if start < inner_len {
                    let res = self
                        .inner
                        .starts_with(term, start, SearchDirection::Forward)?;
                    if res.is_some() {
                        return Ok(res);
                    }
                }
                if self
                    .transient_last
                    .as_deref()
                    .is_some_and(|t| t.starts_with(term))
                {
                    let transient = self.transient_last.as_deref().unwrap_or_default();
                    return Ok(Some(SearchResult {
                        entry: Cow::Borrowed(transient),
                        idx: inner_len,
                        pos: term.len(),
                    }));
                }
                Ok(None)
            }
        }
    }
}

#[cfg(test)]
#[path = "history_tests.rs"]
mod tests;
