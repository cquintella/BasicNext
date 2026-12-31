// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Unit tests for static archive lookup and private staging.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use super::{
    ArchiveSearch, archive_file_name, build_roots_with, search_library_archive, stage_archive_file,
};

fn unique_temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("bn-{label}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

#[test]
fn release_build_roots_omit_compile_time_manifest_dir_unless_opted_in() {
    let builder_crate = "/builder/workspace/crates/bn_cli";
    assert!(
        build_roots_with(Some(builder_crate), None, false).is_empty(),
        "release builds must not search compile-time CARGO_MANIFEST_DIR"
    );
    assert!(
        build_roots_with(Some(builder_crate), Some(OsStr::new("")), false).is_empty(),
        "empty CARGO_TARGET_DIR must not be added as a relative build root"
    );
    assert_eq!(
        build_roots_with(
            Some(builder_crate),
            Some(OsStr::new("/opt/bn/target")),
            false
        ),
        vec![PathBuf::from("/opt/bn/target")],
        "explicit CARGO_TARGET_DIR opt-in works without searching builder CARGO_MANIFEST_DIR"
    );
    assert_eq!(
        build_roots_with(Some(builder_crate), None, true),
        vec![Path::new(builder_crate).join("../../target")],
        "development builds search their workspace target root"
    );

    // Passing `crate_dir = None` (what release builds pass) never resolves an
    // archive sitting in a compile-time workspace target or lists that path.
    let dir = unique_temp_dir("release-no-manifest-root");
    let fake_crate = dir.join("crates/bn_cli");
    let fake_target = dir.join("target/release");
    fs::create_dir_all(&fake_crate).expect("create fake crate dir");
    fs::create_dir_all(&fake_target).expect("create fake target dir");
    let archive_name = archive_file_name("bn_release_probe_zz");
    fs::write(fake_target.join(&archive_name), b"!<arch>\n").expect("write fake archive");

    let fake_crate_str = fake_crate.to_string_lossy().into_owned();
    let release_result = search_library_archive("bn_release_probe_zz", &[], true, None)
        .expect("search in release configuration");
    match release_result {
        ArchiveSearch::Missing { searched, .. } => {
            assert!(
                searched
                    .iter()
                    .all(|path| !path.to_string_lossy().contains(&fake_crate_str)),
                "release search must never mention builder crate path: {searched:?}"
            );
        }
        ArchiveSearch::Found(path) => {
            panic!(
                "release search unexpectedly found archive: {}",
                path.display()
            );
        }
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn stage_archive_file_isolates_verified_bytes_and_refuses_overwrite() {
    let dir = unique_temp_dir("stage-archive-file");
    let source = dir.join("libdemo.a");
    let staged = dir.join("staged_libdemo.a");
    let original_bytes = b"!<arch>\noriginal-verified-bytes";
    fs::write(&source, original_bytes).expect("write source archive");

    stage_archive_file(&source, &staged).expect("stage source archive");
    // Overwriting the original source after staging must not affect the staged copy.
    fs::write(&source, b"TAMPERED").expect("overwrite source archive");
    let mut staged_bytes = Vec::new();
    std::io::Read::read_to_end(
        &mut fs::File::open(&staged).expect("open staged copy"),
        &mut staged_bytes,
    )
    .expect("read staged copy");
    assert_eq!(
        staged_bytes, original_bytes,
        "staged copy must retain the exact bytes read before source tampering"
    );

    // Staging into an existing path must fail closed (`create_new`).
    assert!(
        stage_archive_file(&source, &staged).is_err(),
        "staging must refuse overwriting an existing destination"
    );
    // Staging a directory instead of a regular file must fail closed.
    let subdir = dir.join("not_a_file");
    fs::create_dir_all(&subdir).expect("create subdir");
    assert!(
        stage_archive_file(&subdir, &dir.join("out.a")).is_err(),
        "staging must refuse a directory source"
    );

    // Staging above the configured byte bound must fail closed and leave no destination file.
    let oversized_src = dir.join("oversized.a");
    let oversized_dst = dir.join("oversized_out.a");
    fs::write(&oversized_src, b"0123456789abcdefX").expect("write oversized fixture");
    assert!(
        super::stage_archive_file_bounded(&oversized_src, &oversized_dst, 16).is_err(),
        "staging must refuse files exceeding the size bound"
    );
    assert!(
        !oversized_dst.exists(),
        "failed staging must not leave a destination file behind"
    );

    // On Unix, opening a FIFO must fail closed without blocking.
    #[cfg(unix)]
    {
        let fifo = dir.join("fifo.a");
        let status = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("run mkfifo");
        assert!(status.success(), "mkfifo must succeed");
        let fifo_dst = dir.join("fifo_out.a");
        assert!(
            stage_archive_file(&fifo, &fifo_dst).is_err(),
            "staging must refuse a FIFO without blocking"
        );
        assert!(
            !fifo_dst.exists(),
            "refused FIFO staging must not create destination"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}
