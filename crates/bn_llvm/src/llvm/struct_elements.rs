// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Fixed vectors whose elements are `STRUCT`s, of one or more dimensions.
//!
//! Such a vector holds a pointer to each element, and its storage has a second
//! part with the bytes of the elements. A storage is zeroed and linked once,
//! when it is made, and its pointers never change: a store copies the bytes of
//! the elements and the vectors inside them, and never a pointer. The IR counts
//! the references the elements hold.

use bn_ir::{FunctionKind, Instruction, Module, Type};

use crate::EmissionState;
use crate::ir::{
    BinaryOp, CastOp, ICmpCond, InstSink as _, LlvmFunction, LlvmInst as I, LlvmModule,
    LlvmOperand as O, LlvmType as T,
};
use crate::layout::{self, vector_ty};
use crate::{counted_loop, llvm_function_symbol, sanitize_symbol, vectors};

use super::arc_runtime::{
    FAILING_GLOBAL, STOPPING_GLOBAL, struct_copy_storage_witness_name,
    struct_destroy_storage_witness_name,
};

/// The parts of [`Elements::storage`]: the vector, then the elements' bytes.
const VECTOR_PART: i64 = 0;
const BYTES_PART: i64 = 1;
/// The size of the word that gives the bytes the alignment of a pointer.
const WORD_BYTES: u64 = 8;

/// A fixed vector type whose elements are `STRUCT`s.
pub(crate) struct Elements<'a> {
    ty: &'a Type,
    owner: String,
    /// The vector itself: its element pointers and, for two or more
    /// dimensions, its rows.
    vector: T,
    count: u64,
    /// The words of one element.
    words: u64,
}

/// The shape of `ty`, when it is a fixed vector of `STRUCT`s.
pub(crate) fn elements<'a>(module: &Module, ty: &'a Type) -> Option<Elements<'a>> {
    let Type::Vector {
        element,
        dimensions,
    } = ty
    else {
        return None;
    };
    let owner = layout::struct_owner(module, element)?;
    let (vector, _) = vectors::fixed_vector_array(ty)?;
    Some(Elements {
        ty,
        vector,
        count: dimensions.iter().product(),
        words: layout::class_instance_bytes(module, &owner).div_ceil(WORD_BYTES),
        owner,
    })
}

/// The storage of a fixed vector of any element, and its outermost count.
pub(crate) fn storage_of(module: &Module, ty: &Type) -> Option<(T, u64)> {
    let (vector, count) = vectors::fixed_vector_array(ty)?;
    let storage = elements(module, ty).map_or(vector, |elements| elements.storage());
    Some((storage, count))
}

/// The fixed row type of a mixed vector whose outer dimension is runtime:
/// `Pair[n][2]` has row type `Pair[2]`, whose element is a `STRUCT`.
pub(crate) fn mixed_row_type(module: &Module, ty: &Type) -> Option<Type> {
    let Type::Vector {
        element,
        dimensions,
    } = ty
    else {
        return None;
    };
    if dimensions.len() < 2
        || dimensions[0] != bn_types::RUNTIME_DIMENSION
        || dimensions[1..].contains(&bn_types::RUNTIME_DIMENSION)
    {
        return None;
    }
    layout::struct_owner(module, element)?;
    Some(Type::Vector {
        element: element.clone(),
        dimensions: dimensions[1..].to_vec(),
    })
}

/// Makes the `count` rows of a mixed `STRUCT` vector at `buffer`: each row is
/// an `Elements::storage` block linked to its own bytes, and the row table at
/// `buffer` holds its fat pointer. The rows are copies of those in the row
/// table `source`, or defaults without one.
pub(crate) fn emit_mixed_rows(
    text: &mut LlvmModule,
    module: &Module,
    ty: &Type,
    buffer: &O,
    count: &O,
    source: Option<&O>,
    state: &mut EmissionState,
) {
    let Some(row_ty) = mixed_row_type(module, ty) else {
        return;
    };
    let Some(row_elements) = elements(module, &row_ty) else {
        return;
    };
    let row_storage = row_elements.storage();
    let row_len = match &row_ty {
        Type::Vector { dimensions, .. } => dimensions.first().copied().unwrap_or(0),
        _ => 0,
    };
    let entry_size = vectors::emit_size(text, &vector_ty());
    let table_size = format!("mixtable{}", text.fresh_tag());
    text.assign(
        &table_size,
        I::binary(BinaryOp::Mul, T::I64, count.clone(), entry_size),
    );
    let blocks_base = format!("mixblocks{}", text.fresh_tag());
    text.assign(
        &blocks_base,
        I::gep(T::I8, buffer.clone(), vec![(T::I64, O::reg(&table_size))]),
    );
    let blocks = O::reg(&blocks_base);
    let tag = format!("mixdef{}", text.fresh_tag());
    counted_loop::emit_loop_to(text, state, &tag, count, |text, state, at| {
        let row_block_ptr = format!("{tag}_block");
        text.assign(
            &row_block_ptr,
            I::gep(
                row_storage.clone(),
                blocks.clone(),
                vec![(T::I64, at.clone())],
            ),
        );
        let row_block = O::reg(&row_block_ptr);
        if let Some(source) = source {
            let (slot, row) = (format!("{tag}_from"), format!("{tag}_fromrow"));
            let address = I::gep(vector_ty(), source.clone(), vec![(T::I64, at.clone())]);
            text.assign(&slot, address);
            text.assign(&row, I::load(T::Ptr, O::reg(slot)));
            row_elements.emit_new(text, &row_block);
            row_elements.emit_copy(text, &row_block, O::reg(row));
        } else {
            row_elements.emit_default_at(text, module, &row_block, state);
        }
        let row_head = format!("{tag}_row0");
        text.assign(
            &row_head,
            I::insert(vector_ty(), O::undef(), T::Ptr, row_block, 0),
        );
        let row_value = format!("{tag}_row");
        text.assign(
            &row_value,
            I::insert(vector_ty(), O::reg(&row_head), T::I32, O::uint(row_len), 1),
        );
        let row_slot = format!("{tag}_slot");
        text.assign(
            &row_slot,
            I::gep(vector_ty(), buffer.clone(), vec![(T::I64, at.clone())]),
        );
        text.emit(I::store(vector_ty(), O::reg(&row_value), O::reg(&row_slot)));
    });
}

/// Ends the rows of a mixed `STRUCT` vector and frees its buffer (`null` is a
/// no-op).
pub(crate) fn emit_mixed_free(
    text: &mut LlvmModule,
    module: &Module,
    ty: &Type,
    buffer: &O,
    count: &O,
    state: &mut EmissionState,
) {
    let Some(row_ty) = mixed_row_type(module, ty) else {
        return;
    };
    let Some(row_elements) = elements(module, &row_ty) else {
        return;
    };
    let row_storage = row_elements.storage();
    let tag = format!("mixfree{}", text.fresh_tag());
    let done = format!("{tag}_done");
    let live = format!("{tag}_live");
    text.assign(
        format!("{tag}_null"),
        I::icmp(ICmpCond::Eq, T::Ptr, buffer.clone(), O::null()),
    );
    text.emit(I::CondBr {
        cond: O::reg(format!("{tag}_null")),
        true_dest: done.clone(),
        false_dest: live.clone(),
    });
    state.control_flow.label(text, live);
    let entry_size = vectors::emit_size(text, &vector_ty());
    let table_bytes = format!("{tag}_tablebytes");
    text.assign(
        &table_bytes,
        I::binary(BinaryOp::Mul, T::I64, count.clone(), entry_size),
    );
    let blocks_base = format!("{tag}_blocks");
    text.assign(
        &blocks_base,
        I::gep(T::I8, buffer.clone(), vec![(T::I64, O::reg(&table_bytes))]),
    );
    let blocks = O::reg(&blocks_base);
    counted_loop::emit_loop_to(text, state, &tag, count, |text, _, at| {
        let row_block_ptr = format!("{tag}_block");
        text.assign(
            &row_block_ptr,
            I::gep(
                row_storage.clone(),
                blocks.clone(),
                vec![(T::I64, at.clone())],
            ),
        );
        row_elements.emit_end(text, &O::reg(&row_block_ptr));
    });
    text.emit(I::call(T::Void, "free", vec![(T::Ptr, buffer.clone())]));
    text.emit(I::Br { dest: done.clone() });
    state.control_flow.label(text, done);
}

/// Zeroes and links the storage at `storage` of a fixed vector of any element.
pub(crate) fn emit_new(text: &mut LlvmModule, module: &Module, ty: &Type, storage: &O) {
    if let Some(elements) = elements(module, ty) {
        elements.emit_new(text, storage);
    } else if let Some((block, _)) = vectors::fixed_vector_array(ty) {
        vectors::emit_zero(text, &block, storage.clone());
        if let Some(nest) = vectors::nest(ty) {
            nest.emit_copy(text, storage, O::null());
        }
    }
}

/// A storage in the frame of the function being emitted, ended at its exits.
#[derive(Clone)]
pub(crate) struct FrameStorage {
    name: String,
    ty: Type,
}

/// Reserves the storage `name` of `ty` at the entry of the function, zeroed
/// and linked. Returns whether `ty` is a vector of `STRUCT`s.
pub(crate) fn reserve(
    text: &mut LlvmModule,
    module: &Module,
    name: &str,
    ty: &Type,
    state: &mut EmissionState,
) -> bool {
    let Some(elements) = elements(module, ty) else {
        return false;
    };
    text.entry_alloca(name, elements.storage());
    elements.emit_new(text, &O::reg(name));
    track_frame_storage(module, name, ty, state);
    true
}

/// Registers already initialized storage that needs to end with the frame.
pub(crate) fn track_frame_storage(
    module: &Module,
    name: &str,
    ty: &Type,
    state: &mut EmissionState,
) {
    if elements(module, ty).is_some() {
        state.element_storages.push(FrameStorage {
            name: name.to_owned(),
            ty: ty.clone(),
        });
    }
}

/// Reserves the storage of the vector of `STRUCT`s that `instruction` makes: a
/// literal, a default, or the row it replaces.
pub(crate) fn reserve_instruction(
    text: &mut LlvmModule,
    module: &Module,
    instruction: &Instruction,
    state: &mut EmissionState,
) {
    let (name, ty) = match instruction {
        Instruction::Vector {
            destination, ty, ..
        } if vectors::nest(ty).is_none() => (format!("vecdata{}", destination.0), ty),
        Instruction::Default {
            destination, ty, ..
        } => (default_storage(destination.0), ty),
        Instruction::SetIndex {
            previous: Some(previous),
            ty,
            ..
        }
        | Instruction::SetMemberIndex {
            previous: Some(previous),
            ty,
            ..
        }
        | Instruction::SetFieldIndex {
            previous: Some(previous),
            ty,
            ..
        }
        | Instruction::SetStaticIndex {
            previous: Some(previous),
            ty,
            ..
        } => (replaced_row(previous.0), ty),
        _ => return,
    };
    reserve(text, module, &name, ty, state);
}

/// Ends the vectors inside the elements of every storage of this frame.
pub(crate) fn emit_frame_end(text: &mut LlvmModule, module: &Module, state: &EmissionState) {
    for storage in &state.element_storages {
        if let Some(elements) = elements(module, &storage.ty) {
            elements.emit_end(text, &O::reg(&storage.name));
        }
    }
}

impl Elements<'_> {
    /// `{ vector, elements }`: a pointer to the storage points at the vector.
    pub(crate) fn storage(&self) -> T {
        // A validated fixed vector has a size that fits the target's memory.
        let words = self.count.saturating_mul(self.words);
        let words = usize::try_from(words).unwrap_or(usize::MAX);
        T::Struct(vec![self.vector.clone(), T::Array(words, Box::new(T::I64))])
    }

    /// Where the element pointers start, from the start of the storage.
    fn leaf_path(&self) -> Vec<(T, O)> {
        let mut path = vec![(T::I32, O::int(0)), (T::I32, O::int(VECTOR_PART))];
        if vectors::nest(self.ty).is_some() {
            path.push((T::I32, O::int(vectors::NEST_ELEMENTS_FIELD)));
        }
        path
    }

    /// The element pointers of the vector at `vector`.
    fn leaves(&self, text: &mut LlvmModule, vector: &O) -> O {
        if vectors::nest(self.ty).is_none() {
            return vector.clone();
        }
        let leaves = format!("elleaves{}", text.fresh_tag());
        let address = I::gep(self.storage(), vector.clone(), self.leaf_path());
        text.assign(&leaves, address);
        O::reg(leaves)
    }

    fn call(&self, text: &mut LlvmModule, action: Action, mut args: Vec<(T, O)>) {
        args.push((T::I64, O::uint(self.count)));
        text.emit(I::call(T::Void, &action.name(&self.owner), args));
    }

    /// Zeroes and links the storage at `storage`, whose bytes are undefined.
    pub(crate) fn emit_new(&self, text: &mut LlvmModule, storage: &O) {
        let ty = self.storage();
        vectors::emit_zero(text, &ty, storage.clone());
        if let Some(nest) = vectors::nest(self.ty) {
            nest.emit_copy(text, storage, O::null());
        }
        let leaves = self.leaves(text, storage);
        let bytes = format!("elbytes{}", text.fresh_tag());
        let part = vec![(T::I32, O::int(0)), (T::I32, O::int(BYTES_PART))];
        text.assign(&bytes, I::gep(ty, storage.clone(), part));
        let args = vec![(T::Ptr, leaves), (T::Ptr, O::reg(bytes))];
        self.call(text, Action::Link, args);
    }

    /// Initializes a fresh storage block at `storage` with the defaults of all
    /// its elements.
    pub(crate) fn emit_default_at(
        &self,
        text: &mut LlvmModule,
        module: &Module,
        storage: &O,
        state: &mut EmissionState,
    ) {
        self.emit_new(text, storage);
        let leaves = self.leaves(text, storage);
        let count = O::uint(self.count);
        let name = format!("mixrow{}", text.fresh_tag());
        emit_default_elements(text, module, &self.owner, &name, &leaves, &count, state);
    }

    /// Copies the elements of the vector that starts at `source` (null: none)
    /// into the one that starts at `target`.
    pub(crate) fn emit_copy(&self, text: &mut LlvmModule, target: &O, source: O) {
        let source = match vectors::nest(self.ty) {
            // The rows of a source need not follow one another.
            Some(nest) => nest.emit_gathered(text, source),
            None => source,
        };
        let target = self.leaves(text, target);
        self.call(text, Action::Copy, vec![(T::Ptr, target), (T::Ptr, source)]);
    }

    /// Copies the elements of the vector that starts at `source` over those of
    /// the one at `target`, a part, of the shape `nest`, of a storage.
    pub(crate) fn emit_store(
        &self,
        text: &mut LlvmModule,
        nest: &vectors::Nest<'_>,
        target: O,
        source: O,
    ) {
        if nest.is_empty() {
            return;
        }
        let source = nest.emit_gathered(text, source);
        let target = nest.emit_first(text, target);
        self.call(text, Action::Copy, vec![(T::Ptr, target), (T::Ptr, source)]);
    }

    /// Ends the vectors inside the elements; the storage itself stays.
    pub(crate) fn emit_end(&self, text: &mut LlvmModule, storage: &O) {
        let leaves = self.leaves(text, storage);
        self.call(text, Action::End, vec![(T::Ptr, leaves)]);
    }

    /// What ends the elements of the heap storage at `buffer` (null: none) and
    /// frees it: the registers to assign, whose names start with `tag`, and the
    /// call.
    pub(crate) fn free(&self, tag: &str, buffer: O) -> (Vec<(String, I)>, I) {
        let (address, offset) = (format!("{tag}_elements"), format!("{tag}_offset"));
        // The offset of the element pointers, measured from address zero.
        let from_zero = if vectors::nest(self.ty).is_some() {
            I::gep(self.storage(), O::null(), self.leaf_path())
        } else {
            I::gep(T::I8, O::null(), vec![(T::I64, O::int(0))])
        };
        let distance = I::cast(CastOp::PtrToInt, T::Ptr, O::reg(&address), T::I64);
        let args = vec![
            (T::Ptr, buffer),
            (T::I64, O::reg(&offset)),
            (T::I64, O::uint(self.count)),
        ];
        let call = I::call(T::Void, &Action::Free.name(&self.owner), args);
        (vec![(address, from_zero), (offset, distance)], call)
    }

    /// The default value `v{destination}` in the storage `name`: each element
    /// runs its own default, first index first, until one of them stops.
    pub(crate) fn emit_default(
        &self,
        text: &mut LlvmModule,
        module: &Module,
        destination: u32,
        state: &mut EmissionState,
    ) {
        let name = default_storage(destination);
        let storage = O::reg(&name);
        let leaves = self.leaves(text, &storage);
        // A loop makes the value again: what the last turn left was copied
        // into its binding, and its references went with it.
        self.call(text, Action::End, vec![(T::Ptr, leaves.clone())]);
        let part = vec![(T::I32, O::int(0)), (T::I32, O::int(BYTES_PART))];
        let bytes = format!("{name}_bytes");
        text.assign(&bytes, I::gep(self.storage(), storage.clone(), part));
        let T::Struct(parts) = self.storage() else {
            unreachable!()
        };
        if let Some(words) = parts.get(1) {
            vectors::emit_zero(text, words, O::reg(bytes));
        }
        let count = O::uint(self.count);
        emit_default_elements(text, module, &self.owner, &name, &leaves, &count, state);
        let length = O::uint(vectors::fixed_vector_array(self.ty).map_or(0, |(_, count)| count));
        vectors::emit_fat(
            text,
            format!("{name}_fat"),
            format!("v{destination}"),
            storage,
            length,
        );
    }
}

/// Bytes per element for a heap-allocated dynamic vector of `owner`:
/// one pointer slot in the leading table plus the aligned element storage.
pub(crate) fn dynamic_element_stride(module: &Module, owner: &str) -> u64 {
    let words = layout::class_instance_bytes(module, owner).div_ceil(WORD_BYTES);
    1_u64.saturating_add(words).saturating_mul(WORD_BYTES)
}

/// Links each pointer in `buffer[0..count]` to its inline element bytes at
/// `buffer + count * sizeof(ptr)` and runs `owner`'s default initializer on
/// each element until one stops.
pub(crate) fn emit_dynamic_default(
    text: &mut LlvmModule,
    module: &Module,
    owner: &str,
    dest: u32,
    buffer: &O,
    count: &O,
    state: &mut EmissionState,
) {
    let name = format!("dynvecdefstruct{dest}");
    emit_dynamic_link(text, owner, &name, buffer, count);
    emit_default_elements(text, module, owner, &name, buffer, count, state);
}

/// Links the elements of the zeroed `buffer` and copies those of `source` into
/// them.
pub(crate) fn emit_dynamic_copy(
    text: &mut LlvmModule,
    owner: &str,
    dest: u32,
    buffer: &O,
    source: O,
    count: &O,
) {
    emit_dynamic_link(
        text,
        owner,
        &format!("dynveccopystruct{dest}"),
        buffer,
        count,
    );
    let args = vec![
        (T::Ptr, buffer.clone()),
        (T::Ptr, source),
        (T::I64, count.clone()),
    ];
    text.emit(I::call(T::Void, &Action::Copy.name(owner), args));
}

/// Points each pointer in `buffer[0..count]` at its bytes, which follow them.
fn emit_dynamic_link(text: &mut LlvmModule, owner: &str, name: &str, buffer: &O, count: &O) {
    let bytes = format!("{name}_bytes");
    text.assign(
        &bytes,
        I::gep(T::Ptr, buffer.clone(), vec![(T::I64, count.clone())]),
    );
    text.emit(I::call(
        T::Void,
        &Action::Link.name(owner),
        vec![
            (T::Ptr, buffer.clone()),
            (T::Ptr, O::reg(bytes)),
            (T::I64, count.clone()),
        ],
    ));
}

/// Destroys the owned storage inside each element of a dynamic `STRUCT` vector
/// at `buffer` (`null` is a no-op) and frees `buffer`.
pub(crate) fn emit_dynamic_free(text: &mut LlvmModule, owner: &str, buffer: O, count: O) {
    text.emit(I::call(
        T::Void,
        &Action::Free.name(owner),
        vec![(T::Ptr, buffer), (T::I64, O::int(0)), (T::I64, count)],
    ));
}

fn emit_default_elements(
    text: &mut LlvmModule,
    module: &Module,
    owner: &str,
    name: &str,
    leaves: &O,
    count: &O,
    state: &mut EmissionState,
) {
    let default = module
        .function_of_kind(FunctionKind::Default, owner)
        .map(|function| llvm_function_symbol(&function.name))
        .expect("a STRUCT has a default");
    let mut flags = vec![STOPPING_GLOBAL];
    if state.contains_runs {
        flags.push(FAILING_GLOBAL);
    }
    counted_loop::emit_loop_to(text, state, name, count, |text, state, at| {
        let skip = format!("{name}_skip");
        for (index, flag) in flags.iter().enumerate() {
            let left = format!("{name}_left{index}");
            let next = format!("{name}_made{index}");
            text.assign(&left, I::load(T::I1, O::global(*flag)));
            text.emit(I::cond_br(O::reg(left), &skip, &next));
            state.control_flow.label(text, next);
        }
        let slot = format!("{name}_slot");
        let element = format!("{name}_element");
        text.assign(
            &slot,
            I::gep(T::Ptr, leaves.clone(), vec![(T::I64, at.clone())]),
        );
        text.assign(&element, I::load(T::Ptr, O::reg(slot)));
        let call = I::call(T::Ptr, &default, vec![(T::Ptr, O::reg(element))]);
        text.assign(format!("{name}_value"), call);
        text.emit(I::br(&skip));
        state.control_flow.label(text, skip);
    });
}

/// The register of the storage of the default value `destination`.
pub(crate) fn default_storage(destination: u32) -> String {
    format!("vecdefault{destination}")
}

/// What the functions of a `STRUCT` do with the elements of a vector.
#[derive(Clone, Copy)]
enum Action {
    /// `(leaves, bytes, count)`: points each element at its bytes.
    Link,
    /// `(leaves, source, count)`: ends each element and copies its source.
    Copy,
    /// `(leaves, count)`: ends the vectors inside each element.
    End,
    /// `(buffer, offset, count)`: ends the elements whose pointers start at
    /// `offset`, and frees the buffer.
    Free,
}

impl Action {
    fn name(self, owner: &str) -> String {
        let action = match self {
            Self::Link => "link",
            Self::Copy => "copy",
            Self::End => "end",
            Self::Free => "free",
        };
        format!("__bn_elements_{action}_{}", sanitize_symbol(owner))
    }

    fn parameters(self) -> Vec<(T, String)> {
        let named = |ty: T, name: &str| (ty, name.to_owned());
        let count = named(T::I64, "count");
        match self {
            Self::Link => vec![named(T::Ptr, "leaves"), named(T::Ptr, "bytes"), count],
            Self::Copy => vec![named(T::Ptr, "leaves"), named(T::Ptr, "source"), count],
            Self::End => vec![named(T::Ptr, "leaves"), count],
            Self::Free => vec![named(T::Ptr, "buffer"), named(T::I64, "offset"), count],
        }
    }
}

/// The functions of `owner` that [`Elements`] calls.
pub(crate) fn emit_functions(text: &mut LlvmModule, module: &Module, owner: &str) {
    let words = layout::class_instance_bytes(module, owner).div_ceil(WORD_BYTES);
    for action in [Action::Link, Action::Copy, Action::End, Action::Free] {
        let mut function =
            LlvmFunction::new_definition(action.name(owner), T::Void, action.parameters());
        function.set_linkage("private");
        text.blank();
        text.begin_function(function);
        let mut state = EmissionState::empty();
        match action {
            Action::Link => emit_each(text, &mut state, |text, _, at, slot| {
                let start = I::binary(BinaryOp::Mul, T::I64, at.clone(), O::uint(words));
                text.assign("start", start);
                let element = I::gep(T::I64, O::reg("bytes"), vec![(T::I64, O::reg("start"))]);
                text.assign("element", element);
                text.emit(I::store(T::Ptr, O::reg("element"), slot.clone()));
            }),
            Action::Copy => emit_copy_function(text, &mut state, owner),
            Action::End => emit_each(text, &mut state, |text, _, _, slot| {
                text.assign("element", I::load(T::Ptr, slot.clone()));
                emit_end_element(text, owner, "element");
            }),
            Action::Free => {
                emit_unless_null(text, "buffer");
                let leaves = I::gep(T::I8, O::reg("buffer"), vec![(T::I64, O::reg("offset"))]);
                text.assign("leaves", leaves);
                let args = vec![(T::Ptr, O::reg("leaves")), (T::I64, O::reg("count"))];
                text.emit(I::call(T::Void, &Action::End.name(owner), args));
                text.emit(I::call(T::Void, "free", vec![(T::Ptr, O::reg("buffer"))]));
                text.emit(I::br("done"));
                text.label("done");
            }
        }
        text.emit(I::Ret { val: None });
        text.end_function();
    }
}

/// A source that is null, as is the result of a function that stopped, or that
/// is the target itself copies nothing.
fn emit_copy_function(text: &mut LlvmModule, state: &mut EmissionState, owner: &str) {
    emit_unless_null(text, "source");
    emit_each(text, state, |text, state, at, slot| {
        text.assign("element", I::load(T::Ptr, slot.clone()));
        let from = I::gep(T::Ptr, O::reg("source"), vec![(T::I64, at.clone())]);
        text.assign("from_slot", from);
        text.assign("from", I::load(T::Ptr, O::reg("from_slot")));
        let same = I::icmp(ICmpCond::Eq, T::Ptr, O::reg("element"), O::reg("from"));
        text.assign("same", same);
        text.emit(I::cond_br(O::reg("same"), "kept", "given"));
        state.control_flow.label(text, "given".to_owned());
        let empty = I::icmp(ICmpCond::Eq, T::Ptr, O::reg("from"), O::null());
        text.assign("empty", empty);
        text.emit(I::cond_br(O::reg("empty"), "kept", "replaced"));
        state.control_flow.label(text, "replaced".to_owned());
        emit_replace_element(text, owner, &O::reg("element"), O::reg("from"));
        text.emit(I::br("kept"));
        state.control_flow.label(text, "kept".to_owned());
    });
    text.emit(I::br("done"));
    text.label("done");
}

/// Goes on in the block `live` when `%value` is not null, else to `done`.
fn emit_unless_null(text: &mut LlvmModule, value: &str) {
    let null = I::icmp(ICmpCond::Eq, T::Ptr, O::reg(value), O::null());
    text.assign("none", null);
    text.emit(I::cond_br(O::reg("none"), "done", "live"));
    text.label("live");
}

/// Runs `body` for each of the `%count` element pointers from `%leaves`, with
/// the index and the address of the pointer.
fn emit_each(
    text: &mut LlvmModule,
    state: &mut EmissionState,
    mut body: impl FnMut(&mut LlvmModule, &mut EmissionState, &O, &O),
) {
    let count = O::reg("count");
    counted_loop::emit_loop_to(text, state, "each", &count, |text, state, at| {
        let slot = I::gep(T::Ptr, O::reg("leaves"), vec![(T::I64, at.clone())]);
        text.assign("slot", slot);
        body(text, state, at, &O::reg("slot"));
    });
}

fn emit_end_element(text: &mut LlvmModule, owner: &str, element: &str) {
    let end = struct_destroy_storage_witness_name(owner);
    text.emit(I::call(T::Void, &end, vec![(T::Ptr, O::reg(element))]));
}

/// Ends the element at `target` and copies `source` into it; the references
/// are the IR's to count.
fn emit_replace_element(text: &mut LlvmModule, owner: &str, target: &O, source: O) {
    let end = struct_destroy_storage_witness_name(owner);
    text.emit(I::call(T::Void, &end, vec![(T::Ptr, target.clone())]));
    let copy = struct_copy_storage_witness_name(owner);
    let args = vec![(T::Ptr, target.clone()), (T::Ptr, source)];
    text.emit(I::call(T::Void, &copy, args));
}

/// Copies the `STRUCT` at `source` into the element of a literal whose pointer
/// is at `slot`.
pub(crate) fn emit_literal_element(text: &mut LlvmModule, owner: &str, slot: O, source: O) {
    let element = format!("elliteral{}", text.fresh_tag());
    text.assign(&element, I::load(T::Ptr, slot));
    emit_replace_element(text, owner, &O::reg(element), source);
}

/// The storage that keeps the row a store replaces, for its release.
pub(crate) fn replaced_row(previous: u32) -> String {
    format!("vrowprev{previous}")
}

/// The value `v{previous}`: a copy of `row`, whose storage a store is about to
/// overwrite, in a storage of its own.
pub(crate) fn emit_keep_row(
    text: &mut LlvmModule,
    module: &Module,
    ty: &Type,
    previous: u32,
    row: &O,
) {
    let name = replaced_row(previous);
    let kept = O::reg(&name);
    if elements(module, ty).is_none()
        && let Some((storage, _)) = vectors::fixed_vector_array(ty)
    {
        text.entry_alloca(name, storage);
    }
    let start = format!("vrowstart{previous}");
    text.assign(&start, I::extract(vector_ty(), row.clone(), 0));
    vectors::emit_copy_elements(text, module, ty, kept.clone(), O::reg(start));
    let moved = I::insert(vector_ty(), row.clone(), T::Ptr, kept, 0);
    text.assign(format!("v{previous}"), moved);
}
