//! Shared program preparation: module graph → semantic models → validated IR.
//! Returns structured results and errors; never prints. CLI, LSP and DAP
//! adapt the outcome to their own presentation.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use bn_ir::ValidatedModule;

use crate::{
    ast::Program,
    diagnostic::Diagnostic,
    frontend_session::FrontendSession,
    lowering::lower_graph_validated,
    module_graph::{self, ModuleError, ModuleGraph, ModuleRoot},
    semantic::{ModuleAnalysisError, SemanticModel, analyze_modules_with_warnings},
};

/// A program that passed language `validate` (W1): the only artifact a backend
/// may consume.
#[derive(Debug)]
pub struct Prepared {
    /// Shared with what outlives a borrow of the program: the threads that
    /// render its diagnostics.
    pub graph: Arc<ModuleGraph>,
    pub models: Vec<SemanticModel>,
    pub warnings: Vec<ModuleAnalysisError>,
    pub validated: ValidatedModule,
}

impl Prepared {
    /// The executable (root) module's syntax tree.
    ///
    /// # Panics
    ///
    /// Never for a `Prepared` built by [`prepare`]: a graph always contains
    /// its root module.
    #[must_use]
    pub fn root_program(&self) -> &Program {
        self.graph
            .modules
            .iter()
            .find(|module| module.id == self.graph.root)
            .map(|module| &module.program)
            .expect("module graph always contains its root")
    }

    /// The executable (root) module's semantic model.
    #[must_use]
    pub fn root_model(&self) -> Option<&SemanticModel> {
        let index = self
            .graph
            .modules
            .iter()
            .position(|module| module.id == self.graph.root)?;
        self.models.get(index)
    }
}

/// Phase in which preparation stopped, with the diagnostic that stopped it.
#[derive(Debug)]
pub enum PrepareError {
    /// Lexical, syntax, missing-module or import-cycle error; owns its source.
    Load(ModuleError),
    /// Semantic error; `error.module` indexes `graph.modules`.
    Semantic {
        graph: Box<ModuleGraph>,
        error: ModuleAnalysisError,
    },
    /// Lowering or language-validation error over the loaded graph.
    Lower {
        graph: Box<ModuleGraph>,
        diagnostic: Box<Diagnostic>,
    },
}

impl PrepareError {
    #[must_use]
    pub fn diagnostic(&self) -> &Diagnostic {
        match self {
            Self::Load(error) => &error.diagnostic,
            Self::Semantic { error, .. } => &error.diagnostic,
            Self::Lower { diagnostic, .. } => diagnostic,
        }
    }

    #[must_use]
    pub fn into_diagnostic(self) -> Diagnostic {
        match self {
            Self::Load(error) => *error.diagnostic,
            Self::Semantic { error, .. } => *error.diagnostic,
            Self::Lower { diagnostic, .. } => *diagnostic,
        }
    }

    /// Stable phase name used by CLI diagnostics (`parse`, `semantic`, `lower`).
    #[must_use]
    pub const fn phase(&self) -> &'static str {
        match self {
            Self::Load(_) => "parse",
            Self::Semantic { .. } => "semantic",
            Self::Lower { .. } => "lower",
        }
    }
}

/// Loads `entry` (with in-memory `overlays` and extra module roots), analyzes
/// every module and lowers to validated IR.
///
/// # Errors
///
/// Returns the first phase that failed together with its diagnostic.
pub fn prepare(
    entry: impl AsRef<Path>,
    session: &mut FrontendSession,
    overlays: &BTreeMap<PathBuf, String>,
    extras: &[ModuleRoot],
) -> Result<Prepared, PrepareError> {
    let analyzed = analyze_entry(entry, session, overlays, extras)?;
    lower_analyzed(analyzed, session)
}

/// A program loaded and analyzed, not yet lowered: what a caller needs to
/// know the types of a program without building its IR.
#[derive(Debug)]
pub struct Analyzed {
    pub graph: ModuleGraph,
    pub models: Vec<SemanticModel>,
    pub warnings: Vec<ModuleAnalysisError>,
}

impl Analyzed {
    /// The executable (root) module's semantic model.
    #[must_use]
    pub fn root_model(&self) -> Option<&SemanticModel> {
        let index = self
            .graph
            .modules
            .iter()
            .position(|module| module.id == self.graph.root)?;
        self.models.get(index)
    }
}

/// Loads `entry` (with in-memory `overlays` and extra module roots) and
/// analyzes every module, without lowering.
///
/// # Errors
///
/// The load or semantic phase that failed, with its diagnostic.
pub fn analyze_entry(
    entry: impl AsRef<Path>,
    session: &mut FrontendSession,
    overlays: &BTreeMap<PathBuf, String>,
    extras: &[ModuleRoot],
) -> Result<Analyzed, PrepareError> {
    let graph = module_graph::load_with_overlays_and_paths(entry, session, overlays, extras)
        .map_err(PrepareError::Load)?;
    match analyze_modules_with_warnings(&graph) {
        Ok(analysis) => Ok(Analyzed {
            graph,
            models: analysis.models,
            warnings: analysis.warnings,
        }),
        Err(error) => Err(PrepareError::Semantic {
            graph: Box::new(graph),
            error,
        }),
    }
}

/// Lowers an analyzed program to validated IR.
///
/// # Errors
///
/// The lowering or language-validation diagnostic.
pub fn lower_analyzed(
    analyzed: Analyzed,
    session: &mut FrontendSession,
) -> Result<Prepared, PrepareError> {
    session.note_lowering();
    let Analyzed {
        graph,
        models,
        warnings,
    } = analyzed;
    let analysis = crate::semantic::ModuleAnalysis { models, warnings };
    let validated = match lower_graph_validated(&graph, &analysis.models) {
        Ok(validated) => validated,
        Err(diagnostic) => {
            return Err(PrepareError::Lower {
                graph: Box::new(graph),
                diagnostic: Box::new(diagnostic),
            });
        }
    };
    Ok(Prepared {
        graph: Arc::new(graph),
        models: analysis.models,
        warnings: analysis.warnings,
        validated,
    })
}
