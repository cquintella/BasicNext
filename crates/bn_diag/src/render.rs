// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Plain-text formatting of rendered diagnostics and source excerpts.

use bn_source::{Position, SourceFile};

use super::{RenderedDiagnostic, Severity};

pub(super) fn headline(rendered: &RenderedDiagnostic) -> String {
    let severity = match rendered.severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
    };
    let (code, title) = (&rendered.code, &rendered.title);
    format!("{severity}[{code}]: {title}: {}", rendered.message)
}

pub(super) fn render_catalog_diagnostic(
    source: &SourceFile,
    rendered: &RenderedDiagnostic,
) -> String {
    if rendered.labels.is_empty() {
        // A tool diagnostic (no source position): no excerpt.
        return headline(rendered) + &explanation(rendered, 1);
    }
    let position = rendered.labels.first().map_or(
        Position {
            source_id: source.source_id,
            revision: source.revision,
            offset: 0,
            line: 1,
            column: 1,
        },
        |label| label.span.start(),
    );
    let label = rendered
        .labels
        .first()
        .and_then(|label| label.text.as_deref())
        .unwrap_or("");
    let (excerpt, width) = excerpt(source, position, label);
    headline(rendered) + &excerpt + &explanation(rendered, width)
}

/// The source excerpt under a diagnostic's first line, and its gutter width: as
/// wide as the line number, so every `|` lines up and `^` is under the column.
pub(super) fn excerpt(source: &SourceFile, position: Position, label: &str) -> (String, usize) {
    let width = position.line.to_string().len();
    let gutter = " ".repeat(width);
    let label = format!("{}{label}", if label.is_empty() { "" } else { " " });
    let text = format!(
        "\n{gutter}--> {name}:{line}:{column}\n{gutter} |\n{line:>width$} | {text}\n{gutter} | {padding}^{label}",
        name = source.name,
        line = position.line,
        column = position.column,
        text = source.line(position.line),
        padding = " ".repeat(position.column.saturating_sub(1)),
    );
    (text, width)
}

/// The catalog's causes and help, one line each, indented to the gutter `width`
/// (every diagnostic explains itself: what happened and what to do).
fn explanation(rendered: &RenderedDiagnostic, width: usize) -> String {
    use std::fmt::Write as _;
    let mut text = String::new();
    for cause in &rendered.causes {
        let _ = write!(text, "\n{:width$} = cause: {cause}", "");
    }
    if let Some(help) = &rendered.help {
        let _ = write!(text, "\n{:width$} = help: {help}", "");
    }
    text
}
