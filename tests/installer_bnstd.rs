// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The installer of this system offers the standard libraries: it installs a
//! package that fits, refuses any other and says why, and leaves no file behind.
//! The package holds a small library with a real provider.

#![allow(
    clippy::disallowed_methods,
    clippy::expect_used,
    clippy::let_underscore_must_use,
    clippy::panic,
    unreachable_pub,
    reason = "integration tests and test helpers"
)]

#[path = "support/mod.rs"]
mod support;

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use bn_ir::binding::{
    AbiType, BINDING_FORMAT_VERSION, BindingTable, MemberBinding, NativeBinding, Receiver,
    ResultConvention, compute_interface_hash,
};
use sha2::{Digest, Sha256};
use support::native_provider::{
    compile_shared_provider, compile_static_provider, format_hash_initializer, header_path,
    shared_lib_name, static_lib_name, target_dir,
};
use support::{ProcessOutput, TestDir, executable_path, run, runtime_archive, workspace_root};

const TIMEOUT: Duration = Duration::from_secs(120);
const EXE: &str = std::env::consts::EXE_SUFFIX;
const ARCHIVE: &str = "vendor_sum";
const RECORD: &str = "share/bn/bnstd.release";
/// The texts that the licenses of the code inside the libraries ask for.
const LICENSE: &str = "share/bn/licenses/bnstd-rust-crates.txt";
const CORE_LICENSE: &str = "share/bn/licenses/rust-crates.txt";
/// The C header that native libraries are built with.
const HEADER: &str = "share/bn/include/bn_abi.h";
const MODULE_SOURCE: &str = "EXPORT CLASS Sum\n    PUBLIC STATIC FUNCTION Pair(a AS INTEGER, b AS INTEGER) AS INTEGER\n    END FUNCTION\nEND CLASS\n";
const BINDING_SOURCE: &str =
    "binding\t2\nabi\t0\narchive\tvendor_sum\nsymbol\tSum.Pair\tvendor_sum_pair\n";
const PROGRAM: &str = "IMPORT VendorSum AS V\n\nFUNCTION Start() AS VOID\n    PRINT V.Sum.Pair(19, 23)\nEND FUNCTION\n";
const WITH: &str = "--with-bnstd";
const WITHOUT: &str = "--without-bnstd";

/// The version of the toolchain under test.
const VERSION: &str = env!("CARGO_PKG_VERSION");

fn provider_source() -> String {
    let mut table = BindingTable {
        version: BINDING_FORMAT_VERSION,
        abi: Some(0),
        archive: ARCHIVE.to_owned(),
        ..BindingTable::default()
    };
    table.members.insert(
        "Sum.Pair".to_owned(),
        MemberBinding::Native(NativeBinding {
            symbol: "vendor_sum_pair".to_owned(),
            parameters: vec![AbiType::Int32, AbiType::Int32],
            result: ResultConvention::Value(AbiType::Int32),
            receiver: Receiver::Static,
            stops: Vec::new(),
            declared_parameters: Vec::new(),
            declared_result: "INTEGER".to_owned(),
        }),
    );
    let hash = format_hash_initializer(&compute_interface_hash(&table, &[]));
    format!(
        "#include <stdint.h>\n#include \"bn_abi.h\"\n#ifdef _WIN32\n#define BN_EXPORT __declspec(dllexport)\n#else\n#define BN_EXPORT __attribute__((visibility(\"default\")))\n#endif\nBN_EXPORT int32_t vendor_sum_pair(const bn_ctx *ctx, int32_t a, int32_t b) {{ (void)ctx; return a + b; }}\nBN_EXPORT const bn_library_info bn_vendor_sum_library_info = {{ 0u, {{{hash}}} }};\n"
    )
}

/// A path as the tools of Git Bash read it on Windows.
fn shell_path(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    text.strip_prefix("//?/").unwrap_or(&text).to_owned()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).replace("\r\n", "\n")
}

/// A checkout with the tools of this build as its release, and a release of
/// the libraries beside it.
struct Setup {
    directory: TestDir,
}

impl Setup {
    fn new(label: &str) -> Self {
        let directory = TestDir::new(label).expect("a directory");
        let built = directory.join("checkout/target/release");
        fs::create_dir_all(&built).expect("the release folder");
        fs::create_dir_all(directory.join("checkout/scripts")).expect("the scripts");
        fs::create_dir_all(directory.join("checkout/crates/bni")).expect("the layout's mark");
        fs::write(directory.join("checkout/Cargo.toml"), "").expect("the checkout's mark");
        let license = directory.join("checkout").join(CORE_LICENSE);
        fs::create_dir_all(license.parent().expect("a folder")).expect("the licenses");
        fs::write(license, "The license of another crate.\n").expect("a license");
        let header = directory.join("checkout").join(HEADER);
        fs::create_dir_all(header.parent().expect("a folder")).expect("the header folder");
        fs::copy(workspace_root().join(HEADER), header).expect("copy the header");
        for script in ["install.sh", "install.ps1"] {
            let from = workspace_root().join("scripts").join(script);
            fs::copy(from, directory.join("checkout/scripts").join(script)).expect("copy a script");
        }
        let runtime = runtime_archive("bn_rt");
        let tools = [executable_path("bni"), executable_path("bnc"), runtime];
        for from in tools {
            let to = built.join(from.file_name().expect("a name"));
            // A link when the two folders share a disk: the tools are large.
            if fs::hard_link(&from, &to).is_err() {
                fs::copy(&from, &to).expect("copy a tool");
            }
        }
        let setup = Self { directory };
        setup.build_libraries();
        setup.pack(VERSION);
        setup
    }

    fn path(&self, name: &str) -> PathBuf {
        self.directory.join(name)
    }

    fn package(&self) -> PathBuf {
        self.path(&format!("release/bnstd-{}.tar.gz", target_dir()))
    }

    fn build_libraries(&self) {
        let modules = self.path("package/share/bn/modules/bn");
        let archives = self.path("package/share/bn/lib");
        let shared = self.path("package/lib").join(target_dir());
        let work = self.path("work");
        for folder in [&modules, &archives, &shared, &work, &self.path("release")] {
            fs::create_dir_all(folder).expect("a folder of the package");
        }
        fs::write(modules.join("VendorSum.bn"), MODULE_SOURCE).expect("the module");
        fs::write(modules.join("VendorSum.binding"), BINDING_SOURCE).expect("the descriptor");
        let (header, source) = (header_path(), provider_source());
        let code = work.join("provider.c");
        let object = work.join(shared_lib_name(ARCHIVE));
        compile_shared_provider(&header, &code, &source, &object);
        // Beside the object, Windows leaves an import library.
        fs::copy(&object, shared.join(shared_lib_name(ARCHIVE))).expect("the shared object");
        let archive = archives.join(static_lib_name(ARCHIVE));
        compile_static_provider(&header, &code, &source, &work, &archive);
        let license = self.path("package").join(LICENSE);
        fs::create_dir_all(license.parent().expect("a folder")).expect("the licenses");
        fs::write(license, "The license of a crate.\n").expect("a license");
    }

    /// Writes the record of the files in the package, built with `core`, then the
    /// package and its checksum.
    fn pack(&self, core: &str) {
        let root = self.path("package");
        let mut record = format!("version\t1.2.3\ncore\t{core}\n");
        for file in files(&root).iter().filter(|file| *file != RECORD) {
            record.push_str("file\t");
            record.push_str(file);
            record.push('\n');
        }
        fs::write(root.join(RECORD), record).expect("the record");
        self.archive();
    }

    /// The package of the folder as it is, and its checksum.
    fn archive(&self) {
        let package = self.package();
        let mut tar = Command::new("bash");
        tar.args([
            "-c",
            "cd \"$1\" && COPYFILE_DISABLE=1 tar -czf - * > \"$2\"",
            "pack",
        ])
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .arg(shell_path(&self.path("package")))
        .arg(shell_path(&package));
        let packed = run(&mut tar, None, TIMEOUT).expect("run tar");
        assert!(packed.status.success(), "{}", text(&packed.stderr));
        self.checksum();
    }

    /// Writes the checksum of the package as it is.
    fn checksum(&self) {
        let package = self.package();
        let digest = format!(
            "{:x}",
            Sha256::digest(fs::read(&package).expect("read the package"))
        );
        let name = package.file_name().expect("a name").to_string_lossy();
        fs::write(
            self.path("release/SHA256SUMS"),
            format!("{digest}  {name}\n"),
        )
        .expect("the checksums");
    }

    fn settings(&self, command: &mut Command) {
        for name in [
            "PREFIX",
            "BN_PREFIX",
            "BN_HOME",
            "BN_HOST_CONFIG",
            "BN_LIBRARY_PATH",
            "BN_RT_LIB",
            "BNSTD_VERSION",
        ] {
            command.env_remove(name);
        }
        command
            .env("BN_STATE_DIR", self.path("state"))
            .env("BNSTD_RELEASE_BASE", self.path("release"))
            .current_dir(self.directory.path());
    }

    fn installer(&self, options: &[&str]) -> Command {
        self.installer_at(&self.path("prefix"), options)
    }

    fn installer_at(&self, prefix: &Path, options: &[&str]) -> Command {
        let mut command = if cfg!(windows) {
            let mut command = Command::new("powershell");
            command
                .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
                .arg(self.path("checkout/scripts/install.ps1"))
                .args(["-NoBuild", "-NoPathUpdate", "-Prefix"]);
            command
        } else {
            let mut command = Command::new("bash");
            command
                .arg(self.path("checkout/scripts/install.sh"))
                .args(["--no-build", "--prefix"]);
            command
        };
        command.arg(prefix).args(options);
        self.settings(&mut command);
        command
    }

    fn install(&self, options: &[&str]) -> ProcessOutput {
        run(&mut self.installer(options), None, TIMEOUT).expect("run the installer")
    }

    fn uninstall(&self) {
        let mut command = if cfg!(windows) {
            let mut command = Command::new("powershell");
            command
                .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
                .arg(self.path("state/uninstall.ps1"));
            command
        } else {
            let mut command = Command::new("bash");
            command.arg(self.path("state/uninstall.sh"));
            command
        };
        let done = run(&mut command, None, TIMEOUT).expect("run the uninstaller");
        assert!(done.status.success(), "{}", text(&done.stderr));
        let left = files(&self.path("prefix"));
        assert!(left.is_empty(), "the uninstall left {left:?}");
        let record = self.path("state/install.manifest");
        assert!(!record.exists(), "the uninstall left its record");
    }

    /// Whether the installed prefix has the language, and the files it has of
    /// the package.
    fn installed(&self) -> (bool, BTreeSet<String>) {
        let found = files(&self.path("prefix"));
        let package = files(&self.path("package"));
        let language = [&format!("bin/bni{EXE}"), CORE_LICENSE, HEADER]
            .iter()
            .all(|path| found.contains(*path));
        (language, found.intersection(&package).cloned().collect())
    }

    /// What a program that uses the library prints with the installed tools:
    /// `bni`, and `bnc` with the library linked in and loaded.
    fn outputs(&self) -> [String; 3] {
        let folder = self.path("program");
        fs::create_dir_all(&folder).expect("the program's folder");
        let main = folder.join("main.bn");
        fs::write(&main, PROGRAM).expect("the program");
        let shared = self.path("prefix/lib").join(target_dir());
        let beside = folder.join("lib").join(target_dir());
        fs::create_dir_all(&beside).expect("the program's libraries");
        let object = shared_lib_name(ARCHIVE);
        fs::copy(shared.join(&object), beside.join(&object)).expect("the shared object");
        let printed = |program: PathBuf, arguments: &[&str]| {
            let mut command = Command::new(program);
            self.settings(&mut command);
            command.args(arguments).current_dir(&folder);
            let output = run(&mut command, None, TIMEOUT).expect("run a tool");
            assert!(
                output.status.success(),
                "{arguments:?}: {}",
                text(&output.stderr)
            );
            text(&output.stdout)
        };
        let tool = |name: &str| self.path("prefix/bin").join(format!("{name}{EXE}"));
        let (linked, loaded) = (format!("linked{EXE}"), format!("loaded{EXE}"));
        printed(tool("bnc"), &["main.bn", "-o", &linked]);
        printed(
            tool("bnc"),
            &["--dynamic-libraries", "main.bn", "-o", &loaded],
        );
        [
            printed(tool("bni"), &["run", "main.bn"]),
            printed(folder.join(linked), &[]),
            printed(folder.join(loaded), &[]),
        ]
    }

    /// The installer refuses the package, says `reason`, and installs the language.
    fn refuses(&self, reason: &str) {
        let output = self.install(&[WITH]);
        let said = text(&output.stdout);
        assert_eq!(
            output.status.code(),
            Some(1),
            "{reason}: {said}{}",
            text(&output.stderr)
        );
        assert!(
            said.contains(&format!(
                "the standard libraries are not installed: {reason}"
            )),
            "{reason}: {said}{}",
            text(&output.stderr)
        );
        assert_eq!(self.installed(), (true, BTreeSet::new()), "{reason}");
        self.uninstall();
    }
}

/// The files below `root`, relative to it.
fn files(root: &Path) -> BTreeSet<String> {
    let (mut found, mut folders) = (BTreeSet::new(), vec![root.to_path_buf()]);
    while let Some(folder) = folders.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries {
            let path = entry.expect("an entry").path();
            if path.is_dir() && !path.is_symlink() {
                folders.push(path);
            } else {
                let path = path.strip_prefix(root).expect("a path below the root");
                found.insert(path.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    found
}

#[test]
fn a_package_that_fits_is_installed_replaced_and_removed() {
    let setup = Setup::new("installer-fits");
    let everything = files(&setup.path("package"));
    for _ in 0..2 {
        let output = setup.install(&[WITH]);
        assert!(
            output.status.success(),
            "{}{}",
            text(&output.stdout),
            text(&output.stderr)
        );
        assert_eq!(setup.installed(), (true, everything.clone()));
    }
    assert_eq!(setup.outputs(), ["42\n", "42\n", "42\n"]);
    // An install without the libraries takes those of the previous one away.
    let output = setup.install(&[WITHOUT]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(setup.installed(), (true, BTreeSet::new()));
    let output = setup.install(&[WITH]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    setup.uninstall();
}

/// Windows gives a folder a second, short name, and a prefix may come with it.
#[cfg(windows)]
#[test]
fn a_prefix_by_its_short_name_is_replaced_too() {
    const SHORT: &str =
        "& { (New-Object -ComObject Scripting.FileSystemObject).GetFolder($args[0]).ShortPath }";
    let setup = Setup::new("installer-short");
    let prefix = setup.path("prefix");
    fs::create_dir_all(&prefix).expect("the prefix");
    let mut command = Command::new("powershell");
    command.args(["-NoProfile", "-Command", SHORT]).arg(&prefix);
    let answer = run(&mut command, None, TIMEOUT).expect("ask for the short name");
    let short = PathBuf::from(text(&answer.stdout).trim());
    assert_ne!(short, prefix, "the volume keeps no short names");
    for (option, libraries) in [(WITH, true), (WITHOUT, false)] {
        let output = run(&mut setup.installer_at(&short, &[option]), None, TIMEOUT)
            .expect("run the installer");
        assert!(output.status.success(), "{}", text(&output.stderr));
        let (language, found) = setup.installed();
        assert!(language);
        assert_eq!(!found.is_empty(), libraries, "{found:?}");
    }
    setup.uninstall();
}

#[test]
fn a_package_that_cannot_be_trusted_is_refused() {
    let setup = Setup::new("installer-refuses");
    let package = setup.package();
    let name = package
        .file_name()
        .expect("a name")
        .to_string_lossy()
        .into_owned();
    let sums = setup.path("release/SHA256SUMS");

    let good = fs::read(&package).expect("the package");
    let mut changed = good.clone();
    changed.push(0);
    fs::write(&package, changed).expect("change the package");
    setup.refuses(&format!("SHA-256 mismatch for {name}"));
    fs::remove_file(&package).expect("remove the package");
    setup.refuses(&format!("no {name} at "));
    fs::write(&package, good).expect("restore the package");
    fs::write(&sums, "0000  another.tar.gz\n").expect("change the checksums");
    setup.refuses(&format!("{name} is absent from SHA256SUMS"));
    fs::remove_file(&sums).expect("remove the checksums");
    setup.refuses("no SHA256SUMS at ");

    // A file the record does not name, then one that it names in a place that is
    // not the libraries'.
    let stray = setup.path("package/bin/other");
    fs::create_dir_all(stray.parent().expect("a folder")).expect("a folder");
    fs::write(&stray, "not a tool").expect("a stray file");
    setup.archive();
    setup.refuses(&format!("the files of {name} differ from its list"));
    setup.pack(VERSION);
    setup.refuses(&format!("{name} holds an unexpected file: bin/other"));
}

#[test]
fn a_package_for_another_version_is_refused() {
    let setup = Setup::new("installer-version");
    let numbers: Vec<u32> = VERSION
        .split('.')
        .map(|part| part.parse().expect("a number"))
        .collect();
    let [major, minor, patch] = numbers[..] else {
        panic!("{VERSION} is not MAJOR.MINOR.PATCH");
    };
    for core in [
        format!("{major}.{minor}.{}", patch + 1),
        format!("{major}.{}.{patch}", minor + 1),
        format!("{}.{minor}.{patch}", major + 1),
    ] {
        setup.pack(&core);
        setup.refuses(&format!(
            "the package was built with Basic Next {core} and does not fit {VERSION}"
        ));
    }
    setup.pack(&format!("{major}.{minor}.0"));
    let output = setup.install(&[WITH]);
    assert!(
        output.status.success(),
        "{}{}",
        text(&output.stdout),
        text(&output.stderr)
    );
    setup.uninstall();
}

#[cfg(unix)]
#[test]
fn a_link_in_the_package_is_refused() {
    let setup = Setup::new("installer-link");
    let link = setup.path("package/share/bn/modules/bn/Link.bn");
    std::os::unix::fs::symlink("/etc/hosts", link).expect("a link");
    setup.pack(VERSION);
    setup.refuses(&format!(
        "{} holds an unexpected file: share/bn/modules/bn/Link.bn",
        setup
            .package()
            .file_name()
            .expect("a name")
            .to_string_lossy()
    ));
}

/// `installer` in a session of its own, which has no terminal until `prepare`,
/// Perl code, opens one.
fn in_a_session(prepare: &str, setup: &Setup, installer: &Command) -> Command {
    let mut command = Command::new("perl");
    command
        .args(["-MPOSIX", "-e"])
        .arg(format!(
            "if (my $child = fork) {{ waitpid $child, 0; exit($? >> 8) }} \
             POSIX::setsid(); {prepare} exec @ARGV or exit 127"
        ))
        .arg(installer.get_program())
        .args(installer.get_args());
    setup.settings(&mut command);
    command
}

/// A tar entry without contents: `kind` is `2` for a link and `6` for a pipe.
fn odd_entry(name: &str, kind: u8, target: &str) -> [u8; 512] {
    const CHECKSUM: std::ops::Range<usize> = 148..156;
    let mut header = [0_u8; 512];
    let mut put = |at: usize, text: &str| {
        header[at..at + text.len()].copy_from_slice(text.as_bytes());
    };
    put(0, name);
    put(100, "0000644\0");
    put(108, "0000000\0");
    put(116, "0000000\0");
    put(124, "00000000000\0");
    put(136, "00000000000\0");
    put(157, target);
    put(257, "ustar\x0000");
    header[156] = kind;
    header[CHECKSUM].fill(b' ');
    let sum: u32 = header.iter().map(|byte| u32::from(*byte)).sum();
    header[CHECKSUM].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    header
}

/// The record names the entry, so only its type can refuse it.
#[test]
fn an_entry_that_is_not_a_file_is_refused() {
    let setup = Setup::new("installer-entries");
    let name = format!("share/bn/lib/{}", static_lib_name("odd"));
    let mut record = fs::read_to_string(setup.path("package").join(RECORD)).expect("the record");
    record.push_str("file\t");
    record.push_str(&name);
    record.push('\n');
    fs::write(setup.path("package").join(RECORD), record).expect("the record");
    for (kind, target) in [(b'2', "bn_rt"), (b'6', "")] {
        let mut entry = odd_entry(&name, kind, target).to_vec();
        entry.resize(512 + 1024, 0);
        fs::write(setup.path("odd.tar"), entry).expect("the entry");
        // The odd entry, then those of the package.
        let pack = "cd \"$1\" && COPYFILE_DISABLE=1 tar -cf - * > \"$2\" && head -c 512 \"$3\" > \"$2.one\" && cat \"$2\" >> \"$2.one\" && gzip -c \"$2.one\" > \"$4\"";
        let mut command = Command::new("bash");
        command
            .args(["-c", pack, "pack"])
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .arg(shell_path(&setup.path("package")))
            .arg(shell_path(&setup.path("all.tar")))
            .arg(shell_path(&setup.path("odd.tar")))
            .arg(shell_path(&setup.package()));
        let packed = run(&mut command, None, TIMEOUT).expect("run tar");
        assert!(packed.status.success(), "{}", text(&packed.stderr));
        setup.checksum();
        let package = setup.package();
        let package = package.file_name().expect("a name").to_string_lossy();
        setup.refuses(&format!("{package} holds an unexpected file: {name}"));
    }
}

/// The language's own modules are not the package's to replace.
#[test]
fn a_package_that_holds_a_module_of_the_language_is_refused() {
    let setup = Setup::new("installer-module");
    let own = setup.path("checkout/modules/bn");
    fs::create_dir_all(&own).expect("the language's modules");
    fs::write(own.join("VendorSum.bn"), "EXPORT CLASS Other\nEND CLASS\n").expect("a module");
    let refused = |name: &str| {
        let output = setup.install(&[WITH]);
        let said = text(&output.stdout);
        assert_eq!(output.status.code(), Some(1), "{said}");
        let reason = format!("holds an unexpected file: share/bn/modules/bn/{name}");
        assert!(said.contains(&reason), "{said}");
    };
    refused("VendorSum.");
    // The descriptor alone would tell the language's module what to load.
    let source = "share/bn/modules/bn/VendorSum.bn";
    fs::remove_file(setup.path("package").join(source)).expect("the package's module");
    let record = setup.path("package").join(RECORD);
    let listed = fs::read_to_string(&record).expect("the record");
    fs::write(&record, listed.replace(&format!("file\t{source}\n"), "")).expect("the record");
    setup.archive();
    refused("VendorSum.binding");
    let installed = fs::read_to_string(setup.path("prefix/share/bn/modules/bn/VendorSum.bn"));
    assert!(
        installed.expect("the module").contains("Other"),
        "it was replaced"
    );
    setup.uninstall();
}

/// A folder of the package that nobody may write is no reason to leave it
/// behind, and a variable of the caller names no folder of the installer.
#[cfg(unix)]
#[test]
fn the_installer_removes_its_own_folders_only() {
    use std::os::unix::fs::PermissionsExt as _;

    let setup = Setup::new("installer-cleaning");
    let folder = setup.path("package/share/bn/lib");
    let allow = |mode| fs::set_permissions(&folder, fs::Permissions::from_mode(mode));
    allow(0o555).expect("the mode of the folder");
    setup.archive();
    allow(0o755).expect("the mode of the folder");
    let of_the_caller = setup.path("of-the-caller");
    fs::create_dir_all(&of_the_caller).expect("a folder");
    fs::write(of_the_caller.join("notes"), "kept").expect("a file");
    let temporary = setup.path("temporary");
    fs::create_dir_all(&temporary).expect("a folder");
    let mut installer = setup.installer(&[WITH]);
    installer
        .env("work", &of_the_caller)
        .env("bnstd_dir", &of_the_caller)
        .env("TMPDIR", &temporary);
    let output = run(&mut installer, None, TIMEOUT).expect("run the installer");
    assert!(of_the_caller.join("notes").exists(), "it was removed");
    let left: Vec<_> = fs::read_dir(&temporary).expect("the folder").collect();
    // What is left has the folder's mode; the test's own cleaning needs another.
    let mut open = Command::new("chmod");
    let opened = run(open.args(["-R", "u+rwx"]).arg(&temporary), None, TIMEOUT);
    assert!(opened.expect("run chmod").status.success());
    assert!(left.is_empty(), "{left:?}");
    assert!(output.status.success(), "{}", text(&output.stderr));
    setup.uninstall();
}

/// Without a terminal and without an option there is no one to ask.
#[test]
fn an_install_that_cannot_ask_leaves_the_libraries_out() {
    let setup = Setup::new("installer-silent");
    let installer = setup.installer(&[]);
    let mut command = if cfg!(windows) {
        installer
    } else {
        in_a_session("", &setup, &installer)
    };
    let output = run(&mut command, None, TIMEOUT).expect("run the installer");
    let said = text(&output.stdout);
    assert!(output.status.success(), "{said}{}", text(&output.stderr));
    assert!(
        said.contains("the standard libraries are not installed (use "),
        "{said}"
    );
    assert_eq!(setup.installed(), (true, BTreeSet::new()));
    setup.uninstall();
}

#[cfg(unix)]
#[path = "support/pty.rs"]
mod pty;

#[cfg(unix)]
#[test]
fn the_question_takes_yes_by_default() {
    use std::io::Write as _;

    // The first terminal that the leader of a session opens becomes its own.
    let terminal = "open(my $terminal, '+<', POSIX::ttyname(0)) or exit 126;";
    let setup = Setup::new("installer-asks");
    let everything = files(&setup.path("package"));
    for (answer, expected) in [("\n", &everything), ("maybe\nn\n", &BTreeSet::new())] {
        let (mut keyboard, screen) = pty::open_pair();
        keyboard
            .write_all(answer.as_bytes())
            .expect("type the answer");
        let mut command = in_a_session(terminal, &setup, &setup.installer(&[]));
        command.stdin(screen);
        // The installer cannot end before its terminal is read. The read ends,
        // with an error on Linux, when no one has the terminal open.
        let reader = std::thread::spawn(move || {
            let mut shown = Vec::new();
            let _ = std::io::copy(&mut keyboard, &mut shown);
            text(&shown)
        });
        let output = command.output().expect("run the installer");
        drop(command);
        let shown = reader.join().expect("read the terminal");
        let said = text(&output.stdout);
        assert!(output.status.success(), "{said}{}", text(&output.stderr));
        assert!(shown.contains("Install the standard libraries"), "{shown}");
        assert_eq!(&setup.installed().1, expected, "{answer:?}: {said}");
    }
    setup.uninstall();
}

/// The licenses of the language are its own: a package never replaces one.
#[test]
fn a_package_with_a_license_of_the_language_is_refused() {
    let setup = Setup::new("installer-core-license");
    let own = setup.path("package").join(CORE_LICENSE);
    fs::write(own, "Another text.\n").expect("a license");
    setup.pack(VERSION);
    let output = setup.install(&[WITH]);
    let said = text(&output.stdout);
    assert_eq!(output.status.code(), Some(1), "{said}");
    assert!(
        said.contains(&format!("holds an unexpected file: {CORE_LICENSE}")),
        "{said}"
    );
    let installed = fs::read_to_string(setup.path("prefix").join(CORE_LICENSE));
    assert_eq!(
        installed.expect("the license"),
        "The license of another crate.\n"
    );
    setup.uninstall();
}

/// A link in the sources names a file outside them, which an install with more
/// rights would publish.
#[cfg(unix)]
#[test]
fn a_link_in_the_sources_is_not_installed() {
    let setup = Setup::new("installer-links");
    let private = setup.path("private");
    fs::write(&private, "private\n").expect("a private file");
    let links = [
        "share/bn/licenses/link.txt",
        "modules/bn/Link.bn",
        "man/bni.1",
    ];
    for link in links {
        let link = setup.path("checkout").join(link);
        fs::create_dir_all(link.parent().expect("a folder")).expect("a folder");
        std::os::unix::fs::symlink(&private, link).expect("a link");
    }
    let output = setup.install(&[WITHOUT]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    for file in files(&setup.path("prefix")) {
        let content = fs::read(setup.path("prefix").join(&file)).expect("an installed file");
        assert_ne!(content, b"private\n", "{file}");
    }
    setup.uninstall();
}
