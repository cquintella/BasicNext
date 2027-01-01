//! LLVM object-layout calculations derived exclusively from validated BN IR
//! metadata, and the typed LLVM forms of the shared BN value layouts.

use bn_ir::FieldRef;

use crate::ir::{InstSink as _, LlvmType};
use bn_types::alternatives::member_code;

#[allow(clippy::wildcard_imports)]
use super::*;

pub(crate) const OBJECT_HEADER_BYTES: u32 = 16;
pub(crate) const I8_BYTES: u32 = 1;
pub(crate) const I16_BYTES: u32 = 2;
pub(crate) const I32_BYTES: u32 = 4;
pub(crate) const POINTER_BYTES: u32 = 8;
pub(crate) const FAT_POINTER_BYTES: u32 = 16;
pub(crate) const REGION_DESCRIPTOR_BYTES: u32 = 24;

pub(crate) const I8_ALIGNMENT: u32 = 1;
pub(crate) const I16_ALIGNMENT: u32 = 2;
pub(crate) const I32_ALIGNMENT: u32 = 4;
pub(crate) const POINTER_ALIGNMENT: u32 = 8;
pub(crate) const AGGREGATE_ALIGNMENT: u32 = 8;

/// Bytes of a STRING header before the payload: count, then length.
pub(crate) const STRING_HEADER_BYTES: i64 = 16;
/// Signed distance from the payload back to the length field.
pub(crate) const STRING_LEN_FROM_PAYLOAD: i64 = (POINTER_BYTES as i64) - STRING_HEADER_BYTES;

pub(crate) const VECTOR_BUFFER_FIELD_INDEX: usize = 0;
pub(crate) const VECTOR_LENGTH_FIELD_INDEX: usize = 1;

#[derive(Clone, Debug)]
pub(crate) struct LayoutField {
    pub reference: FieldRef,
    pub ty: Type,
}

#[expect(
    clippy::unwrap_in_result,
    reason = "target validation accepted every member field type; None here means only a field that is not in the class"
)]
pub(crate) fn field_byte_offset(module: &Module, field: &FieldRef) -> Option<u32> {
    let mut offset = OBJECT_HEADER_BYTES;
    for candidate in class_layout_fields(module, &field.owner) {
        let (size, alignment) = llvm_storage_layout(module, &candidate.ty)
            .expect("target validation accepted member field type");
        offset = align_to(offset, alignment);
        if candidate.reference == *field {
            return Some(offset);
        }
        offset = offset.saturating_add(size);
    }
    None
}

pub(crate) fn class_instance_bytes(module: &Module, type_name: &str) -> u64 {
    let mut visited = std::collections::HashSet::new();
    class_instance_bytes_inner(module, type_name, &mut visited)
}

fn class_instance_bytes_inner(
    module: &Module,
    type_name: &str,
    visited: &mut std::collections::HashSet<String>,
) -> u64 {
    if !visited.insert(type_name.to_string()) {
        return u64::from(OBJECT_HEADER_BYTES);
    }
    let mut total = OBJECT_HEADER_BYTES;
    let mut object_alignment = OBJECT_HEADER_BYTES;
    for field in class_layout_fields(module, type_name) {
        let (size, alignment) = llvm_storage_layout_inner(module, &field.ty, visited)
            .expect("target validation accepted member field type");
        total = align_to(total, alignment).saturating_add(size);
        object_alignment = object_alignment.max(alignment);
    }
    visited.remove(type_name);
    u64::from(align_to(total, object_alignment))
}

pub(crate) fn field_type(module: &Module, owner: &str, field: &str) -> Option<Type> {
    module.field_ref(owner, field).and_then(|reference| {
        class_layout_fields(module, owner)
            .into_iter()
            .find_map(|candidate| (candidate.reference == reference).then_some(candidate.ty))
    })
}

/// Whether a field of type `ty` points to storage of its own, which ends with
/// its object: a vector, or an alternative that holds a vector or a `STRUCT`.
pub(crate) fn has_heap_storage(module: &Module, ty: &Type) -> bool {
    matches!(ty, Type::Vector { .. }) || crate::alternative_vectors::has_field_storage(module, ty)
}

/// Heap vector buffers embedded in a class allocation, including buffers
/// reached through inline STRUCT fields.
pub(crate) fn vector_fields(module: &Module, owner: &str) -> Vec<(u64, Type)> {
    let mut fields = Vec::new();
    collect_vector_fields(module, owner, 0, &mut fields);
    fields
}

fn collect_vector_fields(module: &Module, owner: &str, base: u64, fields: &mut Vec<(u64, Type)>) {
    for field in class_layout_fields(module, owner) {
        let relative = field_byte_offset(module, &field.reference).expect("validated field");
        let offset = base + u64::from(relative);
        if has_heap_storage(module, &field.ty) {
            fields.push((offset, field.ty));
        } else if let Some(nested) = struct_owner(module, &field.ty) {
            collect_vector_fields(module, &nested, offset, fields);
        }
    }
}

/// The layout owner of the STRUCT `ty` names: its own name, or `#<module>.Name`
/// for a STRUCT of an imported module (`Log.Event`); `None` for any other type.
pub(crate) fn struct_owner(module: &Module, ty: &Type) -> Option<String> {
    let owner = match ty {
        Type::Named(name) => name.clone(),
        Type::ImportedNamed {
            module: module_id,
            name,
        } => format!("#{}.{name}", module_id.0),
        _ => return None,
    };
    module
        .function_of_kind(FunctionKind::Default, &owner)
        .is_some()
        .then_some(owner)
}

pub(crate) fn is_struct_type(module: &Module, ty: &Type) -> bool {
    struct_owner(module, ty).is_some()
}

pub(crate) fn struct_copy_supported(module: &Module, ty: &Type) -> bool {
    let Some(name) = struct_owner(module, ty) else {
        return true;
    };
    class_layout_fields(module, &name)
        .into_iter()
        .all(|field| llvm_type(&field.ty).is_some())
}

pub(crate) fn all_struct_owners(module: &Module) -> std::collections::BTreeSet<String> {
    let mut owners = std::collections::BTreeSet::new();
    for name in module.field_layouts.keys() {
        if module
            .function_of_kind(FunctionKind::Default, name)
            .is_some()
        {
            owners.insert(name.clone());
        }
    }
    owners
}

pub(crate) fn struct_managed_fields(module: &Module, owner: &str) -> Vec<LayoutField> {
    let mut visited = std::collections::HashSet::new();
    struct_managed_fields_inner(module, owner, &mut visited)
}

fn struct_managed_fields_inner(
    module: &Module,
    owner: &str,
    visited: &mut std::collections::HashSet<String>,
) -> Vec<LayoutField> {
    if !visited.insert(owner.to_string()) {
        return Vec::new();
    }
    let fields = class_layout_fields(module, owner)
        .into_iter()
        .filter(|field| {
            if matches!(field.ty, Type::Vector { .. })
                || crate::alternative_vectors::has_field_storage(module, &field.ty)
            {
                return true;
            }
            if let Some(nested_owner) = struct_owner(module, &field.ty) {
                return !struct_managed_fields_inner(module, &nested_owner, visited).is_empty();
            }
            false
        })
        .collect();
    visited.remove(owner);
    fields
}

pub(crate) fn class_layout_fields(module: &Module, class: &str) -> Vec<LayoutField> {
    let layout = module.field_layouts.get(class);
    layout.map_or_else(Vec::new, |layout| {
        layout
            .fields
            .iter()
            .map(|entry| LayoutField {
                reference: FieldRef {
                    owner: class.to_string(),
                    id: entry.id,
                    slot: entry.slot,
                },
                ty: entry.ty.clone(),
            })
            .collect()
    })
}

fn align_to(offset: u32, alignment: u32) -> u32 {
    let remainder = offset % alignment;
    if remainder == 0 {
        offset
    } else {
        offset.saturating_add(alignment - remainder)
    }
}

pub(crate) fn llvm_storage_layout(module: &Module, ty: &Type) -> Option<(u32, u32)> {
    let mut visited = std::collections::HashSet::new();
    llvm_storage_layout_inner(module, ty, &mut visited)
}

fn llvm_storage_layout_inner(
    module: &Module,
    ty: &Type,
    visited: &mut std::collections::HashSet<String>,
) -> Option<(u32, u32)> {
    if let Some(owner) = struct_owner(module, ty) {
        let bytes = class_instance_bytes_inner(module, &owner, visited);
        return Some((
            u32::try_from(bytes).unwrap_or_else(|_| {
                panic!("{}", bn_catalog::text("llvm", "msg.struct_size_fits_u32"))
            }),
            POINTER_ALIGNMENT,
        ));
    }
    match llvm_type(ty)? {
        LlvmType::I1 | LlvmType::I8 => Some((I8_BYTES, I8_ALIGNMENT)),
        LlvmType::I16 => Some((I16_BYTES, I16_ALIGNMENT)),
        LlvmType::I32 | LlvmType::Float => Some((I32_BYTES, I32_ALIGNMENT)),
        LlvmType::I64 | LlvmType::Double | LlvmType::Ptr => {
            Some((POINTER_BYTES, POINTER_ALIGNMENT))
        }
        layout
            if is_one_of(
                &layout,
                &[vector_ty(), optional_float_ty(), status_pointer_ty()],
            ) =>
        {
            Some((FAT_POINTER_BYTES, AGGREGATE_ALIGNMENT))
        }
        layout
            if is_one_of(
                &layout,
                &[
                    region_ty(),
                    status_endpoint_ty(),
                    handle_result_ty(),
                    crate::general_alternative::layout(),
                ],
            ) =>
        {
            Some((REGION_DESCRIPTOR_BYTES, AGGREGATE_ALIGNMENT))
        }
        _ => None,
    }
}

/// The payload of a static STRING global: 16 bytes past the header.
#[must_use]
pub(crate) fn string_payload(global: &str) -> crate::ir::LlvmOperand {
    use crate::ir::{LlvmOperand, LlvmType};
    LlvmOperand::ConstGep {
        element: LlvmType::I8,
        base: global.trim_start_matches('@').to_string(),
        indices: vec![(LlvmType::I64, LlvmOperand::int(STRING_HEADER_BYTES))],
    }
}

/// An SSA `getelementptr` of [`string_payload`].
#[must_use]
pub(crate) fn string_payload_address(global: &str) -> crate::ir::LlvmInst {
    use crate::ir::{LlvmInst, LlvmOperand, LlvmType};
    LlvmInst::gep(
        LlvmType::I8,
        LlvmOperand::global(global.trim_start_matches('@')),
        vec![(LlvmType::I64, LlvmOperand::int(STRING_HEADER_BYTES))],
    )
}

/// The immortal payload a scalar default points at: the empty `STRING` or the
/// canonical `UTC` `TIMEZONE`. Other pointer types have no non-null default.
#[must_use]
pub(crate) fn default_payload_global(ty: &Type) -> Option<&'static str> {
    if *ty == Type::String {
        Some(".bn_empty")
    } else if matches!(ty, Type::Named(name) if name == "TIMEZONE") {
        Some(".bn_utc")
    } else {
        None
    }
}

/// The default `HOST.Net.Endpoint` value in `destination`: the immortal
/// payload of the unspecified IPv4 address and port 0.
pub(crate) fn emit_endpoint_default(
    text: &mut crate::ir::LlvmModule,
    tag: &str,
    destination: &str,
) {
    use crate::ir::{InstSink as _, LlvmInst, LlvmOperand, LlvmType};
    let layout = vector_ty();
    let head = format!("{tag}head");
    text.assign(
        &head,
        LlvmInst::insert(
            layout.clone(),
            LlvmOperand::undef(),
            LlvmType::Ptr,
            string_payload(".bn_any_addr"),
            0,
        ),
    );
    text.assign(
        destination,
        LlvmInst::insert(
            layout,
            LlvmOperand::reg(&head),
            LlvmType::I32,
            LlvmOperand::int(0),
            1,
        ),
    );
}

/// `{ i1, ptr, i64 }`: a handle or status result (`T OR Error`).
pub(crate) fn handle_result_ty() -> crate::ir::LlvmType {
    use crate::ir::LlvmType::{I1, I64, Ptr};
    LlvmType::struct_of([I1, Ptr, I64])
}

/// `{ i32, i32, i64, i64 }`: C ABI `BnCallbackValue` (`kind` at 0, `flags` at 4,
/// 16-byte aligned union `payload` at 8..24).
pub(crate) fn callback_value_ty() -> crate::ir::LlvmType {
    use crate::ir::LlvmType::{I32, I64};
    LlvmType::struct_of([I32, I32, I64, I64])
}

/// `{ i32, ptr, i32, ptr, ptr, ptr }`: C ABI `BnCallbackError` (`code` at 0,
/// `message` at 8, `message_length` at 16, `domain` at 24, `operation` at 32,
/// `cause` at 40).
pub(crate) fn callback_error_ty() -> crate::ir::LlvmType {
    use crate::ir::LlvmType::{I32, Ptr};
    LlvmType::struct_of([I32, Ptr, I32, Ptr, Ptr, Ptr])
}

/// `{ ptr, i32 }`: a vector or byte buffer (data, length), and an `Endpoint`.
pub(crate) fn vector_ty() -> crate::ir::LlvmType {
    use crate::ir::LlvmType::{I32, Ptr};
    LlvmType::struct_of([Ptr, I32])
}

/// Whether `ty` is one of `layouts`: an aggregate type cannot be a `match`
/// pattern, so a match on a layout tests it in a guard.
pub(crate) fn is_one_of(ty: &LlvmType, layouts: &[LlvmType]) -> bool {
    layouts.contains(ty)
}

/// `{ i1, ptr }`: `HOST.Net.Addresses OR Error`.
pub(crate) fn status_pointer_ty() -> LlvmType {
    LlvmType::struct_of([LlvmType::I1, LlvmType::Ptr])
}

/// `{ i1, ptr, i32 }`: `HOST.Net.Endpoint OR Error`.
pub(crate) fn status_endpoint_ty() -> LlvmType {
    LlvmType::struct_of([LlvmType::I1, LlvmType::Ptr, LlvmType::I32])
}

/// `{ i1, double }`: a `FLOAT OR NA`-style optional float.
pub(crate) fn optional_float_ty() -> LlvmType {
    LlvmType::struct_of([LlvmType::I1, LlvmType::Double])
}

/// `{ ptr, i32, i32 }`: a `POINTER TO VOID` region.
pub(crate) fn region_ty() -> LlvmType {
    LlvmType::struct_of([LlvmType::Ptr, LlvmType::I32, LlvmType::I32])
}

/// How an alternative is represented natively (`value-memory-abi.md`,
/// "Alternative values"). The one place that decides it: `llvm_type`, `IS`,
/// construction and extraction all follow this.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AlternativeLayout {
    /// `ptr` with a sentinel: `Class OR NULL` (null) and `STRING OR EOF`
    /// (`@.bn_eof`).
    Sentinel,
    /// `{ i1 error, ptr, i64 }`: a `T OR Error` form `bn_rt` returns; `NA` and
    /// `EOF` are sentinel pointers in field 1.
    Status,
    /// `{ i1 error, ptr }`: `HOST.Net.Addresses OR Error`.
    StatusPointer,
    /// `{ i1 error, ptr, i32 }`: `HOST.Net.Endpoint OR Error`.
    StatusEndpoint,
    /// `{ i32 tag, ptr, i64 }`: every other form (`general_alternative.rs`).
    General,
    /// `{ ptr, i32 }`: `POINTER TO T OR NULL`, the region, null for `NULL`.
    /// `POINTER TO VOID OR NULL` is `General`.
    Region,
}

impl AlternativeLayout {
    /// The layout of the alternative `members`; `None` when none represents
    /// it (the backend then refuses the form with a support diagnostic).
    pub(crate) fn of(members: &[Type]) -> Option<Self> {
        let sentinel = members.len() == 2
            && ((members.contains(&Type::Null)
                && members.iter().any(|ty| {
                    (matches!(ty, Type::Named(name) if name != "Error")
                        || matches!(ty, Type::ImportedNamed { .. }))
                        && llvm_type(ty) == Some(LlvmType::Ptr)
                }))
                || (members.contains(&Type::String) && members.contains(&Type::EndOfFile)));
        let status = string_or_error(members)
            || string_na_or_error(members)
            || string_eof_or_error(members)
            || scalar_na_or_error(members)
            || error_or_na(members)
            || float_or_error(members)
            || boolean_or_error(members);
        let late_status = void_or_error(members)
            || integer_or_error(members)
            || integer_eof_or_error(members)
            || imported_or_error(members)
            || opaque_or_error(members);
        // `POINTER TO VOID OR NULL` takes the general layout, which keeps the
        // element code of the allocation.
        let region = members.len() == 2
            && members.contains(&Type::Null)
            && members.iter().any(|member| {
                matches!(member, Type::Pointer { .. }) && !opaque_pointer_member(member)
            });
        Some(if sentinel {
            Self::Sentinel
        } else if status {
            Self::Status
        } else if net_or_error(members) || status_or_null(members) {
            // HOST.Net, FS.File and Task aggregate results OR Error / OR NULL.
            if members.iter().any(is_net_addresses_type) {
                Self::StatusPointer
            } else if members.iter().any(is_net_endpoint_type) {
                Self::StatusEndpoint
            } else {
                Self::Status
            }
        } else if late_status {
            Self::Status
        } else if region {
            Self::Region
        } else if general_members(members) {
            Self::General
        } else {
            return None;
        })
    }

    pub(crate) fn llvm(self) -> LlvmType {
        match self {
            Self::Sentinel => LlvmType::Ptr,
            Self::Status => handle_result_ty(),
            Self::StatusPointer => status_pointer_ty(),
            Self::StatusEndpoint => status_endpoint_ty(),
            Self::General => crate::general_alternative::layout(),
            Self::Region => vector_ty(),
        }
    }
}

pub(crate) fn llvm_type(ty: &Type) -> Option<LlvmType> {
    match ty {
        Type::Boolean => Some(LlvmType::I1),
        Type::Integer(IntegerType::Byte | IntegerType::Int8) => Some(LlvmType::I8),
        Type::Integer(IntegerType::Int16 | IntegerType::UInt16) => Some(LlvmType::I16),
        Type::Integer(IntegerType::Int32 | IntegerType::UInt32) => Some(LlvmType::I32),
        // Untyped integer literals lower as i64 so UINT64/INT64 initializers
        // (including hex source text) stay in range; Store coerces to the slot.
        Type::IntegerLiteral(_) | Type::Integer(IntegerType::Int64 | IntegerType::UInt64) => {
            Some(LlvmType::I64)
        }
        Type::Float(FloatType::Float32) => Some(LlvmType::Float),
        Type::Float(FloatType::Float64) | Type::FloatLiteral => Some(LlvmType::Double),
        Type::String => Some(LlvmType::Ptr),
        Type::Null => Some(LlvmType::Ptr),
        // `EOF` is the `@.bn_eof` sentinel, the value `INPUT` reads at end of
        // input; `PRINT` writes its text.
        Type::EndOfFile => Some(LlvmType::Ptr),
        Type::Function { .. } => Some(LlvmType::Ptr),
        Type::Named(name) if name == "DATE" || name == "TIME" => Some(LlvmType::I32),
        Type::NotAvailable => Some(optional_float_ty()),
        Type::Alternative(members) => AlternativeLayout::of(members).map(AlternativeLayout::llvm),
        Type::Named(name) if name == "Error" || name == "Task" => Some(handle_result_ty()),
        ty if crate::type_names::is_net_cidr_type(ty) => Some(handle_result_ty()),
        Type::Named(name) if name == "HOST.Net.Address" || name == "HOST.Net.PingReply" => {
            Some(handle_result_ty())
        }
        Type::Named(name) if name == "HOST.Net.Addresses" => Some(status_pointer_ty()),
        Type::Named(name) if name == "HOST.Net.Endpoint" => Some(vector_ty()),
        // A file handle alone has the layout of `FS.File OR Error`, whose
        // methods read the handle from the payload.
        Type::Named(name) if name == "FS.File" => Some(handle_result_ty()),
        Type::Named(name)
            if matches!(
                name.as_str(),
                "HOST.Net.TCPStream"
                    | "HOST.Net.TCPListener"
                    | "HOST.Net.UDPSocket"
                    | "HOST.Net.UDPPacket"
            ) =>
        {
            Some(handle_result_ty())
        }
        Type::ImportedNamed { name, .. } if dispatch_handle_name(name) => Some(handle_result_ty()),
        Type::ImportedTypeName { name, .. } if dispatch_handle_name(name) => {
            Some(handle_result_ty())
        }
        Type::ImportedNamed { .. } => Some(LlvmType::Ptr),
        Type::ImportedTypeName { .. } => Some(LlvmType::Ptr),
        Type::Vector {
            element,
            dimensions,
        } if !dimensions.is_empty() && llvm_type(element).is_some() => Some(vector_ty()),
        // Dynamic `NEW T[n]` / `POINTER TO T[]` share the vector fat pointer.
        Type::Pointer { element, .. } if matches!(element.as_ref(), Type::Named(name) if name == "VOID") => {
            Some(region_ty())
        }
        Type::Pointer { element, .. } if llvm_type(element).is_some() => Some(vector_ty()),
        Type::Named(name) if name == "POINTER" => Some(vector_ty()),
        // User class instances (NEW Box(...)) lower as opaque pointers.
        Type::Named(name)
            if !matches!(
                name.as_str(),
                "VOID" | "POINTER" | "DATE" | "TIME" | "Error" | "Task"
            ) =>
        {
            Some(LlvmType::Ptr)
        }
        _ => None,
    }
}

pub(crate) fn is_native_vector(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Vector { element, dimensions }
            if !dimensions.is_empty()
                && llvm_type(element).is_some()
    )
}

pub(crate) fn is_native_pointer(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Pointer { element, .. }
            if llvm_type(element).is_some()
                || matches!(element.as_ref(), Type::Vector { dimensions, .. } if dimensions.len() == 1)
    ) || matches!(ty, Type::Named(name) if name == "POINTER")
}

/// `POINTER TO T OR NULL`: the region fat pointer, null when the alternative
/// holds `NULL`. Indexing it is a region index; a definite `Type::Null`
/// value is not this type.
pub(crate) fn is_region_alternative(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Alternative(members)
            if AlternativeLayout::of(members) == Some(AlternativeLayout::Region)
    )
}

// The general layout of an alternative: which members it represents. It is
// part of the type mapping (`llvm_type` of an alternative asks it, and it asks
// `llvm_type` of the members), so it lives with that mapping.

pub(crate) fn general_layout() -> LlvmType {
    LlvmType::struct_of([LlvmType::I32, LlvmType::Ptr, LlvmType::I64])
}

/// Whether two vectors have different elements of one code, as two classes have:
/// the code then does not tell which of them takes the vector of a subclass.
fn shares_element_code(members: &[Type]) -> bool {
    let element = |member: &Type| match member {
        Type::Vector { element, .. } => Some((member_code(element), element.clone())),
        _ => None,
    };
    let elements: Vec<_> = members.iter().filter_map(element).collect();
    elements.iter().enumerate().any(|(index, (code, element))| {
        elements[index + 1..]
            .iter()
            .any(|(other_code, other)| code == other_code && element != other)
    })
}

/// Whether the general layout can distinguish and store each member.
/// Function values share a tag and compare by address.
pub(crate) fn general_members(members: &[Type]) -> bool {
    // Distinct function values have distinct addresses. They share the function
    // tag, and the address is the only information needed to compare them.
    let mut codes = members
        .iter()
        .filter(|member| !matches!(member, Type::Function { .. }))
        .map(member_code)
        .collect::<Option<Vec<_>>>();
    let distinct = codes.as_mut().is_some_and(|codes| {
        let count = codes.len();
        codes.sort_unstable();
        codes.dedup();
        codes.len() == count
    });
    // `STRING OR EOF` is the `INPUT` result: a `ptr` with the `@.bn_eof`
    // sentinel, whose slot also owns the line buffer. It keeps that form.
    let input_result =
        members.len() == 2 && members.contains(&Type::String) && members.contains(&Type::EndOfFile);
    distinct
        && !shares_element_code(members)
        && !input_result
        && members.iter().all(|member| {
            stage_one_member(member)
                || pointer_payload_member(member)
                || vector_member(member)
                || region_member(member)
                || opaque_pointer_member(member)
        })
}

/// Members whose payload is a pointer. Function addresses are not ARC objects.
pub(crate) fn pointer_payload_member(member: &Type) -> bool {
    matches!(member, Type::Function { .. }) || pointer_member(member)
}

pub(crate) fn vector_member(member: &Type) -> bool {
    matches!(member, Type::Vector { .. }) && llvm_type(member) == Some(vector_ty())
}

pub(crate) fn region_member(member: &Type) -> bool {
    matches!(member, Type::Pointer { .. }) && llvm_type(member) == Some(vector_ty())
}

/// `POINTER TO VOID`, the opaque pointer whose descriptor is `{ ptr, i32, i32 }`.
pub(crate) fn opaque_pointer_member(member: &Type) -> bool {
    matches!(
        member,
        Type::Pointer { element, .. } if matches!(element.as_ref(), Type::Named(name) if name == "VOID")
    )
}

/// The `POINTER TO T[]` member of a general alternative (`{ i32, ptr, i64 }`)
/// whose element is `element`, when a narrowed local is mutated by `SetIndex`:
/// the slot keeps the whole alternative.
pub(crate) fn general_region_member<'a>(ty: &'a Type, element: &Type) -> Option<&'a Type> {
    let Type::Alternative(members) = ty else {
        return None;
    };
    (AlternativeLayout::of(members) == Some(AlternativeLayout::General))
        .then(|| {
            members.iter().find(|member| {
                region_member(member)
                    && matches!(member, Type::Pointer { element: held, .. } if **held == *element)
            })
        })
        .flatten()
}

/// The vector members of a general alternative in which `count` indices reach
/// an element, or a row, of type `stored`.
pub(crate) fn general_vector_members<'a>(
    ty: &'a Type,
    count: usize,
    stored: &Type,
) -> Vec<&'a Type> {
    let Type::Alternative(members) = ty else {
        return Vec::new();
    };
    if AlternativeLayout::of(members) != Some(AlternativeLayout::General) {
        return Vec::new();
    }
    members
        .iter()
        .filter(|member| {
            vector_member(member)
                && crate::analysis_validate::vector_store_supported(member, count, stored)
        })
        .collect()
}

/// A class or interface instance member (a `ptr` to an object or boxed
/// `HOST.NativeHandle`). Two of them in one alternative share the `OBJECT`
/// code, so `general_members` rejects that; whether an imported name is a
/// class/interface and not a `STRUCT` is checked by target validation.
pub(crate) fn pointer_member(member: &Type) -> bool {
    (is_local_class_pointer(member)
        || is_module_type(member)
        || matches!(member, Type::ImportedNamed { .. }))
        && !is_error_type(member)
        && !matches!(member, Type::Named(name) if name == "DATE" || name == "TIME")
        && llvm_type(member) == Some(LlvmType::Ptr)
}

/// A type written with its canonical name, `#<module>.<Name>`.
pub(crate) fn is_module_type(ty: &Type) -> bool {
    matches!(ty, Type::Named(name) | Type::TypeName(name)
        if bn_ir::ownership::parse_qualified_module_name(name).is_some())
}

fn is_local_class_pointer(member: &Type) -> bool {
    matches!(member, Type::Named(name) if !name.contains(['.', '#']) && !is_known_handle_name(name))
}

fn is_known_handle_name(name: &str) -> bool {
    bn_ir::names::is_counted_host_handle(name) || name == "Task"
}

fn stage_one_member(member: &Type) -> bool {
    matches!(
        member,
        Type::Integer(_)
            | Type::Float(_)
            | Type::Boolean
            | Type::String
            | Type::Null
            | Type::NotAvailable
            | Type::EndOfFile
    ) || is_error_type(member)
        || matches!(member, Type::Named(name) if name == "DATE" || name == "TIME")
}

/// A HOST or module handle `OR Error`, the form `bn_rt` returns. A program
/// class (`Box OR Error`) is not one: it has the general layout.
pub(crate) fn opaque_or_error(alternatives: &[Type]) -> bool {
    alternatives.len() == 2
        && alternatives
            .iter()
            .any(|ty| matches!(ty, Type::Named(name) if name == "Error"))
        && alternatives.iter().any(|ty| {
            !is_error_type(ty)
                && !is_local_class_pointer(ty)
                && matches!(
                    ty,
                    Type::Named(_) | Type::ImportedNamed { .. } | Type::ImportedTypeName { .. }
                )
        })
}

pub(crate) fn function_return_llvm(ty: &Type) -> Option<LlvmType> {
    if is_void_type(ty) {
        Some(LlvmType::Void)
    } else {
        llvm_type(ty)
    }
}

/// The `i32` a runtime call takes for an integer value: truncated from
/// `i64`, extended from a narrower type by its signedness.
pub(crate) fn extend_to_i32(
    text: &mut crate::ir::LlvmModule,
    value: ValueId,
    ty: &Type,
) -> crate::ir::LlvmOperand {
    let llvm_ty = llvm_type(ty).unwrap_or(LlvmType::I32);
    match llvm_ty {
        LlvmType::I32 => crate::names::value_reg(value),
        llvm_ty => {
            let op = match llvm_ty {
                LlvmType::I64 => crate::ir::CastOp::Trunc,
                _ if crate::type_names::is_unsigned(ty) => crate::ir::CastOp::ZExt,
                _ => crate::ir::CastOp::SExt,
            };
            let from = llvm_ty;
            let temp = format!("bnrti32{}", value.0);
            text.assign(
                temp.clone(),
                crate::ir::LlvmInst::cast(op, from, crate::names::value_reg(value), LlvmType::I32),
            );
            crate::ir::LlvmOperand::reg(&temp)
        }
    }
}

#[cfg(test)]
#[path = "layout_tests.rs"]
mod tests;
