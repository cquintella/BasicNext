// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The descriptor reader: every record kind, and every way a
//! descriptor is refused, with the line of the fault.

use super::{
    AbiType, BindingError, BindingErrorReason, BindingTable, LinkKind, LinkRequirement,
    MAX_BINDING_BYTES, MemberBinding, NativeBinding, Platform, Receiver, ResultConvention,
    TASK_SUBMIT_MEMBER, WordCategory,
};

const FULL: &str = "\
# BNKit binding descriptor (test copy)
binding\t2

archive\tbn_kit
link\tmacos\tframework\tSecurity
link\twindows\tlibrary\tcrypt32
destroy\tClient\tbn_kit_client_destroy
symbol\tClient.Ping\tbn_kit_client_ping_custom
stop\tResponse.Status\tNUMERIC_OVERFLOW
native\tClient.New\tbn_kit_client_create\tstatic\thandle\thandle|error
native\tClient.Close\tbn_kit_client_close\tself\t-\tvoid|error
native\tResponse.SetHeader\tbn_kit_response_set_header\tself\tstring,string\tvoid|error
native\tResponse.Status\tbn_kit_response_status\tself\t-\ti64
native\tScraper.Text\tbn_kit_scraper_text\tself\tstring\tstring|error
native\tServer.Route\tbn_kit_server_route\tself\tstring,string,callback\tvoid|error
native\tServer.Stop\tbn_kit_server_stop\tself\t-\tvoid
";

#[test]
fn legacy_four_field_handle_record_is_refused() {
    let err =
        parse_error("binding\t2\nhandle\tClient\tbn_kit_client_retain\tbn_kit_client_release\n");
    assert_eq!(
        err.reason,
        BindingErrorReason::UnknownRecord {
            record: "handle".to_owned(),
        }
    );
    let body_err = parse_error("binding\t2\nbody\tClient.Download\n");
    assert_eq!(
        body_err.reason,
        BindingErrorReason::UnknownRecord {
            record: "body".to_owned(),
        }
    );
}

fn parse_error(text: &str) -> BindingError {
    BindingTable::parse(text).expect_err("the descriptor is refused")
}

fn native(
    symbol: &str,
    receiver: Receiver,
    parameters: &[AbiType],
    result: ResultConvention,
) -> MemberBinding {
    MemberBinding::Native(NativeBinding {
        symbol: symbol.to_owned(),
        parameters: parameters.to_vec(),
        result,
        receiver,
        stops: Vec::new(),
        declared_parameters: Vec::new(),
        declared_result: String::new(),
    })
}

#[test]
fn binding_reads_every_record_kind() {
    let table = BindingTable::parse(FULL).expect("a well-formed descriptor");
    assert_eq!(table.version, 2);
    assert_eq!(table.archive, "bn_kit");
    assert_eq!(
        table.link,
        [
            LinkRequirement {
                platform: Platform::MacOs,
                kind: LinkKind::Framework,
                name: "Security".to_owned(),
            },
            LinkRequirement {
                platform: Platform::Windows,
                kind: LinkKind::Library,
                name: "crypt32".to_owned(),
            },
        ]
    );
    assert_eq!(
        table.destroy_overrides.get("Client").map(String::as_str),
        Some("bn_kit_client_destroy")
    );
    assert_eq!(
        table
            .symbol_overrides
            .get("Client.Ping")
            .map(String::as_str),
        Some("bn_kit_client_ping_custom")
    );
    assert_eq!(
        table
            .stop_overrides
            .get("Response.Status")
            .map(Vec::as_slice),
        Some(&[bn_diag::DiagId::NUMERIC_OVERFLOW][..])
    );
    assert_eq!(table.handle("Response"), None);
    assert_full_members(&table);
}

fn assert_full_members(table: &BindingTable) {
    assert_eq!(
        table.member("Client.New"),
        Some(&native(
            "bn_kit_client_create",
            Receiver::Static,
            &[AbiType::Handle],
            ResultConvention::ValueOrError(AbiType::Handle),
        ))
    );
    assert_eq!(
        table.member("Client.Close"),
        Some(&native(
            "bn_kit_client_close",
            Receiver::Instance,
            &[],
            ResultConvention::VoidOrError,
        ))
    );
    assert_eq!(
        table.member("Response.SetHeader"),
        Some(&native(
            "bn_kit_response_set_header",
            Receiver::Instance,
            &[AbiType::String, AbiType::String],
            ResultConvention::VoidOrError,
        ))
    );
    assert_eq!(
        table.member("Response.Status"),
        Some(&native(
            "bn_kit_response_status",
            Receiver::Instance,
            &[],
            ResultConvention::Value(AbiType::Int64),
        ))
    );
    assert_eq!(
        table.member("Scraper.Text"),
        Some(&native(
            "bn_kit_scraper_text",
            Receiver::Instance,
            &[AbiType::String],
            ResultConvention::ValueOrError(AbiType::String),
        ))
    );
    assert_eq!(
        table.member("Server.Route"),
        Some(&native(
            "bn_kit_server_route",
            Receiver::Instance,
            &[AbiType::String, AbiType::String, AbiType::Callback],
            ResultConvention::VoidOrError,
        ))
    );
    assert_eq!(
        table.member("Server.Stop"),
        Some(&native(
            "bn_kit_server_stop",
            Receiver::Instance,
            &[],
            ResultConvention::Void,
        ))
    );
    assert_eq!(table.member("Client.Missing"), None);
    assert_eq!(table.members.len(), 7);
}

#[test]
fn binding_reads_every_type_word() {
    for (word, expected) in [
        ("i32", AbiType::Int32),
        ("i64", AbiType::Int64),
        ("f64", AbiType::Float64),
        ("bool", AbiType::Boolean),
        ("string", AbiType::String),
        ("bytes", AbiType::Bytes),
        ("handle", AbiType::Handle),
        ("callback", AbiType::Callback),
    ] {
        assert_eq!(AbiType::from_word(word), Some(expected), "{word}");
        assert_eq!(expected.word(), word);
    }
    assert_eq!(AbiType::from_word("I64"), None, "words are case-sensitive");
}

#[test]
fn binding_accepts_crlf_line_endings_and_a_free_function() {
    let text =
        "binding\t2\r\narchive\tbn_kit\r\nnative\tVersion\tbn_kit_version\tstatic\t-\tstring\r\n";
    let table = BindingTable::parse(text).expect("CRLF is a line ending");
    assert_eq!(
        table.member("Version"),
        Some(&native(
            "bn_kit_version",
            Receiver::Static,
            &[],
            ResultConvention::Value(AbiType::String),
        ))
    );
}

#[test]
fn binding_refuses_a_text_above_the_ceiling() {
    let mut text = String::from("binding\t2\narchive\tbn_kit\n");
    while text.len() <= MAX_BINDING_BYTES {
        text.push_str("# padding padding padding padding padding padding padding\n");
    }
    let error = parse_error(&text);
    assert_eq!(error.line, 0);
    assert_eq!(
        error.reason,
        BindingErrorReason::TooLarge { bytes: text.len() }
    );
}

#[test]
fn binding_refuses_a_missing_or_late_version() {
    assert_eq!(parse_error("").reason, BindingErrorReason::MissingVersion);
    assert_eq!(
        parse_error("# only a comment\n\n").reason,
        BindingErrorReason::MissingVersion
    );
    let late = parse_error("# header\narchive\tbn_kit\nbinding\t2\n");
    assert_eq!(late.line, 2);
    assert_eq!(late.reason, BindingErrorReason::MissingVersion);
}

#[test]
fn binding_refuses_another_format_version() {
    for found in ["1", "3", "0", "one", "-1", "99999999999999999999"] {
        let error = parse_error(&format!("binding\t{found}\narchive\tbn_kit\n"));
        assert_eq!(error.line, 1);
        assert_eq!(
            error.reason,
            BindingErrorReason::UnsupportedVersion {
                found: found.to_owned()
            }
        );
    }
}

#[test]
fn binding_refuses_a_second_version_record() {
    let error = parse_error("binding\t2\narchive\tbn_kit\nbinding\t2\n");
    assert_eq!(error.line, 3);
    assert_eq!(
        error.reason,
        BindingErrorReason::UnknownRecord {
            record: "binding".to_owned()
        }
    );
}

#[test]
fn binding_refuses_an_unknown_record() {
    let error = parse_error("binding\t2\narchive\tbn_kit\nNative\tA.B\tsym\tself\t-\tvoid\n");
    assert_eq!(error.line, 3);
    assert_eq!(
        error.reason,
        BindingErrorReason::UnknownRecord {
            record: "Native".to_owned()
        }
    );
}

#[test]
fn binding_refuses_a_wrong_field_count() {
    for (line, record, expected, found) in [
        ("archive", "archive", 2, 1),
        ("archive\tbn_kit\textra", "archive", 2, 3),
        ("link\tmacos\tframework", "link", 4, 3),
        ("destroy\tClient", "destroy", 3, 2),
        ("destroy\tClient\ta\tb", "destroy", 3, 4),
        ("symbol\tClient.New", "symbol", 3, 2),
        ("stop\tABS\tNUMERIC_OVERFLOW\tmore", "stop", 3, 4),
        ("native\tA.B\tsym\tself\t-", "native", 6, 5),
        ("native\tA.B\tsym\tself\t-\tvoid\tmore", "native", 6, 7),
        (
            "native  A.B  sym  self  -  void",
            "native  A.B  sym  self  -  void",
            0,
            0,
        ),
    ] {
        let text = format!("binding\t2\narchive\tbn_kit\n{line}\n");
        let error = parse_error(&text);
        assert_eq!(error.line, 3, "{line}");
        let expected_reason = if expected == 0 {
            BindingErrorReason::UnknownRecord {
                record: record.to_owned(),
            }
        } else {
            BindingErrorReason::FieldCount {
                record: record.to_owned(),
                expected,
                found,
            }
        };
        assert_eq!(error.reason, expected_reason, "{line}");
    }
    let header = parse_error("binding\n");
    assert_eq!(header.line, 1);
    assert_eq!(
        header.reason,
        BindingErrorReason::FieldCount {
            record: "binding".to_owned(),
            expected: 2,
            found: 1,
        }
    );
}

#[test]
fn binding_refuses_an_unknown_word() {
    for (field, word, category) in [
        (
            "native\tA.B\tsym\tself\ti65\tvoid",
            "i65",
            WordCategory::Type,
        ),
        (
            "native\tA.B\tsym\tself\tstring,,i64\tvoid",
            "",
            WordCategory::Type,
        ),
        (
            "native\tA.B\tsym\tself\t-\tstring|Error",
            "string|Error",
            WordCategory::Result,
        ),
        (
            "native\tA.B\tsym\tself\t-\terror",
            "error",
            WordCategory::Result,
        ),
        (
            "native\tA.B\tsym\tself\t-\tcallback|error|error",
            "callback|error|error",
            WordCategory::Result,
        ),
        (
            "native\tA.B\tsym\tthis\t-\tvoid",
            "this",
            WordCategory::Receiver,
        ),
        ("link\tbeos\tlibrary\tm", "beos", WordCategory::Platform),
        ("link\tlinux\tbundle\tm", "bundle", WordCategory::LinkKind),
    ] {
        let error = parse_error(&format!("binding\t2\narchive\tbn_kit\n{field}\n"));
        assert_eq!(error.line, 3, "{field}");
        assert_eq!(
            error.reason,
            BindingErrorReason::UnknownWord {
                word: word.to_owned(),
                category,
            },
            "{field}"
        );
    }
}

#[test]
fn binding_refuses_an_invalid_name() {
    for (field, name, category) in [
        (
            "native\tA.B\t1sym\tself\t-\tvoid",
            "1sym",
            WordCategory::Symbol,
        ),
        (
            "native\tA.B\tbn kit\tself\t-\tvoid",
            "bn kit",
            WordCategory::Symbol,
        ),
        (
            "native\tA.B.C\tsym\tself\t-\tvoid",
            "A.B.C",
            WordCategory::Member,
        ),
        ("native\t.B\tsym\tself\t-\tvoid", ".B", WordCategory::Member),
        ("symbol\tA.\tsym", "A.", WordCategory::Member),
        ("destroy\tA.B\tdestroy", "A.B", WordCategory::Class),
        (
            "destroy\tClient\tdestroy()",
            "destroy()",
            WordCategory::Symbol,
        ),
        ("link\tlinux\tlibrary\t", "", WordCategory::Symbol),
    ] {
        let error = parse_error(&format!("binding\t2\narchive\tbn_kit\n{field}\n"));
        assert_eq!(error.line, 3, "{field}");
        assert_eq!(
            error.reason,
            BindingErrorReason::InvalidName {
                name: name.to_owned(),
                category,
            },
            "{field}"
        );
    }
    let archive = parse_error("binding\t2\narchive\tbn-kit\n");
    assert_eq!(archive.line, 2);
    assert_eq!(
        archive.reason,
        BindingErrorReason::InvalidName {
            name: "bn-kit".to_owned(),
            category: WordCategory::Archive,
        }
    );
}

#[test]
fn binding_refuses_duplicates() {
    let member = parse_error(
        "binding\t2\narchive\tbn_kit\nnative\tA.B\tsym\tself\t-\tvoid\nnative\tA.B\tsym2\tself\t-\tvoid\n",
    );
    assert_eq!(member.line, 4);
    assert_eq!(
        member.reason,
        BindingErrorReason::DuplicateMember {
            name: "A.B".to_owned()
        }
    );
    let handle =
        parse_error("binding\t2\narchive\tbn_kit\ndestroy\tA\td1\n# again\ndestroy\tA\td2\n");
    assert_eq!(handle.line, 5);
    assert_eq!(
        handle.reason,
        BindingErrorReason::DuplicateDestroy {
            name: "A".to_owned()
        }
    );
    let archive = parse_error("binding\t2\narchive\tbn_kit\narchive\tbn_kit\n");
    assert_eq!(archive.line, 3);
    assert_eq!(archive.reason, BindingErrorReason::DuplicateArchive);
}

#[test]
fn binding_refuses_a_descriptor_with_no_archive() {
    let error = parse_error("binding\t2\nsymbol\tA.B\tsym\n");
    assert_eq!(error.line, 0);
    assert_eq!(error.reason, BindingErrorReason::MissingArchive);
}

#[test]
fn binding_never_panics_on_hostile_lines() {
    let hostile = [
        "\t",
        "\t\t\t\t\t\t\t\t",
        "native\t\t\t\t\t",
        "native\tA.B\tsym\tself\t-\t|error",
        "native\tA.B\tsym\tself\t,\tvoid",
        "link\t\t\t",
        "handle\t\t\t",
        "\u{feff}binding\t1",
        "\u{0}",
        "é\tü",
        "native\tÁ.B\tsym\tself\t-\tvoid",
        "binding\t1\t",
    ];
    for line in hostile {
        for text in [
            line.to_owned(),
            format!("binding\t1\n{line}\n"),
            format!("binding\t1\narchive\tbn_kit\n{line}"),
        ] {
            let _ = BindingTable::parse(&text);
        }
    }
}

#[test]
fn binding_errors_render_from_the_catalog() {
    let reasons = [
        BindingErrorReason::TooLarge { bytes: 7 },
        BindingErrorReason::MissingVersion,
        BindingErrorReason::UnsupportedVersion {
            found: "2".to_owned(),
        },
        BindingErrorReason::UnknownRecord {
            record: "x".to_owned(),
        },
        BindingErrorReason::FieldCount {
            record: "x".to_owned(),
            expected: 2,
            found: 1,
        },
        BindingErrorReason::UnknownWord {
            word: "x".to_owned(),
            category: WordCategory::Type,
        },
        BindingErrorReason::InvalidName {
            name: "x".to_owned(),
            category: WordCategory::Archive,
        },
        BindingErrorReason::DuplicateMember {
            name: "x".to_owned(),
        },
        BindingErrorReason::DuplicateHandle {
            name: "x".to_owned(),
        },
        BindingErrorReason::DuplicateArchive,
        BindingErrorReason::DuplicateAbi,
        BindingErrorReason::MissingArchive,
    ];
    for reason in reasons {
        let rendered = BindingError { line: 12, reason }.to_string();
        assert!(rendered.contains("12"), "{rendered}");
        assert!(
            !rendered.contains('{'),
            "every placeholder is filled: {rendered}"
        );
    }
}

/// A word echoed in a refusal cannot drive the terminal or flood it: control
/// characters are escaped, and a long word is cut.
#[test]
fn binding_errors_echo_a_word_tamed() {
    let hostile = BindingErrorReason::UnknownWord {
        word: "\u{1b}[31mRED\u{1b}[0m".to_owned(),
        category: WordCategory::Type,
    }
    .to_string();
    assert!(!hostile.contains('\u{1b}'), "{hostile:?}");
    assert!(hostile.contains("\\u{1b}[31mRED"), "{hostile:?}");
    let long = BindingErrorReason::UnknownRecord {
        record: "x".repeat(100_000),
    }
    .to_string();
    assert!(long.len() < 1_000, "{} bytes", long.len());
}

#[test]
fn native_binding_argument_count_adds_the_receiver_of_an_instance_member() {
    let binding = |receiver| NativeBinding {
        symbol: "bn_test_member".to_owned(),
        parameters: vec![AbiType::String, AbiType::Int32],
        result: ResultConvention::Void,
        receiver,
        stops: Vec::new(),
        declared_parameters: Vec::new(),
        declared_result: String::new(),
    };
    assert_eq!(binding(Receiver::Instance).argument_count(), 3);
    assert_eq!(binding(Receiver::Static).argument_count(), 2);
}

/// A constructor cannot fail (`NEW` yields no `Error`): its only result
/// word is `handle`.
#[test]
fn binding_refuses_a_constructor_that_can_fail() {
    let error = parse_error(
        "binding\t2\narchive\tbn_kit\nnative\tOptions.CONSTRUCTOR\tbn_kit_options_new\tstatic\ti64\thandle|error\n",
    );
    assert_eq!(error.line, 3);
    assert_eq!(
        error.reason,
        BindingErrorReason::UnknownWord {
            word: "handle|error".to_owned(),
            category: WordCategory::Result,
        }
    );
    let accepted = BindingTable::parse(
        "binding\t2\narchive\tbn_kit\nnative\tOptions.CONSTRUCTOR\tbn_kit_options_new\tstatic\ti64\thandle\n",
    );
    assert!(accepted.is_ok(), "{accepted:?}");
}

/// A constructor makes the object: it has no receiver.
#[test]
fn binding_refuses_a_constructor_with_a_receiver() {
    let error = parse_error(
        "binding\t2\narchive\tbn_kit\nnative\tOptions.CONSTRUCTOR\tbn_kit_options_new\tself\ti64\thandle\n",
    );
    assert_eq!(error.line, 3);
    assert_eq!(
        error.reason,
        BindingErrorReason::UnknownWord {
            word: "self".to_owned(),
            category: WordCategory::Receiver,
        }
    );
}

/// A `STRUCT` argument crosses as its fields (`struct`); a result is never
/// one, in either convention.
#[test]
fn binding_reads_a_struct_parameter_and_refuses_a_struct_result() {
    assert_eq!(AbiType::from_word("struct"), Some(AbiType::Struct));
    assert_eq!(AbiType::Struct.word(), "struct");
    let accepted = BindingTable::parse(
        "binding\t2\narchive\tbn_log\nnative\tLogger.Info\tbn_rt_log_logger_info\tself\tstring,struct\tvoid|error\n",
    );
    assert!(accepted.is_ok(), "{accepted:?}");
    for result in ["struct", "struct|error"] {
        let error = parse_error(&format!(
            "binding\t2\narchive\tbn_log\nnative\tLogger.Info\tbn_rt_log_logger_info\tself\tstring\t{result}\n"
        ));
        assert_eq!(error.line, 3, "{result}");
        assert_eq!(
            error.reason,
            BindingErrorReason::UnknownWord {
                word: result.to_owned(),
                category: WordCategory::Result,
            },
            "{result}"
        );
    }
}

/// A library names the `HOST` capabilities it writes through (`uses`), so a
/// program's import of one is used even with no member access.
#[test]
fn binding_reads_the_capabilities_a_library_uses() {
    let table =
        BindingTable::parse("binding\t2\narchive\tbn_log\nuses\tConsole\nuses\tFileSystem\n")
            .expect("descriptor");
    assert_eq!(table.uses, ["Console", "FileSystem"]);
    let error = parse_error("binding\t2\narchive\tbn_log\nuses\tHOST.Console\n");
    assert_eq!(error.line, 3);
    assert_eq!(
        error.reason,
        BindingErrorReason::InvalidName {
            name: "HOST.Console".to_owned(),
            category: WordCategory::Capability,
        }
    );
    // A name that nobody knows is a mistake of the author.
    let error = parse_error("binding\t2\narchive\tbn_log\nuses\tnativecode\n");
    assert_eq!(error.line, 3);
    assert_eq!(
        error.reason,
        BindingErrorReason::UnknownWord {
            word: "nativecode".to_owned(),
            category: WordCategory::Capability,
        }
    );
}

/// A one-member descriptor whose result field is `result`.
fn stop_descriptor(result: &str) -> String {
    format!("binding\t2\narchive\tbn_calc\nnative\tABS\tbn_calc_abs\tstatic\ti64\t{result}\n")
}

#[test]
fn binding_reads_a_stop_result_with_its_diagnostics() {
    let table = BindingTable::parse(&stop_descriptor(
        "i64|stop:NUMERIC_OVERFLOW+VECTOR_LENGTH_MISMATCH",
    ))
    .expect("a stop result");
    let Some(MemberBinding::Native(binding)) = table.member("ABS") else {
        panic!("ABS is a native member");
    };
    assert_eq!(
        binding.result,
        ResultConvention::ValueOrStop(AbiType::Int64)
    );
    assert_eq!(
        binding.stops,
        [
            bn_diag::DiagId::NUMERIC_OVERFLOW,
            bn_diag::DiagId::VECTOR_LENGTH_MISMATCH
        ]
    );
    let table =
        BindingTable::parse(&stop_descriptor("f64|stop:VECTOR_LENGTH_MISMATCH")).expect("one id");
    let Some(MemberBinding::Native(binding)) = table.member("ABS") else {
        panic!("ABS is a native member");
    };
    assert_eq!(
        binding.result,
        ResultConvention::ValueOrStop(AbiType::Float64)
    );
    assert_eq!(binding.stops, [bn_diag::DiagId::VECTOR_LENGTH_MISMATCH]);
}

/// A `VOID` member may carry a `stop` record too (value-memory-abi.md,
/// "Native member result statuses"): it crosses with a status and no value.
#[test]
fn binding_reads_a_void_stop_result() {
    for (result, stops) in [
        ("void|stop:", Vec::new()),
        (
            "void|stop:NUMERIC_OVERFLOW",
            vec![bn_diag::DiagId::NUMERIC_OVERFLOW],
        ),
    ] {
        let table = BindingTable::parse(&stop_descriptor(result)).expect("a void stop result");
        let Some(MemberBinding::Native(binding)) = table.member("ABS") else {
            panic!("ABS is a native member");
        };
        assert_eq!(binding.result, ResultConvention::VoidOrStop, "{result}");
        assert_eq!(binding.result.crossing(), ResultConvention::VoidOrError);
        assert!(binding.result.failure_stops(), "{result}");
        assert_eq!(binding.stops, stops, "{result}");
        assert_eq!(
            super::interface::result_word(binding.result, &binding.stops),
            result
        );
    }
}

#[test]
fn binding_refuses_a_malformed_stop_result() {
    for result in [
        "i64|stop",
        "i64|stop:+",
        "i64|stop:NUMERIC_OVERFLOW+",
        "i64|stop:+NUMERIC_OVERFLOW",
        "i64|stop:NUMERIC_OVERFLOW+NUMERIC_OVERFLOW",
        "vector|stop:NUMERIC_OVERFLOW",
        "i64|error|stop:NUMERIC_OVERFLOW",
        "i64|stop:NUMERIC_OVERFLOW|error",
        "|stop:NUMERIC_OVERFLOW",
    ] {
        let error = parse_error(&stop_descriptor(result));
        assert_eq!(error.line, 3, "{result}");
        assert_eq!(
            error.reason,
            BindingErrorReason::UnknownWord {
                word: result.to_owned(),
                category: WordCategory::Result,
            },
            "{result}"
        );
    }
}

#[test]
fn binding_refuses_a_stop_that_names_no_run_time_error() {
    // Not a registered diagnostic, a lowercase spelling, a warning, and a
    // run-time error whose facts no host can fill from the member alone.
    for id in [
        "NOT_A_DIAGNOSTIC",
        "numeric_overflow",
        "UNUSED_BINDING",
        "DIVISION_BY_ZERO",
    ] {
        let error = parse_error(&stop_descriptor(&format!("i64|stop:NUMERIC_OVERFLOW+{id}")));
        assert_eq!(error.line, 3, "{id}");
        assert_eq!(
            error.reason,
            BindingErrorReason::UnknownWord {
                word: id.to_owned(),
                category: WordCategory::Diagnostic,
            },
            "{id}"
        );
    }
}

#[test]
fn binding_reads_region_parameter_refuses_region_result_and_hashes_region_distinctly() {
    assert_eq!(AbiType::from_word("region"), Some(AbiType::Region));
    assert_eq!(AbiType::Region.word(), "region");

    let region_desc =
        "binding\t2\narchive\tbn_rows\nnative\tFill\tbn_rows_fill\tstatic\tregion\tvoid|error\n";
    let vector_desc =
        "binding\t2\narchive\tbn_rows\nnative\tFill\tbn_rows_fill\tstatic\tvector\tvoid|error\n";
    let region_table = BindingTable::parse(region_desc).expect("region parameter accepted");
    let vector_table = BindingTable::parse(vector_desc).expect("vector parameter accepted");

    let region_text = super::canonical_interface_text(&region_table, &[]);
    let vector_text = super::canonical_interface_text(&vector_table, &[]);
    assert!(
        region_text.contains("\tregion\tvoid|error"),
        "{region_text}"
    );
    assert!(
        vector_text.contains("\tvector\tvoid|error"),
        "{vector_text}"
    );
    assert_ne!(
        super::compute_interface_hash(&region_table, &[]),
        super::compute_interface_hash(&vector_table, &[])
    );

    for result in [
        "region",
        "region|error",
        "region|na",
        "region|stop:NUMERIC_OVERFLOW",
    ] {
        let err = parse_error(&format!(
            "binding\t2\narchive\tbn_rows\nnative\tFill\tbn_rows_fill\tstatic\tregion\t{result}\n"
        ));
        assert_eq!(err.line, 3, "{result}");
        assert_eq!(
            err.reason,
            BindingErrorReason::UnknownWord {
                word: result.to_owned(),
                category: WordCategory::Result,
            },
            "{result}"
        );
    }
}

/// A `FLOAT OR NA` member may declare stops, and its failures stop: the
/// status is never read as `NA` (value-memory-abi.md, "Native member result
/// statuses").
#[test]
fn a_value_or_na_result_accepts_stops_and_crosses_with_an_na_flag() {
    use super::ResultFlags;
    let flags = |has_stops| ResultFlags {
        has_na: true,
        has_error: false,
        has_stops,
    };
    let na = ResultConvention::from_flags(AbiType::Float64, flags(true));
    assert_eq!(na, Some(ResultConvention::ValueOrNa(AbiType::Float64)));
    assert_eq!(
        ResultConvention::from_flags(AbiType::Float64, flags(false)),
        Some(ResultConvention::ValueOrNa(AbiType::Float64))
    );
    let both = ResultFlags {
        has_na: true,
        has_error: true,
        has_stops: true,
    };
    assert_eq!(ResultConvention::from_flags(AbiType::Float64, both), None);

    let value_or_na = ResultConvention::ValueOrNa(AbiType::Float64);
    assert_eq!(
        value_or_na.crossing(),
        ResultConvention::ValueOrNaOrError(AbiType::Float64)
    );
    assert!(value_or_na.failure_stops());
    assert_eq!(
        ResultConvention::ValueOrStop(AbiType::Int64).crossing(),
        ResultConvention::ValueOrError(AbiType::Int64)
    );
    assert!(ResultConvention::ValueOrStop(AbiType::Int64).failure_stops());
    for keeps in [
        ResultConvention::ValueOrError(AbiType::Float64),
        ResultConvention::ValueOrNaOrError(AbiType::Float64),
        ResultConvention::ErrorOrNa,
        ResultConvention::VoidOrError,
    ] {
        assert_eq!(keeps.crossing(), keeps, "{keeps:?}");
        assert!(!keeps.failure_stops(), "{keeps:?}");
    }
}

/// The interface word of a `FLOAT OR NA` result names its stop reading, so
/// a provider built for the earlier result layout fails the hash check.
#[test]
fn a_value_or_na_result_word_carries_its_stops() {
    use super::result_word;
    let na = ResultConvention::ValueOrNa(AbiType::Float64);
    assert_eq!(result_word(na, &[]), "f64|na|stop:");
    assert_eq!(
        result_word(na, &[bn_diag::DiagId::NUMERIC_OVERFLOW]),
        "f64|na|stop:NUMERIC_OVERFLOW"
    );
}

/// An explicit `native` record reads `f64|na|stop:` with and without ids.
#[test]
fn binding_reads_a_value_or_na_result_with_stops() {
    for (word, stops) in [
        ("f64|na|stop:", Vec::new()),
        (
            "f64|na|stop:NUMERIC_OVERFLOW",
            vec![bn_diag::DiagId::NUMERIC_OVERFLOW],
        ),
    ] {
        let text = format!(
            "binding\t2\narchive\tbn_probe\nnative\tMode\tbn_probe_mode\tstatic\tvector\t{word}\n"
        );
        let table = BindingTable::parse(&text).unwrap_or_else(|error| panic!("{word}: {error:?}"));
        let Some(MemberBinding::Native(native)) = table.members.get("Mode") else {
            panic!("{word}: no native member");
        };
        assert_eq!(
            native.result,
            ResultConvention::ValueOrNa(AbiType::Float64),
            "{word}"
        );
        assert_eq!(native.stops, stops, "{word}");
    }
}

/// `f64` is the only word with `|na` and no `|error`, with and without stops
/// (value-memory-abi.md, "Native member result statuses").
#[test]
fn binding_refuses_na_without_error_for_every_type_but_f64() {
    for (word, abi) in AbiType::WORDS {
        for suffix in ["|na", "|na|stop:", "|na|stop:NUMERIC_OVERFLOW"] {
            let result = format!("{word}{suffix}");
            let parsed = BindingTable::parse(&format!(
                "binding\t2\narchive\tbn_probe\nnative\tPick\tbn_probe_pick\tstatic\t-\t{result}\n"
            ));
            if abi == AbiType::Float64 {
                assert!(parsed.is_ok(), "{result}: {parsed:?}");
                continue;
            }
            let error = parsed.expect_err(&result);
            assert_eq!(error.line, 3, "{result}");
            assert_eq!(
                error.reason,
                BindingErrorReason::UnknownWord {
                    word: result,
                    category: super::WordCategory::Result,
                }
            );
        }
    }
}

/// A `stop` record without a diagnostic marks a member whose failures stop
/// with no declared id; the explicit `T|stop:` word is the same contract.
#[test]
fn binding_reads_a_stop_record_and_a_stop_result_without_diagnostics() {
    let table = BindingTable::parse("binding\t2\narchive\tbn_calc\nstop\tSUM\n")
        .unwrap_or_else(|error| panic!("{error:?}"));
    assert_eq!(table.stop_overrides.get("SUM"), Some(&Vec::new()));
    let table = BindingTable::parse(&stop_descriptor("f64|stop:"))
        .unwrap_or_else(|error| panic!("{error:?}"));
    let Some(MemberBinding::Native(native)) = table.members.get("ABS") else {
        panic!("no native member");
    };
    assert_eq!(
        native.result,
        ResultConvention::ValueOrStop(AbiType::Float64)
    );
    assert!(native.stops.is_empty());
    assert!(native.result.failure_stops());
}

/// A `stop` record has the member and at most one list of diagnostics.
#[test]
fn binding_refuses_a_stop_record_with_extra_fields() {
    let error = parse_error("binding\t2\narchive\tbn_calc\nstop\tSUM\tNUMERIC_OVERFLOW\tx\n");
    assert!(
        matches!(error.reason, BindingErrorReason::FieldCount { .. }),
        "{error:?}"
    );
}

#[test]
fn a_library_runs_tasks_only_through_a_queue_that_takes_a_callback() {
    let submit = |parameters: Vec<AbiType>| {
        MemberBinding::Native(NativeBinding {
            symbol: "sample_submit".to_owned(),
            receiver: Receiver::Instance,
            parameters,
            result: ResultConvention::VoidOrError,
            stops: Vec::new(),
            declared_parameters: Vec::new(),
            declared_result: String::new(),
        })
    };
    let table = |member: &str, binding| BindingTable {
        archive: "sample".to_owned(),
        members: std::iter::once((member.to_owned(), binding)).collect(),
        ..BindingTable::default()
    };
    let queue = table(TASK_SUBMIT_MEMBER, submit(vec![AbiType::Callback]));
    let symbols = queue.task_symbols().expect("a task library");
    assert_eq!(symbols.submit, "sample_submit");
    assert_eq!(symbols.wait, "bn_sample_ticket_await");

    let no_callback = table(TASK_SUBMIT_MEMBER, submit(vec![AbiType::Int64]));
    assert_eq!(no_callback.task_symbols(), None);
    let other = table("Queue.Push", submit(vec![AbiType::Callback]));
    assert_eq!(other.task_symbols(), None);
}
