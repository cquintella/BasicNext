// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use std::{
    collections::{BTreeMap, HashMap},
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
            Self::BnHome => "BN_HOME",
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
    pub program: Program,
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
    let entry = normalize(entry.as_ref());
    let root_directory = entry.parent().map_or_else(PathBuf::new, PathBuf::from);
    let standard = discover_standard_root(&root_directory, std::env::var_os("BN_HOME"));
    let roots = effective_module_paths(&root_directory, &standard, extras);
    let mut loader = Loader {
        root_directory,
        states: HashMap::new(),
        modules: Vec::new(),
        session,
        overlays: normalized_overlays(overlays),
        roots: &roots,
    };
    let root = loader.visit(&entry, None, None)?;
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
            .flat_map(|directory| {
                [
                    directory.join("modules/bn"),
                    directory.join("bnstandardlibs/modules/bn"),
                ]
            })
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
}

impl Loader<'_> {
    fn visit(
        &mut self,
        path: &Path,
        importer: Option<(&SourceFile, Span)>,
        root: Option<ModuleRoot>,
    ) -> Result<ModuleId, ModuleError> {
        let requested = path.display().to_string();
        let path = normalize(path);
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
        let tokens = lex(&source).map_err(|diagnostic| ModuleError {
            source: Box::new(source.clone()),
            diagnostic: Box::new(diagnostic),
        })?;
        let program = parse_named(&tokens, &source.name).map_err(|diagnostic| ModuleError {
            source: Box::new(source.clone()),
            diagnostic: Box::new(diagnostic),
        })?;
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
        let parent = read_source(
            &normalize(&parent_path),
            Some((importer, span)),
            self.session,
            &self.overlays,
        )?;
        let exports_name = lex(&parent)
            .ok()
            .and_then(|tokens| parse_named(&tokens, &parent.name).ok())
            .is_some_and(|program| {
                program.items.iter().any(|item| match item {
                    Item::Declaration { exported, name, .. }
                    | Item::Constant { exported, name, .. } => *exported && name == export,
                    Item::Import { .. } => false,
                })
            });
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

    fn import_path(&self, parts: &[String]) -> (PathBuf, Option<ModuleRoot>) {
        let mut fallback = self.root_directory.clone();
        for part in parts {
            fallback.push(part);
        }
        fallback.set_extension("bn");
        for root in self.roots {
            let mut candidate = root.path.clone();
            for part in parts {
                candidate.push(part);
            }
            candidate.set_extension("bn");
            if exact_module_exists(&root.path, parts) {
                return (candidate, Some(root.clone()));
            }
        }
        (fallback, None)
    }
}

/// Whether `root` holds the module `parts` with every directory and the file
/// named letter for letter (0.6.md, "Module names and files"), even on a file
/// system that ignores case.
fn exact_module_exists(root: &Path, parts: &[String]) -> bool {
    let Some((file, directories)) = parts.split_last() else {
        return false;
    };
    let mut directory = root.to_path_buf();
    for name in directories {
        if !has_exact_entry(&directory, name) {
            return false;
        }
        directory.push(name);
    }
    has_exact_entry(&directory, &format!("{file}.bn"))
}

fn has_exact_entry(directory: &Path, name: &str) -> bool {
    fs::read_dir(directory).is_ok_and(|entries| {
        entries
            .flatten()
            .any(|entry| entry.file_name() == std::ffi::OsStr::new(name))
    })
}

fn read_source(
    path: &Path,
    importer: Option<(&SourceFile, Span)>,
    session: &mut FrontendSession,
    overlays: &BTreeMap<PathBuf, String>,
) -> Result<SourceFile, ModuleError> {
    let name = path.display().to_string();
    let text = overlays
        .get(path)
        .cloned()
        .map_or_else(|| fs::read_to_string(path), Ok);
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

#[cfg(test)]
#[allow(clippy::items_after_test_module)]
mod tests {
    use super::{
        BTreeMap, HashMap, Item, Loader, ModuleRoot, PathBuf, RootProvenance,
        discover_standard_root, effective_module_paths, load_with_overlays, load_with_session,
        source_of, spell_diagnostic_text,
    };
    use crate::frontend_session::FrontendSession;

    #[test]
    fn loader_reuses_a_module_across_equivalent_path_spellings() {
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let repository = if manifest.join("tests/modules").is_dir() {
            manifest
        } else {
            manifest
                .parent()
                .and_then(|parent| parent.parent())
                .expect("frontend crate lives below the repository root")
                .to_path_buf()
        };
        let graph = repository.join("tests/modules/graph");
        let mut session = FrontendSession::default();
        let standard = ModuleRoot {
            path: repository.join("modules/bn"),
            provenance: RootProvenance::EntryAncestor,
        };
        let roots = effective_module_paths(&graph, &standard, &[]);
        let mut loader = Loader {
            root_directory: graph.clone(),
            states: HashMap::new(),
            modules: Vec::new(),
            session: &mut session,
            overlays: BTreeMap::new(),
            roots: &roots,
        };
        let first = loader
            .visit(&graph.join("main.bn"), None, None)
            .expect("load module");
        let second = loader
            .visit(&graph.join("./main.bn"), None, None)
            .expect("reuse module");
        assert_eq!(first, second);
    }

    #[test]
    fn bn_home_overrides_ancestor_search_even_when_empty() {
        let scratch = std::env::temp_dir().join(format!("bn-home-{}", std::process::id()));
        let home = scratch.join("home");
        std::fs::create_dir_all(home.join("modules/bn")).expect("home stdlib");
        // Entry lives under a directory that has its own ancestor modules/bn.
        // Created explicitly: Windows resolves `..` before creating, so the
        // `modules/bn` inside the entry path would not exist there.
        std::fs::create_dir_all(scratch.join("hijack/modules/bn")).expect("ancestor stdlib");
        let project = scratch.join("hijack/modules/bn/../../src");
        std::fs::create_dir_all(&project).expect("project dir");
        let root = discover_standard_root(&project, Some(home.clone().into_os_string()));
        assert_eq!(root.provenance, RootProvenance::BnHome);
        assert_eq!(root.path, home.join("modules/bn"));

        let missing = scratch.join("nowhere");
        let root = discover_standard_root(&project, Some(missing.clone().into_os_string()));
        assert_eq!(root.provenance, RootProvenance::BnHome);
        assert_eq!(
            root.path,
            missing.join("modules/bn"),
            "BN_HOME never falls through"
        );

        let root = discover_standard_root(&project, None);
        assert_eq!(root.provenance, RootProvenance::EntryAncestor);
        std::fs::remove_dir_all(&scratch).ok();
    }

    #[test]
    fn effective_roots_keep_first_provenance_for_duplicate_paths() {
        let entry = PathBuf::from("/tmp/bn-roots/app");
        let standard = ModuleRoot {
            path: PathBuf::from("/tmp/bn-roots/modules/bn"),
            provenance: RootProvenance::Cwd,
        };
        let extras = [
            ModuleRoot {
                path: PathBuf::from("/tmp/bn-roots/app"),
                provenance: RootProvenance::CliFlag,
            },
            ModuleRoot {
                path: PathBuf::from("/opt/bn"),
                provenance: RootProvenance::Config,
            },
        ];
        let roots = effective_module_paths(&entry, &standard, &extras);
        let labels: Vec<_> = roots.iter().map(|root| root.provenance.label()).collect();
        assert_eq!(
            labels,
            ["entry-dir", "entry-dir", "cwd-ancestor", "config"],
            "duplicate entry dir from CLI is dropped, keeping entry-dir provenance"
        );
    }

    #[test]
    fn load_with_session_propagates_snapshot_identity_to_module_spans() {
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let repository = if manifest.join("tests/modules").is_dir() {
            manifest
        } else {
            manifest
                .parent()
                .and_then(|parent| parent.parent())
                .expect("frontend crate lives below the repository root")
                .to_path_buf()
        };
        let entry = repository.join("tests/modules/graph/main.bn");
        let mut session = FrontendSession::default();
        let graph = load_with_session(&entry, &mut session).expect("load module graph");
        let root = graph
            .modules
            .iter()
            .find(|module| module.id == graph.root)
            .expect("graph root");
        let snapshot = session
            .snapshot(root.source.source_id)
            .expect("root snapshot");
        assert_eq!(root.source.source_id, snapshot.source);
        assert_eq!(root.source.revision, snapshot.revision);
        let span = match &root.program.items[0] {
            Item::Import { span, .. }
            | Item::Constant { span, .. }
            | Item::Declaration { span, .. } => *span,
        };
        assert_ne!(span.source_id(), crate::source::SourceId::UNKNOWN);
        assert_eq!(span.revision(), snapshot.revision);
    }

    #[test]
    fn imported_type_names_use_the_diagnosing_modules_spelling() {
        let entry = PathBuf::from("/bn-module-spelling/main.bn");
        let library = PathBuf::from("/bn-module-spelling/lib.bn");
        let mut overlays = BTreeMap::new();
        overlays.insert(library.clone(), "EXPORT CONST Answer = 1\n".into());
        overlays.insert(
            entry.clone(),
            "IMPORT lib AS L\nFUNCTION Start() AS VOID\nEND FUNCTION\n".into(),
        );
        let mut session = FrontendSession::default();
        let graph = load_with_overlays(&entry, &mut session, &overlays).expect("load overlays");
        let main = graph
            .modules
            .iter()
            .find(|module| module.id == graph.root)
            .expect("entry module");
        let library_module = graph
            .modules
            .iter()
            .find(|module| module.id != graph.root)
            .expect("imported module");
        let stored = &source_of(&graph, library_module.source.source_id)
            .expect("library source")
            .name;
        // Windows may spell the same path with `\` or `/`.
        assert_eq!(
            std::path::Path::new(stored)
                .components()
                .collect::<Vec<_>>(),
            super::normalize(&library).components().collect::<Vec<_>>()
        );
        let internal = "POINTER TO MODULE#0.Box OR NULL, and #0.Box";
        assert_eq!(
            spell_diagnostic_text(internal, main.source.source_id, &graph),
            "POINTER TO L.Box OR NULL, and L.Box"
        );
        assert_eq!(
            spell_diagnostic_text(internal, library_module.source.source_id, &graph),
            "POINTER TO Box OR NULL, and Box"
        );
        assert_eq!(
            spell_diagnostic_text("a#0.Box HOST.Net", main.source.source_id, &graph),
            "a#0.Box HOST.Net"
        );
    }
}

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
