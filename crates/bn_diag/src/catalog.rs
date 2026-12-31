// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The diagnostic catalog: Fluent shards, their selection and rendering.

use super::{
    DiagId, DiagnosticSpec, DiagnosticValue, HashSet, Label, LabelStyle, OnceLock, Path, Severity,
    parse_config_string, strip_config_comment,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct CatalogEntry {
    pub id: DiagId,
    pub code: &'static str,
    pub title: String,
    pub message: String,
    pub label: Option<String>,
    pub label_secondary: Option<String>,
    pub causes: Vec<String>,
    pub help: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RenderedDiagnostic {
    pub severity: Severity,
    pub code: &'static str,
    pub title: String,
    pub message: String,
    pub labels: Vec<Label>,
    pub causes: Vec<String>,
    pub help: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Catalog {
    pub(crate) entries: std::collections::BTreeMap<DiagId, CatalogEntry>,
}

impl Catalog {
    /// Selects one immutable catalog using environment, configured directory,
    /// installation share directory, then embedded en-US precedence.
    ///
    /// # Errors
    ///
    /// Returns an error when the selected overlay cannot be read or validated.
    pub fn selected(configured_directory: Option<&Path>) -> Result<Self, String> {
        let environment = std::env::var_os("BN_DIAGNOSTICS_DIR").map(std::path::PathBuf::from);
        let beside = std::env::current_exe().ok().and_then(|exe| {
            let parent = exe.parent()?;
            let local = parent.join("share/bn/diagnostics/en-US");
            if local.is_dir() {
                return Some(local);
            }
            let prefix = parent.parent()?.join("share/bn/diagnostics/en-US");
            prefix.is_dir().then_some(prefix)
        });
        Self::selected_from_paths(
            environment.as_deref(),
            configured_directory,
            beside.as_deref(),
        )
    }

    /// Pure selection primitive used to verify path precedence without
    /// mutating process environment.
    ///
    /// # Errors
    ///
    /// Returns an error when the selected overlay cannot be read or validated.
    pub(crate) fn selected_from_paths(
        environment: Option<&Path>,
        configured: Option<&Path>,
        installed: Option<&Path>,
    ) -> Result<Self, String> {
        if let Some(directory) = environment.or(configured).or(installed) {
            return Self::embedded_en_us_with_overlay(directory);
        }
        Self::embedded_en_us()
    }

    /// Returns the process-wide validated embedded `en-US` catalog.
    ///
    /// # Panics
    ///
    /// Panics only if the repository's embedded catalog is invalid; that is a
    /// programmer/build-time invariant.
    #[must_use]
    pub fn embedded_global() -> &'static Self {
        static CATALOG: OnceLock<Catalog> = OnceLock::new();
        CATALOG.get_or_init(|| {
            Self::embedded_en_us().expect("embedded en-US diagnostics must be valid")
        })
    }

    /// Returns the process-wide catalog selected by the CLI environment.
    ///
    /// `BN_DIAGNOSTICS_DIR` is intentionally resolved once, so all diagnostics
    /// in one process observe the same immutable catalog. Without the
    /// variable, the validated embedded catalog is used.
    ///
    /// # Errors
    ///
    /// Returns an invalid overlay error without panicking.
    pub fn global_for_environment() -> Result<&'static Self, String> {
        static CATALOG: OnceLock<Result<Catalog, String>> = OnceLock::new();
        match CATALOG.get_or_init(|| Self::selected(None)) {
            Ok(catalog) => Ok(catalog),
            Err(error) => Err(error.clone()),
        }
    }

    /// Loads and validates the embedded `en-US` Fluent shards.
    ///
    /// # Errors
    ///
    /// Returns a catalog error if a shard has an unknown or duplicate id, a
    /// duplicate display code, a malformed attribute, or misses a registry id.
    pub(crate) fn embedded_en_us() -> Result<Self, String> {
        Self::from_shards([
            include_str!("../../../share/bn/diagnostics/en-US/lex.ftl"),
            include_str!("../../../share/bn/diagnostics/en-US/parse.ftl"),
            include_str!("../../../share/bn/diagnostics/en-US/sem.ftl"),
            include_str!("../../../share/bn/diagnostics/en-US/runtime.ftl"),
            include_str!("../../../share/bn/diagnostics/en-US/build.ftl"),
            include_str!("../../../share/bn/diagnostics/en-US/lsp.ftl"),
        ])
    }

    /// Loads embedded `en-US` and replaces entries found in an overlay
    /// directory. Missing overlay shards and entries fall back to embedded
    /// messages.
    ///
    /// # Errors
    ///
    /// Returns an error when an overlay shard cannot be read, contains a
    /// duplicate entry, or contains invalid Fluent attributes.
    pub(crate) fn embedded_en_us_with_overlay(directory: &Path) -> Result<Self, String> {
        if !directory.is_dir() {
            return Err(format!(
                "diagnostic overlay is not a readable directory: {}",
                directory.display()
            ));
        }
        let mut catalog = Self::embedded_en_us()?;
        let mut overlay_ids = HashSet::new();
        for shard in ["lex", "parse", "sem", "runtime", "build", "lsp"] {
            let path = directory.join(format!("{shard}.ftl"));
            if !path.is_file() {
                continue;
            }
            let text = std::fs::read_to_string(&path).map_err(|error| {
                format!("cannot read diagnostic overlay {}: {error}", path.display())
            })?;
            for entry in parse_shard(&text)? {
                validate_catalog_entry(&entry)?;
                if !overlay_ids.insert(entry.id) {
                    return Err(format!(
                        "duplicate diagnostic id in overlay: {}",
                        entry.id.code()
                    ));
                }
                catalog.entries.insert(entry.id, entry);
            }
        }
        Ok(catalog)
    }

    /// Parses the supported Fluent message subset from one or more shards.
    ///
    /// # Errors
    ///
    /// Returns an error for malformed entries or incomplete registry coverage.
    pub fn from_ftl(text: &str) -> Result<Self, String> {
        Self::from_shards([text])
    }

    fn from_shards<const N: usize>(shards: [&str; N]) -> Result<Self, String> {
        let mut entries = std::collections::BTreeMap::new();
        let mut codes = HashSet::new();
        for shard in shards {
            let parsed = parse_shard(shard)?;
            for entry in parsed {
                validate_catalog_entry(&entry)?;
                if entries.insert(entry.id, entry).is_some() {
                    return Err("duplicate diagnostic id".into());
                }
            }
        }
        for entry in entries.values() {
            if !codes.insert(entry.code) {
                return Err("duplicate diagnostic code".into());
            }
        }
        if let Some(missing) = DiagId::all().find(|id| !entries.contains_key(id)) {
            return Err(format!("missing catalog entry for {}", missing.code()));
        }
        Ok(Self { entries })
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Formats one spec only after it has survived sink filtering/deduplication.
    ///
    /// # Errors
    ///
    /// Returns an error when the spec has no catalog entry or an argument is
    /// missing from its message pattern.
    pub fn render(&self, spec: &DiagnosticSpec) -> Result<RenderedDiagnostic, String> {
        validate_arguments(spec)?;
        let entry = self
            .entries
            .get(&spec.id)
            .ok_or_else(|| format!("missing catalog entry for {}", spec.id.code()))?;
        let message = substitute(&entry.message, &spec.args)?;
        let causes = entry
            .causes
            .iter()
            .map(|cause| substitute(cause, &spec.args))
            .collect::<Result<Vec<_>, _>>()?;
        let help = match (replaced_help(spec), &entry.help) {
            (Some(help), _) => Some(help),
            (None, Some(help)) => Some(substitute(help, &spec.args)?),
            (None, None) => None,
        };
        let labels = spec
            .labels
            .iter()
            .map(|label| {
                let default = match label.style {
                    LabelStyle::Primary => entry.label.as_ref(),
                    LabelStyle::Secondary => entry.label_secondary.as_ref(),
                };
                let text = match (&label.text, default) {
                    (Some(text), _) => Some(text.clone()),
                    (None, Some(pattern)) => Some(substitute(pattern, &spec.args)?),
                    (None, None) => None,
                };
                Ok(Label {
                    span: label.span,
                    style: label.style,
                    text,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(RenderedDiagnostic {
            severity: spec.effective_severity,
            code: entry.code,
            title: substitute(&entry.title, &spec.args)?,
            message,
            labels,
            causes,
            help,
        })
    }
}

/// Reads `[diagnostics].dir` from the supported strict config subset.
///
/// # Errors
///
/// Returns an error for malformed, duplicate or unknown diagnostics settings.
pub fn diagnostic_directory_from_config(
    text: &str,
    config_path: &Path,
) -> Result<Option<std::path::PathBuf>, String> {
    let mut section = "";
    let mut directory = None;
    for raw in text.lines() {
        let line = strip_config_comment(raw)?.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = &line[1..line.len() - 1];
            continue;
        }
        if section != "diagnostics" {
            continue;
        }
        let (key, value) = line
            .split_once('=')
            .ok_or_else(|| format!("malformed diagnostics configuration: {line}"))?;
        if key.trim() != "dir" {
            return Err(format!("unknown diagnostics key: {}", key.trim()));
        }
        if directory.is_some() {
            return Err("duplicate diagnostics configuration key: dir".into());
        }
        let path = std::path::PathBuf::from(parse_config_string(value.trim())?);
        directory = Some(if path.is_absolute() {
            path
        } else {
            config_path
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .join(path)
        });
    }
    Ok(directory)
}

pub(crate) fn validate_catalog_entry(entry: &CatalogEntry) -> Result<(), String> {
    let schema = entry.id.argument_schema();
    for pattern in std::iter::once(&entry.message)
        .chain(std::iter::once(&entry.title))
        .chain(entry.label.iter())
        .chain(entry.label_secondary.iter())
        .chain(entry.causes.iter())
        .chain(entry.help.iter())
    {
        for argument in pattern_arguments(pattern)? {
            if !schema.iter().any(|expected| expected.name == argument) {
                return Err(format!(
                    "unknown catalog argument for {}: {argument}",
                    entry.id.code()
                ));
            }
        }
    }
    Ok(())
}

pub(crate) fn pattern_arguments(pattern: &str) -> Result<Vec<&str>, String> {
    let mut arguments = Vec::new();
    let mut cursor = 0;
    while let Some(relative) = pattern[cursor..].find("{$") {
        let start = cursor + relative + 2;
        let end = pattern[start..]
            .find('}')
            .map(|offset| start + offset)
            .ok_or_else(|| format!("unterminated Fluent argument in {pattern}"))?;
        arguments.push(&pattern[start..end]);
        cursor = end + 1;
    }
    Ok(arguments)
}

/// Renders the human-readable message for a structured spec from its arguments.
/// An explicit `message` argument wins; otherwise a per-code shape is used, and
/// the fallback joins all argument values (so `detail`-only codes render their
/// detail verbatim).
pub(crate) fn render_structured_message(spec: &DiagnosticSpec) -> String {
    spec.args
        .iter()
        .find(|(name, _)| name == "message")
        .map_or_else(
            || {
                let value = |name: &str| {
                    spec.args
                        .iter()
                        .find(|(argument, _)| argument == name)
                        .map_or_else(|| "<unknown>".to_string(), |(_, value)| value.to_string())
                };
                match spec.id {
                    DiagId::LEXICAL => {
                        format!("found '{}', expected {}", value("found"), value("expected"))
                    }
                    DiagId::PARSE => format!("expected {}", value("expected")),
                    _ => spec
                        .args
                        .iter()
                        .filter(|(name, _)| {
                            replaced_help(spec).is_none() || name != crate::schema::HELP
                        })
                        .map(|(_, value)| value.to_string())
                        .collect::<Vec<_>>()
                        .join(", "),
                }
            },
            |(_, value)| value.to_string(),
        )
}

/// The help the producer gave in place of the one of the catalog.
fn replaced_help(spec: &DiagnosticSpec) -> Option<String> {
    let optional = |name: &str| {
        let mut schema = spec.id.argument_schema().iter();
        schema.any(|argument| argument.name == name && !argument.required)
    };
    spec.args
        .iter()
        .find(|(name, _)| name == crate::schema::HELP && optional(name))
        .map(|(_, value)| value.to_string())
}

pub(crate) fn validate_arguments(spec: &DiagnosticSpec) -> Result<(), String> {
    let schema = spec.id.argument_schema();
    let mut seen = HashSet::new();
    for (name, value) in &spec.args {
        if !seen.insert(name.as_str()) {
            return Err(format!("duplicate diagnostic argument: {name}"));
        }
        let expected = schema
            .iter()
            .find(|argument| argument.name == name)
            .ok_or_else(|| format!("unknown diagnostic argument for {}: {name}", spec.id.code()))?;
        if value.kind() != expected.kind {
            return Err(format!(
                "invalid type for diagnostic argument {}.{name}: expected {:?}, got {:?}",
                spec.id.code(),
                expected.kind,
                value.kind()
            ));
        }
    }
    if let Some(missing) = schema
        .iter()
        .find(|argument| argument.required && !seen.contains(argument.name))
    {
        return Err(format!(
            "missing diagnostic argument for {}: {}",
            spec.id.code(),
            missing.name
        ));
    }
    Ok(())
}

pub(crate) fn parse_shard(text: &str) -> Result<Vec<CatalogEntry>, String> {
    let mut entries = Vec::new();
    let mut current: Option<CatalogEntryBuilder> = None;
    for raw in text.lines() {
        let line = raw.trim_end();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if !line.starts_with(' ') && !line.starts_with('\t') {
            let (id, value) = line
                .split_once('=')
                .ok_or_else(|| format!("malformed Fluent message: {line}"))?;
            if let Some(builder) = current.take() {
                entries.push(builder.finish()?);
            }
            let id = DiagId::from_fluent_id(id.trim())
                .ok_or_else(|| format!("unknown Fluent diagnostic id: {}", id.trim()))?;
            current = Some(CatalogEntryBuilder::new(id, value.trim()));
            continue;
        }
        let builder = current
            .as_mut()
            .ok_or_else(|| format!("attribute without message: {line}"))?;
        let attribute = line.trim();
        if !attribute.starts_with('.') {
            builder.continuation(attribute)?;
            continue;
        }
        let (name, value) = attribute
            .split_once('=')
            .ok_or_else(|| format!("malformed Fluent attribute: {line}"))?;
        builder.attribute(name.trim().trim_start_matches('.'), value.trim())?;
    }
    if let Some(builder) = current {
        entries.push(builder.finish()?);
    }
    Ok(entries)
}

#[derive(Default)]
pub(crate) struct CatalogEntryBuilder {
    id: Option<DiagId>,
    message: String,
    title: Option<String>,
    code: Option<&'static str>,
    label: Option<String>,
    label_secondary: Option<String>,
    causes: Vec<String>,
    help: Option<String>,
    last_field: Option<&'static str>,
    attributes: HashSet<String>,
}

impl CatalogEntryBuilder {
    fn new(id: DiagId, message: &str) -> Self {
        Self {
            id: Some(id),
            message: message.into(),
            last_field: Some("message"),
            ..Self::default()
        }
    }

    fn attribute(&mut self, name: &str, value: &str) -> Result<(), String> {
        if !self.attributes.insert(name.into()) {
            return Err(format!("duplicate Fluent attribute: {name}"));
        }
        match name {
            "title" => self.title = Some(value.into()),
            "code" => {
                if value != self.id.expect("builder id").code() {
                    return Err(format!("Fluent code does not match registry: {value}"));
                }
                self.code = Some(self.id.expect("builder id").code());
            }
            "label" => self.label = Some(value.into()),
            "label_secondary" => self.label_secondary = Some(value.into()),
            "cause" | "cause2" | "cause3" => self.causes.push(value.into()),
            "help" => self.help = Some(value.into()),
            _ => return Err(format!("unknown Fluent attribute: {name}")),
        }
        self.last_field = Some(match name {
            "title" => "title",
            "code" => "code",
            "label" => "label",
            "label_secondary" => "label_secondary",
            "cause" | "cause2" | "cause3" => "cause",
            "help" => "help",
            _ => unreachable!("attribute names checked above"),
        });
        Ok(())
    }

    fn continuation(&mut self, value: &str) -> Result<(), String> {
        let target = match self.last_field {
            Some("message") => &mut self.message,
            Some("title") => self.title.as_mut().expect("title was assigned"),
            Some("label") => self.label.as_mut().expect("label was assigned"),
            Some("label_secondary") => self
                .label_secondary
                .as_mut()
                .expect("secondary label was assigned"),
            Some("cause") => self.causes.last_mut().expect("cause was assigned"),
            Some("help") => self.help.as_mut().expect("help was assigned"),
            Some("code") => return Err("Fluent code attribute cannot be multiline".into()),
            _ => return Err("Fluent continuation has no preceding value".into()),
        };
        target.push('\n');
        target.push_str(value);
        Ok(())
    }

    fn finish(self) -> Result<CatalogEntry, String> {
        let id = self.id.expect("builder id");
        if self.message.trim().is_empty() {
            return Err(format!("empty message for {}", id.code()));
        }
        if self
            .title
            .as_deref()
            .is_none_or(|title| title.trim().is_empty())
        {
            return Err(format!("empty or missing title for {}", id.code()));
        }
        Ok(CatalogEntry {
            id,
            code: self
                .code
                .ok_or_else(|| format!("missing code for {}", id.code()))?,
            title: self.title.expect("non-empty title checked above"),
            message: self.message,
            label: self.label,
            label_secondary: self.label_secondary,
            causes: self.causes,
            help: self.help,
        })
    }
}

pub(crate) fn substitute(
    pattern: &str,
    args: &[(String, DiagnosticValue)],
) -> Result<String, String> {
    let mut output = pattern.to_owned();
    let mut cursor = 0;
    while let Some(relative) = output[cursor..].find("{$") {
        let start = cursor + relative;
        let end = output[start..]
            .find('}')
            .map(|offset| start + offset)
            .ok_or_else(|| format!("unterminated Fluent argument in {pattern}"))?;
        let name = &output[start + 2..end];
        let value = args
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.to_string())
            .ok_or_else(|| format!("missing Fluent argument: {name}"))?;
        output.replace_range(start..=end, &value);
        cursor = start + value.len();
    }
    Ok(output)
}
