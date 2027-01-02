//! Structured companion process logs shared by Basic Next command-line tools.

use std::{
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum LogLevel {
    Error,
    Warn,
    Info,
    Debug,
}

impl LogLevel {
    /// Parses a configured process-log level.
    ///
    /// # Errors
    ///
    /// Returns an error when `value` is not an accepted level spelling.
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "error" => Ok(Self::Error),
            "warn" | "warning" => Ok(Self::Warn),
            "info" => Ok(Self::Info),
            "debug" => Ok(Self::Debug),
            _ => Err(format!(
                "--log-level expects error, warn, info, or debug (got {value})"
            )),
        }
    }

    const fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warn => "warn",
            Self::Info => "info",
            Self::Debug => "debug",
        }
    }
}

#[derive(Debug)]
pub struct ProcessLog {
    level: LogLevel,
    lines: Vec<String>,
    warning_count: usize,
}

impl ProcessLog {
    #[must_use]
    pub const fn new(level: LogLevel) -> Self {
        Self {
            level,
            lines: Vec::new(),
            warning_count: 0,
        }
    }

    pub(crate) fn record_warning(&mut self) {
        self.warning_count = self.warning_count.saturating_add(1);
    }

    #[must_use]
    pub const fn warning_count(&self) -> usize {
        self.warning_count
    }

    pub fn event(&mut self, level: LogLevel, phase: &str, event: &str, detail: impl AsRef<str>) {
        if level > self.level {
            return;
        }
        self.lines.push(format!(
            "level={} phase={} event={} detail={}",
            level.as_str(),
            field(phase),
            field(event),
            field(&redact(detail.as_ref()))
        ));
    }

    /// Writes the filtered events to `target`: a path the user named (its
    /// directories are created) or the companion beside the product (they
    /// exist). Either way the file is opened without following a symlink
    /// and must be a regular file.
    ///
    /// # Errors
    ///
    /// Returns an I/O error when a directory cannot be created, the path is
    /// a symlink or not a regular file, or the file cannot be written.
    pub fn write_to(&self, target: &LogTarget) -> io::Result<()> {
        if let LogTarget::Explicit(path) = target
            && let Some(parent) = path.parent()
        {
            fs::create_dir_all(parent)?;
        }
        let mut file = open_regular_file(target.path())?;
        file.write_all(
            (self.lines.join("\n") + if self.lines.is_empty() { "" } else { "\n" }).as_bytes(),
        )
    }

    /// Writes the log to `path` when one is configured, reporting a failure
    /// on stderr. Returns `true` when the write failed.
    #[must_use]
    pub fn finish(&self, target: Option<&LogTarget>) -> bool {
        let Some(target) = target else {
            return false;
        };
        if let Err(error) = self.write_to(target) {
            crate::error_line!(
                "{}",
                crate::diagnostics::tool_diagnostic(
                    bn_diag::DiagId::PROCESS_LOG_WRITE,
                    format!(
                        "cannot write process log {}: {error}",
                        target.path().display()
                    ),
                    bn_diag::Catalog::embedded_global(),
                )
            );
            return true;
        }
        false
    }

    /// Mirrors every frontend warning as a `diagnostic emit` event.
    pub fn mirror_frontend_diagnostics(&mut self, frontend: &bn_frontend::prepare::Prepared) {
        for diagnostic in &frontend.warnings {
            self.record_warning();
            self.event(
                LogLevel::Warn,
                "diagnostic",
                "emit",
                bn_catalog::fill(
                    "cli",
                    "log.diagnostic_position",
                    &[
                        ("code", &diagnostic.diagnostic.code),
                        ("source", &diagnostic.module.0),
                        ("line", &diagnostic.diagnostic.span.start().line),
                        ("column", &diagnostic.diagnostic.span.start().column),
                    ],
                ),
            );
        }
    }

    #[cfg(test)]
    fn lines(&self) -> &[String] {
        &self.lines
    }
}

fn field(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace(' ', "\\s")
}

fn redact(value: &str) -> String {
    let lower = value.to_ascii_lowercase();
    if [
        "token=",
        "password=",
        "passwd=",
        "cookie=",
        "authorization=",
        "request_body=",
        "private_key=",
    ]
    .iter()
    .any(|key| lower.contains(key))
    {
        return "[REDACTED]".into();
    }
    value.into()
}

/// Where the process log goes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LogTarget {
    /// `--log-file` or `[logging] file`: the user named it.
    Explicit(PathBuf),
    /// `<product>.bnbuild.log`, beside the product the build writes.
    Companion(PathBuf),
}

impl LogTarget {
    #[must_use]
    pub fn path(&self) -> &Path {
        match self {
            Self::Explicit(path) | Self::Companion(path) => path,
        }
    }
}

/// The companion log of `product`: its file name with `.bnbuild.log`
/// appended, so it never equals the product and keeps the product's own
/// extension. `None` when `product` exists and is not a regular file
/// (`/dev/null`, a device, a FIFO, a directory): there is no product to sit
/// beside. A product not written yet (a failed build) still gets its log.
#[must_use]
pub fn companion_log(product: &Path) -> Option<PathBuf> {
    // Only a regular file or a product not written yet: a device the system
    // cannot describe (Windows `NUL` fails `symlink_metadata` with an error
    // other than `NotFound`) is not a product either.
    match fs::symlink_metadata(product) {
        Ok(metadata) if metadata.file_type().is_file() => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        _ => return None,
    }
    let mut name = product.file_name()?.to_os_string();
    name.push(".bnbuild.log");
    Some(product.with_file_name(name))
}

/// Opens `path` for writing without following a symlink and without
/// blocking on a FIFO, accepts only a regular file, then truncates it.
fn open_regular_file(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        // FILE_FLAG_OPEN_REPARSE_POINT: a symlink is opened itself, never
        // its target; the regular-file check below then refuses it.
        options.custom_flags(0x0020_0000);
    }
    let file = options.open(path)?;
    if !file.metadata()?.file_type().is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the log path is not a regular file",
        ));
    }
    file.set_len(0)?;
    Ok(file)
}

#[cfg(test)]
#[path = "process_log_tests.rs"]
mod tests;
