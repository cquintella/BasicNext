// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Native runtime diagnostics. A trap site branches to
//! its own block, which prints the diagnostic `bni` would print and then
//! joins the function's trap exit. The text is rendered at compile time by
//! the caller's renderer (the shared catalog and the source), so the program
//! embeds no catalog; facts known only at run time (an index, an exact
//! result) are marked slots that `bn_rt_trap_report` fills.
//!
//! The diagnostic travels in the constant's symbol (`@.bn_trap_<hex>`), the
//! pattern `@.bn_typename_<hex>` uses: sites need no module-wide registry,
//! and [`define_trap_globals`] renders every symbol the text references.

#![allow(clippy::wildcard_imports)]
use super::*;

use crate::ir::{
    BinaryOp, CastOp, ICmpCond, InstSink as _, LlvmInst as I, LlvmOperand as O, LlvmType as T,
};
use bn_diag::{DiagId, Diagnostic, DiagnosticValue, Label, LabelStyle};
use bn_source::{Position, Revision, SourceId, Span};

/// One argument of a trap diagnostic.
pub(crate) enum Fact {
    /// Known when compiling.
    Text(String),
    /// `template` with its `{}` replaced by an `i128` LLVM operand read when
    /// the trap fires (at most two runtime facts per site).
    Runtime(&'static str, O),
    /// A runtime fact with a dynamically constructed template.
    RuntimeDynamic(String, O),
}

/// A slot for runtime fact `index` in rendered text; `bn_rt_trap_report`
/// replaces it with the value. Control characters never occur in rendered
/// catalog text or BN source excerpts.
const SLOT: char = '\u{1}';
const FIELD: char = '\u{1f}';
const PAIR: char = '\u{1e}';
const PREFIX: &str = "@.bn_trap_";
/// A site whose runtime function records its failure (`RuntimeFailure`):
/// one rendered text per identity the call can raise, every fact a named
/// slot `\u{1}name\u{2}` the runtime fills from the record.
const SET_PREFIX: &str = "@.bn_trapset_";
const NAMED_END: char = '\u{2}';
/// Opens one fact a site fixed at compile time inside a set entry:
/// `CODE\u{1c}name\u{1e}value`; a fixed fact fills its slot when rendering.
const FACT: char = '\u{1c}';
/// The constant a `stop` call passes `bn_rt_library_stop`: the member's
/// name, its declared ids and, inside a library member written in BN, that
/// member: `member\u{1f}A+B\u{1f}body`.
const STOP_CALL_PREFIX: &str = "@.bn_stopcall_";
/// The rendered location of a program call into a library member written in
/// BN and the member's name, `block\u{1f}indent\u{1f}member`, which `bn_rt_library_call_site` holds while the
/// member runs.
const CALL_SITE_PREFIX: &str = "@.bn_callsite_";
/// Starts the payload of a trap raised inside such a member, and, in its
/// rendered text, stands for the call site's location block.
const CALL_SITE: char = '\u{3}';
/// Starts a note line of such a trap: it takes the call site's indent.
const NOTE_INDENT: char = '\u{4}';
/// Stands, in a call site's location block, for the label after its carets:
/// the label belongs to the trap, which the call site does not know.
const SITE_LABEL: char = '\u{5}';
/// Ends, in such a trap, the label that follows [`CALL_SITE`] and fills
/// [`SITE_LABEL`].
const LABEL_END: char = '\u{6}';
const ENTRY: char = '\u{1d}';
const CODE_END: char = '\u{1e}';

/// Branches to a trap block when `condition` holds, else to `ok`: the block
/// reports `id` with `facts` at the current instruction's span, then joins
/// the function's trap exit (`trap_numeric_overflow`).
pub(crate) fn emit_trap(
    text: &mut crate::ir::LlvmModule,
    block_id: BlockId,
    state: &mut EmissionState,
    condition: &O,
    ok: String,
    id: DiagId,
    facts: Vec<(&'static str, Fact)>,
) {
    let (symbol, runtime) = trap_symbol(state, id, facts);
    let mut operands = runtime.into_iter();
    let first = operands.next().unwrap_or_else(|| O::int(0));
    let second = operands.next().unwrap_or_else(|| O::int(0));
    let site = take_continuation(block_id, state);
    emit_branch_to_site(text, condition, &site, &ok);
    state.control_flow.label(text, site.clone());
    // Each fact crosses the ABI as two i64 halves (no portable i128 C ABI).
    let mut args = vec![(T::Ptr, O::global(symbol))];
    for (index, operand) in [first, second].into_iter().enumerate() {
        let name = format!("{site}.fact{index}");
        let r = |part: &str| O::reg(format!("{name}.{part}"));
        let low = I::cast(CastOp::Trunc, T::I128, operand.clone(), T::I64);
        text.assign(format!("{name}.lo"), low);
        let shifted = I::binary(BinaryOp::LShr, T::I128, operand, O::int(64));
        text.assign(format!("{name}.shr"), shifted);
        text.assign(
            format!("{name}.hi"),
            I::cast(CastOp::Trunc, T::I128, r("shr"), T::I64),
        );
        args.extend([(T::I64, r("lo")), (T::I64, r("hi"))]);
    }
    text.emit(I::call(T::Void, "bn_rt_trap_report", args));
    text.emit(I::Br {
        dest: "trap_numeric_overflow".into(),
    });
    state.control_flow.label(text, ok);
    state.needs_numeric_overflow_trap = true;
}

/// The constant symbol carrying `id` with `facts` at the current span, and
/// the runtime operands in slot order. A `bn_rt` function that fails inside
/// takes the symbol as an argument and supplies the runtime facts itself.
pub(crate) fn trap_symbol(
    state: &EmissionState,
    id: DiagId,
    facts: Vec<(&'static str, Fact)>,
) -> (String, Vec<O>) {
    let mut runtime = Vec::new();
    let mut payload = String::new();
    if state.library_body.is_some() {
        payload.push(CALL_SITE);
    }
    payload.push_str(id.code());
    payload.push_str(&span_payload(state));
    for (name, fact) in facts {
        let value = match fact {
            Fact::Text(text) => text,
            Fact::Runtime(template, operand) => {
                let slot = format!("{SLOT}{}", runtime.len());
                runtime.push(operand);
                template.replacen("{}", &slot, 1)
            }
            Fact::RuntimeDynamic(template, operand) => {
                let slot = format!("{SLOT}{}", runtime.len());
                runtime.push(operand);
                template.replacen("{}", &slot, 1)
            }
        };
        let _ = write!(payload, "{FIELD}{name}{PAIR}{value}");
    }
    (format!("{PREFIX}{}", hex(&payload)), runtime)
}

/// Inclusive process-status limit (`0.7.md`, "`STOP`"): `0..255`.
const EXIT_CODE_MAX: i64 = 255;

/// `INVALID_EXIT_CODE` when `value` is outside `0..255`. The caret is the
/// `Start` function, which is where `bni` reports the status (`exit_code`).
/// The check uses the integer's full width, before a narrowing to the
/// process status.
pub(crate) fn emit_exit_range_check(
    text: &mut crate::ir::LlvmModule,
    module: &Module,
    block_id: BlockId,
    value: ValueId,
    ty: &Type,
    state: &mut EmissionState,
) {
    let saved = state.span;
    if let Some(entry) = module.entry() {
        state.span = entry.span;
    }
    let tag = text.fresh_tag();
    let wide = format!("exitwide{tag}");
    let from = llvm_type(ty).unwrap_or_else(|| {
        panic!(
            "{}",
            bn_catalog::text("llvm", "msg.validated_exit_code_type")
        )
    });
    let opcode = if is_unsigned(ty) {
        CastOp::ZExt
    } else {
        CastOp::SExt
    };
    text.assign(
        wide.clone(),
        I::cast(opcode, from, value_reg(value), T::I128),
    );
    let bad = format!("exitbad{tag}");
    let wide_reg = O::reg(&wide);
    if is_unsigned(ty) {
        text.assign(
            bad.clone(),
            I::icmp(ICmpCond::Ugt, T::I128, wide_reg, O::int(EXIT_CODE_MAX)),
        );
    } else {
        let below = format!("exitbelow{tag}");
        let above = format!("exitabove{tag}");
        text.assign(
            below.clone(),
            I::icmp(ICmpCond::Slt, T::I128, wide_reg.clone(), O::int(0)),
        );
        text.assign(
            above.clone(),
            I::icmp(ICmpCond::Sgt, T::I128, wide_reg, O::int(EXIT_CODE_MAX)),
        );
        text.assign(
            bad.clone(),
            I::binary(BinaryOp::Or, T::I1, O::reg(below), O::reg(above)),
        );
    }
    let ok = take_continuation(block_id, state);
    emit_trap(
        text,
        block_id,
        state,
        &O::reg(bad),
        ok,
        DiagId::INVALID_EXIT_CODE,
        vec![(
            "detail",
            Fact::Text(bn_diag::trap_texts::EXIT_CODE_RANGE.into()),
        )],
    );
    state.span = saved;
}

/// `NUMERIC_OVERFLOW` when `condition` holds, reporting the exact `i128`
/// value that did not fit `ty` (the interpreter's "converting V to T").
pub(crate) fn emit_overflow_trap(
    text: &mut crate::ir::LlvmModule,
    block_id: BlockId,
    state: &mut EmissionState,
    condition: &O,
    ok: String,
    exact: &O,
    ty: &Type,
) {
    let Type::Integer(kind) = ty else {
        unreachable!("an overflow check on an integer type")
    };
    let template = match kind {
        IntegerType::Byte => "converting {} to BYTE",
        IntegerType::Int8 => "converting {} to INT8",
        IntegerType::Int16 => "converting {} to INT16",
        IntegerType::Int32 => "converting {} to INT32",
        IntegerType::Int64 => "converting {} to INT64",
        IntegerType::UInt16 => "converting {} to UINT16",
        IntegerType::UInt32 => "converting {} to UINT32",
        IntegerType::UInt64 => "converting {} to UINT64",
    };
    emit_trap(
        text,
        block_id,
        state,
        condition,
        ok,
        DiagId::NUMERIC_OVERFLOW,
        vec![("operation", Fact::Runtime(template, exact.clone()))],
    );
}

/// The span before the first instruction of a function is lowered.
pub(crate) const fn unknown_span() -> Span {
    Span::unknown()
}

/// The symbol of a failure set at the current span: the diagnostic of each
/// identity in `ids`, rendered with named slots for all its arguments.
pub(crate) fn trap_set_symbol(state: &EmissionState, ids: &[DiagId]) -> String {
    let entries = ids.iter().map(|id| (*id, Vec::new())).collect::<Vec<_>>();
    trap_set_symbol_with_facts(state, &entries)
}

/// The ten span numbers, each preceded by `FIELD`.
fn span_payload(state: &EmissionState) -> String {
    let mut payload = String::new();
    for position in [state.span.start(), state.span.end()] {
        for value in [
            position.source_id.0,
            position.revision.0,
            position.offset as u64,
            position.line as u64,
            position.column as u64,
        ] {
            let _ = write!(payload, "{FIELD}{value}");
        }
    }
    payload
}

/// A set whose entries carry facts fixed at compile time (a library stop:
/// the member's name); a fact left out stays a slot the runtime fills.
pub(crate) fn trap_set_symbol_with_facts(
    state: &EmissionState,
    entries: &[(DiagId, Vec<(&'static str, String)>)],
) -> String {
    let mut payload = String::new();
    if state.library_body.is_some() {
        payload.push(CALL_SITE);
    }
    payload.push_str(&span_payload(state));
    for (id, facts) in entries {
        let _ = write!(payload, "{FIELD}{}", id.code());
        for (name, value) in facts {
            let _ = write!(payload, "{FACT}{name}{PAIR}{value}");
        }
    }
    format!("{SET_PREFIX}{}", hex(&payload))
}

/// The constant of a `stop` call of `member` declaring `declared` (`A+B`).
pub(crate) fn stop_call_symbol(state: &EmissionState, member: &str, declared: &str) -> String {
    let mut payload = format!("{member}{FIELD}{declared}");
    if let Some(body) = &state.library_body {
        let _ = write!(payload, "{FIELD}{body}");
    }
    format!("{STOP_CALL_PREFIX}{}", hex(&payload))
}

/// The slot the runtime fills with the library member the program called.
pub(crate) fn called_member_slot() -> String {
    format!("{SLOT}called{NAMED_END}")
}

/// Branches to `trap_bn_rt` when `failed` holds, printing the failure the
/// runtime recorded with this site's texts for `ids` first.
pub(crate) fn emit_failure_trap(
    text: &mut crate::ir::LlvmModule,
    block_id: BlockId,
    state: &mut EmissionState,
    failed: &O,
    ok: String,
    ids: &[DiagId],
) {
    let set = trap_set_symbol(state, ids);
    emit_set_trap(text, block_id, state, failed, ok, set);
}

/// Branches to `trap_bn_rt` when `failed` holds, printing the recorded
/// failure with the texts of `set` first.
pub(crate) fn emit_set_trap(
    text: &mut crate::ir::LlvmModule,
    block_id: BlockId,
    state: &mut EmissionState,
    failed: &O,
    ok: String,
    set: String,
) {
    let site = take_continuation(block_id, state);
    emit_branch_to_site(text, failed, &site, &ok);
    state.control_flow.label(text, site);
    let args = vec![(T::Ptr, O::global(set))];
    text.emit(I::call(T::Void, "bn_rt_trap_report_failure", args));
    text.emit(I::Br {
        dest: "trap_bn_rt".into(),
    });
    state.control_flow.label(text, ok);
    state.needs_bn_rt_trap = true;
}

/// Branches to `trap_bn_rt` when `failed` holds: the runtime function already
/// printed this site's diagnostic.
pub(crate) fn emit_reported_trap(
    text: &mut crate::ir::LlvmModule,
    state: &mut EmissionState,
    failed: &O,
    ok: String,
) {
    emit_branch_to_site(text, failed, "trap_bn_rt", &ok);
    state.control_flow.label(text, ok);
    state.needs_bn_rt_trap = true;
}

fn hex(text: &str) -> String {
    text.bytes().fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    })
}

fn unhex(hex: &str) -> Option<String> {
    let bytes = (0..hex.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(hex.get(index..index + 2)?, 16).ok())
        .collect::<Option<Vec<u8>>>()?;
    String::from_utf8(bytes).ok()
}

/// The span encoded by `span_payload`, read from `fields`.
fn decode_span<'a>(fields: &mut impl Iterator<Item = &'a str>) -> Option<Span> {
    let mut number = || fields.next()?.parse::<u64>().ok();
    let mut position = || {
        Some(Position {
            source_id: SourceId(number()?),
            revision: Revision(number()?),
            offset: usize::try_from(number()?).ok()?,
            line: usize::try_from(number()?).ok()?,
            column: usize::try_from(number()?).ok()?,
        })
    };
    Some(Span::new(position()?, position()?))
}

fn primary(span: Span) -> Vec<Label> {
    vec![Label {
        span,
        style: LabelStyle::Primary,
        text: None,
    }]
}

/// The diagnostic a trap symbol carries.
fn decode(payload: &str) -> Option<Diagnostic> {
    let mut fields = payload.split(FIELD);
    let id = DiagId::from_code(fields.next()?)?;
    let span = decode_span(&mut fields)?;
    let arguments = fields
        .map(|field| {
            let (name, value) = field.split_once(PAIR)?;
            Some((name.to_owned(), DiagnosticValue::Text(value.to_owned())))
        })
        .collect::<Option<Vec<_>>>()?;
    Diagnostic::structured(id, arguments, primary(span)).ok()
}

/// The diagnostic text of a trap site: one in a library body takes its place
/// from the program's call when it fires.
fn render_site(library: bool, text: String) -> String {
    if library { at_call_site(&text) } else { text }
}

/// Splits the [`CALL_SITE`] mark of a library body from a trap's payload.
fn split_library_mark(payload: &str) -> (bool, &str) {
    payload
        .strip_prefix(CALL_SITE)
        .map_or((false, payload), |rest| (true, rest))
}

/// The entries of a failure set: `CODE\u{1e}text` joined by `\u{1d}`.
fn render_set(payload: &str, render: &dyn Fn(&Diagnostic) -> String) -> Option<String> {
    let (library, payload) = split_library_mark(payload);
    let mut fields = payload.split(FIELD).skip(1);
    let span = decode_span(&mut fields)?;
    let entries = fields
        .map(|field| {
            let mut parts = field.split(FACT);
            let code = parts.next()?;
            let fixed = parts
                .map(|fact| fact.split_once(PAIR))
                .collect::<Option<Vec<_>>>()?;
            let id = DiagId::from_code(code)?;
            let arguments = id
                .argument_schema()
                .iter()
                .map(|argument| {
                    let value = fixed
                        .iter()
                        .find(|(name, _)| *name == argument.name)
                        .map_or_else(
                            || format!("{SLOT}{}{NAMED_END}", argument.name),
                            |(_, value)| (*value).to_owned(),
                        );
                    (argument.name.to_owned(), DiagnosticValue::Text(value))
                })
                .collect();
            let diagnostic = Diagnostic::structured(id, arguments, primary(span)).ok()?;
            let text = render_site(library, render(&diagnostic));
            Some(format!("{code}{CODE_END}{text}"))
        })
        .collect::<Option<Vec<_>>>()?;
    Some(entries.join(&ENTRY.to_string()))
}

/// Defines every `@.bn_trap_<hex>` the module references with the text
/// `render` gives its diagnostic, and declares `bn_rt_trap_report`.
pub(crate) fn define_trap_globals(
    text: &mut crate::ir::LlvmModule,
    render: &dyn Fn(&Diagnostic) -> String,
) {
    let globals = text.referenced_globals();
    let referenced = |prefix: &str| {
        let prefix = prefix.trim_start_matches('@');
        (globals.iter().filter_map(|name| name.strip_prefix(prefix)))
            .map(|rest| {
                rest.chars()
                    .take_while(char::is_ascii_hexdigit)
                    .collect::<String>()
            })
            .collect::<std::collections::BTreeSet<_>>()
    };
    let symbols = referenced(PREFIX);
    let sets = referenced(SET_PREFIX);
    let message = |name: String, rendered: &str| {
        let bytes = rendered.bytes().chain(std::iter::once(0)).collect();
        crate::ir::LlvmGlobal::c_string(name, bytes, true)
    };
    for hex in &sets {
        let rendered = unhex(hex)
            .and_then(|payload| render_set(&payload, render))
            .unwrap_or_default();
        text.global(message(format!("{SET_PREFIX}{hex}"), &rendered));
    }
    for hex in referenced(STOP_CALL_PREFIX) {
        let payload = unhex(&hex).unwrap_or_default();
        text.global(message(format!("{STOP_CALL_PREFIX}{hex}"), &payload));
    }
    let call_sites = referenced(CALL_SITE_PREFIX);
    if !call_sites.is_empty() {
        define_call_sites(text, &call_sites, render);
        report_function(text, &crate::runtime_abi::LIBRARY_CALL_SITE);
    }
    // The ARC glue reports a broken core invariant with the null set.
    let failure = &crate::runtime_abi::TRAP_REPORT_FAILURE;
    if !sets.is_empty() || globals.contains(failure.name) {
        report_function(text, failure);
    }
    if symbols.is_empty() {
        return;
    }
    for hex in symbols {
        let payload = unhex(&hex).unwrap_or_default();
        let (library, payload) = split_library_mark(&payload);
        let rendered = decode(payload).map_or_else(
            || "error: runtime failure".into(),
            |diagnostic| render_site(library, render(&diagnostic)),
        );
        text.global(message(format!("{PREFIX}{hex}"), &rendered));
    }
    report_function(text, &crate::runtime_abi::TRAP_REPORT);
}
/// Defines every call-site constant the module references: the location
/// block a diagnostic at that call would show, and the indent of its notes.
fn define_call_sites(
    text: &mut crate::ir::LlvmModule,
    hexes: &std::collections::BTreeSet<String>,
    render: &dyn Fn(&Diagnostic) -> String,
) {
    for hex in hexes {
        let site = unhex(hex)
            .and_then(|payload| {
                let mut fields = payload.split(FIELD);
                let _ = fields.next();
                let span = decode_span(&mut fields)?;
                let member = fields.next().unwrap_or_default();
                let diagnostic = Diagnostic::structured(
                    DiagId::NUMERIC_OVERFLOW,
                    vec![("operation".into(), DiagnosticValue::Text(String::new()))],
                    primary(span),
                )
                .ok()?;
                let block = location_block(&render(&diagnostic));
                Some(format!("{block}{FIELD}{member}"))
            })
            .unwrap_or_default();
        let bytes = site.bytes().chain(std::iter::once(0)).collect();
        text.global(crate::ir::LlvmGlobal::c_string(
            format!("{CALL_SITE_PREFIX}{hex}"),
            bytes,
            true,
        ));
    }
}

/// The location lines of a rendered diagnostic (after its first line, before
/// its notes), with the label after the carets replaced by [`SITE_LABEL`],
/// and, after `\u{1f}`, the indent its notes take.
fn location_block(rendered: &str) -> String {
    let mut block = String::new();
    let mut indent = String::from("  ");
    for line in rendered.lines().skip(1) {
        if line.trim_start().starts_with("= ") {
            break;
        }
        if let Some(arrow) = line.find("-->") {
            indent = " ".repeat(arrow + 1);
        }
        match caret_end(line) {
            Some(end) => {
                block.push_str(&line[..end]);
                block.push(SITE_LABEL);
            }
            None => block.push_str(line),
        }
        block.push('\n');
    }
    format!("{block}{FIELD}{indent}")
}

/// The byte index just after the carets of a rendered caret line
/// (`  |     ^^^ label`), or `None` when `line` is not one.
fn caret_end(line: &str) -> Option<usize> {
    let gutter = line.find('|')?;
    let after = &line[gutter + 1..];
    let marks = after.trim_start();
    if !marks.starts_with('^') {
        return None;
    }
    let start = gutter + 1 + (after.len() - marks.len());
    let carets = marks.len() - marks.trim_start_matches('^').len();
    Some(start + carets)
}

/// `rendered` with its location lines replaced by [`CALL_SITE`], then the
/// label after its carets and [`LABEL_END`], and each note line starting
/// with [`NOTE_INDENT`] instead of its own indent.
fn at_call_site(rendered: &str) -> String {
    let mut lines = rendered.lines();
    let mut text = lines.next().unwrap_or_default().to_owned();
    text.push('\n');
    text.push(CALL_SITE);
    let mut label = "";
    let mut notes = Vec::new();
    for line in lines {
        let trimmed = line.trim_start();
        if trimmed.starts_with("= ") || !notes.is_empty() {
            notes.push(format!("{NOTE_INDENT}{trimmed}"));
        } else if let Some(end) = caret_end(line) {
            label = &line[end..];
        }
    }
    text.push_str(label);
    text.push(LABEL_END);
    text.push_str(&notes.join("\n"));
    text
}

/// A library member a call may run: how a stop names it, and the constant the
/// call's `selector` equals when it does.
pub(crate) struct LibraryTarget {
    pub(crate) name: String,
    pub(crate) selected_by: O,
}

/// Names the program's call at the current span, and the library member it
/// calls, as what a stop inside is reported with; returns the register holding
/// the previous call site, for [`leave_library_call`]. A call that may run
/// more than one member picks its name by `selector`, a pointer: the
/// receiver's class or the FUNCTION value.
pub(crate) fn enter_library_call(
    text: &mut crate::ir::LlvmModule,
    state: &EmissionState,
    targets: &[LibraryTarget],
    selector: impl FnOnce(&mut crate::ir::LlvmModule) -> O,
) -> String {
    let site = |member: &str| {
        let payload = format!("{}{FIELD}{member}", span_payload(state));
        O::global(format!("{CALL_SITE_PREFIX}{}", hex(&payload)))
    };
    let first = targets.first().map_or("", |target| target.name.as_str());
    let mut current = site(first);
    if targets.iter().any(|target| target.name != first) {
        let selector = selector(text);
        for target in &targets[1..] {
            let tag = text.fresh_tag();
            let hit = format!("sitehit{tag}");
            text.assign(
                &hit,
                I::icmp(
                    ICmpCond::Eq,
                    T::Ptr,
                    selector.clone(),
                    target.selected_by.clone(),
                ),
            );
            let chosen = format!("site{tag}");
            text.assign(
                &chosen,
                I::select(O::reg(hit), T::Ptr, site(&target.name), current),
            );
            current = O::reg(chosen);
        }
    }
    let previous = format!("callsite{}", text.fresh_tag());
    text.assign(
        previous.clone(),
        crate::runtime_abi::LIBRARY_CALL_SITE.call([current]),
    );
    previous
}

/// Restores the call site [`enter_library_call`] replaced.
pub(crate) fn leave_library_call(text: &mut crate::ir::LlvmModule, previous: &str) {
    text.assign(
        format!("{previous}.restored"),
        crate::runtime_abi::LIBRARY_CALL_SITE.call([O::reg(previous)]),
    );
}

/// Declares the `bn_rt` report function `report`. The native link provides it.
fn report_function<const N: usize>(
    text: &mut crate::ir::LlvmModule,
    report: &crate::ir::RuntimeFn<N>,
) {
    crate::ir::write_declarations(text, &[report]);
}

/// `br i1 condition, label %site, label %ok`.
fn emit_branch_to_site(text: &mut crate::ir::LlvmModule, condition: &O, site: &str, ok: &str) {
    text.emit(I::CondBr {
        cond: condition.clone(),
        true_dest: site.into(),
        false_dest: ok.into(),
    });
}

/// Stops with `STACK_OVERFLOW` naming `callee` when this call would exhaust
/// the stack (0.7.md, "Recursion depth"): `bn_rt` compares
/// the frame with the bounds of the running thread's stack, as `bni` does
/// before each BN call.
pub(crate) fn emit_stack_check(
    text: &mut crate::ir::LlvmModule,
    block_id: BlockId,
    callee: &str,
    state: &mut EmissionState,
) {
    let n = state.continuation_count;
    let frame = format!("stkframe{n}");
    text.assign(
        &frame,
        I::call(
            T::Ptr,
            crate::runtime_abi::frame_address().name,
            vec![(T::I32, O::int(0))],
        ),
    );
    let check = format!("stkover{n}");
    text.assign(
        &check,
        I::call(T::I32, "bn_rt_stack_check", vec![(T::Ptr, O::reg(&frame))]),
    );
    let exhausted = format!("stkbad{n}");
    text.assign(
        &exhausted,
        I::icmp(ICmpCond::Ne, T::I32, O::reg(&check), O::int(0)),
    );
    let ok = take_continuation(block_id, state);
    emit_trap(
        text,
        block_id,
        state,
        &O::reg(&exhausted),
        ok,
        DiagId::STACK_OVERFLOW,
        vec![("name", Fact::Text(callee.to_owned()))],
    );
}

#[cfg(test)]
#[path = "traps_tests.rs"]
mod tests;
