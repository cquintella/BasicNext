#![allow(clippy::wildcard_imports, clippy::too_many_lines)]
use super::*;

impl Executor<'_, '_> {
    /// `Release` of a value: a native handle goes back to the library or
    /// HOST capability that owns it; anything else gives up the strong
    /// references it holds.
    pub(crate) fn release_value(&mut self, target: Value, span: Span) -> Result<(), Diagnostic> {
        let native = match &target {
            Value::File(_) => return self.host_release(&target, span),
            // A library class has no field layout.
            Value::Object { class, .. } => !self.module.field_layouts.contains_key(class.as_ref()),
            // A library handle is counted through its descriptor hooks, as any
            // owned value.
            Value::LibraryHandle { .. }
            | Value::Pointer { .. }
            | Value::Vector(_)
            | Value::Record { .. } => false,
            _ => true,
        };
        if native && let Some(released) = self.release_from_library(&target, span) {
            // A library object (a hasher, a MAC stream) counts its native
            // handle and its shell together: one `Release` drops one of each.
            if matches!(target, Value::Object { .. }) {
                let shell = self.release_owned_value(target, span);
                return released.and(shell);
            }
            return released;
        }
        self.release_owned_value(target, span)
    }

    pub(crate) fn coerce_to(
        &self,
        value: Value,
        ty: &Type,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        if matches!(ty, Type::Unknown) {
            return Ok(value);
        }
        if let (
            Value::Pointer { handle, element },
            Type::Pointer {
                element: target_element,
                length: target_length,
            },
        ) = (&value, ty)
        {
            let is_void_target =
                matches!(target_element.as_ref(), Type::Named(name) if name == "VOID");
            if !is_void_target {
                let to_code = bn_types::alternatives::member_code(target_element).unwrap_or(0);
                let actual_len = u64::try_from(self.memory.len(*handle, span)?).map_err(|_| {
                    runtime_error(
                        bn_diag::DiagId::POINTER_LENGTH_MISMATCH,
                        bn_diag::trap_texts::POINTER_LENGTH_HOST,
                        span,
                    )
                })?;
                let to_len = match target_length {
                    PointerLength::Fixed(expected) => Some(*expected),
                    PointerLength::One => Some(1),
                    PointerLength::Dynamic => None,
                };
                match bn_types::pointers::check_restore(*element, actual_len, to_code, to_len) {
                    bn_types::pointers::RestoreCheck::Ok => {}
                    bn_types::pointers::RestoreCheck::TypeMismatch => {
                        return Err(runtime_error(
                            bn_diag::DiagId::POINTER_TYPE_MISMATCH,
                            bn_diag::trap_texts::POINTER_TYPE_MISMATCH,
                            span,
                        ));
                    }
                    bn_types::pointers::RestoreCheck::LengthMismatch => {
                        return Err(runtime_error(
                            bn_diag::DiagId::POINTER_LENGTH_MISMATCH,
                            format!(
                                "pointer length {actual_len} does not match {}",
                                to_len.unwrap_or(actual_len)
                            ),
                            span,
                        ));
                    }
                }
            }
        }
        coerce(value, ty, span)
    }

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
            (Value::Error { detail, .. }, "Operation" | "Cause") => Ok(Value::String(
                bn_value::error_detail_field(detail.as_deref(), name == "Cause"),
            )),
            (Value::Record { record }, _) => record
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
                .ok_or_else(|| super::name_not_found(name, "record member", span)),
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

    pub(crate) fn default_value(
        &mut self,
        ty: &Type,
        dimensions: &[usize],
        span: Span,
    ) -> Result<Value, Diagnostic> {
        match ty {
            Type::Boolean => Ok(Value::Boolean(false)),
            Type::Integer(kind) => Ok(Value::Integer(0, *kind)),
            Type::Float(kind) => Ok(Value::Float(0.0, *kind)),
            Type::String => Ok(Value::String(shared_string(""))),
            Type::Vector {
                element,
                dimensions: declared_dimensions,
            } => {
                let owned_dimensions;
                let dimensions = if dimensions.is_empty() {
                    owned_dimensions = declared_dimensions
                        .iter()
                        .map(|dimension| usize::try_from(*dimension))
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(|_| {
                            runtime_error(
                                bn_diag::DiagId::INVALID_IR,
                                "vector dimension is too large",
                                span,
                            )
                        })?;
                    &owned_dimensions
                } else {
                    dimensions
                };
                let Some(_) = dimensions.first() else {
                    return Err(runtime_error(
                        bn_diag::DiagId::INVALID_IR,
                        "vector default is missing its dimension",
                        span,
                    ));
                };
                let element_size = static_size_of(element).unwrap_or(1);
                let total = dimensions.iter().try_fold(element_size, |size, length| {
                    size.checked_mul(u64::try_from(*length).ok()?)
                });
                if total.is_none_or(|size| size > isize::MAX as u64) {
                    return Err(runtime_error(
                        bn_diag::DiagId::NUMERIC_OVERFLOW,
                        "vector allocation size overflowed",
                        span,
                    ));
                }
                let mut value = if let Some(name) = default_function_owner(element) {
                    self.default_named(&name, span)?
                } else {
                    self.default_value(element, &[], span)?
                };
                for length in dimensions.iter().rev() {
                    value = Value::vector(vec![value; *length]);
                }
                Ok(value)
            }
            // The first member's default; `NULL`, `NA`, and `EOF` are their own
            // default (0.7.md, "Alternative types: identity and assignment",
            // rule 5).
            Type::Alternative(types) => match types.first() {
                Some(Type::Null) => Ok(Value::Null),
                Some(Type::NotAvailable) => Ok(Value::NotAvailable),
                Some(Type::EndOfFile) => Ok(Value::EndOfFile),
                Some(first) => self.default_value(first, dimensions, span),
                None => Err(runtime_error(
                    bn_diag::DiagId::INVALID_IR,
                    "empty alternative type",
                    span,
                )),
            },
            Type::Named(name) | Type::TypeName(name) => Ok(self.empty_named_value(name)),
            Type::ImportedNamed { module, name } | Type::ImportedTypeName { module, name } => {
                Ok(self.empty_named_value(&format!("#{}.{name}", module.0)))
            }
            Type::HostClock => Ok(Value::Type("HOST.Clock".into())),
            Type::HostRandom => Ok(Value::Type("HOST.Random".into())),
            Type::HostFileSystem => Ok(Value::Type("HOST.FileSystem".into())),
            Type::HostNet => Ok(Value::Type("HOST.Net".into())),
            Type::HostExec => Ok(Value::Type("HOST.Exec".into())),
            Type::HostEnv => Ok(Value::Type("HOST.Env".into())),
            Type::HostConfig => Ok(Value::Type(bn_types::HOST_CONFIG.into())),
            _ => Err(runtime_error(
                bn_diag::DiagId::UNINITIALIZED_VALUE,
                "type has no default value",
                span,
            )),
        }
    }

    pub(crate) fn default_named(&mut self, ir_name: &str, span: Span) -> Result<Value, Diagnostic> {
        if let Some(default) = self
            .module
            .function_of_kind(bn_ir::FunctionKind::Default, ir_name)
            .map(|function| function.name.clone())
        {
            self.call_named(&default, Vec::new(), span)
        } else {
            Ok(self.empty_named_value(ir_name))
        }
    }

    fn empty_named_value(&self, ir_name: &str) -> Value {
        // These language values have a scalar runtime representation even
        // though semantic analysis exposes their readable members in a field
        // layout.  Their defaults must not be materialized as records.
        if matches!(ir_name, "DATE" | "TIME" | "TIMEZONE" | "VOID" | "Error") {
            return empty_named(ir_name);
        }
        let Some(layout) = self.module.field_layouts.get(ir_name) else {
            return empty_named(ir_name);
        };
        Value::Record {
            record: RecordValue::new(ir_name, vec![Value::Null; layout.fields.len()]),
        }
    }

    #[allow(clippy::self_only_used_in_recursion)]
    pub(crate) fn size_of_value(&self, value: &Value, span: Span) -> Result<Value, Diagnostic> {
        let size = match value {
            Value::Integer(_, kind) => integer_byte_size(*kind),
            Value::Float(_, FloatType::Float32) | Value::Date(_) | Value::Time(_) => 4,
            Value::Float(_, FloatType::Float64) => 8,
            Value::Boolean(_) => 1,
            Value::String(text) => u64::try_from(text.len()).map_err(|_| integer_overflow(span))?,
            Value::Vector(elements) => {
                let mut total = 0u64;
                for element in elements.iter() {
                    total = add_sizes(total, &self.size_of_value(element, span)?, span)?;
                }
                total
            }
            Value::Record { record } => {
                let mut total = 0u64;
                for field in record.iter() {
                    total = add_sizes(total, &self.size_of_value(field, span)?, span)?;
                }
                total
            }
            _ => {
                return Err(super::type_mismatch(
                    "sized value",
                    "unsized value",
                    "SIZE operation",
                    span,
                ));
            }
        };
        integer_from_u64(size, span)
    }
}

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
