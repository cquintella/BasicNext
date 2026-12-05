use super::*;

#[test]
fn renders_numbered_nodes_and_module_flags() {
    let mut table = DebugMetadata::new("h.bn", "/src", "bnc", false, DebugFormat::Dwarf(4));
    let file = table.file("h.bn", "/src");
    assert_eq!(file, MdRef(0), "the entry file is interned once");
    let sp = table.subprogram("Twice", file, 1);
    let loc = table.location(2, 5, sp);
    assert_eq!(
        table.location(2, 5, sp),
        loc,
        "equal locations are interned"
    );
    assert_eq!(
        table.to_string(),
        "!llvm.dbg.cu = !{!1}\n\
             !llvm.module.flags = !{!5, !6}\n\
             !0 = !DIFile(filename: \"h.bn\", directory: \"/src\")\n\
             !1 = distinct !DICompileUnit(language: DW_LANG_C, file: !0, producer: \"bnc\", isOptimized: false, runtimeVersion: 0, emissionKind: FullDebug)\n\
             !2 = !DISubroutineType(types: !{})\n\
             !3 = distinct !DISubprogram(name: \"Twice\", scope: !0, file: !0, line: 1, type: !2, scopeLine: 1, spFlags: DISPFlagDefinition, unit: !1)\n\
             !4 = !DILocation(line: 2, column: 5, scope: !3)\n\
             !5 = !{i32 7, !\"Dwarf Version\", i32 4}\n\
             !6 = !{i32 2, !\"Debug Info Version\", i32 3}\n"
    );
}

#[test]
fn codeview_flag_replaces_dwarf_version() {
    let table = DebugMetadata::new("a.bn", "C:\\x", "bnc", true, DebugFormat::CodeView);
    let text = table.to_string();
    assert!(text.contains("!{i32 2, !\"CodeView\", i32 1}"));
    assert!(!text.contains("Dwarf Version"));
    assert!(text.contains("isOptimized: true"));
}

#[test]
fn metadata_strings_escape_quotes_backslashes_and_non_ascii() {
    let node = DebugNode::File {
        filename: "a\"b.bn".into(),
        directory: "C:\\dir\\é".into(),
    };
    assert_eq!(
        node.to_string(),
        "!DIFile(filename: \"a\\22b.bn\", directory: \"C:\\5Cdir\\5C\\C3\\A9\")"
    );
}
