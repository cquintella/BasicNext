//! Revision-keyed frontend work for one editor session.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use crate::{
    diagnostic::Diagnostic,
    lowering::{EditorLoweringCache, lower_editor_graph},
    module_graph::{ModuleGraph, ModuleId},
    semantic::{EditorSemanticCache, ModuleAnalysis, ModuleAnalysisError, analyze_editor_graph},
    source::{Revision, SourceId},
};

#[derive(Debug, Eq, PartialEq)]
struct ModuleInputs {
    revision: Revision,
    index: ModuleId,
    executable: bool,
    imports: Vec<u64>,
    selectors: Vec<Option<String>>,
    binding: Option<Arc<bn_ir::binding::BindingTable>>,
}

/// Cached semantic models and lowered functions for the current editor graph.
#[derive(Debug, Default)]
pub struct EditorCache {
    inputs: BTreeMap<SourceId, (ModuleInputs, u64)>,
    /// The sources the last graph of each entry reached, by the entry's
    /// source: what an open document that is not the active one still needs.
    reached: BTreeMap<SourceId, BTreeSet<SourceId>>,
    generation: u64,
    semantic: EditorSemanticCache,
    lowering: EditorLoweringCache,
}

impl EditorCache {
    /// Source identities retained by the most recent graph.
    pub fn sources(&self) -> impl Iterator<Item = SourceId> + '_ {
        self.inputs.keys().copied()
    }

    /// The sources an editor session still needs: the `open` documents and
    /// every module the last graph of one of them reached. An entry that is no
    /// longer open is forgotten.
    pub fn live_sources(&mut self, open: &BTreeSet<SourceId>) -> BTreeSet<SourceId> {
        self.reached.retain(|entry, _| open.contains(entry));
        let mut live = open.clone();
        live.extend(self.reached.values().flatten().copied());
        live.extend(self.inputs.keys().copied());
        live
    }

    fn revisions(&mut self, graph: &ModuleGraph) -> Vec<u64> {
        let mut revisions = Vec::with_capacity(graph.modules.len());
        let mut current = BTreeMap::new();
        // Modules are stored in postorder, so each import already has a stamp.
        for module in &graph.modules {
            let inputs = ModuleInputs {
                revision: module.source.revision,
                index: module.id,
                executable: module.id == graph.root,
                imports: module
                    .imports
                    .iter()
                    .map(|id| revisions[id.0 as usize])
                    .collect(),
                selectors: module.export_selectors.clone(),
                binding: module.binding.clone(),
            };
            let revision = match self.inputs.get(&module.source.source_id) {
                Some((previous, revision)) if previous == &inputs => *revision,
                _ => {
                    self.generation += 1;
                    self.generation
                }
            };
            revisions.push(revision);
            current.insert(module.source.source_id, (inputs, revision));
        }
        self.inputs = current;
        revisions
    }

    /// Reuses unchanged work and validates the assembled IR.
    /// # Errors
    /// Returns a semantic error before attempting lowering.
    pub fn check(
        &mut self,
        graph: &ModuleGraph,
    ) -> Result<(ModuleAnalysis, Option<Diagnostic>), ModuleAnalysisError> {
        let revisions = self.revisions(graph);
        if let Some(root) = graph.modules.iter().find(|module| module.id == graph.root) {
            let sources = graph.modules.iter().map(|module| module.source.source_id);
            self.reached
                .insert(root.source.source_id, sources.collect());
        }
        if self.semantic.update_context(graph, &revisions) {
            self.lowering.clear();
        }
        let analysis = analyze_editor_graph(graph, &revisions, &mut self.semantic)?;
        let diagnostic =
            lower_editor_graph(graph, &analysis.models, &revisions, &mut self.lowering).err();
        Ok((analysis, diagnostic))
    }

    #[cfg(test)]
    pub(crate) const fn misses(&self) -> (usize, usize) {
        (self.semantic.misses, self.lowering.misses)
    }
}
