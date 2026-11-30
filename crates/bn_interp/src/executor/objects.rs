//! Allocating objects, regions and vectors.

#![allow(clippy::wildcard_imports, clippy::too_many_lines)]
use super::*;

impl Executor<'_, '_> {
    pub fn allocate_heap_object(&mut self, class: &str, span: Span) -> Result<Value, Diagnostic> {
        let field_count = self
            .module
            .field_layouts
            .get(class)
            .map_or(0, |layout| layout.fields.len());
        let handle = self.register_allocation(class, span);
        self.objects.insert(
            handle,
            1,
            Instance {
                fields: vec![Value::Null; field_count].into_boxed_slice(),
            },
            span,
        )?;
        Ok(Value::Object {
            handle,
            class: shared_string(class),
        })
    }

    pub(crate) fn allocate_region(
        &mut self,
        element: &Type,
        arguments: &[ValueId],
        values: &ValueSlots,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let count = if let Some(argument) = arguments.first() {
            let (count, _) = integer(value(values, *argument, span)?, span)?;
            if count < 0 {
                return Err(runtime_error(
                    bn_diag::DiagId::ALLOCATION_SIZE_INVALID,
                    "numeric NEW length cannot be negative",
                    span,
                ));
            }
            usize::try_from(count).map_err(|_| {
                runtime_error(
                    bn_diag::DiagId::ALLOCATION_SIZE_OVERFLOW,
                    "allocation length does not fit the host",
                    span,
                )
            })?
        } else {
            1
        };
        let element_size = pointer_element_size(element).ok_or_else(|| {
            super::type_mismatch(
                "numeric pointer element",
                "non-numeric type",
                "pointer allocation",
                span,
            )
        })?;
        let bytes = u64::try_from(count)
            .ok()
            .and_then(|count| count.checked_mul(element_size))
            .ok_or_else(|| {
                runtime_error(
                    bn_diag::DiagId::ALLOCATION_SIZE_OVERFLOW,
                    "allocation byte size overflowed",
                    span,
                )
            })?;
        if bytes > isize::MAX as u64 {
            return Err(runtime_error(
                bn_diag::DiagId::ALLOCATION_TOO_LARGE,
                "allocation exceeds the host limit",
                span,
            ));
        }
        let initial = pointer_element_default(element, span)?;
        let handle = self.register_allocation(&display_element(element), span);
        self.memory.insert(handle, count, initial, span)?;
        let code = bn_types::alternatives::member_code(element).unwrap_or(0);
        Ok(Value::Pointer {
            handle,
            element: code,
        })
    }
}
