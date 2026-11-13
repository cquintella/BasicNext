// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

#![allow(unsafe_code)]
#![allow(clippy::missing_errors_doc)]
#![allow(clippy::must_use_candidate)]
#![allow(clippy::too_many_arguments)]

//! C ABI for `BNWeb` compiled code (`bnc`).
//!
//! Provides `bn_web_*` symbols linked when native executables use `BNWeb`.
//! Handles are thread/task isolated through `bn_core_copy`. Error reports
//! are recorded for `bn_rt_error_take` via `bn_rt_error_set_report`.
//!
//! # Safety contract
//!
//! The exports are called from emitted code, never from Rust. Each takes as
//! a precondition of its C ABI that a string argument is a STRING payload or
//! null (checked by `string_text`, never guessed), and that a non-null
//! out-parameter points at a writable slot of its type, which `bnc` reserves
//! at function entry and initialises before the call. A failed call leaves
//! the slot as the caller set it.

use std::collections::HashMap;
use std::ffi::{c_char, c_void};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};

use crate::web_error::WebFailure;
use crate::web_state::CookieOptions;

// SAFETY: the foreign signature matches the C or system function this module calls.
unsafe extern "C" {
    fn bn_rt_error_set_report(
        code: i32,
        operation: *const c_char,
        message: *const c_char,
        cause: *const c_char,
    );
    fn bn_abi_program_context() -> *const c_void;
    fn bn_rt_log_client_access(
        ctx: *const c_void,
        handle: u64,
        method: *const c_char,
        url: *const c_char,
        status: i64,
        bytes: i64,
        duration_ms: i64,
        headers: *const c_char,
    ) -> i32;
}

// ---- Native String Marshalling -------------------------------------------

// One STRING layout for the whole runtime: `bn_rt::string` owns the header,
// the reader's checks and the allocator; this module does not copy them.

pub(crate) use bn_rt::string::c_string_from_bytes;

/// A STRING payload as owned text. Null, any other pointer and invalid UTF-8
/// are `None`: the reader never guesses a C string.
pub(crate) fn string_text(ptr: *const c_char) -> Option<String> {
    bn_rt::string::string_text(ptr)
}

pub(crate) fn c_string(text: &str) -> *mut c_char {
    c_string_from_bytes(text.as_bytes())
}

/// Writes the value of a `STRING OR Error` export through its out-parameter
/// and returns the success status. A failure returns its status and leaves
/// the slot as the caller set it; a null slot allocates nothing.
pub(crate) fn write_string(out: *mut *mut c_char, text: &str) -> i32 {
    if !out.is_null() {
        // SAFETY: checked non-null; the C ABI precondition of every export is that a non-null out-parameter points at a writable slot of its type.
        unsafe { *out = c_string(text) };
    }
    BN_WEB_OK
}

// ---- Error Recording -----------------------------------------------------

pub(crate) const BN_WEB_OK: i32 = 0;
pub(crate) const BN_WEB_FAILED: i32 = 1;
/// A boolean crosses the C ABI as `i32`: this value is false, any other is true.
pub(crate) const BN_FALSE: i32 = 0;

pub(crate) fn record_failure(operation: &str, failure: &WebFailure) -> i32 {
    let mut parts = operation.rsplit('.');
    let method = parts.next().unwrap_or_default();
    let class = parts.next().unwrap_or_default();
    let op_name = if class.is_empty() || class == "BNWeb" {
        format!("BNWeb.{method}\0")
    } else {
        format!("BNWeb.{class}.{method}\0")
    };
    let msg = format!("{}\0", failure.message());
    let cause = format!("{}\0", failure.cause());
    // SAFETY: the three strings were just built with a trailing NUL and live for this call.
    unsafe {
        bn_rt_error_set_report(
            failure.code(),
            op_name.as_ptr().cast(),
            msg.as_ptr().cast(),
            cause.as_ptr().cast(),
        );
    }
    BN_WEB_FAILED
}

// ---- State Table ---------------------------------------------------------

pub(crate) struct ServerEntry {
    pub(crate) state: Arc<Mutex<crate::web::ServerState>>,
    pub(crate) filters: Vec<extern "C" fn(u64, u64)>,
    pub(crate) routes: Vec<(String, String, extern "C" fn(u64, u64))>,
}

#[derive(Default)]
#[allow(dead_code)]
pub(crate) struct WebTable {
    pub(crate) servers: crate::counted::Counted<ServerEntry>,
    pub(crate) server_options: crate::counted::Counted<crate::web::ServerOptions>,
    pub(crate) tls_configs: crate::counted::Counted<Arc<rustls::ServerConfig>>,
    pub(crate) cookie_jars: crate::counted::Counted<crate::web_state::CookieJar>,
    pub(crate) session_stores: crate::counted::Counted<crate::web_state::SessionStore>,
    pub(crate) scrapers: crate::counted::Counted<crate::web_state::Scraper>,
    pub(crate) acls: crate::counted::Counted<crate::web_state::Acl>,
    pub(crate) egress_policies: crate::counted::Counted<crate::web::EgressPolicy>,
    pub(crate) responses: crate::counted::Counted<crate::web::Response>,
    pub(crate) requests: crate::counted::Counted<crate::web::Request>,
    pub(crate) values: HashMap<u64, Vec<String>>,
    pub(crate) request_sessions: HashMap<u64, crate::web::sessions::RequestSession>,
    /// Logger handle for each client; `0` means the client does not log.
    pub(crate) clients: crate::counted::Counted<u64>,
    pub(crate) client_replies: crate::counted::Counted<crate::web::ClientReply>,
    pub(crate) headers: crate::counted::Counted<crate::web::Headers>,
    pub(crate) queries: crate::counted::Counted<crate::web::Query>,
    pub(crate) fields: crate::counted::Counted<crate::web::Fields>,
    pub(crate) forms: crate::counted::Counted<crate::web::Form>,
    pub(crate) next_id: u64,
}

macro_rules! counted_abi {
    ($table:ident, $retain_fn:ident, $release_fn:ident) => {
        #[unsafe(no_mangle)]
        pub extern "C" fn $retain_fn(handle: u64) -> i32 {
            if handle == 0 {
                return BN_WEB_OK;
            }
            let wrapper = table();
            let mut guard = wrapper.lock_table();
            if guard.$table.retain(handle) {
                BN_WEB_OK
            } else {
                BN_WEB_FAILED
            }
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn $release_fn(handle: u64) -> i32 {
            if handle == 0 {
                return BN_WEB_OK;
            }
            let wrapper = table();
            let mut guard = wrapper.lock_table();
            match guard.$table.release(handle) {
                crate::counted::Release::Unknown => BN_WEB_FAILED,
                _ => BN_WEB_OK,
            }
        }
    };
}

/// Every counted handle class: its table and the retain and release hooks
/// the descriptor names in its `handle` record. One list gives the C ABI
/// exports `bnc` calls and [`COUNTED_HOOKS`], which `bni` looks up by the
/// same symbols, so both backends count through the same functions.
macro_rules! counted_abis {
    ($(($table:ident, $retain_fn:ident, $release_fn:ident)),+ $(,)?) => {
        $(counted_abi!($table, $retain_fn, $release_fn);)+

        /// The counted-handle hooks by descriptor symbol.
        pub(crate) const COUNTED_HOOKS: &[(&str, extern "C" fn(u64) -> i32)] = &[
            $(
                (stringify!($retain_fn), $retain_fn),
                (stringify!($release_fn), $release_fn),
            )+
        ];
    };
}

counted_abis!(
    (servers, bn_rt_web_server_retain, bn_rt_web_server_release),
    (
        server_options,
        bn_rt_web_server_options_retain,
        bn_rt_web_server_options_release
    ),
    (
        tls_configs,
        bn_rt_web_tls_config_retain,
        bn_rt_web_tls_config_release
    ),
    (
        cookie_jars,
        bn_rt_web_cookie_jar_retain,
        bn_rt_web_cookie_jar_release
    ),
    (
        session_stores,
        bn_rt_web_session_store_retain,
        bn_rt_web_session_store_release
    ),
    (
        scrapers,
        bn_rt_web_scraper_retain,
        bn_rt_web_scraper_release
    ),
    (acls, bn_rt_web_acl_retain, bn_rt_web_acl_release),
    (
        egress_policies,
        bn_rt_web_egress_policy_retain,
        bn_rt_web_egress_policy_release
    ),
    (
        responses,
        bn_rt_web_response_retain,
        bn_rt_web_response_release
    ),
    (
        requests,
        bn_rt_web_request_retain,
        bn_rt_web_request_release
    ),
    (clients, bn_rt_web_client_retain, bn_rt_web_client_release),
    (
        client_replies,
        bn_rt_web_client_reply_retain,
        bn_rt_web_client_reply_release
    ),
    (headers, bn_rt_web_headers_retain, bn_rt_web_headers_release),
    (queries, bn_rt_web_query_retain, bn_rt_web_query_release),
    (fields, bn_rt_web_fields_retain, bn_rt_web_fields_release),
    (forms, bn_rt_web_form_retain, bn_rt_web_form_release),
);

/// Runs the counted-handle hook named `symbol` in a descriptor `handle`
/// record on `handle`: the same function `bnc` calls. `None` = no such hook;
/// `Some(false)` = the table does not hold `handle`.
#[must_use]
pub fn counted_handle_hook(symbol: &str, handle: u64) -> Option<bool> {
    COUNTED_HOOKS
        .iter()
        .find(|(name, _)| *name == symbol)
        .map(|(_, hook)| hook(handle) == BN_WEB_OK)
}

pub(crate) struct WebTableWrapper(pub(crate) Mutex<WebTable>);

impl Default for WebTableWrapper {
    fn default() -> Self {
        Self(Mutex::new(WebTable {
            next_id: 1,
            ..Default::default()
        }))
    }
}

impl WebTableWrapper {
    pub(crate) fn lock_table(&self) -> std::sync::MutexGuard<'_, WebTable> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

pub(crate) fn table() -> Arc<WebTableWrapper> {
    bn_core_copy::table::<WebTableWrapper>()
}

pub(crate) fn alloc_handle() -> u64 {
    let wrapper = table();
    let mut guard = wrapper.lock_table();
    guard.next_id = guard.next_id.wrapping_add(1).max(1);
    guard.next_id
}

// ---- Response C ABI ------------------------------------------------------

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_response_create() -> u64 {
    let handle = alloc_handle();
    let wrapper = table();
    let mut guard = wrapper.lock_table();
    guard
        .responses
        .insert(handle, crate::web::Response::default());
    handle
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_response_set_status(handle: u64, status: i64) -> i32 {
    let Ok(u16_status) = u16::try_from(status) else {
        return record_failure(
            "Response.SetStatus",
            &WebFailure::InvalidArgument("status code out of range".into()),
        );
    };
    let wrapper = table();
    let mut guard = wrapper.lock_table();
    let Some(response) = guard.responses.get_mut(&handle) else {
        return record_failure(
            "Response.SetStatus",
            &WebFailure::Closed("response handle closed".into()),
        );
    };
    if response.is_committed() {
        return record_failure("Response.SetStatus", &WebFailure::ResponseCommittedOrClosed);
    }
    match response.set_status(u16_status) {
        Ok(()) => BN_WEB_OK,
        Err(err) => record_failure("Response.SetStatus", &err),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_response_status(handle: u64) -> i64 {
    let wrapper = table();
    let guard = wrapper.lock_table();
    guard
        .responses
        .get(&handle)
        .map_or(200, |r| r.status.into())
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_response_set_header(
    handle: u64,
    name: *const c_char,
    value: *const c_char,
) -> i32 {
    let (Some(name_str), Some(val_str)) = (string_text(name), string_text(value)) else {
        return record_failure(
            "Response.SetHeader",
            &WebFailure::InvalidArgument("invalid string".into()),
        );
    };
    let wrapper = table();
    let mut guard = wrapper.lock_table();
    let Some(response) = guard.responses.get_mut(&handle) else {
        return record_failure(
            "Response.SetHeader",
            &WebFailure::Closed("response handle closed".into()),
        );
    };
    if response.is_committed() {
        return record_failure("Response.SetHeader", &WebFailure::ResponseCommittedOrClosed);
    }
    match response.set_header(&name_str, &val_str) {
        Ok(()) => BN_WEB_OK,
        Err(err) => record_failure("Response.SetHeader", &err),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_response_header(
    handle: u64,
    name: *const c_char,
    out: *mut *mut c_char,
) -> i32 {
    let Some(name_str) = string_text(name) else {
        return record_failure(
            "Response.Header",
            &WebFailure::InvalidArgument("invalid header name".into()),
        );
    };
    let wrapper = table();
    let guard = wrapper.lock_table();
    let Some(response) = guard.responses.get(&handle) else {
        return record_failure(
            "Response.Header",
            &WebFailure::Closed("response closed".into()),
        );
    };
    if let Some(val) = response.header(&name_str) {
        write_string(out, val)
    } else {
        record_failure(
            "Response.Header",
            &WebFailure::HeaderNotFound("response header is not present".into()),
        )
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_response_set_cookie(
    handle: u64,
    name: *const c_char,
    val: *const c_char,
    domain: *const c_char,
    path: *const c_char,
    max_age_ms: i64,
) -> i32 {
    set_response_cookie(
        handle,
        "Response.SetCookie",
        name,
        val,
        domain,
        path,
        max_age_ms,
        Ok(CookieOptions::default()),
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_response_set_cookie_with_policy(
    handle: u64,
    name: *const c_char,
    val: *const c_char,
    domain: *const c_char,
    path: *const c_char,
    max_age_ms: i64,
    secure: i32,
    http_only: i32,
    same_site: *const c_char,
) -> i32 {
    set_response_cookie(
        handle,
        "Response.SetCookieWithPolicy",
        name,
        val,
        domain,
        path,
        max_age_ms,
        cookie_policy(secure, http_only, same_site),
    )
}

/// The policy a `WithPolicy` export names; a null `same_site` is `Lax`.
fn cookie_policy(
    secure: i32,
    http_only: i32,
    same_site: *const c_char,
) -> Result<CookieOptions, WebFailure> {
    let same_site_str = string_text(same_site).unwrap_or_else(|| "Lax".to_string());
    CookieOptions::from_policy(secure != BN_FALSE, http_only != BN_FALSE, &same_site_str)
}

/// `Response.SetCookie` with the default policy or the one its arguments name.
fn set_response_cookie(
    handle: u64,
    operation: &str,
    name: *const c_char,
    val: *const c_char,
    domain: *const c_char,
    path: *const c_char,
    max_age_ms: i64,
    policy: Result<CookieOptions, WebFailure>,
) -> i32 {
    let (Some(name_str), Some(val_str)) = (string_text(name), string_text(val)) else {
        return record_failure(
            operation,
            &WebFailure::InvalidArgument("invalid cookie name or value".into()),
        );
    };
    let domain_str = string_text(domain).unwrap_or_default();
    let path_str = string_text(path).unwrap_or_default();
    let options = match policy {
        Ok(opt) => opt,
        Err(err) => {
            return record_failure(operation, &err);
        }
    };
    let max_age = match crate::web_state::cookie_max_age(max_age_ms.into()) {
        Ok(age) => (!age.is_zero()).then_some(age),
        Err(err) => return record_failure(operation, &err),
    };
    let domain_opt = (!domain_str.is_empty()).then_some(domain_str.as_str());

    let wrapper = table();
    let mut guard = wrapper.lock_table();
    let Some(response) = guard.responses.get_mut(&handle) else {
        return record_failure(operation, &WebFailure::Closed("response closed".into()));
    };
    if response.is_committed() {
        return record_failure(operation, &WebFailure::ResponseCommittedOrClosed);
    }
    match response.set_cookie(&name_str, &val_str, domain_opt, &path_str, max_age, options) {
        Ok(()) => BN_WEB_OK,
        Err(err) => record_failure(operation, &err),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_response_clear_cookie(
    handle: u64,
    name: *const c_char,
    domain: *const c_char,
    path: *const c_char,
) -> i32 {
    let Some(name_str) = string_text(name) else {
        return record_failure(
            "Response.ClearCookie",
            &WebFailure::InvalidArgument("invalid cookie name".into()),
        );
    };
    let domain_str = string_text(domain).unwrap_or_default();
    let path_str = string_text(path).unwrap_or_default();
    let domain_opt = (!domain_str.is_empty()).then_some(domain_str.as_str());

    let wrapper = table();
    let mut guard = wrapper.lock_table();
    let Some(response) = guard.responses.get_mut(&handle) else {
        return record_failure(
            "Response.ClearCookie",
            &WebFailure::Closed("response closed".into()),
        );
    };
    if response.is_committed() {
        return record_failure(
            "Response.ClearCookie",
            &WebFailure::ResponseCommittedOrClosed,
        );
    }
    match response.clear_cookie(&name_str, domain_opt, &path_str) {
        Ok(()) => BN_WEB_OK,
        Err(err) => record_failure("Response.ClearCookie", &err),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_response_write(handle: u64, body: *const c_char) -> i32 {
    let body_str = string_text(body).unwrap_or_default();
    let wrapper = table();
    let mut guard = wrapper.lock_table();
    let Some(response) = guard.responses.get_mut(&handle) else {
        return record_failure(
            "Response.Write",
            &WebFailure::Closed("response closed".into()),
        );
    };
    if response.is_committed() {
        return record_failure("Response.Write", &WebFailure::ResponseCommittedOrClosed);
    }
    match response.write(&body_str) {
        Ok(()) => BN_WEB_OK,
        Err(err) => record_failure("Response.Write", &err),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_response_commit(handle: u64) -> i32 {
    let wrapper = table();
    let mut guard = wrapper.lock_table();
    let Some(response) = guard.responses.get_mut(&handle) else {
        return record_failure(
            "Response.Commit",
            &WebFailure::Closed("response closed".into()),
        );
    };
    if response.is_committed() {
        return record_failure("Response.Commit", &WebFailure::ResponseCommittedOrClosed);
    }
    match response.commit() {
        Ok(()) => BN_WEB_OK,
        Err(err) => record_failure("Response.Commit", &err),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_response_is_committed(handle: u64) -> i32 {
    let wrapper = table();
    let guard = wrapper.lock_table();
    // `i32`, not `bool`: the caller reads the full register, and a C `bool`
    // leaves the upper bits undefined on x86-64.
    i32::from(
        guard
            .responses
            .get(&handle)
            .is_some_and(super::web::Response::is_committed),
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_response_close(handle: u64) -> i32 {
    let wrapper = table();
    let mut guard = wrapper.lock_table();
    if let Some(mut response) = guard.responses.remove(&handle) {
        let () = response.close();
    }
    BN_WEB_OK
}

// ---- Request C ABI -------------------------------------------------------

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_request_create() -> u64 {
    let handle = alloc_handle();
    let wrapper = table();
    let mut guard = wrapper.lock_table();
    guard
        .requests
        .insert(handle, crate::web::Request::default());
    handle
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_request_method(handle: u64) -> *mut c_char {
    let wrapper = table();
    let guard = wrapper.lock_table();
    guard
        .requests
        .get(&handle)
        .map_or_else(|| c_string("GET"), |r| c_string(&r.method))
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_request_target(handle: u64) -> *mut c_char {
    let wrapper = table();
    let guard = wrapper.lock_table();
    guard
        .requests
        .get(&handle)
        .map_or_else(|| c_string("/"), |r| c_string(&r.target.path))
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_request_header(
    handle: u64,
    name: *const c_char,
    out: *mut *mut c_char,
) -> i32 {
    let Some(name_str) = string_text(name) else {
        return record_failure(
            "Request.Header",
            &WebFailure::InvalidArgument("invalid header name".into()),
        );
    };
    let wrapper = table();
    let guard = wrapper.lock_table();
    let Some(request) = guard.requests.get(&handle) else {
        return record_failure(
            "Request.Header",
            &WebFailure::Closed("request closed".into()),
        );
    };
    match request.header(&name_str) {
        Ok(vals) => write_string(out, vals.get(0).unwrap_or("")),
        Err(err) => record_failure("Request.Header", &err),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_request_param(
    handle: u64,
    name: *const c_char,
    out: *mut *mut c_char,
) -> i32 {
    let Some(name_str) = string_text(name) else {
        return record_failure(
            "Request.Param",
            &WebFailure::InvalidArgument("invalid param name".into()),
        );
    };
    let wrapper = table();
    let guard = wrapper.lock_table();
    let Some(request) = guard.requests.get(&handle) else {
        return record_failure(
            "Request.Param",
            &WebFailure::Closed("request closed".into()),
        );
    };
    if let Some(val) = request.param(&name_str) {
        write_string(out, val)
    } else {
        record_failure("Request.Param", &WebFailure::RouteParameterNotFound)
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_request_cookie(
    handle: u64,
    name: *const c_char,
    out: *mut *mut c_char,
) -> i32 {
    let Some(name_str) = string_text(name) else {
        return record_failure(
            "Request.Cookie",
            &WebFailure::InvalidArgument("invalid cookie name".into()),
        );
    };
    let wrapper = table();
    let guard = wrapper.lock_table();
    let Some(request) = guard.requests.get(&handle) else {
        return record_failure(
            "Request.Cookie",
            &WebFailure::Closed("request closed".into()),
        );
    };
    if let Some(val) = request.cookie(&name_str) {
        write_string(out, val)
    } else {
        record_failure("Request.Cookie", &WebFailure::RequestCookieNotFound)
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_request_body(handle: u64, max_bytes: i64, out: *mut *mut c_char) -> i32 {
    let wrapper = table();
    let guard = wrapper.lock_table();
    let Some(request) = guard.requests.get(&handle) else {
        return record_failure("Request.Body", &WebFailure::Closed("request closed".into()));
    };
    match request.body(i128::from(max_bytes)) {
        Ok(text) => write_string(out, text),
        Err(err) => record_failure("Request.Body", &err),
    }
}

// ---- Server C ABI --------------------------------------------------------

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_server_create() -> u64 {
    let handle = alloc_handle();
    let wrapper = table();
    let mut guard = wrapper.lock_table();
    guard.servers.insert(
        handle,
        ServerEntry {
            state: Arc::new(Mutex::new(crate::web::ServerState::new())),
            filters: Vec::new(),
            routes: Vec::new(),
        },
    );
    handle
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_server_add_filter(handle: u64, filter_fn: extern "C" fn(u64, u64)) -> i32 {
    let wrapper = table();
    let mut guard = wrapper.lock_table();
    let Some(entry) = guard.servers.get_mut(&handle) else {
        return record_failure(
            "Server.AddFilter",
            &WebFailure::Closed("server closed".into()),
        );
    };
    if entry.filters.len() >= 64 {
        return record_failure("Server.AddFilter", &WebFailure::FilterLimitExceeded);
    }
    entry.filters.push(filter_fn);
    BN_WEB_OK
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_server_route(
    handle: u64,
    method: *const c_char,
    pattern: *const c_char,
    handler_fn: extern "C" fn(u64, u64),
) -> i32 {
    let (Some(method_str), Some(pattern_str)) = (string_text(method), string_text(pattern)) else {
        return record_failure(
            "Server.Route",
            &WebFailure::InvalidArgument("invalid method or pattern".into()),
        );
    };
    let wrapper = table();
    let mut guard = wrapper.lock_table();
    let Some(entry) = guard.servers.get_mut(&handle) else {
        return record_failure("Server.Route", &WebFailure::Closed("server closed".into()));
    };
    let mut state = entry
        .state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match state.add_route(method_str.clone(), pattern_str.clone()) {
        Ok(()) => {
            entry.routes.push((method_str, pattern_str, handler_fn));
            BN_WEB_OK
        }
        Err(err) => record_failure("Server.Route", &err),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_server_static(
    handle: u64,
    prefix: *const c_char,
    directory: *const c_char,
) -> i32 {
    let (Some(prefix_str), Some(dir_str)) = (string_text(prefix), string_text(directory)) else {
        return record_failure(
            "Server.Static",
            &WebFailure::InvalidArgument("invalid prefix or directory".into()),
        );
    };
    let wrapper = table();
    let guard = wrapper.lock_table();
    let Some(entry) = guard.servers.get(&handle) else {
        return record_failure("Server.Static", &WebFailure::Closed("server closed".into()));
    };
    let mut state = entry
        .state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match state.add_static(&prefix_str, &dir_str) {
        Ok(()) => BN_WEB_OK,
        Err(err) => record_failure("Server.Static", &err),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_server_use_sessions(handle: u64, capacity: i64, idle_ms: i64) -> i32 {
    let wrapper = table();
    let guard = wrapper.lock_table();
    let Some(entry) = guard.servers.get(&handle) else {
        return record_failure(
            "Server.UseSessions",
            &WebFailure::Closed("server closed".into()),
        );
    };
    let mut state = entry
        .state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match state.use_sessions(i128::from(capacity), i128::from(idle_ms)) {
        Ok(()) => BN_WEB_OK,
        Err(err) => record_failure("Server.UseSessions", &err),
    }
}

#[allow(clippy::too_many_lines)]
fn start_server_internal(
    handle: u64,
    addr_ptr: *const c_char,
    port: i32,
    tls_handle: Option<u64>,
    options_handle: Option<u64>,
    operation: &str,
) -> i32 {
    let (filters, routes, state_arc, tls_config, options) = {
        let wrapper = table();
        let guard = wrapper.lock_table();
        let Some(entry) = guard.servers.get(&handle) else {
            return record_failure(operation, &WebFailure::Closed("server closed".into()));
        };
        let options = if let Some(opt_h) = options_handle {
            match guard.server_options.get(&opt_h) {
                Some(opts) => opts.clone(),
                None => {
                    return record_failure(
                        operation,
                        &WebFailure::InvalidArgument(
                            bn_catalog::text("web", "server.options_not_live").into(),
                        ),
                    );
                }
            }
        } else {
            crate::web::ServerOptions::default()
        };
        let tls_config = if let Some(tls_h) = tls_handle {
            match guard.tls_configs.get(&tls_h) {
                Some(cfg) => Some(Arc::clone(cfg)),
                None => {
                    return record_failure(
                        operation,
                        &WebFailure::InvalidArgument(
                            bn_catalog::text("web", "server.tls_config_not_live").into(),
                        ),
                    );
                }
            }
        } else {
            None
        };
        (
            entry.filters.clone(),
            entry.routes.clone(),
            Arc::clone(&entry.state),
            tls_config,
            options,
        )
    };

    if let Err(message) = options.validate() {
        return record_failure(operation, &message);
    }

    let Some(address_text) = string_text(addr_ptr) else {
        return record_failure(
            operation,
            &WebFailure::InvalidArgument(bn_catalog::text("web", "server.invalid_address").into()),
        );
    };
    let Ok(address) = bn_core_net::Address::parse(&address_text) else {
        return record_failure(
            operation,
            &WebFailure::InvalidArgument(bn_catalog::text("web", "server.invalid_address").into()),
        );
    };
    let Ok(port_u16) = u16::try_from(port) else {
        return record_failure(
            operation,
            &WebFailure::InvalidArgument(
                bn_catalog::text("web", "server.port_out_of_range").into(),
            ),
        );
    };
    let endpoint = bn_core_net::Endpoint::new(address, port_u16);

    let listener = match bn_core_net::TcpListener::bind_with_backlog(endpoint, options.backlog) {
        Ok(listener) => listener,
        Err(error) => {
            return record_failure(operation, &crate::web_error::listen_failure(&error));
        }
    };

    {
        let mut state = state_arc
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Err(message) = state.start_with_options(options) {
            return record_failure(operation, &message);
        }
        if let Err(message) = state.install_worker_pool() {
            return record_failure(operation, &message);
        }
    }

    let handler_state = Arc::clone(&state_arc);
    let request_handler: crate::http::Handler = Arc::new(move |req, resp| {
        let req_handle = alloc_handle();
        let resp_handle = alloc_handle();
        {
            let wrapper = table();
            let mut guard = wrapper.lock_table();
            guard.requests.insert(req_handle, req.clone());
            guard.responses.insert(resp_handle, resp.clone());
        }

        for filter in &filters {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                filter(req_handle, resp_handle);
            }));
            let committed = {
                let wrapper = table();
                let guard = wrapper.lock_table();
                guard
                    .responses
                    .get(&resp_handle)
                    .is_some_and(crate::web::Response::is_committed)
            };
            if committed {
                break;
            }
        }

        let is_committed = {
            let wrapper = table();
            let guard = wrapper.lock_table();
            guard
                .responses
                .get(&resp_handle)
                .is_some_and(crate::web::Response::is_committed)
        };

        if !is_committed {
            let matched_pattern = {
                let state = handler_state.lock().ok();
                state.and_then(|s| s.matched_route_pattern(&req.method, &req.target.path))
            };
            if let Some(pattern) = matched_pattern {
                let handler_fn = routes
                    .iter()
                    .find(|(m, p, _)| m == &req.method && p == &pattern)
                    .map(|(_, _, f)| *f);
                if let Some(handler_fn) = handler_fn {
                    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        handler_fn(req_handle, resp_handle);
                    }));
                    if outcome.is_err() {
                        let wrapper = table();
                        let mut guard = wrapper.lock_table();
                        if let Some(r) = guard.responses.get_mut(&resp_handle) {
                            let _ = r.set_status(500);
                        }
                    }
                } else {
                    let wrapper = table();
                    let mut guard = wrapper.lock_table();
                    if let Some(r) = guard.responses.get_mut(&resp_handle) {
                        let _ = r.set_status(404);
                    }
                }
            }
        }

        let wrapper = table();
        let mut guard = wrapper.lock_table();
        if let Some(modified_resp) = guard.responses.remove(&resp_handle) {
            *resp = modified_resp;
        }
        guard.requests.remove(&req_handle);
        guard.values.remove(&req_handle);
        guard.values.remove(&resp_handle);

        Ok(())
    });

    if let Err(message) =
        crate::web::spawn_listener_thread(&state_arc, listener, request_handler, tls_config)
    {
        return record_failure(operation, &message);
    }

    BN_WEB_OK
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_server_start(handle: u64, addr_ptr: *const c_char, port: i32) -> i32 {
    start_server_internal(handle, addr_ptr, port, None, None, "Server.Start")
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_server_start_with_options(
    handle: u64,
    addr_ptr: *const c_char,
    port: i32,
    options_handle: u64,
) -> i32 {
    start_server_internal(
        handle,
        addr_ptr,
        port,
        None,
        Some(options_handle),
        "Server.StartWithOptions",
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_server_start_tls(
    handle: u64,
    addr_ptr: *const c_char,
    port: i32,
    tls_handle: u64,
) -> i32 {
    start_server_internal(
        handle,
        addr_ptr,
        port,
        Some(tls_handle),
        None,
        "Server.StartTLS",
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_server_start_tls_with_options(
    handle: u64,
    addr_ptr: *const c_char,
    port: i32,
    tls_handle: u64,
    options_handle: u64,
) -> i32 {
    start_server_internal(
        handle,
        addr_ptr,
        port,
        Some(tls_handle),
        Some(options_handle),
        "Server.StartTLSWithOptions",
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_server_dispatch(handle: u64, req_handle: u64, resp_handle: u64) -> i32 {
    let wrapper = table();
    let (filters, routes, state_arc) = {
        let guard = wrapper.lock_table();
        let Some(entry) = guard.servers.get(&handle) else {
            return record_failure(
                "Server.Dispatch",
                &WebFailure::Closed("server closed".into()),
            );
        };
        (
            entry.filters.clone(),
            entry.routes.clone(),
            std::sync::Arc::clone(&entry.state),
        )
    };

    let (method, target) = {
        let guard = wrapper.lock_table();
        let Some(req) = guard.requests.get(&req_handle) else {
            return record_failure(
                "Server.Dispatch",
                &WebFailure::Closed("request closed".into()),
            );
        };
        (req.method.clone(), req.target.path.clone())
    };

    // Dispatch via state to check acceptance and match route
    let matched = {
        let mut state = state_arc
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut res = None;
        if state
            .dispatch(&method, &target, |outcome| {
                res = Some(match outcome {
                    crate::web::RouteOutcome::Matched(route, found) => {
                        Ok((route.pattern().to_owned(), found))
                    }
                    crate::web::RouteOutcome::MethodNotAllowed(_) => Err(405),
                    crate::web::RouteOutcome::NotFound => Err(404),
                });
            })
            .is_err()
        {
            return record_failure("Server.Dispatch", &WebFailure::ServerNotAccepting);
        }
        res.unwrap_or(Err(500))
    };

    let (pattern, params) = match matched {
        Ok((pat, p)) => (pat, p),
        Err(code) => {
            let status = if matches!(code, 404 | 405) { code } else { 500 };
            let mut guard = wrapper.lock_table();
            if let Some(resp) = guard.responses.get_mut(&resp_handle) {
                let _ = resp.set_status(status);
            }
            return BN_WEB_OK;
        }
    };

    // Store params on request
    {
        let mut guard = wrapper.lock_table();
        if let Some(req) = guard.requests.get_mut(&req_handle) {
            req.params = crate::web::sorted_params(&params);
        }
    }

    // Execute filters under bn_core_copy::run and catch_unwind
    // Execute filters under catch_unwind
    for filter in filters {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            filter(req_handle, resp_handle);
        }));
    }

    // Find and execute route handler
    let handler = routes
        .iter()
        .find(|(m, p, _)| m == &method && p == &pattern)
        .map(|(_, _, f)| *f);
    if let Some(handler_fn) = handler {
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            handler_fn(req_handle, resp_handle);
        }));
        if outcome.is_err() {
            let mut guard = wrapper.lock_table();
            if let Some(resp) = guard.responses.get_mut(&resp_handle) {
                let _ = resp.set_status(500);
            }
        }
    } else {
        let mut guard = wrapper.lock_table();
        if let Some(resp) = guard.responses.get_mut(&resp_handle) {
            let _ = resp.set_status(404);
        }
    }

    BN_WEB_OK
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_server_stop(handle: u64, timeout_ms: i64) -> i32 {
    let wrapper = table();
    let state_arc = {
        let guard = wrapper.lock_table();
        let Some(entry) = guard.servers.get(&handle) else {
            return record_failure("Server.Stop", &WebFailure::Closed("server closed".into()));
        };
        std::sync::Arc::clone(&entry.state)
    };
    match crate::web::drain_server(&state_arc, i128::from(timeout_ms), false) {
        Ok(()) => BN_WEB_OK,
        Err(err) => record_failure("Server.Stop", &err),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_server_close(handle: u64, timeout_ms: i64) -> i32 {
    let wrapper = table();
    let state_arc = {
        let guard = wrapper.lock_table();
        let Some(entry) = guard.servers.get(&handle) else {
            return record_failure("Server.Close", &WebFailure::Closed("server closed".into()));
        };
        std::sync::Arc::clone(&entry.state)
    };
    match crate::web::drain_server(&state_arc, i128::from(timeout_ms), true) {
        Ok(()) => BN_WEB_OK,
        Err(err) => record_failure("Server.Close", &err),
    }
}

// ---- ServerOptions C ABI -------------------------------------------------

/// The options the eighteen values give, each negative value read as 0.
/// No bound admits 0 (`ServerOptions::validate`), so a negative value stays
/// outside the bounds and is reported wherever the options are checked:
/// `ServerOptions.New` and `Server.Start*WithOptions` (bnweb.md, "Server
/// options").
fn stored_server_options(
    active_connections: i64,
    backlog: i64,
    pending_work: i64,
    worker_count: i64,
    max_header_bytes: i64,
    max_header_fields: i64,
    max_target_bytes: i64,
    max_body_bytes: i64,
    tls_handshake_ms: i64,
    header_read_ms: i64,
    body_read_ms: i64,
    idle_keep_alive_ms: i64,
    connection_total_ms: i64,
    stop_drain_ms: i64,
    rate_limit_burst: i64,
    rate_limit_refill_per_second: i64,
    rate_limit_key_capacity: i64,
    trusted_proxy: i32,
) -> crate::web::ServerOptions {
    crate::web::ServerOptions::from_declared(
        &[
            active_connections,
            backlog,
            pending_work,
            worker_count,
            max_header_bytes,
            max_header_fields,
            max_target_bytes,
            max_body_bytes,
            tls_handshake_ms,
            header_read_ms,
            body_read_ms,
            idle_keep_alive_ms,
            connection_total_ms,
            stop_drain_ms,
            rate_limit_burst,
            rate_limit_refill_per_second,
            rate_limit_key_capacity,
        ],
        trusted_proxy != BN_FALSE,
    )
}

/// A live handle for `options`.
fn server_options_handle(options: crate::web::ServerOptions) -> u64 {
    let handle = alloc_handle();
    let wrapper = table();
    let mut guard = wrapper.lock_table();
    guard.server_options.insert(handle, options);
    handle
}

/// `NEW ServerOptions(...)`: stores the values and cannot fail; they are
/// checked by `ServerOptions.New` and `Server.Start*WithOptions`.
#[unsafe(no_mangle)]
pub extern "C" fn bn_web_server_options_store(
    active_connections: i64,
    backlog: i64,
    pending_work: i64,
    worker_count: i64,
    max_header_bytes: i64,
    max_header_fields: i64,
    max_target_bytes: i64,
    max_body_bytes: i64,
    tls_handshake_ms: i64,
    header_read_ms: i64,
    body_read_ms: i64,
    idle_keep_alive_ms: i64,
    connection_total_ms: i64,
    stop_drain_ms: i64,
    rate_limit_burst: i64,
    rate_limit_refill_per_second: i64,
    rate_limit_key_capacity: i64,
    trusted_proxy: i32,
) -> u64 {
    server_options_handle(stored_server_options(
        active_connections,
        backlog,
        pending_work,
        worker_count,
        max_header_bytes,
        max_header_fields,
        max_target_bytes,
        max_body_bytes,
        tls_handshake_ms,
        header_read_ms,
        body_read_ms,
        idle_keep_alive_ms,
        connection_total_ms,
        stop_drain_ms,
        rate_limit_burst,
        rate_limit_refill_per_second,
        rate_limit_key_capacity,
        trusted_proxy,
    ))
}

/// `ServerOptions.New(...)`: the options when every value is inside the
/// bounds of the build, otherwise `Web.INVALID_ARGUMENT`.
#[unsafe(no_mangle)]
pub extern "C" fn bn_web_server_options_new(
    active_connections: i64,
    backlog: i64,
    pending_work: i64,
    worker_count: i64,
    max_header_bytes: i64,
    max_header_fields: i64,
    max_target_bytes: i64,
    max_body_bytes: i64,
    tls_handshake_ms: i64,
    header_read_ms: i64,
    body_read_ms: i64,
    idle_keep_alive_ms: i64,
    connection_total_ms: i64,
    stop_drain_ms: i64,
    rate_limit_burst: i64,
    rate_limit_refill_per_second: i64,
    rate_limit_key_capacity: i64,
    trusted_proxy: i32,
    out_handle: *mut u64,
) -> i32 {
    let options = stored_server_options(
        active_connections,
        backlog,
        pending_work,
        worker_count,
        max_header_bytes,
        max_header_fields,
        max_target_bytes,
        max_body_bytes,
        tls_handshake_ms,
        header_read_ms,
        body_read_ms,
        idle_keep_alive_ms,
        connection_total_ms,
        stop_drain_ms,
        rate_limit_burst,
        rate_limit_refill_per_second,
        rate_limit_key_capacity,
        trusted_proxy,
    );
    if let Err(err) = options.validate() {
        return record_failure("ServerOptions.New", &err);
    }
    let handle = server_options_handle(options);
    if !out_handle.is_null() {
        // SAFETY: checked non-null; the C ABI precondition of every export is that a non-null out-parameter points at a writable slot of its type.
        unsafe { *out_handle = handle };
    }
    BN_WEB_OK
}

// ---- TLSConfig C ABI -----------------------------------------------------

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_tls_from_pem(
    cert_pem: *const c_char,
    key_pem: *const c_char,
    out_handle: *mut u64,
) -> i32 {
    let (Some(cert), Some(key)) = (string_text(cert_pem), string_text(key_pem)) else {
        return record_failure(
            "TLSConfig.FromPEM",
            &WebFailure::InvalidArgument("invalid cert or key".into()),
        );
    };
    match crate::tls::server_config_from_pem(&cert, &key) {
        Ok(config) => {
            let handle = alloc_handle();
            let wrapper = table();
            let mut guard = wrapper.lock_table();
            guard.tls_configs.insert(handle, Arc::new(config));
            if !out_handle.is_null() {
                // SAFETY: checked non-null; the C ABI precondition of every export is that a non-null out-parameter points at a writable slot of its type.
                unsafe { *out_handle = handle };
            }
            BN_WEB_OK
        }
        Err(err) => record_failure("TLSConfig.FromPEM", &err),
    }
}

// ---- CookieJar C ABI -----------------------------------------------------

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_cookie_jar_create() -> u64 {
    let handle = alloc_handle();
    let wrapper = table();
    let mut guard = wrapper.lock_table();
    guard
        .cookie_jars
        .insert(handle, crate::web_state::CookieJar::default());
    handle
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_cookie_jar_set(
    handle: u64,
    name: *const c_char,
    val: *const c_char,
    domain: *const c_char,
    path: *const c_char,
    max_age_ms: i64,
) -> i32 {
    set_jar_cookie(
        handle,
        "CookieJar.Set",
        name,
        val,
        domain,
        path,
        max_age_ms,
        Ok(CookieOptions::default()),
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_cookie_jar_set_with_policy(
    handle: u64,
    name: *const c_char,
    val: *const c_char,
    domain: *const c_char,
    path: *const c_char,
    max_age_ms: i64,
    secure: i32,
    http_only: i32,
    same_site: *const c_char,
) -> i32 {
    set_jar_cookie(
        handle,
        "CookieJar.SetWithPolicy",
        name,
        val,
        domain,
        path,
        max_age_ms,
        cookie_policy(secure, http_only, same_site),
    )
}

/// `CookieJar.Set` with the default policy or the one its arguments name.
fn set_jar_cookie(
    handle: u64,
    operation: &str,
    name: *const c_char,
    val: *const c_char,
    domain: *const c_char,
    path: *const c_char,
    max_age_ms: i64,
    policy: Result<CookieOptions, WebFailure>,
) -> i32 {
    let (Some(name_str), Some(val_str)) = (string_text(name), string_text(val)) else {
        return record_failure(
            operation,
            &WebFailure::InvalidArgument("invalid cookie name or val".into()),
        );
    };
    let domain_str = string_text(domain).unwrap_or_default();
    let path_str = string_text(path).unwrap_or_default();
    let options = match policy {
        Ok(opt) => opt,
        Err(err) => return record_failure(operation, &err),
    };
    let duration = match crate::web_state::cookie_max_age(max_age_ms.into()) {
        Ok(age) => age,
        Err(err) => return record_failure(operation, &err),
    };

    let wrapper = table();
    let mut guard = wrapper.lock_table();
    let Some(jar) = guard.cookie_jars.get_mut(&handle) else {
        return record_failure(operation, &WebFailure::Closed("cookie jar closed".into()));
    };
    match jar.set_with_options(
        &name_str,
        &val_str,
        &domain_str,
        &path_str,
        duration,
        options,
    ) {
        Ok(()) => BN_WEB_OK,
        Err(err) => record_failure(operation, &err),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_cookie_jar_get(
    handle: u64,
    name: *const c_char,
    domain: *const c_char,
    path: *const c_char,
    out: *mut *mut c_char,
) -> i32 {
    let (Some(name_str), Some(domain_str), Some(path_str)) =
        (string_text(name), string_text(domain), string_text(path))
    else {
        return record_failure(
            "CookieJar.Get",
            &WebFailure::InvalidArgument("invalid argument".into()),
        );
    };
    let wrapper = table();
    let mut guard = wrapper.lock_table();
    let Some(jar) = guard.cookie_jars.get_mut(&handle) else {
        return record_failure(
            "CookieJar.Get",
            &WebFailure::Closed("cookie jar closed".into()),
        );
    };
    if let Some(val) = jar.get(&name_str, &domain_str, &path_str) {
        write_string(out, &val)
    } else {
        record_failure("CookieJar.Get", &WebFailure::CookieNotFound)
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_cookie_jar_count(handle: u64) -> i64 {
    let wrapper = table();
    let guard = wrapper.lock_table();
    guard
        .cookie_jars
        .get(&handle)
        .map_or(0, |jar| i64::try_from(jar.len()).unwrap_or(i64::MAX))
}

// ---- SessionStore C ABI --------------------------------------------------

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_session_store_new(
    capacity: i64,
    idle_ms: i64,
    out_handle: *mut u64,
) -> i32 {
    let idle_duration =
        std::time::Duration::from_millis(u64::try_from(idle_ms.max(1)).unwrap_or(1));
    match crate::web_state::SessionStore::new(i128::from(capacity), idle_duration) {
        Ok(store) => {
            let handle = alloc_handle();
            let wrapper = table();
            let mut guard = wrapper.lock_table();
            guard.session_stores.insert(handle, store);
            if !out_handle.is_null() {
                // SAFETY: checked non-null; the C ABI precondition of every export is that a non-null out-parameter points at a writable slot of its type.
                unsafe { *out_handle = handle };
            }
            BN_WEB_OK
        }
        Err(err) => record_failure("SessionStore.New", &err),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_session_store_create(
    handle: u64,
    val: *const c_char,
    out: *mut *mut c_char,
) -> i32 {
    let Some(val_str) = string_text(val) else {
        return record_failure(
            "SessionStore.Create",
            &WebFailure::InvalidArgument("invalid val".into()),
        );
    };
    let wrapper = table();
    let mut guard = wrapper.lock_table();
    let Some(store) = guard.session_stores.get_mut(&handle) else {
        return record_failure(
            "SessionStore.Create",
            &WebFailure::Closed("session store closed".into()),
        );
    };
    match store.create(&val_str) {
        Ok(sid) => write_string(out, &sid),
        Err(err) => record_failure("SessionStore.Create", &err),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_session_store_get(
    handle: u64,
    id: *const c_char,
    out: *mut *mut c_char,
) -> i32 {
    let Some(id_str) = string_text(id) else {
        return record_failure(
            "SessionStore.Get",
            &WebFailure::InvalidArgument("invalid id".into()),
        );
    };
    let wrapper = table();
    let mut guard = wrapper.lock_table();
    let Some(store) = guard.session_stores.get_mut(&handle) else {
        return record_failure(
            "SessionStore.Get",
            &WebFailure::Closed("session store closed".into()),
        );
    };
    if let Some(val) = store.get(&id_str) {
        write_string(out, &val)
    } else {
        record_failure("SessionStore.Get", &WebFailure::SessionNotFound)
    }
}

// ---- Scraper C ABI -------------------------------------------------------

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_scraper_create(html: *const c_char) -> u64 {
    let html_str = string_text(html).unwrap_or_default();
    let scraper = crate::web_state::Scraper::parse(&html_str)
        .unwrap_or_else(|_| crate::web_state::Scraper::empty());
    let handle = alloc_handle();
    let wrapper = table();
    let mut guard = wrapper.lock_table();
    guard.scrapers.insert(handle, scraper);
    handle
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_scraper_text(
    handle: u64,
    selector: *const c_char,
    out: *mut *mut c_char,
) -> i32 {
    let Some(sel_str) = string_text(selector) else {
        return record_failure(
            "Scraper.Text",
            &WebFailure::InvalidArgument("invalid selector".into()),
        );
    };
    let wrapper = table();
    let guard = wrapper.lock_table();
    let Some(scraper) = guard.scrapers.get(&handle) else {
        return record_failure("Scraper.Text", &WebFailure::Closed("scraper closed".into()));
    };
    match scraper.text(&sel_str) {
        Ok(text) => write_string(out, &text),
        Err(err) => record_failure("Scraper.Text", &err),
    }
}

// ---- ACL C ABI -----------------------------------------------------------

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_acl_create() -> u64 {
    let handle = alloc_handle();
    let wrapper = table();
    let mut guard = wrapper.lock_table();
    guard.acls.insert(handle, crate::web_state::Acl::default());
    handle
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_acl_allow(handle: u64, net_str_ptr: *const c_char, prefix: i32) -> i32 {
    let Some(net_text) = string_text(net_str_ptr) else {
        return record_failure(
            "ACL.Allow",
            &WebFailure::InvalidArgument("invalid CIDR network".into()),
        );
    };
    let cidr_text = format!("{net_text}/{prefix}");
    let wrapper = table();
    let mut guard = wrapper.lock_table();
    let Some(acl) = guard.acls.get_mut(&handle) else {
        return record_failure("ACL.Allow", &WebFailure::Closed("ACL closed".into()));
    };
    match acl.allow(&cidr_text) {
        Ok(()) => BN_WEB_OK,
        Err(err) => record_failure("ACL.Allow", &err),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_acl_deny(handle: u64, net_str_ptr: *const c_char, prefix: i32) -> i32 {
    let Some(net_text) = string_text(net_str_ptr) else {
        return record_failure(
            "ACL.Deny",
            &WebFailure::InvalidArgument("invalid CIDR network".into()),
        );
    };
    let cidr_text = format!("{net_text}/{prefix}");
    let wrapper = table();
    let mut guard = wrapper.lock_table();
    let Some(acl) = guard.acls.get_mut(&handle) else {
        return record_failure("ACL.Deny", &WebFailure::Closed("ACL closed".into()));
    };
    match acl.deny(&cidr_text) {
        Ok(()) => BN_WEB_OK,
        Err(err) => record_failure("ACL.Deny", &err),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_acl_check(handle: u64, addr_ptr: *const c_char, out: *mut i32) -> i32 {
    let allowed = string_text(addr_ptr)
        .and_then(|text| text.parse::<IpAddr>().ok())
        .is_some_and(|parsed| {
            table()
                .lock_table()
                .acls
                .get(&handle)
                .is_some_and(|acl| acl.check(parsed))
        });
    if !out.is_null() {
        // SAFETY: checked non-null; the C ABI precondition of every export is that a non-null out-parameter points at a writable slot of its type.
        unsafe { *out = i32::from(allowed) };
    }
    BN_WEB_OK
}

// ---- EgressPolicy C ABI --------------------------------------------------

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_egress_policy_new(
    schemes: *const c_char,
    cidrs: *const c_char,
    ports: *const c_char,
    max_redirects: i64,
    deadline_ms: i64,
    out_handle: *mut u64,
) -> i32 {
    let schemes_str = string_text(schemes).unwrap_or_default();
    let cidrs_str = string_text(cidrs).unwrap_or_default();
    let ports_str = string_text(ports).unwrap_or_default();
    // A negative value is refused, not clamped (`EgressPolicy OR Error`).
    let (Ok(redirects), Ok(deadline)) =
        (usize::try_from(max_redirects), u64::try_from(deadline_ms))
    else {
        return record_failure(
            "EgressPolicy.New",
            &WebFailure::InvalidArgument(crate::web::EGRESS_POLICY_BOUNDS.into()),
        );
    };

    match crate::web::EgressPolicy::from_csv(
        &schemes_str,
        &cidrs_str,
        &ports_str,
        redirects,
        deadline,
    ) {
        Ok(policy) => {
            let handle = alloc_handle();
            let wrapper = table();
            let mut guard = wrapper.lock_table();
            guard.egress_policies.insert(handle, policy);
            if !out_handle.is_null() {
                // SAFETY: checked non-null; the C ABI precondition of every export is that a non-null out-parameter points at a writable slot of its type.
                unsafe { *out_handle = handle };
            }
            BN_WEB_OK
        }
        Err(err) => record_failure("EgressPolicy.New", &WebFailure::InvalidArgument(err.into())),
    }
}

// ---- Client C ABI --------------------------------------------------------

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_client_create() -> u64 {
    alloc_handle()
}

/// `Client.New(logger)`: a client whose requests the logger records. It
/// cannot fail; the status keeps the `T OR Error` convention.
#[unsafe(no_mangle)]
pub extern "C" fn bn_web_client_new(logger: u64, out_handle: *mut u64) -> i32 {
    let handle = alloc_handle();
    if logger != 0 {
        table().lock_table().clients.insert(handle, logger);
    }
    client_values::write_u64(out_handle, handle);
    BN_WEB_OK
}

fn header_blob(headers: &[(String, String)]) -> String {
    let mut blob = String::new();
    for (name, value) in headers {
        if name.contains(['\n', '\r', '\0']) || value.contains(['\n', '\r', '\0']) {
            continue;
        }
        blob.push_str(name);
        blob.push('\n');
        blob.push_str(value);
        blob.push('\n');
    }
    blob
}

fn log_client_access(logger: u64, method: &str, url: &str, access: &crate::web::ClientAccess) {
    if logger == 0 {
        return;
    }
    let Ok(method) = std::ffi::CString::new(method) else {
        return;
    };
    let Ok(url) = std::ffi::CString::new(url) else {
        return;
    };
    let Ok(headers) = std::ffi::CString::new(header_blob(&access.headers)) else {
        return;
    };
    // SAFETY: the context pointer is the program slot, valid for this call.
    let ctx = unsafe { bn_abi_program_context() };
    // SAFETY: the three pointers address the CString buffers above, which outlive this call.
    // `logger` is the handle `Client.New` stored.
    unsafe {
        bn_rt_log_client_access(
            ctx,
            logger,
            method.as_ptr(),
            url.as_ptr(),
            access.status,
            access.bytes,
            access.duration_ms,
            headers.as_ptr(),
        );
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_client_request(
    handle: u64,
    method: *const c_char,
    url: *const c_char,
    body: *const c_char,
    out_resp_handle: *mut u64,
) -> i32 {
    client_request(
        "Client.Request",
        handle,
        method,
        url,
        body,
        0,
        out_resp_handle,
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_client_request_with_policy(
    handle: u64,
    method: *const c_char,
    url: *const c_char,
    body: *const c_char,
    policy_handle: u64,
    out_resp_handle: *mut u64,
) -> i32 {
    client_request(
        "Client.RequestWithPolicy",
        handle,
        method,
        url,
        body,
        policy_handle,
        out_resp_handle,
    )
}

/// `Client.Request` and `Client.RequestWithPolicy`: `operation` names the
/// member the program called, in its `Error`.
fn client_request(
    operation: &str,
    handle: u64,
    method: *const c_char,
    url: *const c_char,
    body: *const c_char,
    policy_handle: u64,
    out_resp_handle: *mut u64,
) -> i32 {
    let (Some(method_str), Some(url_str)) = (string_text(method), string_text(url)) else {
        return record_failure(
            operation,
            &WebFailure::InvalidArgument("invalid method or url".into()),
        );
    };
    let body_str = string_text(body).unwrap_or_default();
    let wrapper = table();
    let (policy, logger) = {
        let guard = wrapper.lock_table();
        let logger = guard.clients.get(&handle).copied().unwrap_or(0);
        // A policy the program named but released is refused, never dropped:
        // dropping it would connect to any destination.
        let policy = match policy_handle {
            0 => None,
            handle => match guard.egress_policies.get(&handle) {
                Some(policy) => Some(policy.clone()),
                None => {
                    return record_failure(
                        operation,
                        &WebFailure::InvalidArgument(
                            bn_catalog::text("web", "client.policy_not_live").into(),
                        ),
                    );
                }
            },
        };
        (policy, logger)
    };
    let outcome = crate::web::client::request(&method_str, &url_str, &body_str, policy.as_ref());
    if let Some(access) = &outcome.access {
        log_client_access(logger, &method_str, &url_str, access);
    }
    match outcome.result {
        Ok(response) => {
            let resp_handle = alloc_handle();
            wrapper.lock_table().responses.insert(resp_handle, response);
            if !out_resp_handle.is_null() {
                // SAFETY: checked non-null; the C ABI precondition of every export is that a non-null out-parameter points at a writable slot of its type.
                unsafe { *out_resp_handle = resp_handle };
            }
            BN_WEB_OK
        }
        Err(failure) => record_failure(operation, &failure),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn bn_web_client_close(handle: u64) -> i32 {
    table().lock_table().clients.remove(&handle);
    BN_WEB_OK
}

#[path = "web_abi/client_bodies.rs"]
mod client_bodies;
#[path = "web_abi/client_transfer.rs"]
mod client_transfer;
#[path = "web_abi/client_values.rs"]
mod client_values;

#[cfg(test)]
#[path = "web_abi/cookie_policy_tests.rs"]
mod cookie_policy_tests;

#[cfg(test)]
mod string_contract_tests {
    /// A NUL-terminated text after 16 bytes that are no STRING header.
    #[repr(C, align(8))]
    struct ForeignText([u8; 32]);

    /// A web argument is a STRING payload; any other pointer is refused,
    /// never guessed to be a C string.
    #[test]
    fn a_web_argument_that_is_not_a_string_is_refused_not_guessed() {
        let mut bytes = [0_u8; 32];
        bytes[..16].fill(0xFE);
        bytes[16..22].copy_from_slice(b"plain\0");
        let foreign = ForeignText(bytes);
        let pointer = foreign.0[16..].as_ptr().cast::<std::ffi::c_char>();
        assert_eq!(super::string_text(pointer), None);
        let real = super::c_string("plain");
        assert_eq!(super::string_text(real).as_deref(), Some("plain"));
    }
}

#[cfg(test)]
mod server_abi_tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpStream;

    extern "C" fn test_route_handler(_req: u64, resp: u64) {
        let msg = c_string("native ok");
        assert_eq!(bn_web_response_write(resp, msg), BN_WEB_OK);
    }

    fn free_port() -> u16 {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("free port");
        listener.local_addr().expect("port").port()
    }

    #[test]
    fn compiled_server_binds_listener_serves_request_and_stops() {
        let handle = bn_web_server_create();
        let method = c_string("GET");
        let pattern = c_string("/test");
        assert_eq!(
            bn_web_server_route(handle, method, pattern, test_route_handler),
            BN_WEB_OK
        );
        let port = free_port();
        let addr = c_string("127.0.0.1");
        assert_eq!(
            bn_web_server_start(handle, addr, i32::from(port)),
            BN_WEB_OK
        );

        let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        stream
            .write_all(b"GET /test HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .expect("write request");
        let mut response = String::new();
        stream.read_to_string(&mut response).expect("read response");
        assert!(response.starts_with("HTTP/1.1 200"), "{response}");
        assert!(response.contains("native ok"), "{response}");

        assert_eq!(bn_web_server_stop(handle, 1000), BN_WEB_OK);
    }

    #[test]
    fn compiled_server_start_with_options_and_start_tls() {
        let handle = bn_web_server_create();
        let mut opt_handle = 0u64;
        assert_eq!(
            bn_web_server_options_new(
                10,
                64,
                10,
                2,
                8192,
                64,
                4096,
                65536,
                5000,
                5000,
                5000,
                10000,
                30000,
                1000,
                10,
                10,
                100,
                BN_FALSE,
                &raw mut opt_handle,
            ),
            BN_WEB_OK
        );
        let port = free_port();
        let addr = c_string("127.0.0.1");
        assert_eq!(
            bn_web_server_start_with_options(handle, addr, i32::from(port), opt_handle),
            BN_WEB_OK
        );
        assert_eq!(bn_web_server_stop(handle, 1000), BN_WEB_OK);

        let cert_str = include_str!("../../../tests/fixtures/tls/server.pem");
        let key_str = include_str!("../../../tests/fixtures/tls/server-key.pem");
        let cert_c = c_string(cert_str);
        let key_c = c_string(key_str);
        let mut tls_handle = 0u64;
        assert_eq!(
            bn_web_tls_from_pem(cert_c, key_c, &raw mut tls_handle),
            BN_WEB_OK
        );

        let tls_server = bn_web_server_create();
        let tls_port = free_port();
        let tls_addr = c_string("127.0.0.1");
        assert_eq!(
            bn_web_server_start_tls_with_options(
                tls_server,
                tls_addr,
                i32::from(tls_port),
                tls_handle,
                opt_handle
            ),
            BN_WEB_OK
        );
        assert_eq!(bn_web_server_stop(tls_server, 1000), BN_WEB_OK);
    }
}

#[cfg(test)]
mod counted_hook_tests {
    use super::*;

    /// `bni` counts a handle through the same hook `bnc` calls: a retain
    /// adds a holder, each release drops one, and a release past the last
    /// is refused.
    #[test]
    fn a_descriptor_hook_counts_the_handle_bnc_counts() {
        let handle = server_options_handle(crate::web::ServerOptions::default());
        assert_eq!(
            counted_handle_hook("bn_rt_web_server_options_retain", handle),
            Some(true)
        );
        assert_eq!(
            counted_handle_hook("bn_rt_web_server_options_release", handle),
            Some(true)
        );
        assert_eq!(
            counted_handle_hook("bn_rt_web_server_options_release", handle),
            Some(true)
        );
        assert_eq!(
            counted_handle_hook("bn_rt_web_server_options_release", handle),
            Some(false)
        );
        assert_eq!(
            counted_handle_hook("bn_rt_web_server_options_retain", handle),
            Some(false)
        );
        assert_eq!(
            counted_handle_hook("bn_rt_web_unknown_retain", handle),
            None
        );
    }

    /// Every `handle` record of the shipped descriptor names two hooks of
    /// this table.
    #[test]
    fn every_descriptor_handle_hook_is_served() {
        let descriptor = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../modules/bn/BNWeb.binding"
        ))
        .expect("descriptor");
        let mut records = 0;
        for line in descriptor.lines() {
            let fields: Vec<&str> = line.split('\t').collect();
            if fields.first() == Some(&"handle") {
                records += 1;
                for symbol in &fields[2..] {
                    assert!(
                        COUNTED_HOOKS.iter().any(|(name, _)| name == symbol),
                        "{symbol}"
                    );
                }
            }
        }
        assert_eq!(COUNTED_HOOKS.len(), records * 2);
    }
}
