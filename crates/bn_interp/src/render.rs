// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use super::Value;

/// The text `PRINT` shows for `value`.
///
/// # Panics
///
/// In a debug build, when a dispatch queue id is 0, which no queue ever has.
pub fn render(value: &Value) -> String {
    match value {
        Value::Integer(value, _) => bn_types::text::integer(*value),
        Value::Float(value, ty) => bn_types::text::float(*value, *ty),
        Value::Boolean(value) => bn_types::text::boolean(*value).into(),
        Value::String(value) => value.to_string(),
        Value::Null => "NULL".into(),
        Value::NotAvailable => "NA".into(),
        Value::EndOfFile => "EOF".into(),
        Value::Vector(values) => format!(
            "[{}]",
            values.iter().map(render).collect::<Vec<_>>().join(", ")
        ),
        Value::Function(name) | Value::Type(name) | Value::TimeZone(name) => name.to_string(),
        Value::HostConsole => "HOST.Console".into(),
        Value::HostArgs => "HOST.Args".into(),
        Value::TcpStream(_) => "HOST.Net.TCPStream".into(),
        Value::TcpListener(_) => "HOST.Net.TCPListener".into(),
        Value::UdpSocket(_) => "HOST.Net.UDPSocket".into(),
        Value::LogFields(_) => "BNLog.Fields".into(),
        Value::LogEntry(_) => "BNLog.Entry".into(),
        Value::LogLogger(_) => "BNLog.Logger".into(),
        Value::Json(_) => "BNJson.Json".into(),
        Value::CryptoBytes(_) => "BNCrypto.Bytes".into(),
        Value::CryptoKey(_) => bn_catalog::text("modules", "type.crypto_key").into(),
        Value::CryptoSecret(_) | Value::CryptoSecretKey(_) => "***".into(),
        Value::CompressBytes(_) => bn_catalog::text("modules", "type.compress_bytes").into(),
        Value::CompressZip(_) => bn_catalog::text("modules", "type.compress_zip_archive").into(),
        Value::DispatchQueue(id) => {
            #[cfg(debug_assertions)]
            #[expect(
                clippy::manual_assert,
                reason = "the queue-id check panics with its message: as an assert message the text-literal gate would count it"
            )]
            if *id == 0 {
                panic!("a dispatch queue id is never 0");
            }
            #[cfg(not(debug_assertions))]
            let _ = id;
            "BNDispatch.Queue".into()
        }
        Value::DispatchTicket(id) => format!("BNDispatch.Ticket#{id}"),
        Value::DispatchGroup(id) => format!("BNDispatch.Group#{id}"),
        Value::DispatchBarrier(id) => format!("BNDispatch.Barrier#{id}"),
        Value::DispatchSemaphore(id) => format!("BNDispatch.Semaphore#{id}"),
        Value::DispatchMutex(id) => format!("BNDispatch.Mutex#{id}"),
        Value::Handle { type_name } => type_name.to_string(),
        Value::Record { record } => record.type_name().to_string(),
        Value::Object { class, .. } => {
            let short = class.rsplit('.').next().unwrap_or(class.as_ref());
            if matches!(short, "Secret" | "SecretKey" | "PrivateKey") {
                "***".into()
            } else {
                short.to_string()
            }
        }
        // As an object of its class: the short class name.
        Value::LibraryHandle { kind, .. } => kind.to_string(),
        Value::Pointer { .. } => "POINTER".into(),
        Value::File(_) => "FS.File".into(),
        Value::DataFrame(_) => "DataFrame".into(),
        Value::Date(days) => crate::temporal::format_date(*days),
        Value::Time(millis) => crate::temporal::format_time(*millis),
        Value::Error {
            code,
            message,
            detail,
        } => bn_types::text::error(
            i64::from(*code),
            &bn_value::error_detail_field(detail.as_deref(), false),
            message,
            &bn_value::error_detail_field(detail.as_deref(), true),
        ),
    }
}
