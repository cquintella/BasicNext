use std::io::Write;

use bn_diag::DiagId;
use bn_interp::HostEnv;
use bn_interp::provider::{CoreContext, Provider};
use bn_ir::{Module, ValidatedModule};
use bn_runtime::{Handle, Heap};
use bn_source::Span;
use bn_types::IntegerType;
use bn_value::{Value, shared_string};

use super::NetProvider;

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

    fn alloc_bytes(&mut self, slot: u32, len: usize) -> Handle {
        let handle = Handle {
            slot,
            generation: 1,
        };
        self.memory
            .insert(
                handle,
                len,
                Value::Integer(0, IntegerType::Byte),
                Span::unknown(),
            )
            .expect("insert buffer");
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
        unreachable!("NetProvider does not invoke BN functions")
    }

    fn library_call(
        &mut self,
        _library: &'static str,
        _member: &str,
        _arguments: Vec<Value>,
        _span: Span,
    ) -> Result<Value, bn_diag::Diagnostic> {
        unreachable!("NetProvider does not invoke other libraries")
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
        unreachable!("NetProvider does not allocate core objects")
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

#[test]
fn address_endpoint_and_cidr_operations_validate_inputs_and_bounds() {
    let mut core = TestCore::new(HostEnv::system(vec![]));
    let mut provider = NetProvider::default();
    let span = Span::unknown();

    let loopback = provider
        .call(&mut core, "Address.Parse", vec![s("127.0.0.1")], span)
        .expect("parse loopback");
    assert!(matches!(
        provider
            .call(&mut core, "Address.IsIPv4", vec![loopback.clone()], span)
            .expect("IsIPv4"),
        Value::Boolean(true)
    ));
    assert!(matches!(
        provider
            .call(&mut core, "Address.IsIPv6", vec![loopback.clone()], span)
            .expect("IsIPv6"),
        Value::Boolean(false)
    ));
    assert!(matches!(
        provider
            .call(
                &mut core,
                "Address.IsLoopback",
                vec![loopback.clone()],
                span
            )
            .expect("IsLoopback"),
        Value::Boolean(true)
    ));
    assert!(matches!(
        provider
            .call(&mut core, "Address.ToString", vec![loopback.clone()], span)
            .expect("ToString"),
        Value::String(ref text) if text.as_ref() == "127.0.0.1"
    ));

    let bad_addr = provider
        .call(&mut core, "Address.Parse", vec![s("999.0.0.1")], span)
        .expect("invalid address returns Error");
    assert!(matches!(bad_addr, Value::Error { .. }));

    // Endpoint port bounds: 0..=65535 accepted, negative and >65535 rejected with INVALID_INPUT.
    let ep = provider
        .call(
            &mut core,
            "Endpoint.Create",
            vec![loopback.clone(), i(8080)],
            span,
        )
        .expect("create endpoint");
    assert!(matches!(
        provider
            .call(&mut core, "Endpoint.Port", vec![ep], span)
            .expect("port"),
        Value::Integer(8080, IntegerType::UInt16)
    ));
    let bad_port = provider
        .call(
            &mut core,
            "Endpoint.Create",
            vec![loopback.clone(), i(70_000)],
            span,
        )
        .expect_err("port > 65535 must fail");
    assert_eq!(bad_port.code, DiagId::INVALID_INPUT.code());
    let neg_port = provider
        .call(
            &mut core,
            "Endpoint.Create",
            vec![loopback.clone(), i(-1)],
            span,
        )
        .expect_err("negative port must fail");
    assert_eq!(neg_port.code, DiagId::INVALID_INPUT.code());

    // CIDR parsing and membership checks.
    let cidr = provider
        .call(&mut core, "CIDR.Parse", vec![s("127.0.0.0/8")], span)
        .expect("parse CIDR");
    assert!(matches!(
        provider
            .call(&mut core, "CIDR.Contains", vec![cidr, loopback], span)
            .expect("contains"),
        Value::Boolean(true)
    ));
    let bad_cidr = provider
        .call(&mut core, "CIDR.Parse", vec![s("127.0.0.0/99")], span)
        .expect("invalid CIDR returns Error");
    assert!(matches!(bad_cidr, Value::Error { .. }));
}

#[test]
fn socket_buffer_bounds_stale_handles_and_unknown_members_fail_closed() {
    let mut core = TestCore::new(HostEnv::system(vec![]));
    let mut provider = NetProvider::default();
    let span = Span::unknown();

    let loopback = provider
        .call(&mut core, "Address.Parse", vec![s("127.0.0.1")], span)
        .expect("parse loopback");
    let ep = provider
        .call(&mut core, "Endpoint.Create", vec![loopback, i(9000)], span)
        .expect("endpoint");
    let buf_handle = core.alloc_bytes(0, 4);
    let buf_ptr = Value::Pointer {
        handle: buf_handle,
        element: 0,
    };

    // UDPSocket.SendTo past buffer length or negative count triggers LIMIT diagnostic.
    let over = provider
        .call(
            &mut core,
            "UDPSocket.SendTo",
            vec![Value::UdpSocket(999), ep.clone(), buf_ptr.clone(), i(8)],
            span,
        )
        .expect_err("count > capacity must fail");
    assert_eq!(over.code, DiagId::LIMIT.code());
    let neg = provider
        .call(
            &mut core,
            "UDPSocket.SendTo",
            vec![Value::UdpSocket(999), ep.clone(), buf_ptr.clone(), i(-1)],
            span,
        )
        .expect_err("negative count must fail");
    assert_eq!(neg.code, DiagId::LIMIT.code());

    // Valid buffer bounds with stale socket id returns BN Error (never panics).
    let stale_send = provider
        .call(
            &mut core,
            "UDPSocket.SendTo",
            vec![Value::UdpSocket(999), ep, buf_ptr, i(2)],
            span,
        )
        .expect("stale socket returns Error");
    assert!(matches!(stale_send, Value::Error { .. }));

    // Stale TCPListener.Accept returns BN Error; Close on unknown handle is idempotent Null.
    let stale_accept = provider
        .call(
            &mut core,
            "TCPListener.Accept",
            vec![Value::TcpListener(999), i(10)],
            span,
        )
        .expect("stale listener returns Error");
    assert!(matches!(stale_accept, Value::Error { .. }));
    assert!(matches!(
        provider
            .call(
                &mut core,
                "TCPListener.Close",
                vec![Value::TcpListener(999)],
                span
            )
            .expect("close unknown listener"),
        Value::Null
    ));

    // Type mismatches and unknown member diagnostics.
    let bad_receiver = provider
        .call(&mut core, "TCPListener.Close", vec![Value::Null], span)
        .expect_err("non-listener receiver");
    assert_eq!(bad_receiver.code, DiagId::TYPE_MISMATCH.code());

    let unknown = provider
        .call(&mut core, "NoSuchOp", vec![], span)
        .expect_err("unknown member");
    assert_eq!(unknown.code, DiagId::HOST_CAPABILITY_UNAVAILABLE.code());
}

/// `INVALID_VALUE` in `CIDR.Contains` is an internal invariant: a `CIDR` value
/// is made only by `CIDR.Parse`, which validates its text, so a program never
/// hands the provider a network it cannot read. The guard is proved here, in
/// the phase that emits it, with a record no program can build.
#[test]
fn a_cidr_record_with_an_unreadable_network_is_an_invalid_value() {
    let mut core = TestCore::new(HostEnv::system(vec![]));
    let mut provider = NetProvider::default();
    let position = bn_source::Position {
        source_id: bn_source::SourceId::UNKNOWN,
        revision: bn_source::Revision::UNKNOWN,
        offset: 0,
        line: 4,
        column: 11,
    };
    let span = Span::new(position, position);
    let address = provider
        .call(&mut core, "Address.Parse", vec![s("10.0.0.1")], span)
        .expect("parse address");
    let unreadable = Value::Record {
        record: bn_value::RecordValue::new("HOST.Net.CIDR", vec![s("not-a-network"), i(8)]),
    };
    let error = provider
        .call(&mut core, "CIDR.Contains", vec![unreadable, address], span)
        .expect_err("a network that is not an address");
    assert_eq!(error.code, DiagId::INVALID_VALUE.code());
    assert_eq!(error.span, span);
    let spec = error.structured.as_ref().expect("structured diagnostic");
    assert_eq!(spec.id, DiagId::INVALID_VALUE);
    assert_eq!(spec.id.fluent_id(), "INVALID_VALUE");
    let rendered = bn_diag::Catalog::selected(None)
        .expect("load default catalog")
        .render(spec)
        .expect("catalog renders diagnostic spec");
    assert_eq!(rendered.code, "INVALID_VALUE");
}
