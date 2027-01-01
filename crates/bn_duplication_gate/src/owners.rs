// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The crate that owns each shared concern, and the marks of a second
//! implementation of it.

use std::collections::BTreeMap;

use super::{Finding, Scanned};

/// A concern one crate owns, and the marks that show it written elsewhere.
#[derive(Debug)]
pub struct Owner {
    /// What the marks implement.
    pub concern: &'static str,
    /// The crates that may hold the marks.
    pub owners: &'static [&'static str],
    /// The files of the owner crates that may hold them; empty: any file.
    pub files: &'static [&'static str],
    /// Text, in code or in a comment, that a file holds when it deals with the
    /// concern: a mark elsewhere counts only beside it. Empty: a mark counts
    /// by itself.
    pub beside: &'static str,
    /// Text that only an implementation of the concern holds.
    pub marks: &'static [&'static str],
}

/// The owner of each shared concern. A new shared concern gets its line
/// here, so a copy of it fails the gates of both repositories.
pub const OWNERS: &[Owner] = &[
    Owner {
        concern: "civil calendar",
        owners: &["bn_core_text"],
        files: &[],
        beside: "",
        marks: &["719_468", "719468", "146_097", "146097"],
    },
    Owner {
        concern: "object file symbols",
        owners: &["bn_native_loader"],
        files: &[],
        beside: "",
        marks: &["b\"\\x7fELF\"", "0xCF, 0xFA, 0xED, 0xFE", "b\"PE\\0\\0\""],
    },
    Owner {
        concern: "integer ranges",
        owners: &["bn_types"],
        files: &[],
        beside: "",
        marks: &["i128::from(i8::MIN)", "i8::MIN.into()", "(-128, 127)"],
    },
    Owner {
        concern: "host table slots",
        owners: &["bn_abi_layout", "bn_provider_abi"],
        files: &[],
        beside: "",
        marks: &["host_table_has_slot("],
    },
    // Strong counts, liveness and weak references of the objects of a program.
    // `Arc::strong_count(` of Rust is another thing, and is no mark.
    Owner {
        concern: "object reference counts",
        owners: &["bn_rt"],
        files: &["src/arc.rs", "src/arc_abi.rs"],
        beside: "",
        marks: &[
            "struct ArcCore",
            "fn bn_rt_arc_",
            "strong_count:",
            "strong_count :",
            // A field; the method of `Weak` has a parenthesis after the name.
            ".strong_count ",
            ".strong_count;",
            ".strong_count,",
            ".strong_count)",
            "strong_count +=",
            "strong_count -=",
            "strong +=",
            "strong -=",
            "weak_register",
            "weak_unregister",
            "weak_invalidate",
            "bn_arc_weak_objects",
            "bn_arc_weak_locations",
        ],
    },
    // A program has one view of its environment: what implements a `HOST.Env`
    // operation reads it through the owner.
    Owner {
        concern: "HOST.Env reader",
        owners: &["bn_host_env"],
        files: &["src/lib.rs"],
        beside: "HOST.Env.",
        // The first also finds an import of a reader, the last a use of it.
        marks: &["env::var", "std::env::{", "std::env::*", "var_os("],
    },
];

impl Owner {
    fn may_hold(&self, file: &Scanned<'_>) -> bool {
        self.owners.contains(&file.source.krate.as_str())
            && (self.files.is_empty()
                || self.files.iter().any(|allowed| {
                    file.source
                        .path
                        .strip_suffix(allowed)
                        .is_some_and(|before| before.ends_with('/'))
                }))
    }

    fn marked(&self, file: &Scanned<'_>) -> bool {
        self.marks.iter().any(|mark| file.code.contains(mark))
    }
}

/// The marks of a concern outside its owner, and the owners that hold none.
pub(crate) fn findings(scanned: &[Scanned<'_>]) -> Vec<Finding> {
    let mut found = Vec::new();
    for owner in OWNERS {
        let mut owner_crates: BTreeMap<&str, bool> = BTreeMap::new();
        for file in scanned {
            if owner.may_hold(file) {
                *owner_crates.entry(&file.source.krate).or_default() |= owner.marked(file);
            } else if owner.marked(file) && file.source.text.contains(owner.beside) {
                found.push(Finding {
                    kind: "owner",
                    key: format!("{}: {}", owner.concern, file.source.path),
                    detail: format!("owned by {}", owner.owners.join(", ")),
                });
            }
        }
        for (krate, holds_marks) in owner_crates {
            if !holds_marks {
                found.push(Finding {
                    kind: "owner-missing",
                    key: format!("{}: {krate}", owner.concern),
                    detail: format!("none of its marks: {}", owner.marks.join(", ")),
                });
            }
        }
    }
    found
}
