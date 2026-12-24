use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use bn_diag::DiagId;
use bn_interp::HostEnv;
use bn_interp::provider::{CoreContext, Provider};
use bn_ir::{Module, ValidatedModule};
use bn_runtime::{Handle, Heap};
use bn_source::Span;
use bn_types::IntegerType;
use bn_value::{Value, shared_string};

use super::FsProvider;

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("bn-host-fs-{label}-{}-{id}", std::process::id()));
        fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        drop(fs::remove_dir_all(&self.0));
    }
}

struct TestCore {
    host: HostEnv,
    memory: Heap<Value>,
    module: ValidatedModule,
    output: Vec<u8>,
    arc: bn_rt::arc::ArcCore,
}

impl TestCore {
    fn new(host: HostEnv) -> Self {
        Self {
            host,
            memory: Heap::default(),
            module: bn_ir::validate_module(Module::default()).expect("a valid module"),
            output: Vec::new(),
            arc: bn_rt::arc::ArcCore::default(),
        }
    }

    fn alloc_bytes(&mut self, slot: u32, bytes: &[u8]) -> Handle {
        let handle = Handle {
            slot,
            generation: 1,
        };
        self.memory
            .insert(
                handle,
                bytes.len(),
                Value::Integer(0, IntegerType::Byte),
                Span::unknown(),
            )
            .expect("insert buffer");
        for (idx, &byte) in bytes.iter().enumerate() {
            *self
                .memory
                .get_mut(handle, idx, Span::unknown())
                .expect("write buffer byte") = Value::Integer(i128::from(byte), IntegerType::Byte);
        }
        handle
    }
}

impl CoreContext for TestCore {
    fn memory(&self) -> &Heap<Value> {
        &self.memory
    }

    fn memory_mut(&mut self) -> &mut Heap<Value> {
        &mut self.memory
    }

    fn call_function(
        &mut self,
        _name: &str,
        _arguments: Vec<Value>,
        _span: Span,
    ) -> Result<Value, bn_diag::Diagnostic> {
        unreachable!("FsProvider does not invoke BN functions")
    }

    fn library_call(
        &mut self,
        _library: &'static str,
        _member: &str,
        _arguments: Vec<Value>,
        _span: Span,
    ) -> Result<Value, bn_diag::Diagnostic> {
        unreachable!("FsProvider does not invoke other libraries")
    }

    fn output(&mut self) -> &mut dyn Write {
        &mut self.output
    }

    fn output_and_arc(&mut self) -> (&mut dyn Write, &mut bn_rt::arc::ArcCore) {
        (&mut self.output, &mut self.arc)
    }

    fn module(&self) -> &ValidatedModule {
        &self.module
    }

    fn host(&self) -> &HostEnv {
        &self.host
    }

    fn policy(&self) -> &bn_rt::Policy {
        self.host.policy()
    }

    fn allocate_object(&mut self, _class: &str, _span: Span) -> Result<Value, bn_diag::Diagnostic> {
        unreachable!("FsProvider allocates only File handles")
    }

    fn library_allocate(
        &mut self,
        _library: &'static str,
        _class: &str,
        _span: Span,
    ) -> Option<Result<Value, bn_diag::Diagnostic>> {
        None
    }

    fn library_release(
        &mut self,
        _value: &Value,
        _span: Span,
    ) -> Option<Result<(), bn_diag::Diagnostic>> {
        None
    }

    fn library_take(&mut self, _library: &'static str) -> Option<Box<dyn Provider>> {
        None
    }

    fn library_insert(&mut self, _library: &'static str, _provider: Box<dyn Provider>) {}

    fn register_async_output(&mut self) -> bn_interp::task_output::TaskOutput {
        bn_interp::task_output::TaskOutput::default()
    }

    fn register_callback_output(&mut self) -> bn_interp::task_output::TaskOutput {
        bn_interp::task_output::TaskOutput::default()
    }
}

fn s(text: impl Into<String>) -> Value {
    Value::String(shared_string(text.into()))
}

fn i(value: i128) -> Value {
    Value::Integer(value, IntegerType::Int32)
}

fn assert_str(value: &Value, expected: &str) {
    assert!(
        matches!(value, Value::String(text) if text.as_ref() == expected),
        "expected STRING {expected:?}, got {value:?}"
    );
}

#[test]
fn allocate_retain_release_and_double_release_enforces_handle_lifecycle() {
    let mut provider = FsProvider;
    let span = Span::unknown();

    assert!(provider.allocate("Other", span).is_none());
    let file = provider
        .allocate("File", span)
        .expect("File allocation")
        .expect("allocated handle");
    assert!(matches!(file, Value::File(_)));

    assert!(provider.retain(&Value::Null, span).is_none());
    assert!(provider.release(&Value::Null, span).is_none());

    provider.retain(&file, span).expect("file").expect("retain");
    provider
        .release(&file, span)
        .expect("file")
        .expect("first release");
    provider
        .release(&file, span)
        .expect("file")
        .expect("second release");

    let double = provider
        .release(&file, span)
        .expect("file")
        .expect_err("third release must fail");
    assert_eq!(double.code, DiagId::DOUBLE_RELEASE.code());

    let stale = provider
        .retain(&file, span)
        .expect("file")
        .expect_err("retain after release must fail");
    assert_eq!(stale.code, DiagId::USE_AFTER_RELEASE.code());
}

#[test]
fn policy_denial_and_invalid_open_mode_return_bn_error_values() {
    let temp = TempDir::new("denied");
    let target = temp.path().join("blocked.txt");
    let host = HostEnv::sandbox(vec![]);
    let mut core = TestCore::new(host);
    let mut provider = FsProvider;
    let span = Span::unknown();

    let exists = provider
        .call(
            &mut core,
            "Exists",
            vec![s(target.display().to_string())],
            span,
        )
        .expect("policy denial returns Error value");
    assert!(matches!(exists, Value::Error { .. }), "got {exists:?}");

    let opened = provider
        .call(
            &mut core,
            "Open",
            vec![s(target.display().to_string()), i(0)],
            span,
        )
        .expect("denied Open returns Error value");
    assert!(matches!(opened, Value::Error { .. }), "got {opened:?}");

    let created = provider
        .call(
            &mut core,
            "CreateDirectory",
            vec![s(temp.path().join("dir").display().to_string())],
            span,
        )
        .expect("denied CreateDirectory returns Error value");
    assert!(matches!(created, Value::Error { .. }), "got {created:?}");

    let allowed_host = HostEnv::system(vec![])
        .with_filesystem_roots(
            vec![temp.path().to_path_buf()],
            vec![temp.path().to_path_buf()],
        )
        .expect("rooted host");
    let mut allowed_core = TestCore::new(allowed_host);
    let bad_mode = provider
        .call(
            &mut allowed_core,
            "Open",
            vec![s(target.display().to_string()), i(99)],
            span,
        )
        .expect("bad open mode returns Error value");
    assert!(matches!(bad_mode, Value::Error { .. }), "got {bad_mode:?}");
}

#[test]
fn open_new_write_read_text_and_binary_roundtrip_with_bounds_checks() {
    let temp = TempDir::new("io");
    let text_file = temp.path().join("notes.txt");
    let bin_file = temp.path().join("data.bin");
    let host = HostEnv::system(vec![])
        .with_filesystem_roots(
            vec![temp.path().to_path_buf()],
            vec![temp.path().to_path_buf()],
        )
        .expect("rooted host");
    let mut core = TestCore::new(host);
    let mut provider = FsProvider;
    let span = Span::unknown();

    let handle = provider
        .call(
            &mut core,
            "OpenNew",
            vec![s(text_file.display().to_string())],
            span,
        )
        .expect("OpenNew");
    assert!(matches!(handle, Value::File(_)), "got {handle:?}");
    let wrote = provider
        .call(
            &mut core,
            "File.Write",
            vec![handle.clone(), s("line1\n")],
            span,
        )
        .expect("Write");
    assert!(matches!(wrote, Value::Null));
    let wrote_line = provider
        .call(
            &mut core,
            "File.WriteLine",
            vec![handle.clone(), s("line2")],
            span,
        )
        .expect("WriteLine");
    assert!(matches!(wrote_line, Value::Null));
    provider
        .call(&mut core, "File.Close", vec![handle.clone()], span)
        .expect("Close");
    provider
        .release(&handle, span)
        .expect("file")
        .expect("release");

    let reader = provider
        .call(
            &mut core,
            "Open",
            vec![s(text_file.display().to_string()), i(0)],
            span,
        )
        .expect("Open read");
    assert_str(
        &provider
            .call(&mut core, "File.ReadLine", vec![reader.clone()], span)
            .expect("line1"),
        "line1",
    );
    assert_str(
        &provider
            .call(&mut core, "File.ReadLine", vec![reader.clone()], span)
            .expect("line2"),
        "line2",
    );
    assert!(matches!(
        provider
            .call(&mut core, "File.ReadLine", vec![reader.clone()], span)
            .expect("eof"),
        Value::EndOfFile
    ));
    provider
        .release(&reader, span)
        .expect("file")
        .expect("release");

    let reader2 = provider
        .call(
            &mut core,
            "Open",
            vec![s(text_file.display().to_string()), i(0)],
            span,
        )
        .expect("Open read 2");
    let all = provider
        .call(&mut core, "File.ReadAll", vec![reader2.clone()], span)
        .expect("ReadAll");
    assert_str(&all, "line1\nline2\n");
    provider
        .release(&reader2, span)
        .expect("file")
        .expect("release");

    verify_binary_roundtrip(&mut provider, &mut core, &bin_file, span);
}

fn verify_binary_roundtrip(
    provider: &mut FsProvider,
    core: &mut TestCore,
    bin_file: &Path,
    span: Span,
) {
    let bw = provider
        .call(
            core,
            "OpenNew",
            vec![s(bin_file.display().to_string())],
            span,
        )
        .expect("OpenNew bin");
    let src_handle = core.alloc_bytes(0, &[10, 20, 30, 40]);
    let src_ptr = Value::Pointer {
        handle: src_handle,
        element: 0,
    };
    let oob = provider
        .call(
            core,
            "File.WriteBytes",
            vec![bw.clone(), src_ptr.clone(), i(5)],
            span,
        )
        .expect_err("count > len must fail");
    assert_eq!(oob.code, DiagId::INDEX_OUT_OF_BOUNDS.code());
    let neg = provider
        .call(
            core,
            "File.WriteBytes",
            vec![bw.clone(), src_ptr.clone(), i(-1)],
            span,
        )
        .expect_err("negative count must fail");
    assert_eq!(neg.code, DiagId::INDEX_OUT_OF_BOUNDS.code());

    assert!(matches!(
        provider
            .call(
                core,
                "File.WriteBytes",
                vec![bw.clone(), src_ptr, i(3)],
                span,
            )
            .expect("WriteBytes"),
        Value::Null
    ));
    provider
        .call(core, "File.Close", vec![bw.clone()], span)
        .expect("Close bin");
    provider.release(&bw, span).expect("file").expect("release");

    let br = provider
        .call(
            core,
            "Open",
            vec![s(bin_file.display().to_string()), i(0)],
            span,
        )
        .expect("Open bin");
    let dst_handle = core.alloc_bytes(1, &[0, 0, 0, 0]);
    let dst_ptr = Value::Pointer {
        handle: dst_handle,
        element: 0,
    };
    let count = provider
        .call(
            core,
            "File.ReadBytes",
            vec![br.clone(), dst_ptr.clone()],
            span,
        )
        .expect("ReadBytes");
    assert!(
        matches!(count, Value::Integer(3, IntegerType::Int32)),
        "got {count:?}"
    );
    assert!(matches!(
        core.memory().get(dst_handle, 0, span).expect("b0"),
        Value::Integer(10, IntegerType::Byte)
    ));
    assert!(matches!(
        core.memory().get(dst_handle, 2, span).expect("b2"),
        Value::Integer(30, IntegerType::Byte)
    ));
    assert!(matches!(
        provider
            .call(core, "File.ReadBytes", vec![br.clone(), dst_ptr], span)
            .expect("ReadBytes EOF"),
        Value::EndOfFile
    ));
    provider.release(&br, span).expect("file").expect("release");
}

#[test]
fn directory_copy_move_delete_and_error_diagnostics() {
    let temp = TempDir::new("dirs");
    let sub = temp.path().join("sub");
    let f1 = sub.join("a.txt");
    let f2 = sub.join("b.txt");
    let f3 = sub.join("c.txt");
    let host = HostEnv::system(vec![])
        .with_filesystem_roots(
            vec![temp.path().to_path_buf()],
            vec![temp.path().to_path_buf()],
        )
        .expect("rooted host");
    let mut core = TestCore::new(host);
    let mut provider = FsProvider;
    let span = Span::unknown();

    assert!(matches!(
        provider
            .call(
                &mut core,
                "CreateDirectory",
                vec![s(sub.display().to_string())],
                span
            )
            .expect("CreateDirectory"),
        Value::Null
    ));
    assert!(matches!(
        provider
            .call(
                &mut core,
                "IsDirectory",
                vec![s(sub.display().to_string())],
                span
            )
            .expect("IsDirectory"),
        Value::Boolean(true)
    ));

    let created = provider
        .call(
            &mut core,
            "OpenNew",
            vec![s(f1.display().to_string())],
            span,
        )
        .expect("OpenNew");
    provider
        .call(
            &mut core,
            "File.Write",
            vec![created.clone(), s("copy me")],
            span,
        )
        .expect("Write");
    provider
        .call(&mut core, "File.Close", vec![created.clone()], span)
        .expect("Close");
    provider
        .release(&created, span)
        .expect("file")
        .expect("release");

    assert_fs_copy_move_delete(&mut provider, &mut core, &sub, &f1, &f2, &f3, span);
    assert_fs_error_diagnostics(&mut provider, &mut core, span);
}

fn assert_fs_copy_move_delete(
    provider: &mut FsProvider,
    core: &mut TestCore,
    sub: &std::path::Path,
    f1: &std::path::Path,
    f2: &std::path::Path,
    f3: &std::path::Path,
    span: Span,
) {
    assert!(matches!(
        provider
            .call(
                core,
                "Copy",
                vec![s(f1.display().to_string()), s(f2.display().to_string())],
                span,
            )
            .expect("Copy"),
        Value::Null
    ));
    assert!(matches!(
        provider
            .call(
                core,
                "Move",
                vec![s(f2.display().to_string()), s(f3.display().to_string())],
                span,
            )
            .expect("Move"),
        Value::Null
    ));
    assert!(matches!(
        provider
            .call(core, "Exists", vec![s(f3.display().to_string())], span)
            .expect("Exists"),
        Value::Boolean(true)
    ));

    provider
        .call(core, "DeleteFile", vec![s(f1.display().to_string())], span)
        .expect("DeleteFile f1");
    provider
        .call(core, "DeleteFile", vec![s(f3.display().to_string())], span)
        .expect("DeleteFile f3");
    provider
        .call(
            core,
            "RemoveDirectory",
            vec![s(sub.display().to_string())],
            span,
        )
        .expect("RemoveDirectory");
}

fn assert_fs_error_diagnostics(provider: &mut FsProvider, core: &mut TestCore, span: Span) {
    let unknown_host = provider
        .call(core, "NoSuchOp", vec![], span)
        .expect_err("unknown host member");
    assert_eq!(
        unknown_host.code,
        DiagId::HOST_CAPABILITY_UNAVAILABLE.code()
    );

    let bad_path = provider
        .call(core, "Exists", vec![i(42)], span)
        .expect_err("non-STRING path");
    assert_eq!(bad_path.code, DiagId::TYPE_MISMATCH.code());

    let bad_receiver = provider
        .call(core, "File.Close", vec![Value::Null], span)
        .expect_err("non-File receiver");
    assert_eq!(bad_receiver.code, DiagId::TYPE_MISMATCH.code());

    let handle = provider
        .allocate("File", span)
        .expect("file")
        .expect("handle");
    let bad_method = provider
        .call(core, "File.Nope", vec![handle.clone()], span)
        .expect_err("unknown File method");
    assert_eq!(bad_method.code, DiagId::NAME_NOT_FOUND.code());
    provider
        .release(&handle, span)
        .expect("file")
        .expect("release");
}
