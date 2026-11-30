// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use std::sync::Arc;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};

use crate::{
    ast::{Item, Program},
    diagnostic::Diagnostic,
    frontend_session::FrontendSession,
    lexer::lex,
    parser::parse_named,
    source::{Position, SourceFile, SourceId, Span},
};

pub use crate::types::ModuleId;

/// The environment variable that names the standard-library home.
const BN_HOME_VARIABLE: &str = "BN_HOME";

/// Where an effective import root came from. Logged per root and per resolved
/// module so a stray ancestor `modules/bn` can never hijack resolution silently.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RootProvenance {
    /// Directory of the entry file, and its `modules/` compatibility root.
    EntryDir,
    /// Stdlib named explicitly through `BN_HOME` (no ancestor search).
    BnHome,
    /// Stdlib found by walking the entry file's ancestors for `modules/bn`.
    EntryAncestor,
    /// Stdlib found by walking the process working directory's ancestors.
    Cwd,
    /// Stdlib found relative to the `bn` executable (installed layout).
    ExeInstall,
    /// No stdlib found; the default `<entry dir>/modules/bn` placeholder.
    StdlibDefault,
    /// Extra root from the `module-path` config array.
    Config,
    /// Extra root from a `--module-path` flag.
    CliFlag,
}

impl RootProvenance {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::EntryDir => "entry-dir",
            Self::BnHome => BN_HOME_VARIABLE,
            Self::EntryAncestor => "entry-ancestor",
            Self::Cwd => "cwd-ancestor",
            Self::ExeInstall => "exe-install",
            Self::StdlibDefault => "stdlib-default",
            Self::Config => "config",
            Self::CliFlag => "cli-flag",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ModuleRoot {
    pub path: PathBuf,
    pub provenance: RootProvenance,
}

#[derive(Debug)]
pub struct LoadedModule {
    pub id: ModuleId,
    pub path: PathBuf,
    pub source: SourceFile,
    pub program: std::sync::Arc<Program>,
    pub imports: Vec<ModuleId>,
    /// Parallel to `imports`: `Some(E)` when `IMPORT M.E AS A` resolved to
    /// export `E` of module `M` (0.5.2 I1) instead of a nested module.
    pub export_selectors: Vec<Option<String>>,
    /// The binding descriptor beside a standard library module;
    /// `None` when the library ships none.
    pub binding: Option<std::sync::Arc<bn_ir::binding::BindingTable>>,
    /// The import root that resolved this module; `None` for the entry file
    /// and for an unresolved import that fell back to the entry directory.
    pub root: Option<ModuleRoot>,
}

#[derive(Debug)]
pub struct ModuleGraph {
    pub root: ModuleId,
    pub modules: Vec<LoadedModule>,
    pub roots: Vec<ModuleRoot>,
}

#[derive(Debug)]
pub struct ModuleError {
    pub source: Box<SourceFile>,
    pub diagnostic: Box<Diagnostic>,
}

/// Loads the executable module and its non-HOST imports beneath its directory.
///
/// # Errors
///
/// Returns the source file that owns a lexical, syntax, missing-module, or
/// import-cycle diagnostic.
pub fn load(entry: impl AsRef<Path>) -> Result<ModuleGraph, ModuleError> {
    let mut session = FrontendSession::default();
    load_with_session(entry, &mut session)
}

/// Loads a module graph while recording every source snapshot in the supplied
/// frontend session.
///
/// The session owns the revision boundary used by frontend clients. The
/// resulting source files and all spans produced from them carry the same
/// `SourceId` and session revision.
///
/// # Errors
///
/// Returns the source file that owns a lexical, syntax, missing-module, or
/// import-cycle diagnostic.
pub fn load_with_session(
    entry: impl AsRef<Path>,
    session: &mut FrontendSession,
) -> Result<ModuleGraph, ModuleError> {
    load_with_overlays(entry, session, &BTreeMap::new())
}

/// Loads a module graph using in-memory source overlays before consulting disk.
///
/// Overlay paths are normalized in the same way as the entry path. This is the
/// handoff used by IDE clients for unsaved buffers.
///
/// # Errors
///
/// Returns the source file that owns a lexical, syntax, missing-module, or
/// import-cycle diagnostic.
pub fn load_with_overlays(
    entry: impl AsRef<Path>,
    session: &mut FrontendSession,
    overlays: &BTreeMap<PathBuf, String>,
) -> Result<ModuleGraph, ModuleError> {
    load_with_overlays_and_paths(entry, session, overlays, &[])
}

/// Loads a module graph with an ordered list of additional import roots.
///
/// # Errors
///
/// Returns the source and diagnostic for a lexical, syntax, missing-module, or
/// import-cycle failure.
pub(crate) fn load_with_overlays_and_paths(
    entry: impl AsRef<Path>,
    session: &mut FrontendSession,
    overlays: &BTreeMap<PathBuf, String>,
    extras: &[ModuleRoot],
) -> Result<ModuleGraph, ModuleError> {
    load_normalized_overlays(
        &normalize(entry.as_ref()),
        session,
        normalized_overlays(overlays),
        extras,
    )
}

/// Loads a graph from absolute editor paths, with filesystem aliases already resolved.
/// # Errors
/// Returns the source and diagnostic for any module load failure.
pub fn load_normalized_overlays(
    entry: &Path,
    session: &mut FrontendSession,
    overlays: BTreeMap<PathBuf, String>,
    extras: &[ModuleRoot],
) -> Result<ModuleGraph, ModuleError> {
    let root_directory = entry.parent().map_or_else(PathBuf::new, PathBuf::from);
    let standard = discover_standard_root(&root_directory, configured_bn_home());
    let roots = effective_module_paths(&root_directory, &standard, extras);
    let mut loader = Loader {
        root_directory,
        states: HashMap::new(),
        modules: Vec::new(),
        session,
        overlays,
        roots: &roots,
        exported_names: HashMap::new(),
        directories: HashMap::new(),
    };
    let root = loader.visit(entry, None, None)?;
    Ok(ModuleGraph {
        root,
        modules: loader.modules,
        roots,
    })
}

fn contains_bn_modules(directory: &Path) -> bool {
    fs::read_dir(directory).is_ok_and(|entries| {
        entries
            .filter_map(Result::ok)
            .any(|entry| entry.path().extension().is_some_and(|ext| ext == "bn"))
    })
}

/// Locates the standard-library `modules/bn` root and records where it came
/// from. An explicit `BN_HOME` is authoritative: it is used even when no
/// stdlib exists beneath it (imports then fail at that path), so an ancestor
/// `modules/bn` can never silently win over a configured home.
fn discover_standard_root(root_directory: &Path, bn_home: Option<OsString>) -> ModuleRoot {
    if let Some(home) = bn_home.filter(|value| !value.is_empty()) {
        let home = PathBuf::from(home);
        let path = [home.join("share/bn/modules/bn"), home.join("modules/bn")]
            .into_iter()
            .find(|directory| directory.is_dir())
            .unwrap_or_else(|| home.join("modules/bn"));
        return ModuleRoot {
            path,
            provenance: RootProvenance::BnHome,
        };
    }
    let ancestor_stdlib = |start: &Path| {
        start
            .ancestors()
            .map(|directory| directory.join("modules/bn"))
            .find(|directory| contains_bn_modules(directory))
            .or_else(|| {
                start
                    .ancestors()
                    .map(|directory| directory.join("modules/bn"))
                    .find(|directory| directory.is_dir())
            })
    };
    if let Some(path) = ancestor_stdlib(root_directory) {
        return ModuleRoot {
            path,
            provenance: RootProvenance::EntryAncestor,
        };
    }
    if let Some(path) = std::env::current_dir()
        .ok()
        .and_then(|working_directory| ancestor_stdlib(&working_directory))
    {
        return ModuleRoot {
            path,
            provenance: RootProvenance::Cwd,
        };
    }
    // Installed layout (FHS): the binary lives in <prefix>/bin and the
    // arch-independent stdlib lives in <prefix>/share/bn/modules/bn, matching
    // the diagnostics-catalog convention. `lib/bn/modules/bn` and a portable
    // `modules/bn` beside the executable are also accepted.
    if let Some(path) = std::env::current_exe().ok().and_then(|executable| {
        executable
            .parent()?
            .ancestors()
            .flat_map(|directory| {
                [
                    directory.join("share/bn/modules/bn"),
                    directory.join("lib/bn/modules/bn"),
                    directory.join("modules/bn"),
                ]
            })
            .find(|directory| directory.is_dir())
    }) {
        return ModuleRoot {
            path,
            provenance: RootProvenance::ExeInstall,
        };
    }
    ModuleRoot {
        path: root_directory.join("modules/bn"),
        provenance: RootProvenance::StdlibDefault,
    }
}

/// The standard-library home this process names (`BN_HOME`), when set.
#[must_use]
pub fn configured_bn_home() -> Option<OsString> {
    std::env::var_os(BN_HOME_VARIABLE)
}

/// The roots an `IMPORT` in the file `entry` is resolved against, in search
/// order: the entry's directory, its `modules/` folder, the standard root
/// (`bn_home` when given, as `BN_HOME`), then `extras`. The same search
/// [`load`] runs, for tools that list what a document can import.
#[must_use]
pub fn import_roots(
    entry: &Path,
    bn_home: Option<OsString>,
    extras: &[ModuleRoot],
) -> Vec<ModuleRoot> {
    let entry = normalize(entry);
    let root_directory = entry.parent().map_or_else(PathBuf::new, PathBuf::from);
    let standard = discover_standard_root(&root_directory, bn_home);
    effective_module_paths(&root_directory, &standard, extras)
}

/// Computes the ordered import roots. Earlier roots win when the same module
/// exists in multiple roots; a repeated path keeps its first provenance.
#[must_use]
pub(crate) fn effective_module_paths(
    root_directory: &Path,
    standard: &ModuleRoot,
    extras: &[ModuleRoot],
) -> Vec<ModuleRoot> {
    let mut roots: Vec<ModuleRoot> = Vec::new();
    for root in [
        ModuleRoot {
            path: root_directory.to_path_buf(),
            provenance: RootProvenance::EntryDir,
        },
        ModuleRoot {
            path: root_directory.join("modules"),
            provenance: RootProvenance::EntryDir,
        },
        standard.clone(),
    ]
    .into_iter()
    .chain(extras.iter().cloned())
    {
        let path = normalize(&root.path);
        if !roots.iter().any(|existing| existing.path == path) {
            roots.push(ModuleRoot {
                path,
                provenance: root.provenance,
            });
        }
    }
    roots
}

enum State {
    Visiting,
    Loaded(ModuleId),
}

struct Loader<'a> {
    root_directory: PathBuf,
    states: HashMap<PathBuf, State>,
    modules: Vec<LoadedModule>,
    session: &'a mut FrontendSession,
    overlays: BTreeMap<PathBuf, String>,
    roots: &'a [ModuleRoot],
    /// The `EXPORT` names of each module a selective import looked into,
    /// by path: a module is read and parsed for this once per graph.
    exported_names: HashMap<PathBuf, HashSet<String>>,
    /// The entry names of each directory an import looked into, read once
    /// per graph (`None` when it cannot be read).
    directories: HashMap<PathBuf, Option<HashSet<OsString>>>,
}

impl Loader<'_> {
    /// The tree of `source`: the one this session parsed at the same
    /// revision, or a fresh lex and parse that the session then keeps.
    fn program_of(
        &mut self,
        source: &SourceFile,
        entry: bool,
    ) -> Result<Arc<Program>, ModuleError> {
        if let Some(program) = self
            .session
            .cached_program(source.source_id, source.revision)
        {
            return Ok(program);
        }
        let tokens = lex(source).map_err(|diagnostic| ModuleError {
            source: Box::new(source.clone()),
            diagnostic: Box::new(diagnostic),
        })?;
        let mut program = parse_named(&tokens, &source.name).map_err(|diagnostic| ModuleError {
            source: Box::new(source.clone()),
            diagnostic: Box::new(diagnostic),
        })?;
        if entry {
            mark_supplied(
                &mut program,
                self.session.carried(),
                self.session.carried_constants(),
            );
        }
        let program = Arc::new(program);
        self.session
            .store_program(source.source_id, source.revision, Arc::clone(&program));
        Ok(program)
    }

    fn visit(
        &mut self,
        path: &Path,
        importer: Option<(&SourceFile, Span)>,
        root: Option<ModuleRoot>,
    ) -> Result<ModuleId, ModuleError> {
        let requested = path.display().to_string();
        let path = if importer.is_some() && !self.overlays.contains_key(path) {
            normalize(path)
        } else {
            path.to_path_buf()
        };
        // An import no module root holds letter for letter is not found, even
        // where the file system would open a name that differs in case.
        if root.is_none()
            && let Some((importer, span)) = importer
            && !self.overlays.contains_key(&path)
        {
            return Err(module_not_found(
                &requested,
                Some((importer, span)),
                &std::io::Error::from(std::io::ErrorKind::NotFound),
            ));
        }
        if let Some(state) = self.states.get(&path) {
            return match state {
                State::Loaded(id) => Ok(*id),
                State::Visiting => {
                    let (source, span) = importer.expect("root module cannot form an import cycle");
                    Err(module_error(
                        source,
                        "IMPORT_CYCLE",
                        format!("import cycle includes {}", path.display()),
                        span,
                    ))
                }
            };
        }
        let source = read_source(&path, importer, self.session, &self.overlays)?;
        let program = self.program_of(&source, importer.is_none())?;
        self.states.insert(path.clone(), State::Visiting);

        let mut imports = Vec::new();
        let mut export_selectors = Vec::new();
        for item in &program.items {
            let Item::Import {
                path: import, span, ..
            } = item
            else {
                continue;
            };
            if import
                .first()
                .is_some_and(|part| part == bn_catalog::text("frontend", "msg.host"))
            {
                continue;
            }
            let (imported_path, winning_root, selector) =
                self.resolve_import(import, &source, *span)?;
            imports.push(self.visit(&imported_path, Some((&source, *span)), winning_root)?);
            export_selectors.push(selector);
        }

        let id = ModuleId(u32::try_from(self.modules.len()).map_err(|_| {
            module_error(
                &source,
                "MODULE_LIMIT",
                "module graph exceeds the portable module limit",
                default_span(),
            )
        })?);
        self.states.insert(path.clone(), State::Loaded(id));
        let binding = crate::module_binding::read_descriptor(&path)
            .map_err(|failure| binding_invalid(&failure, importer))?;
        if let Some(table) = binding.as_deref() {
            crate::module_binding::check_typed_members(table, |public| declares(&program, public))
                .map_err(|detail| {
                    let failure = crate::module_binding::DescriptorFailure {
                        path: crate::module_binding::descriptor_path(&path),
                        detail,
                    };
                    binding_invalid(&failure, importer)
                })?;
        }
        self.modules.push(LoadedModule {
            id,
            path,
            source,
            program,
            imports,
            export_selectors,
            binding,
            root,
        });
        Ok(id)
    }

    /// Resolves an import path. With two or more segments, an `EXPORT` named
    /// by the last segment in the module named by the preceding segments wins
    /// over a nested module file (0.5.2 I1); the nested file is the fallback.
    fn resolve_import(
        &mut self,
        parts: &[String],
        importer: &SourceFile,
        span: Span,
    ) -> Result<(PathBuf, Option<ModuleRoot>, Option<String>), ModuleError> {
        let (nested_path, nested_root) = self.import_path(parts);
        let Some((export, module_parts)) = parts.split_last().filter(|_| parts.len() >= 2) else {
            return Ok((nested_path, nested_root, None));
        };
        let (parent_path, parent_root) = self.import_path(module_parts);
        if parent_root.is_none() {
            return Ok((nested_path, nested_root, None));
        }
        let parent_key = if self.overlays.contains_key(&parent_path) {
            parent_path.clone()
        } else {
            normalize(&parent_path)
        };
        if !self.exported_names.contains_key(&parent_key) {
            let parent = read_source(
                &parent_key,
                Some((importer, span)),
                self.session,
                &self.overlays,
            )?;
            let names = lex(&parent)
                .ok()
                .and_then(|tokens| parse_named(&tokens, &parent.name).ok())
                .map(|program| {
                    program
                        .items
                        .iter()
                        .filter_map(|item| match item {
                            Item::Declaration { exported, name, .. }
                            | Item::Constant { exported, name, .. } => {
                                exported.then(|| name.clone())
                            }
                            Item::Import { .. } => None,
                        })
                        .collect()
                })
                .unwrap_or_default();
            self.exported_names.insert(parent_key.clone(), names);
        }
        let exports_name = self
            .exported_names
            .get(&parent_key)
            .is_some_and(|names| names.contains(export));
        if exports_name {
            return Ok((parent_path, parent_root, Some(export.clone())));
        }
        if nested_root.is_some() {
            return Ok((nested_path, nested_root, None));
        }
        Err(module_error(
            importer,
            "IMPORT_EXPORT_NOT_FOUND",
            format!(
                "'{export}' is not an EXPORT of module '{}' and no nested module '{}' exists",
                module_parts.join("."),
                parts.join(".")
            ),
            span,
        ))
    }

    fn import_path(&mut self, parts: &[String]) -> (PathBuf, Option<ModuleRoot>) {
        let mut fallback = self.root_directory.clone();
        for part in parts {
            fallback.push(part);
        }
        fallback.set_extension("bn");
        let roots = self.roots;
        for root in roots {
            let mut candidate = root.path.clone();
            for part in parts {
                candidate.push(part);
            }
            candidate.set_extension("bn");
            if self.exact_module_exists(&root.path, parts) {
                return (candidate, Some(root.clone()));
            }
        }
        (fallback, None)
    }
}

/// Marks as supplied each top-level `LET` of the session entry function
/// (`bn_ir::names::SESSION_ENTRY`) that names a binding an
/// interactive session carries and has no initializer (ide-tooling.md,
/// "Interactive sessions"). Nothing changes when `carried` is empty, so a
/// program outside a session is never touched.
fn mark_supplied(
    program: &mut Program,
    carried: &std::collections::BTreeSet<String>,
    constants: &std::collections::BTreeSet<String>,
) {
    if carried.is_empty() {
        return;
    }
    for item in &mut program.items {
        let Item::Declaration {
            kind: crate::ast::DeclarationKind::Function,
            name,
            statements,
            ..
        } = item
        else {
            continue;
        };
        if name != bn_ir::names::SESSION_ENTRY {
            continue;
        }
        for statement in statements {
            if let crate::ast::Statement::Binding {
                name,
                initializer: None,
                additional_names,
                supplied,
                constant,
                ..
            } = statement
                && additional_names.is_empty()
                && carried.contains(name.as_str())
            {
                *supplied = true;
                *constant = constants.contains(name.as_str());
            }
        }
    }
}

fn read_source(
    path: &Path,
    importer: Option<(&SourceFile, Span)>,
    session: &mut FrontendSession,
    overlays: &BTreeMap<PathBuf, String>,
) -> Result<SourceFile, ModuleError> {
    let name = path.display().to_string();
    let text = match overlays.get(path) {
        Some(text) if text.len() > bn_limits::source::SOURCE_BYTES => {
            return Err(source_too_large(&name, importer));
        }
        Some(text) => Ok(text.clone()),
        None => match read_source_text(path) {
            Ok(Some(text)) => Ok(text),
            Ok(None) => return Err(source_too_large(&name, importer)),
            Err(error) => Err(error),
        },
    };
    match text {
        Ok(text) => {
            let identity = SourceFile::new(name.clone(), "").source_id;
            let snapshot = session.upsert_if_changed(Some(identity), text.clone());
            Ok(SourceFile {
                name,
                text,
                source_id: snapshot.source,
                revision: snapshot.revision,
            })
        }
        Err(error) => Err(module_not_found(&name, importer, &error)),
    }
}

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
    let file = fs::File::open(path)?;
    if file.metadata()?.len() > cap {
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

/// `SOURCE_TOO_LARGE` for the file `name`, at the importing span when an
/// import names it.
fn source_too_large(name: &str, importer: Option<(&SourceFile, Span)>) -> ModuleError {
    let (source, span) = importer.map_or_else(
        || (SourceFile::new(name.to_owned(), ""), default_span()),
        |(source, span)| {
            (
                SourceFile::new(source.name.clone(), source.text.clone()),
                span,
            )
        },
    );
    let id = crate::diagnostic::DiagId::SOURCE_TOO_LARGE;
    let diagnostic = Diagnostic::structured(
        id,
        vec![
            ("path".into(), name.to_owned().into()),
            (
                "limit".into(),
                bn_limits::source::SOURCE_BYTES.to_string().into(),
            ),
        ],
        vec![crate::diagnostic::Label {
            span,
            style: crate::diagnostic::LabelStyle::Primary,
            text: None,
        }],
    )
    .unwrap_or_else(|reason| Diagnostic {
        code: id.code(),
        message: reason.into(),
        span,
        structured: None,
    });
    ModuleError {
        source: Box::new(source),
        diagnostic: Box::new(diagnostic),
    }
}

fn module_not_found(
    name: &str,
    importer: Option<(&SourceFile, Span)>,
    error: &std::io::Error,
) -> ModuleError {
    let (source, span) = importer.map_or_else(
        || (SourceFile::new(name.to_owned(), ""), default_span()),
        |(source, span)| {
            (
                SourceFile::new(source.name.clone(), source.text.clone()),
                span,
            )
        },
    );
    ModuleError {
        source: Box::new(source),
        diagnostic: Box::new(
            Diagnostic::structured(
                crate::diagnostic::DiagId::MODULE_NOT_FOUND,
                vec![("path".into(), format!("{name}: {error}").into())],
                vec![crate::diagnostic::Label {
                    span,
                    style: crate::diagnostic::LabelStyle::Primary,
                    text: None,
                }],
            )
            .expect("module-not-found diagnostic schema is registered"),
        ),
    }
}

/// The loaded file whose spans carry `source`, when the graph has it.
#[must_use]
pub fn source_of(graph: &ModuleGraph, source: SourceId) -> Option<&SourceFile> {
    graph
        .modules
        .iter()
        .find(|module| module.source.source_id == source)
        .map(|module| &module.source)
}

/// Rewrites internal type names in a diagnostic message to the spelling of
/// the module `source` identifies.
///
/// `MODULE#<id>.Name` and `#<id>.Name` are the module index, not a name the
/// program wrote. In the diagnosing module the spelling is `Alias.Name` when
/// that module imports `<id>`, and `Name` when `<id>` is the module itself.
/// A source the graph does not contain is left unchanged.
#[must_use]
pub fn spell_diagnostic_text(text: &str, source: SourceId, graph: &ModuleGraph) -> String {
    let Some(diagnosing) = graph
        .modules
        .iter()
        .find(|module| module.source.source_id == source)
    else {
        return text.to_string();
    };
    let aliases = import_aliases(diagnosing);
    let mut spelled = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(character) = rest.chars().next() {
        let at_boundary = spelled
            .chars()
            .next_back()
            .is_none_or(|previous| !is_name_character(previous));
        if at_boundary && let Some((module, name, consumed)) = internal_type_at(rest) {
            spelled.push_str(&spell_imported_name(module, name, diagnosing.id, &aliases));
            rest = &rest[consumed..];
            continue;
        }
        spelled.push(character);
        rest = &rest[character.len_utf8()..];
    }
    spelled
}

fn spell_imported_name(
    module: u32,
    name: &str,
    diagnosing: ModuleId,
    aliases: &BTreeMap<u32, String>,
) -> String {
    if diagnosing.0 == module {
        name.to_string()
    } else if let Some(alias) = aliases.get(&module) {
        format!("{alias}.{name}")
    } else {
        name.to_string()
    }
}

/// `alias` → imported module, first alias in alphabetical order when several
/// imports name the same module. `HOST` imports are capabilities, not modules.
fn import_aliases(module: &LoadedModule) -> BTreeMap<u32, String> {
    let mut pairs = Vec::new();
    let mut imported = module.imports.iter();
    for item in &module.program.items {
        let Item::Import { path, alias, .. } = item else {
            continue;
        };
        if path
            .first()
            .is_some_and(|part| part == bn_catalog::text("frontend", "msg.host"))
        {
            continue;
        }
        let Some(id) = imported.next() else {
            break;
        };
        pairs.push((alias.clone(), id.0));
    }
    pairs.sort();
    let mut aliases = BTreeMap::new();
    for (alias, id) in pairs {
        aliases.entry(id).or_insert(alias);
    }
    aliases
}

fn internal_type_at(text: &str) -> Option<(u32, &str, usize)> {
    let (body, marker) = if let Some(body) = text.strip_prefix("MODULE#") {
        (body, "MODULE#".len())
    } else {
        let body = text.strip_prefix('#')?;
        (body, 1)
    };
    let digits = body.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    let module = body[..digits].parse::<u32>().ok()?;
    let after_dot = body[digits..].strip_prefix('.')?;
    let name_len = after_dot
        .bytes()
        .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
        .count();
    let first = after_dot.as_bytes().first().copied()?;
    if name_len == 0 || (!first.is_ascii_alphabetic() && first != b'_') {
        return None;
    }
    Some((
        module,
        &after_dot[..name_len],
        marker + digits + 1 + name_len,
    ))
}

fn is_name_character(character: char) -> bool {
    character.is_ascii_alphanumeric() || character == '_'
}

/// Overlay keys use the same path `visit` looks up. On Windows a rooted
/// path such as `/virtual/main.bn` is not absolute; joining it with the
/// working directory keeps the drive and drops the rest.
fn normalized_overlays(overlays: &BTreeMap<PathBuf, String>) -> BTreeMap<PathBuf, String> {
    overlays
        .iter()
        .map(|(path, text)| (normalize(path), text.clone()))
        .collect()
}

fn normalize(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| {
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir().map_or_else(|_| path.to_path_buf(), |cwd| cwd.join(path))
        }
    })
}

#[path = "module_graph_paths.rs"]
mod paths;

#[cfg(test)]
#[path = "module_graph_tests.rs"]
mod tests;

fn module_error(
    source: &SourceFile,
    code: &'static str,
    message: impl Into<String>,
    span: Span,
) -> ModuleError {
    let diagnostic = crate::diagnostic::DiagId::from_code(code)
        .and_then(|id| {
            Diagnostic::structured(
                id,
                vec![("detail".into(), message.into().into())],
                vec![crate::diagnostic::Label {
                    span,
                    style: crate::diagnostic::LabelStyle::Primary,
                    text: None,
                }],
            )
            .ok()
        })
        .unwrap_or_else(|| Diagnostic {
            code,
            message: "module graph error".into(),
            span,
            structured: None,
        });
    ModuleError {
        source: Box::new(SourceFile::new(source.name.clone(), source.text.clone())),
        diagnostic: Box::new(diagnostic),
    }
}

fn default_span() -> Span {
    let start = Position {
        source_id: Position::UNKNOWN_SOURCE,
        revision: Position::UNKNOWN_REVISION,
        offset: 0,
        line: 1,
        column: 1,
    };
    Span { start, end: start }
}

/// `BINDING_INVALID` at the import that loaded the library.
fn binding_invalid(
    failure: &crate::module_binding::DescriptorFailure,
    importer: Option<(&SourceFile, Span)>,
) -> ModuleError {
    let path = failure.path.display().to_string();
    let (source, span) = importer.map_or_else(
        || (SourceFile::new(path.clone(), ""), default_span()),
        |(source, span)| {
            (
                SourceFile::new(source.name.clone(), source.text.clone()),
                span,
            )
        },
    );
    ModuleError {
        source: Box::new(source),
        diagnostic: Box::new(
            Diagnostic::structured(
                crate::diagnostic::DiagId::BINDING_INVALID,
                vec![
                    ("path".into(), path.into()),
                    ("detail".into(), failure.detail.clone().into()),
                ],
                vec![crate::diagnostic::Label {
                    span,
                    style: crate::diagnostic::LabelStyle::Primary,
                    text: None,
                }],
            )
            .expect("binding-invalid diagnostic schema is registered"),
        ),
    }
}

/// Whether `program` declares `name`: a top-level declaration, or
/// `Class.Member`, a member function of a class it declares.
fn declares(program: &Program, name: &str) -> bool {
    let (class, member) = match name.split_once('.') {
        Some((class, member)) => (class, Some(member)),
        None => (name, None),
    };
    program.items.iter().any(|item| {
        let Item::Declaration {
            name: declared,
            statements,
            ..
        } = item
        else {
            return false;
        };
        declared == class
            && member.is_none_or(|member| {
                statements.iter().any(|statement| {
                    matches!(statement, crate::ast::Statement::MemberFunction { name, .. } if name == member)
                })
            })
    })
}
