//! Allocating objects, regions and vectors.

#![allow(clippy::wildcard_imports, clippy::too_many_lines)]
use super::*;

impl Executor<'_, '_> {
    pub fn allocate_heap_object(&mut self, class: &str, span: Span) -> Result<Value, Diagnostic> {
        // No field has a value yet; the mark of a class that is not built
        // (`names::built_field`) is `FALSE`, as in the zeroed memory of `bnc`.
        let layout = self.module.field_layouts.get(class);
        let fields = layout
            .into_iter()
            .flat_map(|layout| &layout.fields)
            .map(|field| match field.ty {
                Type::Boolean => Value::Boolean(false),
                _ => Value::Null,
            })
            .collect();
        let handle = self.register_allocation(class, span);
        if let Err(err) = self.objects.insert(handle, 1, Instance { fields }, span) {
            self.rollback_allocation(handle, span);
            return Err(err);
        }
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
        let element_size = pointer_element_size(element).ok_or_else(|| {
            super::type_mismatch(
                "numeric pointer element",
                "non-numeric type",
                "pointer allocation",
                span,
            )
        })?;
        let requested = match arguments.first() {
            Some(argument) => integer(value(values, *argument, span)?, span)?.0,
            None => 1,
        };
        let count = bn_core_memory::region_length(requested, element_size).map_err(|failure| {
            let id = bn_diag::DiagId::from_code(failure.code)
                .unwrap_or(bn_diag::DiagId::ALLOCATION_TOO_LARGE);
            runtime_error(id, failure.detail.to_owned(), span)
        })?;
        let initial = pointer_element_default(element, span)?;
        let handle = self.register_allocation(&display_element(element), span);
        if let Err(err) = self.memory.insert(handle, count, initial, span) {
            self.rollback_allocation(handle, span);
            return Err(err);
        }
        let code = bn_types::alternatives::member_code(element).unwrap_or(0);
        Ok(Value::Pointer {
            handle,
            element: code,
        })
    }

    fn rollback_allocation(&mut self, handle: Handle, span: Span) {
        let oid = bn_rt::arc::ObjectId::from_parts(handle.slot, handle.generation);
        let site = bn_rt::arc::Site {
            line: u32::try_from(span.start().line).unwrap_or(u32::MAX),
            column: u32::try_from(span.start().column).unwrap_or(u32::MAX),
        };
        if let Ok(true) = self.arc.release(oid, site) {
            let _ = self.arc.finish_destroy(oid);
        }
    }
}
