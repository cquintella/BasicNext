use super::{Route, RouteOutcome, dispatch_route, valid_method, valid_route_pattern};
use crate::web_error::WebFailure;

#[derive(Debug)]
struct Bucket {
    tokens: usize,
    /// Last instant accounted for refill; fractional elapsed time remains
    /// available for the next calculation.
    updated: std::time::Instant,
}

#[derive(Debug)]
struct RateLimiter {
    burst: usize,
    refill_per_second: usize,
    max_keys: usize,
    buckets: std::collections::HashMap<String, Bucket>,
}

impl RateLimiter {
    fn new(options: &ServerOptions) -> Self {
        Self {
            burst: options.rate_limit_burst,
            refill_per_second: options.rate_limit_refill_per_second,
            max_keys: options.rate_limit_key_capacity,
            buckets: std::collections::HashMap::new(),
        }
    }

    fn allow(&mut self, key: &str, now: std::time::Instant) -> u64 {
        if let Some(bucket) = self.buckets.get_mut(key) {
            let elapsed_ms = now.saturating_duration_since(bucket.updated).as_millis();
            let refill =
                usize::try_from(elapsed_ms.saturating_mul(self.refill_per_second as u128) / 1_000)
                    .unwrap_or(usize::MAX);
            bucket.tokens = bucket.tokens.saturating_add(refill).min(self.burst);
            if refill > 0 {
                let converted_ms = refill as u128 * 1_000 / self.refill_per_second as u128;
                let converted = std::time::Duration::from_millis(
                    u64::try_from(converted_ms).unwrap_or(u64::MAX),
                );
                bucket.updated = bucket.updated.checked_add(converted).unwrap_or(now);
            }
            if bucket.tokens > 0 {
                bucket.tokens -= 1;
                return 0;
            }
            return 1;
        }
        if self.buckets.len() >= self.max_keys {
            let victim = self
                .buckets
                .iter()
                .min_by(|(left_key, left), (right_key, right)| {
                    left.updated
                        .cmp(&right.updated)
                        .then_with(|| left_key.cmp(right_key))
                })
                .map(|(key, _)| key.clone());
            if let Some(victim) = victim {
                self.buckets.remove(&victim);
            }
        }
        self.buckets.insert(
            key.to_owned(),
            Bucket {
                tokens: self.burst.saturating_sub(1),
                updated: now,
            },
        );
        0
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ServerOptions {
    pub active_connections: usize,
    pub backlog: usize,
    pub pending_work: usize,
    pub worker_count: usize,
    pub max_header_bytes: usize,
    pub max_header_fields: usize,
    pub max_target_bytes: usize,
    pub max_body_bytes: usize,
    pub trusted_proxy: bool,
    pub tls_handshake_ms: u64,
    pub header_read_ms: u64,
    pub body_read_ms: u64,
    pub idle_keep_alive_ms: u64,
    pub connection_total_ms: u64,
    pub stop_drain_ms: u64,
    pub rate_limit_burst: usize,
    pub rate_limit_refill_per_second: usize,
    pub rate_limit_key_capacity: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ServerStatus {
    Starting,
    Accepting,
    Draining,
    Stopped,
    Failed,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ServerStats {
    pub accepted: u64,
    pub active: u64,
    pub rejected: u64,
    pub timed_out: u64,
    pub completed: u64,
    pub failed: u64,
    pub rate_limited: u64,
    pub duration_total_ms: u64,
    pub duration_max_ms: u64,
}

impl ServerStats {
    fn increment(value: &mut u64) {
        *value = value.saturating_add(1);
    }
}

impl Default for ServerOptions {
    fn default() -> Self {
        let limits = bn_limits::web_limits();
        Self {
            active_connections: limits.active_connections,
            backlog: limits.backlog,
            pending_work: limits.pending_work,
            worker_count: limits.worker_count,
            max_header_bytes: limits.max_header_bytes,
            max_header_fields: limits.max_header_fields,
            max_target_bytes: limits.max_target_bytes,
            max_body_bytes: limits.max_body_bytes,
            trusted_proxy: limits.trusted_proxy,
            tls_handshake_ms: limits.tls_handshake_ms,
            header_read_ms: limits.header_read_ms,
            body_read_ms: limits.body_read_ms,
            idle_keep_alive_ms: limits.idle_keep_alive_ms,
            connection_total_ms: limits.connection_total_ms,
            stop_drain_ms: limits.stop_drain_ms,
            rate_limit_burst: limits.rate_limit_burst,
            rate_limit_refill_per_second: limits.rate_limit_refill_per_second,
            rate_limit_key_capacity: limits.rate_limit_key_capacity,
        }
    }
}

/// The `INTEGER` parameters of `NEW ServerOptions(...)` and
/// `ServerOptions.New(...)`, before the final `trustedProxy` (bnweb.md,
/// "Server options").
pub const SERVER_OPTION_INTEGERS: usize = 17;

impl ServerOptions {
    /// The options as declared, in parameter order; stores any values and
    /// cannot fail. A negative value is stored as zero, which [`Self::validate`]
    /// refuses like any other value outside the bounds. Both backends build
    /// options here so they agree on what `NEW` stores.
    #[must_use]
    pub fn from_declared(values: &[i64; SERVER_OPTION_INTEGERS], trusted_proxy: bool) -> Self {
        let count = |index: usize| usize::try_from(values[index]).unwrap_or(0);
        let millis = |index: usize| u64::try_from(values[index]).unwrap_or(0);
        Self {
            active_connections: count(0),
            backlog: count(1),
            pending_work: count(2),
            worker_count: count(3),
            max_header_bytes: count(4),
            max_header_fields: count(5),
            max_target_bytes: count(6),
            max_body_bytes: count(7),
            trusted_proxy,
            tls_handshake_ms: millis(8),
            header_read_ms: millis(9),
            body_read_ms: millis(10),
            idle_keep_alive_ms: millis(11),
            connection_total_ms: millis(12),
            stop_drain_ms: millis(13),
            rate_limit_burst: count(14),
            rate_limit_refill_per_second: count(15),
            rate_limit_key_capacity: count(16),
        }
    }

    pub fn validate(&self) -> Result<(), WebFailure> {
        let limits = bn_limits::web_limits();
        if self.active_connections == 0
            || self.active_connections > limits.active_connections_max
            || self.backlog == 0
            || self.backlog > limits.backlog_max
            || self.pending_work == 0
            || self.pending_work > limits.pending_work_max
            || self.worker_count == 0
            || self.worker_count > limits.worker_count_max
            || self.max_header_bytes == 0
            || self.max_header_bytes > limits.max_header_bytes
            || self.max_header_fields == 0
            || self.max_header_fields > limits.max_header_fields
            || self.max_target_bytes == 0
            || self.max_target_bytes > limits.max_target_bytes
            || self.max_body_bytes == 0
            || self.max_body_bytes > limits.max_body_bytes
            || self.max_body_bytes > limits.max_response_body_bytes
            || self.tls_handshake_ms == 0
            || self.tls_handshake_ms > limits.tls_handshake_max_ms
            || self.header_read_ms == 0
            || self.header_read_ms > limits.header_read_max_ms
            || self.body_read_ms == 0
            || self.body_read_ms > limits.body_read_max_ms
            || self.idle_keep_alive_ms == 0
            || self.idle_keep_alive_ms > limits.idle_keep_alive_max_ms
            || self.connection_total_ms == 0
            || self.connection_total_ms > limits.connection_total_max_ms
            || self.stop_drain_ms == 0
            || self.stop_drain_ms > limits.stop_drain_max_ms
            || self.rate_limit_burst == 0
            || self.rate_limit_burst > limits.rate_limit_burst_max
            || self.rate_limit_refill_per_second == 0
            || self.rate_limit_refill_per_second > limits.rate_limit_refill_per_second_max
            || self.rate_limit_key_capacity == 0
            || self.rate_limit_key_capacity > limits.rate_limit_key_capacity
        {
            return Err(WebFailure::InvalidArgument(
                "server options are outside the configured bounds".into(),
            ));
        }
        Ok(())
    }
}

pub struct ServerState {
    routes: Vec<Route>,
    started: bool,
    stopping: bool,
    closed: bool,
    failed: Option<()>,
    pending: usize,
    active_connections: usize,
    active_sockets: Vec<bn_core_net::TcpStream>,
    listener: Option<std::thread::JoinHandle<()>>,
    connection_workers: Vec<std::thread::JoinHandle<()>>,
    work_sender: Option<std::sync::mpsc::SyncSender<ConnectionWork>>,
    http_runtime: Option<std::sync::Arc<tokio::runtime::Runtime>>,
    /// One permit: without a queue, handlers run one at a time
    /// (`bnweb.md`, "Server lifecycle").
    serial_gate: std::sync::Arc<tokio::sync::Semaphore>,
    active_handler_tasks: std::sync::Arc<super::HandlerTasks>,
    drain_signal: std::sync::Arc<super::DrainSignal>,
    options: ServerOptions,
    rate_limiter: RateLimiter,
    stats: ServerStats,
    /// The `BNDispatch` queue that runs the handlers (`Server.UseQueue`).
    queue: Option<bn_core_dispatch::Queue>,
    /// The server sessions (`Server.UseSessions`).
    sessions: Option<std::sync::Arc<super::sessions::SessionTable>>,
    /// Optional access logger (`Web.Server.New(logger)`).
    logger: Option<std::sync::Arc<std::sync::Mutex<bn_core_log::Logger>>>,
    /// The sink through which access records are written.
    log_sink: Option<std::sync::Arc<dyn bn_core_log::LogSink + Send + Sync>>,
    /// Registered static file mounts (`Server.Static`).
    static_mounts: Vec<super::static_files::StaticMount>,
    /// File opener for static files.
    static_opener: Option<std::sync::Arc<dyn super::static_files::StaticFileOpener + Send + Sync>>,
}

impl std::fmt::Debug for ServerState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerState")
            .field("routes", &self.routes)
            .field("started", &self.started)
            .field("stopping", &self.stopping)
            .field("closed", &self.closed)
            .field("active_connections", &self.active_connections)
            .field("options", &self.options)
            .field("stats", &self.stats)
            .field("has_logger", &self.logger.is_some())
            .field("static_mounts", &self.static_mounts)
            .finish_non_exhaustive()
    }
}

pub type ConnectionWork = Box<dyn FnOnce() + Send + 'static>;

impl Default for ServerState {
    fn default() -> Self {
        Self::new()
    }
}

impl ServerState {
    #[must_use]
    pub fn new() -> Self {
        let drain_signal = std::sync::Arc::new(super::DrainSignal::default());
        Self {
            routes: Vec::new(),
            started: false,
            stopping: false,
            closed: false,
            failed: None,
            pending: 0,
            active_connections: 0,
            active_sockets: Vec::new(),
            listener: None,
            connection_workers: Vec::new(),
            work_sender: None,
            http_runtime: None,
            serial_gate: std::sync::Arc::new(tokio::sync::Semaphore::new(1)),
            active_handler_tasks: std::sync::Arc::new(super::HandlerTasks::new(
                std::sync::Arc::clone(&drain_signal),
            )),
            drain_signal,
            options: ServerOptions::default(),
            rate_limiter: RateLimiter::new(&ServerOptions::default()),
            stats: ServerStats::default(),
            queue: None,
            sessions: None,
            logger: None,
            log_sink: None,
            static_mounts: Vec::new(),
            static_opener: None,
        }
    }
    /// Sets the static file opener.
    pub fn set_static_opener(
        &mut self,
        opener: std::sync::Arc<dyn super::static_files::StaticFileOpener + Send + Sync>,
    ) {
        self.static_opener = Some(opener);
    }
    /// Returns the static opener, or the policy-checked opener if none set.
    #[must_use]
    pub fn static_opener(
        &self,
    ) -> std::sync::Arc<dyn super::static_files::StaticFileOpener + Send + Sync> {
        self.static_opener
            .clone()
            .unwrap_or_else(|| std::sync::Arc::new(super::policy_opener::PolicyFileOpener))
    }
    /// Registers a static file mount point (before `Start`).
    pub fn add_static(&mut self, prefix: &str, directory: &str) -> Result<(), WebFailure> {
        self.before_start()?;
        let mount = super::static_files::StaticMount::new(prefix, directory)
            .map_err(|reason| WebFailure::InvalidArgument(reason.into()))?;
        self.static_mounts.push(mount);
        self.static_mounts
            .sort_by_key(|a| std::cmp::Reverse(a.prefix.len()));
        Ok(())
    }
    /// Returns the static mounts.
    #[must_use]
    pub fn static_mounts(&self) -> &[super::static_files::StaticMount] {
        &self.static_mounts
    }
    /// Finds a matching static mount for a path, returning the mount and subpath.
    #[must_use]
    pub fn match_static_mount<'a>(
        &'a self,
        path: &'a str,
    ) -> Option<(&'a super::static_files::StaticMount, &'a str)> {
        for mount in &self.static_mounts {
            if let Some(subpath) = mount.match_path(path) {
                return Some((mount, subpath));
            }
        }
        None
    }
    /// Attaches a logger and its destination sink for access records.
    pub fn set_logger(
        &mut self,
        logger: std::sync::Arc<std::sync::Mutex<bn_core_log::Logger>>,
        sink: std::sync::Arc<dyn bn_core_log::LogSink + Send + Sync>,
    ) {
        self.logger = Some(logger);
        self.log_sink = Some(sink);
    }
    /// Returns the attached logger, if any.
    #[must_use]
    pub fn logger(&self) -> Option<std::sync::Arc<std::sync::Mutex<bn_core_log::Logger>>> {
        self.logger.clone()
    }
    /// Emits an access record for a served request if a logger is configured.
    pub fn log_access(&self, method: &str, path: &str, status: u16, request_id: Option<&str>) {
        let (Some(logger), Some(sink)) = (&self.logger, &self.log_sink) else {
            return;
        };
        let mut fields = bn_core_log::FieldMap::new();
        fields.insert("http.method".into(), method.to_string());
        fields.insert("http.path".into(), path.to_string());
        fields.insert("http.status".into(), status.to_string());
        if let Some(request_id) = request_id {
            fields.insert("request_id".into(), request_id.to_string());
        }
        if let Ok(logger) = logger.lock() {
            let _ = logger.write_access(sink.as_ref(), &fields);
        }
    }
    /// Runs every handler as a task of `queue` (before `Start`).
    pub fn use_queue(&mut self, queue: bn_core_dispatch::Queue) -> Result<(), WebFailure> {
        self.before_start()?;
        self.queue = Some(queue);
        Ok(())
    }
    /// Keeps server sessions (before `Start`).
    pub fn use_sessions(&mut self, capacity: i128, idle_ms: i128) -> Result<(), WebFailure> {
        self.before_start()?;
        self.sessions = Some(super::sessions::SessionTable::new(capacity, idle_ms)?);
        Ok(())
    }
    fn before_start(&self) -> Result<(), WebFailure> {
        if self.closed || self.stopping {
            return Err(WebFailure::ServerStoppingOrClosed);
        }
        if self.started {
            return Err(WebFailure::ServerAlreadyStarted);
        }
        Ok(())
    }
    #[must_use]
    pub fn queue(&self) -> Option<bn_core_dispatch::Queue> {
        self.queue.clone()
    }
    #[must_use]
    pub fn sessions(&self) -> Option<std::sync::Arc<super::sessions::SessionTable>> {
        self.sessions.clone()
    }
    pub fn add_route(&mut self, method: String, pattern: String) -> Result<(), WebFailure> {
        if self.closed || self.stopping {
            return Err(WebFailure::ServerStoppingOrClosed);
        }
        if !valid_method(&method) || !valid_route_pattern(&pattern) {
            return Err(WebFailure::InvalidRoute("invalid route".into()));
        }
        self.routes.push(Route {
            method,
            pattern,
            order: self.routes.len(),
        });
        Ok(())
    }
    #[must_use]
    pub fn matched_route_pattern(&self, method: &str, path: &str) -> Option<String> {
        super::route_for_request(&self.routes, method, path)
            .map(|(route, _)| route.pattern().to_owned())
    }
    #[cfg(test)]
    pub(crate) fn start(&mut self) -> Result<(), WebFailure> {
        self.start_with_options(ServerOptions::default())
    }
    pub fn start_with_options(&mut self, options: ServerOptions) -> Result<(), WebFailure> {
        if self.closed || self.stopping {
            return Err(WebFailure::ServerStoppingOrClosed);
        }
        if self.started {
            return Err(WebFailure::ServerAlreadyStarted);
        }
        options.validate()?;
        self.options = options;
        self.rate_limiter = RateLimiter::new(&self.options);
        self.started = true;
        Ok(())
    }
    pub fn install_worker_pool(&mut self) -> Result<(), WebFailure> {
        if self.work_sender.is_some() {
            return Err(WebFailure::InvalidArgument(
                "server worker pool is already installed".into(),
            ));
        }
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(self.options.worker_count)
            .enable_io()
            .enable_time()
            .build()
            .map_err(|_| WebFailure::InvalidArgument("failed to start server runtime".into()))?;
        let (sender, receiver) = std::sync::mpsc::sync_channel(self.options.pending_work);
        let receiver = std::sync::Arc::new(std::sync::Mutex::new(receiver));
        let mut workers = Vec::with_capacity(self.options.worker_count);
        for index in 0..self.options.worker_count {
            let worker_receiver = std::sync::Arc::clone(&receiver);
            let exit_notice = self.drain_signal.notify_on_drop();
            let worker = std::thread::Builder::new()
                .name(format!("bnweb-worker-{index}"))
                .spawn(move || {
                    let _exit_notice = exit_notice;
                    loop {
                        let work = match worker_receiver.lock() {
                            Ok(receiver) => receiver.recv(),
                            Err(_) => return,
                        };
                        match work {
                            Ok(work) => {
                                let _ =
                                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
                            }
                            Err(_) => return,
                        }
                    }
                })
                .map_err(|_| {
                    WebFailure::InvalidArgument("failed to start server worker pool".into())
                })?;
            workers.push(worker);
        }
        self.work_sender = Some(sender);
        self.http_runtime = Some(std::sync::Arc::new(runtime));
        self.serial_gate = std::sync::Arc::new(tokio::sync::Semaphore::new(1));
        self.connection_workers.extend(workers);
        Ok(())
    }
    pub fn submit_connection_work(&self, work: ConnectionWork) -> Result<(), &'static str> {
        let sender = self
            .work_sender
            .as_ref()
            .ok_or("server worker pool is unavailable")?;
        sender.try_send(work).map_err(|error| match error {
            std::sync::mpsc::TrySendError::Full(_) => "server worker queue is full",
            std::sync::mpsc::TrySendError::Disconnected(_) => "server worker pool is unavailable",
        })
    }
    #[must_use]
    pub fn http_runtime(&self) -> Option<std::sync::Arc<tokio::runtime::Runtime>> {
        self.http_runtime.clone()
    }
    pub(crate) fn serial_gate(&self) -> std::sync::Arc<tokio::sync::Semaphore> {
        std::sync::Arc::clone(&self.serial_gate)
    }
    pub(crate) fn active_handler_tasks(&self) -> std::sync::Arc<super::HandlerTasks> {
        std::sync::Arc::clone(&self.active_handler_tasks)
    }
    /// What `Server.Stop` waits on: it is notified when a connection, handler
    /// task, worker or listener ends.
    #[must_use]
    pub fn drain_signal(&self) -> std::sync::Arc<super::DrainSignal> {
        std::sync::Arc::clone(&self.drain_signal)
    }
    #[cfg(test)]
    pub(crate) fn begin_handler_task(&self) {
        self.active_handler_tasks.begin();
    }
    pub(crate) fn try_begin_handler(&mut self) -> Result<(), &'static str> {
        if self.pending >= self.options.pending_work {
            return Err("server request queue is full");
        }
        self.pending += 1;
        Ok(())
    }
    pub(crate) fn finish_handler(&mut self) {
        self.pending = self.pending.saturating_sub(1);
        self.drain_signal.notify();
    }
    #[cfg(test)]
    pub(crate) fn finish_handler_task(&self) {
        self.active_handler_tasks.end();
    }
    pub(crate) fn begin_request(&mut self) -> Result<(), &'static str> {
        if !self.started || self.stopping || self.closed {
            return Err("server is not accepting requests");
        }
        if self.pending >= self.options.pending_work {
            ServerStats::increment(&mut self.stats.rejected);
            return Err("server request queue is full");
        }
        self.pending += 1;
        ServerStats::increment(&mut self.stats.accepted);
        ServerStats::increment(&mut self.stats.active);
        Ok(())
    }
    pub(crate) fn finish_request(&mut self) {
        self.pending = self.pending.saturating_sub(1);
        self.stats.active = self.stats.active.saturating_sub(1);
        ServerStats::increment(&mut self.stats.completed);
    }
    pub fn admit_connection(&mut self) -> Result<(), &'static str> {
        if !self.started || self.stopping || self.closed {
            return Err("server is not accepting connections");
        }
        if self.active_connections >= self.options.active_connections {
            return Err("server connection limit reached");
        }
        self.active_connections += 1;
        Ok(())
    }
    pub fn release_connection(&mut self) {
        self.active_connections = self.active_connections.saturating_sub(1);
        let _ = self.active_sockets.pop();
        self.drain_signal.notify();
    }
    #[must_use]
    pub fn active_connections(&self) -> usize {
        self.active_connections
    }
    #[must_use]
    pub fn pending_requests(&self) -> usize {
        self.pending
    }
    #[must_use]
    pub fn stats(&self) -> ServerStats {
        self.stats
    }
    pub(crate) fn record_request_failure(&mut self, timed_out: bool, rate_limited: bool) {
        if timed_out {
            ServerStats::increment(&mut self.stats.timed_out);
        }
        if !timed_out && !rate_limited {
            ServerStats::increment(&mut self.stats.failed);
        }
    }
    pub fn record_connection_error(&mut self, timed_out: bool) {
        self.record_request_failure(timed_out, false);
    }
    pub(crate) fn record_duration(&mut self, duration: std::time::Duration) {
        let milliseconds = u64::try_from(duration.as_millis()).unwrap_or(u64::MAX);
        self.stats.duration_total_ms = self.stats.duration_total_ms.saturating_add(milliseconds);
        self.stats.duration_max_ms = self.stats.duration_max_ms.max(milliseconds);
    }
    #[must_use]
    pub fn status(&self) -> ServerStatus {
        if self.failed.is_some() {
            ServerStatus::Failed
        } else if self.closed {
            ServerStatus::Stopped
        } else if self.stopping {
            ServerStatus::Draining
        } else if self.started {
            ServerStatus::Accepting
        } else {
            ServerStatus::Starting
        }
    }
    #[must_use]
    pub fn is_ready(&self) -> bool {
        self.status() == ServerStatus::Accepting
    }
    pub(crate) fn mark_failed(&mut self) {
        self.failed = Some(());
        self.started = false;
        self.stopping = true;
    }
    pub(crate) fn options(&self) -> ServerOptions {
        self.options.clone()
    }
    pub fn track_connection_socket(&mut self, stream: &bn_core_net::TcpStream) -> bool {
        if let Ok(clone) = stream.try_clone() {
            self.active_sockets.push(clone);
            true
        } else {
            self.release_connection();
            false
        }
    }
    pub(crate) fn cancel_connections(&self) {
        for stream in &self.active_sockets {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
    }
    pub fn install_listener(
        &mut self,
        listener: std::thread::JoinHandle<()>,
    ) -> Result<(), &'static str> {
        if self.listener.is_some() {
            return Err("server listener is already installed");
        }
        self.listener = Some(listener);
        Ok(())
    }
    #[cfg(test)]
    pub(crate) fn track_connection_worker(&mut self, worker: std::thread::JoinHandle<()>) {
        self.connection_workers.push(worker);
    }
    pub fn run_connection_worker<F>(state: &std::sync::Arc<std::sync::Mutex<Self>>, work: F)
    where
        F: FnOnce(),
    {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
        if let Ok(mut server) = state.lock() {
            server.release_connection();
        }
    }
    #[cfg(test)]
    pub(crate) fn tracked_worker_count(&self) -> usize {
        self.connection_workers.len()
    }
    #[cfg(test)]
    pub(crate) fn worker_capacity_available(&self) -> bool {
        self.connection_workers.len() < self.options.worker_count
    }
    pub(crate) fn reap_finished_workers(&mut self) {
        let mut unfinished = Vec::with_capacity(self.connection_workers.len());
        for worker in self.connection_workers.drain(..) {
            if worker.is_finished() {
                let _ = worker.join();
            } else {
                unfinished.push(worker);
            }
        }
        self.connection_workers = unfinished;
    }
    pub(crate) fn workers_finished(&mut self) -> bool {
        self.reap_finished_workers();
        self.connection_workers.is_empty()
    }
    pub(crate) fn begin_stop(&mut self, timeout_ms: i128) -> Result<(), WebFailure> {
        if !(1..=60_000).contains(&timeout_ms) {
            return Err(stop_timeout_outside_bounds());
        }
        if self.closed {
            return Ok(());
        }
        self.stopping = true;
        self.pending = 0;
        self.work_sender.take();
        self.http_runtime.take();
        // Requests still waiting for their turn answer 503.
        self.serial_gate.close();
        self.cancel_connections();
        self.started = false;
        Ok(())
    }
    pub(crate) fn finish_stop(&mut self) -> Result<(), StopPending> {
        if self.closed {
            return Ok(());
        }
        self.reap_finished_workers();
        if self.active_handler_tasks.running() != 0 {
            return Err(StopPending::Handlers);
        }
        if self.active_connections != 0 {
            return Err(StopPending::Connections);
        }
        Ok(())
    }
    pub(crate) fn take_listener(&mut self) -> Option<std::thread::JoinHandle<()>> {
        self.listener.take()
    }
    pub(crate) fn mark_closed(&mut self) {
        self.closed = true;
    }
    #[cfg(test)]
    pub(crate) fn stop(&mut self, timeout_ms: i128) -> Result<(), WebFailure> {
        self.begin_stop(timeout_ms)?;
        self.finish_stop().map_err(StopPending::failure)
    }
    #[cfg(test)]
    pub(crate) fn close(&mut self, timeout_ms: i128) -> Result<(), WebFailure> {
        self.stop(timeout_ms)?;
        self.closed = true;
        Ok(())
    }
    #[cfg(test)]
    pub(crate) fn routes(&self) -> &[Route] {
        &self.routes
    }
    #[must_use]
    pub fn is_stopping(&self) -> bool {
        self.stopping
    }
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.closed
    }
    pub fn dispatch<F>(&mut self, method: &str, path: &str, handler: F) -> Result<(), &'static str>
    where
        F: FnOnce(RouteOutcome<'_>),
    {
        self.dispatch_with_key(method, path, path, handler)
    }
    pub(crate) fn dispatch_with_key<F>(
        &mut self,
        method: &str,
        path: &str,
        key: &str,
        handler: F,
    ) -> Result<(), &'static str>
    where
        F: FnOnce(RouteOutcome<'_>),
    {
        self.dispatch_with_key_at(method, path, key, std::time::Instant::now(), handler)
    }
    pub(crate) fn dispatch_with_key_at<F>(
        &mut self,
        method: &str,
        path: &str,
        key: &str,
        now: std::time::Instant,
        handler: F,
    ) -> Result<(), &'static str>
    where
        F: FnOnce(RouteOutcome<'_>),
    {
        self.begin_request()?;
        let allowed = self.rate_limiter.allow(key, now);
        if allowed != 0 {
            self.finish_request();
            ServerStats::increment(&mut self.stats.rejected);
            ServerStats::increment(&mut self.stats.rate_limited);
            return Err("rate limit exceeded");
        }
        let outcome = dispatch_route(&self.routes, method, path);
        let started = std::time::Instant::now();
        handler(outcome);
        self.record_duration(started.elapsed());
        self.finish_request();
        Ok(())
    }
}

/// Spawns the background listener thread and attaches it to the server state.
pub fn spawn_listener_thread(
    state: &std::sync::Arc<std::sync::Mutex<ServerState>>,
    listener: bn_core_net::TcpListener,
    handler: crate::http::Handler,
    tls_config: Option<std::sync::Arc<rustls::ServerConfig>>,
) -> Result<(), WebFailure> {
    let accept_state = std::sync::Arc::clone(state);
    let exit_notice = accept_state
        .lock()
        .ok()
        .map(|server| server.drain_signal().notify_on_drop());
    let thread_name = if tls_config.is_some() {
        "bnweb-tls-listener"
    } else {
        "bnweb-listener"
    };
    let listener_handle = std::thread::Builder::new()
        .name(thread_name.into())
        .spawn(move || {
            let _exit_notice = exit_notice;
            loop {
                let stopped = accept_state
                    .lock()
                    .map_or(true, |server| server.is_stopping() || server.is_closed());
                if stopped {
                    break;
                }
                match listener.accept_timeout(std::time::Duration::from_millis(25)) {
                    Ok(Some(stream)) => {
                        let admitted = accept_state.lock().is_ok_and(|mut server| {
                            server.admit_connection().is_ok()
                                && server.track_connection_socket(&stream)
                        });
                        if !admitted {
                            continue;
                        }
                        let Some(http_runtime) = accept_state
                            .lock()
                            .ok()
                            .and_then(|server| server.http_runtime())
                        else {
                            if let Ok(mut server) = accept_state.lock() {
                                server.release_connection();
                            }
                            continue;
                        };
                        let connection_state = std::sync::Arc::clone(&accept_state);
                        let connection_handler = std::sync::Arc::clone(&handler);
                        let tls = tls_config.clone();
                        let work: ConnectionWork = Box::new(move || {
                            ServerState::run_connection_worker(&connection_state, || {
                                let result = if let Some(tls) = &tls {
                                    crate::http::serve_tls_connection_with_runtime(
                                        stream,
                                        std::sync::Arc::clone(&connection_state),
                                        std::sync::Arc::clone(tls),
                                        Some(connection_handler),
                                        &http_runtime,
                                    )
                                } else {
                                    crate::http::serve_connection_with_runtime(
                                        stream,
                                        std::sync::Arc::clone(&connection_state),
                                        Some(connection_handler),
                                        &http_runtime,
                                    )
                                };
                                if let Err(error) = result
                                    && let Ok(mut server) = connection_state.lock()
                                {
                                    server.record_connection_error(
                                        error.kind() == std::io::ErrorKind::TimedOut,
                                    );
                                }
                            });
                        });
                        if !accept_state
                            .lock()
                            .is_ok_and(|server| server.submit_connection_work(work).is_ok())
                            && let Ok(mut server) = accept_state.lock()
                        {
                            server.release_connection();
                        }
                    }
                    Ok(None) => {}
                    Err(_) => break,
                }
            }
        })
        .map_err(|_| {
            WebFailure::InvalidArgument(
                bn_catalog::text("web", "server.listener_spawn_failed").into(),
            )
        })?;
    state
        .lock()
        .map_err(|_| WebFailure::ServerStateUnavailable)?
        .install_listener(listener_handle)
        .map_err(|reason| WebFailure::InvalidArgument(reason.into()))
}

/// What still runs when a server is asked to finish stopping.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum StopPending {
    Handlers,
    Connections,
}

impl StopPending {
    /// The failure a program sees when the drain deadline passes with this
    /// work still running.
    pub(crate) fn failure(self) -> WebFailure {
        match self {
            Self::Handlers => {
                WebFailure::Timeout("server drain timed out with active handlers".into())
            }
            Self::Connections => WebFailure::WorkerDrainTimeout,
        }
    }
}

/// `Server.Stop` and `Close` take a timeout in `1..60000` ms.
pub(crate) fn stop_timeout_outside_bounds() -> WebFailure {
    WebFailure::Timeout("stop timeout is outside 1..60000 ms".into())
}
