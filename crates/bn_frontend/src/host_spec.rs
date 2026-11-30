//! Language-owned description of the built-in HOST capability names.
//!
//! This module deliberately contains no runtime implementation. Semantic
//! analysis consumes this catalog and maps the entries to its internal types.

use std::collections::BTreeMap;

#[cfg(feature = "frontend-host-spec-path")]
#[path = "host_spec/members1.rs"]
mod members1;
#[cfg(not(feature = "frontend-host-spec-path"))]
#[path = "host_spec/members1.rs"]
mod members1;
#[cfg(feature = "frontend-host-spec-path")]
#[path = "host_spec/members2.rs"]
mod members2;
#[cfg(not(feature = "frontend-host-spec-path"))]
#[path = "host_spec/members2.rs"]
mod members2;
#[cfg(feature = "frontend-host-spec-path")]
#[path = "host_spec/members3.rs"]
mod members3;
#[cfg(not(feature = "frontend-host-spec-path"))]
#[path = "host_spec/members3.rs"]
mod members3;
#[cfg(feature = "frontend-host-spec-path")]
#[path = "host_spec/members4.rs"]
mod members4;
#[cfg(not(feature = "frontend-host-spec-path"))]
#[path = "host_spec/members4.rs"]
mod members4;
#[path = "host_spec/members5.rs"]
mod members5;
#[path = "host_spec/members6.rs"]
mod members6;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SpecIntegerType {
    Byte,
    Int32,
    Int64,
    UInt16,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SpecFloatType {
    Float64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SpecPointerLength {
    Dynamic,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum SpecType {
    Boolean,
    Integer(SpecIntegerType),
    Float(SpecFloatType),
    String,
    EndOfFile,
    Named(String),
    TypeName(String),
    Function {
        parameters: Vec<SpecType>,
        return_type: Box<SpecType>,
    },
    Vector {
        element: Box<SpecType>,
        dimensions: Vec<u64>,
    },
    Pointer {
        element: Box<SpecType>,
        length: SpecPointerLength,
    },
    Alternative(Vec<SpecType>),
}

#[derive(Clone, Debug)]
pub(crate) struct SpecMember {
    pub(crate) ty: SpecType,
    pub(crate) is_static: bool,
    pub(crate) private: bool,
    pub(crate) mutable: bool,
}

#[derive(Default)]
pub(crate) struct Catalog {
    pub(crate) members: BTreeMap<String, BTreeMap<String, SpecMember>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Capability {
    Args,
    Console,
    Clock,
    Random,
    FileSystem,
    Net,
    Exec,
    Env,
    Config,
    NumProcs,
}

impl Capability {
    #[must_use]
    pub(crate) const fn owner(self) -> &'static str {
        match self {
            Self::Args => "HOST.Args",
            Self::Console => bn_capability::Capability::Console.name(),
            Self::Clock => bn_capability::Capability::Clock.name(),
            Self::Random => bn_capability::Capability::Random.name(),
            Self::FileSystem => bn_capability::Capability::FileSystem.name(),
            Self::Net => bn_capability::Capability::Net.name(),
            Self::Exec => bn_capability::Capability::Exec.name(),
            Self::Env => bn_capability::Capability::Env.name(),
            Self::Config => bn_types::HOST_CONFIG,
            Self::NumProcs => "HOST.NumProcs",
        }
    }
}

#[must_use]
pub(crate) fn capability(name: &str) -> Option<Capability> {
    match name {
        "Args" => Some(Capability::Args),
        "Console" => Some(Capability::Console),
        "Clock" => Some(Capability::Clock),
        "Random" => Some(Capability::Random),
        "FileSystem" => Some(Capability::FileSystem),
        "Net" => Some(Capability::Net),
        "Exec" => Some(Capability::Exec),
        "Env" => Some(Capability::Env),
        "Config" => Some(Capability::Config),
        "NumProcs" => Some(Capability::NumProcs),
        _ => None,
    }
}

/// Every HOST operation the frontend type-checks, as `Owner.Member`
/// (`HOST.Net.Address.Parse`, `FS.File.ReadLine`, …), plus the two
/// capabilities that are not member tables (`HOST.Args`, `HOST.NumProcs`).
/// Conformance tests use it so a new HOST member cannot ship untested.
#[must_use]
pub fn host_operation_names() -> Vec<String> {
    let mut names: Vec<String> = catalog()
        .members
        .into_iter()
        .filter(|(owner, _)| owner.starts_with("HOST.") || owner == "FS.File")
        .flat_map(|(owner, members)| {
            members
                .into_keys()
                .map(move |member| format!("{owner}.{member}"))
        })
        .collect();
    names.extend(["HOST.Args".into(), "HOST.NumProcs".into()]);
    names.sort();
    names
}

/// The members the frontend declares on `owner` (`Error`, `HOST.Net`,
/// `FS.File`, …), sorted; empty for an owner outside the catalog. Editors use
/// it so completion lists what type checking accepts.
#[must_use]
pub fn host_member_names(owner: &str) -> Vec<String> {
    catalog()
        .members
        .remove(owner)
        .map(|members| members.into_keys().collect())
        .unwrap_or_default()
}

/// The portable `Error` codes of each capability, as `INTEGER` members
/// (`FS.NOT_FOUND`, `Net.TIMEOUT`; language/0.6/host.md and host-net.md),
/// from the one table in `bn_types::error_codes`.
fn declare_error_codes(catalog: &mut Catalog) {
    for (owner, codes) in [
        ("HOST.FileSystem", &bn_types::error_codes::fs::ALL[..]),
        ("HOST.Net", &bn_types::error_codes::net::ALL[..]),
        ("HOST.Exec", &bn_types::error_codes::exec::ALL[..]),
        ("HOST.Env", &bn_types::error_codes::env::ALL[..]),
        (
            bn_types::HOST_CONFIG,
            &bn_types::error_codes::config::ALL[..],
        ),
    ] {
        let members = catalog
            .members
            .get_mut(owner)
            .expect("capability declared before its codes");
        for (name, _) in codes {
            members.insert(
                (*name).into(),
                SpecMember {
                    ty: SpecType::Integer(SpecIntegerType::Int32),
                    is_static: false,
                    private: false,
                    mutable: false,
                },
            );
        }
    }
}

pub(crate) fn catalog() -> Catalog {
    let mut catalog = Catalog::default();
    members1::declare_1(&mut catalog);
    members1::declare_2(&mut catalog);
    members1::declare_3(&mut catalog);
    members1::declare_4(&mut catalog);
    members1::declare_filesystem_directories(&mut catalog);
    members1::declare_5(&mut catalog);
    members1::declare_6(&mut catalog);
    members2::declare_7(&mut catalog);
    members2::declare_8(&mut catalog);
    members2::declare_9(&mut catalog);
    members2::declare_10(&mut catalog);
    members3::declare_11(&mut catalog);
    members3::declare_12(&mut catalog);
    members3::declare_13(&mut catalog);
    members3::declare_14(&mut catalog);
    members3::declare_15(&mut catalog);
    members3::declare_16(&mut catalog);
    members4::declare_17(&mut catalog);
    members5::declare_exec(&mut catalog);
    members6::declare_env(&mut catalog);
    members6::declare_config(&mut catalog);
    declare_error_codes(&mut catalog);
    catalog
}

#[cfg(test)]
mod tests {
    use super::capability;

    #[test]
    fn catalog_contains_every_public_host_capability() {
        for name in [
            "Args",
            "Console",
            "Clock",
            "Random",
            "FileSystem",
            "Net",
            "Exec",
            "Env",
            "NumProcs",
        ] {
            assert!(capability(name).is_some(), "missing HOST capability {name}");
        }
    }

    #[test]
    fn withdrawn_and_unknown_capabilities_are_not_catalogued() {
        assert_eq!(capability("Main"), None);
        assert_eq!(capability("Network"), None);
    }

    #[test]
    fn member_catalog_loads_the_host_and_filesystem_namespaces() {
        let catalog = super::catalog();
        for owner in [
            "HOST.Clock",
            "HOST.Random",
            "HOST.FileSystem",
            "HOST.Console",
            "HOST.Net",
            "HOST.Exec",
            "FS.File",
        ] {
            assert!(catalog.members.contains_key(owner), "missing {owner}");
        }
        assert_eq!(catalog.members["HOST.Clock"].len(), 2);
        assert_eq!(catalog.members["HOST.Random"].len(), 2);
        assert_eq!(catalog.members["HOST.Console"].len(), 5);
        assert!(catalog.members["HOST.Exec"].contains_key("Run"));
    }
}
