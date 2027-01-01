//! Snapshot and freshness boundary shared by frontend clients.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use crate::ast::Program;

use crate::source::{Revision, SourceId};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Snapshot {
    pub source: SourceId,
    pub revision: Revision,
    pub text: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AnalysisRequest {
    pub source: SourceId,
    pub revision: Revision,
}

#[derive(Debug, Default)]
pub struct FrontendSession {
    next_source: u64,
    next_revision: BTreeMap<SourceId, u64>,
    snapshots: BTreeMap<SourceId, Snapshot>,
    dependents: BTreeMap<SourceId, BTreeSet<SourceId>>,
    stale: BTreeSet<SourceId>,
    /// The parsed tree of each source at the revision it was parsed from. A
    /// tree is shared, never copied: the AST is not `Clone` (its drop is
    /// iterative so a long operator chain cannot overflow the stack).
    programs: BTreeMap<SourceId, (Revision, Arc<Program>)>,
    /// The names an interactive session supplies to its entry module, already
    /// initialized (ide-tooling.md, "Interactive sessions").
    carried: BTreeSet<String>,
    /// The carried names that are constants.
    carried_constants: BTreeSet<String>,
    /// The name the session binds to the value of an expression turn, while it
    /// compiles that turn.
    result: Option<&'static str>,
    /// Sources lexed and parsed by this session, for the cache tests.
    #[cfg(test)]
    parses: u64,
    /// Programs lowered to IR through this session, for the preparation tests.
    #[cfg(test)]
    lowerings: u64,
}

impl FrontendSession {
    /// Discards source work outside the most recent editor graph, including
    /// partial loads that failed before returning a graph.
    pub fn prune_editor_sources(&mut self, sources: impl IntoIterator<Item = SourceId>) {
        let live: BTreeSet<_> = sources.into_iter().collect();
        self.snapshots.retain(|source, _| live.contains(source));
        self.next_revision.retain(|source, _| live.contains(source));
        self.programs.retain(|source, _| live.contains(source));
        self.stale.retain(|source| live.contains(source));
        self.dependents.retain(|source, importers| {
            importers.retain(|importer| live.contains(importer));
            live.contains(source) && !importers.is_empty()
        });
    }

    pub fn upsert(&mut self, source: Option<SourceId>, text: String) -> Snapshot {
        let source = source.unwrap_or_else(|| {
            self.next_source = self.next_source.saturating_add(1).max(1);
            SourceId(self.next_source)
        });
        let revision = self.next_revision.entry(source).or_insert(0);
        *revision = revision.saturating_add(1).max(1);
        let snapshot = Snapshot {
            source,
            revision: Revision(*revision),
            text,
        };
        let existed = self.snapshots.insert(source, snapshot.clone()).is_some();
        self.stale.remove(&source);
        if existed {
            self.invalidate(source);
            self.stale.remove(&source);
        }
        snapshot
    }

    /// Reuses the current revision when the source text is unchanged.
    ///
    /// # Panics
    ///
    /// This function does not panic for a consistent session; a matching
    /// snapshot is returned directly and otherwise a new snapshot is created.
    pub(crate) fn upsert_if_changed(&mut self, source: Option<SourceId>, text: String) -> Snapshot {
        if let Some(source) = source
            && self
                .snapshots
                .get(&source)
                .is_some_and(|snapshot| snapshot.text == text)
            && let Some(snapshot) = self.snapshots.get(&source).cloned()
        {
            return snapshot;
        }
        self.upsert(source, text)
    }

    /// Names the bindings an interactive session supplies to the entry module:
    /// a top-level `LET` of the session entry function with one of these names and no initializer
    /// is a supplied binding.
    pub(crate) fn set_carried(&mut self, names: BTreeSet<String>, constants: BTreeSet<String>) {
        self.carried = names;
        self.carried_constants = constants;
    }

    /// Names the binding of the value of the turn's expression, which the
    /// session writes with the type of the value.
    pub(crate) const fn set_result(&mut self, name: Option<&'static str>) {
        self.result = name;
    }

    /// The name the session binds to the value of the turn's expression.
    pub(crate) const fn result(&self) -> Option<&'static str> {
        self.result
    }

    /// The carried names that are constants.
    pub(crate) const fn carried_constants(&self) -> &BTreeSet<String> {
        &self.carried_constants
    }

    /// The names the session supplies to its entry module.
    pub(crate) const fn carried(&self) -> &BTreeSet<String> {
        &self.carried
    }

    /// The tree parsed from `source` at `revision`, when this session holds it.
    pub(crate) fn cached_program(
        &self,
        source: SourceId,
        revision: Revision,
    ) -> Option<Arc<Program>> {
        self.programs
            .get(&source)
            .filter(|(parsed, _)| *parsed == revision)
            .map(|(_, program)| Arc::clone(program))
    }

    /// Keeps the tree parsed from `source` at `revision`, replacing an older one.
    pub(crate) fn store_program(
        &mut self,
        source: SourceId,
        revision: Revision,
        program: Arc<Program>,
    ) {
        #[cfg(test)]
        {
            self.parses = self.parses.saturating_add(1);
        }
        self.programs.insert(source, (revision, program));
    }

    /// Records one lowering of a program prepared through this session.
    #[allow(clippy::unused_self, reason = "counts only in test builds")]
    pub(crate) const fn note_lowering(&mut self) {
        #[cfg(test)]
        {
            self.lowerings = self.lowerings.saturating_add(1);
        }
    }

    /// How many programs this session has lowered.
    #[cfg(test)]
    pub(crate) const fn lowering_count(&self) -> u64 {
        self.lowerings
    }

    /// How many sources this session has parsed (cache hits excluded).
    #[cfg(test)]
    pub(crate) const fn parse_count(&self) -> u64 {
        self.parses
    }

    pub fn register_import(&mut self, importer: SourceId, imported_source: SourceId) {
        self.dependents
            .entry(imported_source)
            .or_default()
            .insert(importer);
    }

    #[must_use]
    pub fn request(&self, source: SourceId) -> Option<AnalysisRequest> {
        let snapshot = self.snapshots.get(&source)?;
        (!self.stale.contains(&source)).then_some(AnalysisRequest {
            source,
            revision: snapshot.revision,
        })
    }

    #[must_use]
    pub fn accept(&self, request: AnalysisRequest) -> Option<&Snapshot> {
        let snapshot = self.snapshots.get(&request.source)?;
        (snapshot.revision == request.revision && !self.stale.contains(&request.source))
            .then_some(snapshot)
    }

    #[must_use]
    pub fn snapshot(&self, source: SourceId) -> Option<&Snapshot> {
        self.snapshots.get(&source)
    }

    /// The source whose current text is `text`, if one is held.
    #[must_use]
    pub(crate) fn source_with_text(&self, text: &str) -> Option<SourceId> {
        self.snapshots
            .values()
            .find(|snapshot| snapshot.text == text)
            .map(|snapshot| snapshot.source)
    }

    /// Discards work for the current revision when it matches the request.
    ///
    /// Returns `true` only when the request represented the current fresh
    /// snapshot and cancellation was applied.
    pub fn cancel(&mut self, request: AnalysisRequest) -> bool {
        let matches_current = self
            .snapshots
            .get(&request.source)
            .is_some_and(|snapshot| snapshot.revision == request.revision)
            && !self.stale.contains(&request.source);
        if matches_current {
            self.invalidate(request.source);
        }
        matches_current
    }

    /// Removes a source snapshot and invalidates all of its importers.
    #[must_use]
    pub fn remove(&mut self, source: SourceId) -> Option<Snapshot> {
        let snapshot = self.snapshots.remove(&source);
        self.programs.remove(&source);
        if snapshot.is_some() {
            self.invalidate(source);
        }
        snapshot
    }

    fn invalidate(&mut self, source: SourceId) {
        let mut pending = VecDeque::from([source]);
        while let Some(source) = pending.pop_front() {
            if !self.stale.insert(source) {
                continue;
            }
            if let Some(dependents) = self.dependents.get(&source) {
                pending.extend(dependents.iter().copied());
            }
        }
    }
}

#[cfg(test)]
#[path = "frontend_session_tests.rs"]
mod tests;
