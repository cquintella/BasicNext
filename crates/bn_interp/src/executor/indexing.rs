//! Indexing vectors, regions and strings.

#![allow(clippy::wildcard_imports, clippy::too_many_lines)]
use super::*;

/// `index` as a position in a sequence of `length` elements, or
/// `INDEX_OUT_OF_BOUNDS` naming the index as written (negative ones too) and
/// the length; the native trap reports the same facts.
/// What an index error on a `STRING` names as its context.
const STRING_INDEX_CONTEXT: &str = "string";

/// `text[index]`, one Unicode scalar value: by byte when the text is ASCII,
/// otherwise in one pass; the scalar count is computed only for the error.
fn string_character(text: &str, index: i128, span: Span) -> Result<Value, Diagnostic> {
    if text.is_ascii() {
        let index = checked_index(index, text.len(), STRING_INDEX_CONTEXT, span)?;
        return Ok(Value::String(shared_string(&text[index..=index])));
    }
    usize::try_from(index)
        .ok()
        .and_then(|position| text.chars().nth(position))
        .map(|character| Value::String(shared_string(character.to_string())))
        .ok_or_else(|| {
            super::index_out_of_bounds(index, text.chars().count(), STRING_INDEX_CONTEXT, span)
        })
}

fn checked_index(
    index: i128,
    length: usize,
    context: &str,
    span: Span,
) -> Result<usize, Diagnostic> {
    usize::try_from(index)
        .ok()
        .filter(|index| *index < length)
        .ok_or_else(|| super::index_out_of_bounds(index, length, context, span))
}

pub(crate) fn indexed_value<'a>(
    value: &'a Value,
    indices: &[i128],
    span: Span,
) -> Result<&'a Value, Diagnostic> {
    let Some((&index, remaining)) = indices.split_first() else {
        return Ok(value);
    };
    let Value::Vector(values) = value else {
        return Err(super::type_mismatch(
            "indexable value",
            "non-indexable value",
            "nested index operation",
            span,
        ));
    };
    let index = checked_index(index, values.len(), "vector", span)?;
    indexed_value(&values[index], remaining, span)
}

impl Executor<'_, '_> {
    pub(crate) fn index_value(
        &self,
        object: &Value,
        index: i128,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        match object {
            Value::Null => Err(runtime_error(
                bn_diag::DiagId::NULL_POINTER_ACCESS,
                bn_diag::trap_texts::NULL_POINTER_INDEX,
                span,
            )),
            Value::Vector(vector) => {
                let index = checked_index(index, vector.len(), "vector", span)?;
                Ok(vector[index].clone())
            }
            Value::Pointer { handle, .. } => {
                let length = self.memory.len(*handle, span)?;
                let index = checked_index(index, length, "region", span)?;
                self.memory.get(*handle, index, span).cloned()
            }
            Value::String(text) => string_character(text, index, span),
            Value::HostArgs => {
                let arguments = &self.host.arguments;
                let context = bn_diag::trap_texts::HOST_ARGS_CONTEXT;
                let index = checked_index(index, arguments.len(), context, span)?;
                Ok(Value::String(shared_string(arguments[index].as_str())))
            }
            _ => Err(super::type_mismatch(
                "indexable value",
                "non-indexable value",
                "index operation",
                span,
            )),
        }
    }

    pub(crate) fn set_index(
        &mut self,
        target: &mut Value,
        indices: &[i128],
        stored: Value,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let Some((&index, remaining)) = indices.split_first() else {
            *target = stored;
            return Ok(());
        };
        match target {
            Value::Null => Err(runtime_error(
                bn_diag::DiagId::NULL_POINTER_ACCESS,
                bn_diag::trap_texts::NULL_POINTER_INDEX,
                span,
            )),
            Value::Pointer { handle, .. } => {
                if !remaining.is_empty() {
                    return Err(super::index_out_of_bounds(
                        remaining.len() + 1,
                        1,
                        "pointer indexing",
                        span,
                    ));
                }
                let length = self.memory.len(*handle, span)?;
                let index = checked_index(index, length, "region", span)?;
                *self.memory.get_mut(*handle, index, span)? = stored;
                Ok(())
            }
            Value::Vector(vector) => {
                let vector = std::sync::Arc::make_mut(vector);
                let index = checked_index(index, vector.len(), "vector", span)?;
                self.set_index(&mut vector[index], remaining, stored, span)
            }
            _ => Err(super::type_mismatch(
                "indexable value",
                "non-indexable value",
                "assignment index operation",
                span,
            )),
        }
    }
}

#[cfg(test)]
#[path = "indexing_tests.rs"]
mod tests;
