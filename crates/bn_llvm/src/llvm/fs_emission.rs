// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// Native `HOST.FileSystem`: which calls `bnc` supports, and their lowering
// onto the `bn_rt_file_*` / `bn_rt_fs_*` C ABI (semantics in `bn_rt::file`).
#![allow(clippy::wildcard_imports)]
use super::*;
use crate::ir::{
    BinaryOp, CastOp, ICmpCond, InstSink as _, LlvmInst as I, LlvmOperand as O, LlvmType as T,
};
use crate::layout::{handle_result_ty, vector_ty};

/// Every `HOST.FileSystem` operation native code implements.
pub(crate) const FS_CALLS: [&str; 10] = [
    "HOST.FileSystem.Open",
    "HOST.FileSystem.Exists",
    bn_catalog::modules::OPERATION_FS_DELETE_FILE,
    "FS.File.Close",
    "FS.File.ReadAll",
    "FS.File.ReadLine",
    "FS.File.Write",
    "FS.File.WriteLine",
    "FS.File.ReadBytes",
    "FS.File.WriteBytes",
];

/// Whether the argument shapes of FS call `name` are supported; `None` for a
/// call outside `HOST.FileSystem`.
pub(crate) fn fs_call_supported(
    name: &str,
    arguments: &[ValueId],
    values: &HashMap<ValueId, Type>,
) -> Option<bool> {
    if let Some(call) = DirectoryCall::of(name) {
        return Some(call.arguments_supported(arguments, values));
    }
    Some(match name {
        "HOST.FileSystem.Open" => {
            arguments.len() == 2
                && values.get(&arguments[0]) == Some(&Type::String)
                && values
                    .get(&arguments[1])
                    .and_then(llvm_type)
                    .is_some_and(|ty| ty.is_integer())
        }
        "FS.File.Close" | "FS.File.ReadAll" | "FS.File.ReadLine" => arguments.len() == 1,
        "HOST.FileSystem.Exists" | bn_catalog::modules::OPERATION_FS_DELETE_FILE => {
            arguments.len() == 1 && values.get(&arguments[0]) == Some(&Type::String)
        }
        "FS.File.Write" | "FS.File.WriteLine" => {
            arguments.len() == 2 && values.get(&arguments[1]) == Some(&Type::String)
        }
        "FS.File.ReadBytes" => {
            arguments.len() == 2
                && values.get(&arguments[1]).and_then(llvm_type) == Some(crate::layout::vector_ty())
        }
        "FS.File.WriteBytes" => {
            arguments.len() == 3
                && values.get(&arguments[1]).and_then(llvm_type) == Some(crate::layout::vector_ty())
                && values
                    .get(&arguments[2])
                    .and_then(llvm_type)
                    .is_some_and(|ty| ty.is_integer())
        }
        _ => return None,
    })
}

/// Lowers FS call `name`; false when `name` is not a `HOST.FileSystem` call.
#[allow(clippy::too_many_lines)]
pub(crate) fn lower_fs_call(
    text: &mut crate::ir::LlvmModule,
    block_id: BlockId,
    destination: ValueId,
    name: &str,
    arguments: &[ValueId],
    analysis: &LoweringAnalysis<'_>,
    state: &mut EmissionState,
) -> bool {
    let dest = destination.0;
    let v = |index: usize| O::reg(format!("v{}", arguments[index].0));
    let r = |name: &str| O::reg(format!("{name}{dest}"));
    // `%{prefix}handle{dest}`: the file handle in slot 2 of `FS.File OR Error`.
    let file_handle = |text: &mut crate::ir::LlvmModule, prefix: &str| {
        let handle = I::extract(handle_result_ty(), v(0), 2);
        text.assign(format!("{prefix}handle{dest}"), handle);
        (T::I64, r(&format!("{prefix}handle")))
    };
    // `%{prefix}ptr` and `%{prefix}cap64`: the data and length of a BYTE buffer.
    let buffer = |text: &mut crate::ir::LlvmModule, prefix: &str| {
        text.assign(
            format!("{prefix}ptr{dest}"),
            I::extract(vector_ty(), v(1), 0),
        );
        text.assign(
            format!("{prefix}cap{dest}"),
            I::extract(vector_ty(), v(1), 1),
        );
        let wide = I::cast(CastOp::SExt, T::I32, r(&format!("{prefix}cap")), T::I64);
        text.assign(format!("{prefix}cap64{dest}"), wide);
    };
    let call = |symbol: &str, args| I::call(T::I32, symbol, args);
    match name {
        "HOST.FileSystem.Open" => {
            let mode = extend_to_i32(
                text,
                arguments[1],
                analysis
                    .values
                    .get(&arguments[1])
                    .expect("validated file mode"),
            );
            text.entry_alloca(format!("fileout{dest}"), T::I64);
            let args = vec![(T::Ptr, v(0)), (T::I32, mode), (T::Ptr, r("fileout"))];
            text.assign(
                format!("filerc{dest}"),
                I::call(T::I32, "bn_rt_file_open", args),
            );
            text.assign(format!("filehandle{dest}"), I::load(T::I64, r("fileout")));
            emit_handle_result(
                text,
                destination,
                &O::reg(format!("filerc{dest}")),
                &O::reg(format!("filehandle{dest}")),
            );
        }
        "FS.File.Close" => {
            let handle = file_handle(text, "fileclose");
            emit_void_call_result(text, destination, call("bn_rt_file_close", vec![handle]));
        }
        "HOST.FileSystem.Exists" => {
            text.entry_alloca(format!("fsexout{dest}"), T::I32);
            let args = vec![(T::Ptr, v(0)), (T::Ptr, r("fsexout"))];
            text.assign(
                format!("fsexrc{dest}"),
                I::call(T::I32, "bn_rt_fs_exists", args),
            );
            text.assign(format!("fsexval{dest}"), I::load(T::I32, r("fsexout")));
            let wide = I::cast(CastOp::ZExt, T::I32, r("fsexval"), T::I64);
            text.assign(format!("fsexpay{dest}"), wide);
            emit_status_result(
                text,
                destination,
                &O::reg(format!("fsexrc{dest}")),
                None,
                &O::null(),
                &O::reg(format!("fsexpay{dest}")),
            );
        }
        bn_catalog::modules::OPERATION_FS_DELETE_FILE => {
            let delete = call("bn_rt_fs_delete_file", vec![(T::Ptr, v(0))]);
            emit_void_call_result(text, destination, delete);
        }
        "FS.File.Write" | "FS.File.WriteLine" => {
            let symbol = if name == "FS.File.Write" {
                "bn_rt_file_write"
            } else {
                "bn_rt_file_write_line"
            };
            let handle = file_handle(text, "filew");
            emit_void_call_result(
                text,
                destination,
                call(symbol, vec![handle, (T::Ptr, v(1))]),
            );
        }
        "FS.File.ReadAll" | "FS.File.ReadLine" => {
            let (symbol, eof) = if name == "FS.File.ReadAll" {
                ("bn_rt_file_read_all", None)
            } else {
                ("bn_rt_file_read_line", Some(4))
            };
            let handle = file_handle(text, "filer");
            text.entry_alloca(format!("filerout{dest}"), T::Ptr);
            let args = vec![handle, (T::Ptr, r("filerout"))];
            text.assign(format!("filerrc{dest}"), I::call(T::I32, symbol, args));
            text.assign(format!("filerdata{dest}"), I::load(T::Ptr, r("filerout")));
            emit_status_result(
                text,
                destination,
                &O::reg(format!("filerrc{dest}")),
                eof,
                &O::reg(format!("filerdata{dest}")),
                &O::int(0),
            );
        }
        "FS.File.ReadBytes" => {
            let handle = file_handle(text, "fileb");
            buffer(text, "fileb");
            text.entry_alloca(format!("filebout{dest}"), T::I64);
            let args = vec![
                handle,
                (T::Ptr, r("filebptr")),
                (T::I64, r("filebcap64")),
                (T::Ptr, r("filebout")),
            ];
            let read = I::call(T::I32, "bn_rt_file_read_bytes", args);
            text.assign(format!("filebrc{dest}"), read);
            text.assign(format!("filebcount{dest}"), I::load(T::I64, r("filebout")));
            emit_status_result(
                text,
                destination,
                &O::reg(format!("filebrc{dest}")),
                Some(4),
                &O::null(),
                &O::reg(format!("filebcount{dest}")),
            );
        }
        "FS.File.WriteBytes" => {
            let count_ty = analysis
                .values
                .get(&arguments[2])
                .expect("validated byte count");
            let count = coerce_to_type(
                text,
                analysis.module,
                arguments[2],
                count_ty,
                &Type::Integer(IntegerType::Int64),
            );
            let handle = file_handle(text, "filewb");
            buffer(text, "filewb");
            // host.md: `count` outside 0..=LEN(buffer) is INDEX_OUT_OF_BOUNDS,
            // the same trap as vector indexing.
            let negative = I::icmp(ICmpCond::Slt, T::I64, count.clone(), O::int(0));
            text.assign(format!("filewbneg{dest}"), negative);
            let over = I::icmp(ICmpCond::Sgt, T::I64, count.clone(), r("filewbcap64"));
            text.assign(format!("filewbover{dest}"), over);
            let bad = I::binary(BinaryOp::Or, T::I1, r("filewbneg"), r("filewbover"));
            text.assign(format!("filewbbad{dest}"), bad);
            let ok = take_continuation(block_id, state);
            let index = I::cast(CastOp::SExt, T::I64, count.clone(), T::I128);
            text.assign(format!("filewbidx{dest}"), index);
            let length = I::cast(CastOp::SExt, T::I32, r("filewbcap"), T::I128);
            text.assign(format!("filewblen{dest}"), length);
            emit_trap(
                text,
                block_id,
                state,
                &O::reg(format!("filewbbad{dest}")),
                ok,
                bn_diag::DiagId::INDEX_OUT_OF_BOUNDS,
                vec![
                    (
                        "index",
                        Fact::Runtime("{}", O::reg(format!("filewbidx{dest}"))),
                    ),
                    (
                        "bound",
                        Fact::Runtime("{}", O::reg(format!("filewblen{dest}"))),
                    ),
                    ("context", Fact::Text("BYTE buffer".into())),
                    ("cause", Fact::Text(bn_diag::index_bounds_cause().into())),
                    ("help", Fact::Text(bn_diag::index_bounds_help().into())),
                ],
            );
            let args = vec![handle, (T::Ptr, r("filewbptr")), (T::I64, count)];
            emit_void_call_result(text, destination, call("bn_rt_file_write_bytes", args));
        }
        _ => return lower_directory_call(text, destination, name, arguments),
    }
    true
}

/// The directory, private-create, copy and move calls of `HOST.FileSystem`
/// (host.md, "Directories, private files, copy and move"),
/// recognized by their contract names in the catalog.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DirectoryCall {
    GetCurrentDirectory,
    SetCurrentDirectory,
    CreateDirectory,
    RemoveDirectory,
    IsDirectory,
    OpenNew,
    Copy,
    Move,
}

impl DirectoryCall {
    const ALL: [Self; 8] = [
        Self::GetCurrentDirectory,
        Self::SetCurrentDirectory,
        Self::CreateDirectory,
        Self::RemoveDirectory,
        Self::IsDirectory,
        Self::OpenNew,
        Self::Copy,
        Self::Move,
    ];

    /// The call named `name`, if it is one of these.
    pub(crate) fn of(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|call| call.name() == name)
    }

    fn name(self) -> &'static str {
        match self {
            Self::GetCurrentDirectory => {
                bn_catalog::text("modules", "operation.fs_get_current_directory")
            }
            Self::SetCurrentDirectory => {
                bn_catalog::text("modules", "operation.fs_set_current_directory")
            }
            Self::CreateDirectory => bn_catalog::text("modules", "operation.fs_create_directory"),
            Self::RemoveDirectory => bn_catalog::text("modules", "operation.fs_remove_directory"),
            Self::IsDirectory => bn_catalog::text("modules", "operation.fs_is_directory"),
            Self::OpenNew => bn_catalog::text("modules", "operation.fs_open_new"),
            Self::Copy => bn_catalog::text("modules", "operation.fs_copy"),
            Self::Move => bn_catalog::text("modules", "operation.fs_move"),
        }
    }

    /// Path arguments are `STRING`: none, one, or two.
    fn arguments_supported(self, arguments: &[ValueId], values: &HashMap<ValueId, Type>) -> bool {
        let paths = match self {
            Self::GetCurrentDirectory => 0,
            Self::Copy | Self::Move => 2,
            _ => 1,
        };
        arguments.len() == paths
            && arguments
                .iter()
                .all(|argument| values.get(argument) == Some(&Type::String))
    }
}

/// Lowers a directory, private-create, copy or move call onto its
/// `bn_rt_fs_*` symbol; false for any other name.
fn lower_directory_call(
    text: &mut crate::ir::LlvmModule,
    destination: ValueId,
    name: &str,
    arguments: &[ValueId],
) -> bool {
    let Some(directory_call) = DirectoryCall::of(name) else {
        return false;
    };
    let dest = destination.0;
    let v = |index: usize| O::reg(format!("v{}", arguments[index].0));
    let r = |name: &str| O::reg(format!("{name}{dest}"));
    let call = |symbol: &str, args| I::call(T::I32, symbol, args);
    match directory_call {
        DirectoryCall::SetCurrentDirectory
        | DirectoryCall::CreateDirectory
        | DirectoryCall::RemoveDirectory => {
            let symbol = match directory_call {
                DirectoryCall::SetCurrentDirectory => "bn_rt_fs_set_current_directory",
                DirectoryCall::CreateDirectory => "bn_rt_fs_create_directory",
                _ => "bn_rt_fs_remove_directory",
            };
            emit_void_call_result(text, destination, call(symbol, vec![(T::Ptr, v(0))]));
        }
        DirectoryCall::Copy | DirectoryCall::Move => {
            let symbol = if directory_call == DirectoryCall::Copy {
                "bn_rt_fs_copy"
            } else {
                "bn_rt_fs_move"
            };
            let args = vec![(T::Ptr, v(0)), (T::Ptr, v(1))];
            emit_void_call_result(text, destination, call(symbol, args));
        }
        DirectoryCall::IsDirectory => {
            text.entry_alloca(format!("fsisdout{dest}"), T::I32);
            let args = vec![(T::Ptr, v(0)), (T::Ptr, r("fsisdout"))];
            text.assign(
                format!("fsisdrc{dest}"),
                call("bn_rt_fs_is_directory", args),
            );
            text.assign(format!("fsisdval{dest}"), I::load(T::I32, r("fsisdout")));
            let wide = I::cast(CastOp::ZExt, T::I32, r("fsisdval"), T::I64);
            text.assign(format!("fsisdpay{dest}"), wide);
            emit_status_result(
                text,
                destination,
                &r("fsisdrc"),
                None,
                &O::null(),
                &r("fsisdpay"),
            );
        }
        DirectoryCall::GetCurrentDirectory => {
            text.entry_alloca(format!("fsgcdout{dest}"), T::Ptr);
            let args = vec![(T::Ptr, r("fsgcdout"))];
            text.assign(
                format!("fsgcdrc{dest}"),
                call("bn_rt_fs_get_current_directory", args),
            );
            text.assign(format!("fsgcddata{dest}"), I::load(T::Ptr, r("fsgcdout")));
            emit_status_result(
                text,
                destination,
                &r("fsgcdrc"),
                None,
                &r("fsgcddata"),
                &O::int(0),
            );
        }
        DirectoryCall::OpenNew => {
            text.entry_alloca(format!("fsnewout{dest}"), T::I64);
            let args = vec![(T::Ptr, v(0)), (T::Ptr, r("fsnewout"))];
            text.assign(format!("fsnewrc{dest}"), call("bn_rt_fs_open_new", args));
            text.assign(format!("fsnewhandle{dest}"), I::load(T::I64, r("fsnewout")));
            emit_handle_result(text, destination, &r("fsnewrc"), &r("fsnewhandle"));
        }
    }
    true
}
