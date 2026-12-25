//! Reading and writing the fields and members of objects and structs.

#![allow(clippy::wildcard_imports, clippy::too_many_lines)]
use super::*;

pub(super) fn field_slot(field: Option<&bn_ir::FieldRef>, span: Span) -> Result<usize, Diagnostic> {
    field
        .map(|field| field.slot.value() as usize)
        .ok_or_else(|| {
            runtime_error(
                bn_diag::DiagId::INVALID_IR,
                "record/object member lacks a resolved field slot",
                span,
            )
        })
}

impl Executor<'_, '_> {
    pub(crate) fn member_of(
        &self,
        object: &Value,
        name: &str,
        field: Option<&bn_ir::FieldRef>,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        match (object, name) {
            (Value::Error { code, .. }, "Code") => {
                Ok(Value::Integer(i128::from(*code), IntegerType::Int32))
            }
            (Value::Error { message, .. }, "Message") => {
                Ok(Value::String(std::sync::Arc::clone(message)))
            }
            (Value::Error { detail, .. }, "Domain") => Ok(Value::String(
                detail
                    .as_ref()
                    .map(|fields| std::sync::Arc::clone(&fields.domain))
                    .unwrap_or_default(),
            )),
            (Value::Error { detail, .. }, "Operation" | "Cause") => Ok(Value::String(
                bn_value::error_detail_field(detail.as_deref(), name == "Cause"),
            )),
            (Value::Record { record }, _) => {
                let member = record
                    .get(
                        field
                            .ok_or_else(|| {
                                runtime_error(
                                    bn_diag::DiagId::INVALID_IR,
                                    "record member lacks a field slot",
                                    span,
                                )
                            })?
                            .slot
                            .value() as usize,
                    )
                    .cloned()
                    .ok_or_else(|| super::name_not_found(name, "record member", span))?;
                Ok(match field {
                    Some(field) if self.module.field_is_weak(field) => self.weak_read(member),
                    _ => member,
                })
            }
            (Value::Object { handle, .. }, _) => {
                let instance = self.objects.get(*handle, 0, span)?;
                let member = instance
                    .fields
                    .get(field_slot(field, span)?)
                    .cloned()
                    .ok_or_else(|| super::name_not_found(name, "object member", span))?;
                Ok(match field {
                    Some(field) if self.module.field_is_weak(field) => self.weak_read(member),
                    _ => member,
                })
            }
            _ => Err(super::name_not_found(name, "member lookup", span)),
        }
    }

    pub(crate) fn set_member_value(
        &mut self,
        values: &mut ValueSlots,
        object: ValueId,
        name: &str,
        field: Option<&bn_ir::FieldRef>,
        stored: Value,
        span: Span,
    ) -> Result<(), Diagnostic> {
        match values.get_mut(object) {
            Some(Value::Object { handle, .. }) => {
                let handle = *handle;
                self.objects
                    .get_mut(handle, 0, span)?
                    .fields
                    .get_mut(field_slot(field, span)?)
                    .map(|destination| *destination = stored)
                    .ok_or_else(|| super::name_not_found(name, "object member", span))?;
                Ok(())
            }
            Some(Value::Record { .. }) => {
                let Some(Value::Record { record }) = values.get_mut(object) else {
                    return Err(runtime_error(
                        bn_diag::DiagId::INVALID_IR,
                        "record value disappeared",
                        span,
                    ));
                };
                record
                    .replace(
                        field
                            .ok_or_else(|| {
                                runtime_error(
                                    bn_diag::DiagId::INVALID_IR,
                                    "record member store lacks a field slot",
                                    span,
                                )
                            })?
                            .slot
                            .value() as usize,
                        stored,
                    )
                    .ok_or_else(|| super::name_not_found(name, "record member", span))?;
                Ok(())
            }
            _ => Err(super::name_not_found(name, "member assignment", span)),
        }
    }

    /// Takes field `slot` of object `handle` out, leaving `NULL`: a container
    /// the field alone holds is then mutated in place, not copied whole on
    /// every write. [`Self::put_object_field`] puts it back.
    fn take_object_field(
        &mut self,
        handle: Handle,
        slot: usize,
        name: &str,
        context: &'static str,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        self.objects
            .get_mut(handle, 0, span)?
            .fields
            .get_mut(slot)
            .map(|field| std::mem::replace(field, Value::Null))
            .ok_or_else(|| super::name_not_found(name, context, span))
    }

    /// Puts back a field [`Self::take_object_field`] took out.
    fn put_object_field(
        &mut self,
        handle: Handle,
        slot: usize,
        value: Value,
        span: Span,
    ) -> Result<(), Diagnostic> {
        if let Some(field) = self.objects.get_mut(handle, 0, span)?.fields.get_mut(slot) {
            *field = value;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)] // Carries the resolved field and index operation without allocating a command object.
    pub(crate) fn set_member_index_value(
        &mut self,
        values: &mut ValueSlots,
        object: ValueId,
        name: &str,
        field: Option<&bn_ir::FieldRef>,
        indices: &[i128],
        stored: Value,
        span: Span,
    ) -> Result<(), Diagnostic> {
        match values.get_mut(object) {
            Some(Value::Object { handle, .. }) => {
                let (handle, slot) = (*handle, field_slot(field, span)?);
                let mut target =
                    self.take_object_field(handle, slot, name, "object member", span)?;
                let written = self.set_index(&mut target, indices, stored, span);
                self.put_object_field(handle, slot, target, span)?;
                written
            }
            Some(Value::Record { record }) => {
                let slot = field
                    .ok_or_else(|| {
                        runtime_error(
                            bn_diag::DiagId::INVALID_IR,
                            "record member store lacks a field slot",
                            span,
                        )
                    })?
                    .slot
                    .value() as usize;
                let mut target = record
                    .replace(slot, Value::Null)
                    .ok_or_else(|| super::name_not_found(name, "record member", span))?;
                let written = self.set_index(&mut target, indices, stored, span);
                record.replace(slot, target).ok_or_else(|| {
                    runtime_error(
                        bn_diag::DiagId::INVALID_IR,
                        "record field slot is absent",
                        span,
                    )
                })?;
                written
            }
            _ => Err(super::name_not_found(
                name,
                "indexed member assignment",
                span,
            )),
        }
    }

    pub(crate) fn set_field_index_path(
        &mut self,
        target: &mut Value,
        path: &[String],
        fields: &[bn_ir::FieldRef],
        indices: &[i128],
        stored: Value,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let Some((name, rest)) = path.split_first() else {
            return self.set_index(target, indices, stored, span);
        };
        let Some((field, remaining_fields)) = fields.split_first() else {
            return Err(runtime_error(
                bn_diag::DiagId::INVALID_IR,
                "field path lacks a resolved slot",
                span,
            ));
        };
        match target {
            Value::Record { record } => {
                let slot = field.slot.value() as usize;
                let mut nested = record
                    .replace(slot, Value::Null)
                    .ok_or_else(|| super::name_not_found(name, "nested record member", span))?;
                let written = self.set_field_index_path(
                    &mut nested,
                    rest,
                    remaining_fields,
                    indices,
                    stored,
                    span,
                );
                record.replace(slot, nested).ok_or_else(|| {
                    runtime_error(
                        bn_diag::DiagId::INVALID_IR,
                        "record field slot is absent",
                        span,
                    )
                })?;
                written
            }
            Value::Object { handle, .. } => {
                let handle = *handle;
                let slot = field.slot.value() as usize;
                let mut nested =
                    self.take_object_field(handle, slot, name, "nested object member", span)?;
                let written = self.set_field_index_path(
                    &mut nested,
                    rest,
                    remaining_fields,
                    indices,
                    stored,
                    span,
                );
                self.put_object_field(handle, slot, nested, span)?;
                written
            }
            _ => Err(super::type_mismatch(
                "record or object",
                "value without fields",
                "field index assignment",
                span,
            )),
        }
    }

    pub(crate) fn set_field_path(
        &mut self,
        target: &mut Value,
        path: &[String],
        fields: &[bn_ir::FieldRef],
        stored: Value,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let Some((name, rest)) = path.split_first() else {
            *target = stored;
            return Ok(());
        };
        let Some((field, remaining_fields)) = fields.split_first() else {
            return Err(runtime_error(
                bn_diag::DiagId::INVALID_IR,
                "field path lacks a resolved slot",
                span,
            ));
        };
        match target {
            Value::Record { record } => {
                let slot = field.slot.value() as usize;
                if rest.is_empty() {
                    record.replace(slot, stored).ok_or_else(|| {
                        runtime_error(
                            bn_diag::DiagId::INVALID_IR,
                            "record field slot is absent",
                            span,
                        )
                    })?;
                    return Ok(());
                }
                let mut nested = record
                    .replace(slot, Value::Null)
                    .ok_or_else(|| super::name_not_found(name, "nested record member", span))?;
                let written =
                    self.set_field_path(&mut nested, rest, remaining_fields, stored, span);
                record.replace(slot, nested).ok_or_else(|| {
                    runtime_error(
                        bn_diag::DiagId::INVALID_IR,
                        "record field slot is absent",
                        span,
                    )
                })?;
                written
            }
            Value::Object { handle, .. } => {
                let handle = *handle;
                if rest.is_empty() {
                    self.objects
                        .get_mut(handle, 0, span)?
                        .fields
                        .get_mut(field.slot.value() as usize)
                        .map(|destination| *destination = stored)
                        .ok_or_else(|| super::name_not_found(name, "object member", span))?;
                    return Ok(());
                }
                let slot = field.slot.value() as usize;
                let mut nested =
                    self.take_object_field(handle, slot, name, "nested object member", span)?;
                let written =
                    self.set_field_path(&mut nested, rest, remaining_fields, stored, span);
                self.put_object_field(handle, slot, nested, span)?;
                written
            }
            _ => Err(super::type_mismatch(
                "record or object",
                "value without fields",
                "field assignment",
                span,
            )),
        }
    }
}
