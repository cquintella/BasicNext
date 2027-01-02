// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A region of `STRING`: its element count is before the header, and the header names a descriptor whose
//! destruction, slot 0 as a class's (`vtables`), releases every text.

use bn_types::Type;

use super::{EmissionState, arc::REGION_HEADER_BYTES, counted_loop::emit_loop_to};
use crate::ir::{
    BinaryOp, ICmpCond, InstSink as _, LlvmFunction, LlvmInst as I, LlvmModule, LlvmOperand as O,
    LlvmType as T,
};
use crate::runtime_abi::STR_RELEASE;

/// The descriptor of a region of `STRING`: a reserved word, so no class of
/// the program has it.
pub(crate) const STRING_REGION: &str = "STRING";

/// The address of the descriptor, which the header of the region holds.
pub(crate) fn descriptor() -> O {
    O::global(format!(".bn_cls_{STRING_REGION}"))
}

/// Bytes before the header of a region of `STRING`: its element count (`i64`),
/// padded so the elements keep the alignment of the allocation.
pub(crate) const COUNT_BYTES: u64 = 16;

/// The count of the region whose header is at `object`, or the start of its
/// allocation: both are at this address.
pub(crate) fn before_header(object: O) -> I {
    let offset = -i64::try_from(COUNT_BYTES).expect("the offset fits i64");
    I::gep(T::I8, object, vec![(T::I64, O::int(offset))])
}

/// Whether a region of `element` holds references its end releases.
pub(crate) fn holds_texts(element: &Type) -> bool {
    *element == Type::String
}

/// Begins the new region of `STRING` allocated at `raw` and names its header
/// `base`: writes the element count, the descriptor in the header, and the empty
/// text, which no count ends, in each element.
pub(crate) fn emit_new(
    text: &mut LlvmModule,
    state: &mut EmissionState,
    tag: &str,
    (raw, base): (&O, &str),
    count: &O,
) {
    text.emit(I::store(T::I64, count.clone(), raw.clone()));
    let header_at = vec![(T::I64, O::uint(COUNT_BYTES))];
    text.assign(base, I::gep(T::I8, raw.clone(), header_at));
    let base = O::reg(base);
    text.emit(I::store(T::Ptr, descriptor(), base.clone()));
    let texts = format!("{tag}_texts");
    let texts_at = vec![(T::I64, O::uint(REGION_HEADER_BYTES))];
    text.assign(&texts, I::gep(T::I8, base, texts_at));
    let empty = crate::layout::default_payload_global(&Type::String).expect("a STRING default");
    let walk = format!("{tag}_default");
    emit_loop_to(text, state, &walk, count, |text, _, at| {
        let slot = format!("{walk}_slot");
        let element = vec![(T::I64, at.clone())];
        text.assign(&slot, I::gep(T::Ptr, O::reg(&texts), element));
        text.emit(I::store(
            T::Ptr,
            crate::layout::string_payload(empty),
            O::reg(slot),
        ));
    });
}

/// `i64 bn_arc_drop_STRING(ptr object)`: releases the texts in index order.
/// None of them waits in the release queue.
pub(crate) fn emit_drop(text: &mut LlvmModule) {
    crate::ir::write_declarations(text, &[&STR_RELEASE]);
    let mut function = LlvmFunction::new_definition(
        super::arc_runtime::drop_symbol(STRING_REGION),
        T::I64,
        vec![(T::Ptr, "object".into())],
    );
    function.set_linkage("private");
    let object = || O::reg("object");
    let entry = function.add_block("entry");
    entry.push_assign("count_ptr", before_header(object()));
    entry.push_assign("count", I::load(T::I64, O::reg("count_ptr")));
    let texts_at = vec![(T::I64, O::uint(REGION_HEADER_BYTES))];
    entry.push_assign("texts", I::gep(T::I8, object(), texts_at));
    entry.terminate(I::Br {
        dest: "head".into(),
    });
    let head = function.add_block("head");
    head.push_assign(
        "at",
        I::Phi {
            ty: T::I64,
            incoming: vec![(O::int(0), "entry".into()), (O::reg("next"), "step".into())],
        },
    );
    head.push_assign(
        "more",
        I::icmp(ICmpCond::Ult, T::I64, O::reg("at"), O::reg("count")),
    );
    head.terminate(I::CondBr {
        cond: O::reg("more"),
        true_dest: "step".into(),
        false_dest: "end".into(),
    });
    let step = function.add_block("step");
    let element = vec![(T::I64, O::reg("at"))];
    step.push_assign("text_ptr", I::gep(T::Ptr, O::reg("texts"), element));
    step.push_assign("text", I::load(T::Ptr, O::reg("text_ptr")));
    step.push_assign("left", STR_RELEASE.call([O::reg("text")]));
    step.push_assign(
        "next",
        I::binary(BinaryOp::Add, T::I64, O::reg("at"), O::int(1)),
    );
    step.terminate(I::Br {
        dest: "head".into(),
    });
    function.add_block("end").terminate(I::Ret {
        val: Some((T::I64, O::int(super::arc_runtime::NONE_WAITS))),
    });
    text.blank();
    text.function(function);
}
