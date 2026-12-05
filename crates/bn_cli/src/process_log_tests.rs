use super::{LogLevel, LogTarget, Path, ProcessLog, companion_log};

#[test]
fn level_filtering_preserves_order_and_redacts_secrets() {
    let mut log = ProcessLog::new(LogLevel::Info);
    log.event(LogLevel::Debug, "compile", "argv", "token=secret");
    log.event(LogLevel::Info, "compile", "start", "line one\nline two");
    log.event(LogLevel::Error, "compile", "fail", "exit=1");
    assert_eq!(log.lines().len(), 2);
    assert!(log.lines()[0].contains("line\\sone\\nline\\stwo"));
    assert!(log.lines()[1].contains("event=fail"));
    assert!(!log.lines().iter().any(|line| line.contains("secret")));
}

#[test]
fn writes_a_real_companion_file() {
    let directory = std::env::temp_dir().join(format!("bn-process-log-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    let path = directory.join("build.log");
    let mut log = ProcessLog::new(LogLevel::Debug);
    log.event(LogLevel::Info, "pipeline", "start", "target=native");
    log.write_to(&LogTarget::Explicit(path.clone()))
        .expect("write process log");
    let text = std::fs::read_to_string(&path).expect("read process log");
    assert!(text.contains("phase=pipeline"));
    assert!(text.ends_with('\n'));
    std::fs::remove_dir_all(directory).expect("remove process log directory");
}

/// The companion appends `.bnbuild.log`: it never equals the product,
/// not even a product named `*.log`, and keeps the product's extension.
#[test]
fn companion_log_appends_its_suffix() {
    let directory = std::env::temp_dir().join(format!("bn-companion-{}", std::process::id()));
    assert_eq!(
        companion_log(&directory.join("hello")),
        Some(directory.join("hello.bnbuild.log"))
    );
    assert_eq!(
        companion_log(&directory.join("result.log")),
        Some(directory.join("result.log.bnbuild.log"))
    );
    assert_eq!(
        companion_log(&directory.join("app.exe")),
        Some(directory.join("app.exe.bnbuild.log"))
    );
}

/// A product that is not a regular file (the null device, a directory) has
/// no companion log: nothing is written beside it.
#[test]
fn special_products_have_no_companion_log() {
    assert_eq!(companion_log(&std::env::temp_dir()), None);
    let null_device = if cfg!(windows) { "NUL" } else { "/dev/null" };
    assert_eq!(companion_log(Path::new(null_device)), None);
}

/// The log never follows a symlink: a planted link cannot redirect the
/// write to another file (the FIFO case is in `tests/process_log.rs`).
#[cfg(unix)]
#[test]
fn the_log_refuses_symlinks() {
    let directory = std::env::temp_dir().join(format!("bn-log-links-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).expect("create directory");
    let victim = directory.join("victim.txt");
    std::fs::write(&victim, "keep").expect("write victim");
    let link = directory.join("planted.bnbuild.log");
    std::os::unix::fs::symlink(&victim, &link).expect("plant symlink");
    let mut log = ProcessLog::new(LogLevel::Debug);
    log.event(LogLevel::Info, "pipeline", "start", "x");
    assert!(log.write_to(&LogTarget::Companion(link)).is_err());
    assert_eq!(
        std::fs::read_to_string(&victim).expect("read victim"),
        "keep"
    );

    std::fs::remove_dir_all(directory).expect("remove directory");
}
