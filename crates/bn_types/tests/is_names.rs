// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The words `IS` tests have one list (`bn_types::test_word`). The programs
//! that read it are checked beside them: the interpreter answers each word
//! (`bn_interp`, `compare_tests.rs`), the debugger knows it (`bn_dap`,
//! `evaluate.rs`).

use bn_types::scalar_test_type;
use bn_types::test_word::TestWord;

#[test]
fn every_word_is_found_by_its_name_and_only_once() {
    for word in TestWord::ALL {
        assert_eq!(TestWord::of(word.spelling()), Some(word));
        assert!(
            scalar_test_type(word.spelling()).is_none(),
            "{word:?} is not a scalar type"
        );
    }
}

#[test]
fn the_words_are_those_of_the_specification() {
    let words = TestWord::ALL.map(TestWord::spelling);
    assert_eq!(
        words,
        [
            "NULL", "NA", "EOF", "NAN", "INF", "-INF", "Error", "DATE", "TIME", "TIMEZONE"
        ]
    );
    for other in ["INTEGER", "null", "Node", "", "-NAN"] {
        assert_eq!(TestWord::of(other), None, "{other}");
    }
}

/// No other list of the words: neither reader spells one as a pattern.
#[test]
fn the_readers_spell_no_word_themselves() {
    for (reader, text) in [
        ("compare.rs", include_str!("../../bn_interp/src/compare.rs")),
        (
            "watch.rs",
            include_str!("../../bn_interp/src/executor/watch.rs"),
        ),
        (
            "frontend watch.rs",
            include_str!("../../bn_frontend/src/watch.rs"),
        ),
    ] {
        for word in ["NULL", "NA", "EOF", "NAN", "INF", "-INF"] {
            assert!(!text.contains(&format!("\"{word}\"")), "{reader}: {word}");
        }
    }
}
