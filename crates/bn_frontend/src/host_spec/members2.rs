use super::{Catalog, SpecIntegerType, SpecMember, SpecType};
use std::collections::BTreeMap;

fn console_fn(parameters: Vec<SpecType>, return_type: SpecType) -> SpecMember {
    SpecMember {
        ty: SpecType::Function {
            parameters,
            return_type: Box::new(return_type),
        },
        is_static: false,
        private: false,
        mutable: false,
    }
}

pub(super) fn declare_7(catalog: &mut Catalog) {
    let owner = "HOST.Console";
    let void_ty = SpecType::Named("VOID".into());
    let i32_ty = SpecType::Integer(SpecIntegerType::Int32);
    let u32_ty = SpecType::Integer(SpecIntegerType::UInt32);
    catalog.members.insert(
        owner.into(),
        BTreeMap::from([
            ("Cls".into(), console_fn(Vec::new(), void_ty.clone())),
            ("Beep".into(), console_fn(Vec::new(), void_ty.clone())),
            (
                "PrintAt".into(),
                console_fn(
                    vec![i32_ty.clone(), i32_ty.clone(), SpecType::String],
                    void_ty.clone(),
                ),
            ),
            ("NumCols".into(), console_fn(Vec::new(), i32_ty.clone())),
            ("NumRows".into(), console_fn(Vec::new(), i32_ty.clone())),
            ("NumColors".into(), console_fn(Vec::new(), i32_ty.clone())),
            ("HideCursor".into(), console_fn(Vec::new(), void_ty.clone())),
            ("ShowCursor".into(), console_fn(Vec::new(), void_ty.clone())),
            ("Flush".into(), console_fn(Vec::new(), void_ty.clone())),
            (
                "ReadAt".into(),
                console_fn(vec![i32_ty.clone(), i32_ty.clone()], SpecType::String),
            ),
            (
                "SetForeground".into(),
                console_fn(vec![u32_ty.clone()], void_ty),
            ),
        ]),
    );
    catalog.add_overload(owner, "Cls", vec![u32_ty.clone()]);
    catalog.add_overload(
        owner,
        "PrintAt",
        vec![i32_ty.clone(), i32_ty, SpecType::String, u32_ty],
    );
}

#[allow(clippy::too_many_lines)]
pub(super) fn declare_8(catalog: &mut Catalog) {
    catalog.members.insert(
        "HOST.Net".into(),
        BTreeMap::from([
            (
                "Address".into(),
                SpecMember {
                    ty: SpecType::TypeName("HOST.Net.Address".into()),
                    is_static: false,
                    private: false,
                    mutable: false,
                },
            ),
            (
                "Endpoint".into(),
                SpecMember {
                    ty: SpecType::TypeName("HOST.Net.Endpoint".into()),
                    is_static: false,
                    private: false,
                    mutable: false,
                },
            ),
            (
                "CIDR".into(),
                SpecMember {
                    ty: SpecType::TypeName("HOST.Net.CIDR".into()),
                    is_static: false,
                    private: false,
                    mutable: false,
                },
            ),
            (
                "Addresses".into(),
                SpecMember {
                    ty: SpecType::TypeName("HOST.Net.Addresses".into()),
                    is_static: false,
                    private: false,
                    mutable: false,
                },
            ),
            (
                "TCPStream".into(),
                SpecMember {
                    ty: SpecType::TypeName("HOST.Net.TCPStream".into()),
                    is_static: false,
                    private: false,
                    mutable: false,
                },
            ),
            (
                "TCPListener".into(),
                SpecMember {
                    ty: SpecType::TypeName("HOST.Net.TCPListener".into()),
                    is_static: false,
                    private: false,
                    mutable: false,
                },
            ),
            (
                "TCPConnect".into(),
                SpecMember {
                    ty: SpecType::Function {
                        parameters: vec![
                            SpecType::Named("HOST.Net.Endpoint".into()),
                            SpecType::Integer(SpecIntegerType::Int32),
                        ],
                        return_type: Box::new(SpecType::Alternative(vec![
                            SpecType::Named("HOST.Net.TCPStream".into()),
                            SpecType::Named("Error".into()),
                        ])),
                    },
                    is_static: false,
                    private: false,
                    mutable: false,
                },
            ),
            (
                "TCPListen".into(),
                SpecMember {
                    ty: SpecType::Function {
                        parameters: vec![
                            SpecType::Vector {
                                element: Box::new(SpecType::Named("HOST.Net.Endpoint".into())),
                                dimensions: vec![bn_types::RUNTIME_DIMENSION],
                            },
                            SpecType::Integer(SpecIntegerType::Int32),
                        ],
                        return_type: Box::new(SpecType::Alternative(vec![
                            SpecType::Named("HOST.Net.TCPListener".into()),
                            SpecType::Named("Error".into()),
                        ])),
                    },
                    is_static: false,
                    private: false,
                    mutable: false,
                },
            ),
            (
                "UDPBind".into(),
                SpecMember {
                    ty: SpecType::Function {
                        parameters: vec![SpecType::Named("HOST.Net.Endpoint".into())],
                        return_type: Box::new(SpecType::Alternative(vec![
                            SpecType::Named("HOST.Net.UDPSocket".into()),
                            SpecType::Named("Error".into()),
                        ])),
                    },
                    is_static: false,
                    private: false,
                    mutable: false,
                },
            ),
            (
                "Ping".into(),
                SpecMember {
                    ty: SpecType::Function {
                        parameters: vec![
                            SpecType::Named("HOST.Net.Address".into()),
                            SpecType::Integer(SpecIntegerType::Int32),
                        ],
                        return_type: Box::new(SpecType::Alternative(vec![
                            SpecType::Named("HOST.Net.PingReply".into()),
                            SpecType::Named("Error".into()),
                        ])),
                    },
                    is_static: false,
                    private: false,
                    mutable: false,
                },
            ),
            (
                "Neighbor".into(),
                SpecMember {
                    ty: SpecType::Function {
                        parameters: vec![SpecType::Named("HOST.Net.Address".into())],
                        return_type: Box::new(SpecType::Alternative(vec![
                            SpecType::Named("HOST.Net.Address".into()),
                            SpecType::Named("Error".into()),
                        ])),
                    },
                    is_static: false,
                    private: false,
                    mutable: false,
                },
            ),
            (
                "Resolve".into(),
                SpecMember {
                    ty: SpecType::Function {
                        parameters: vec![
                            SpecType::String,
                            SpecType::Integer(SpecIntegerType::Int32),
                        ],
                        return_type: Box::new(SpecType::Alternative(vec![
                            SpecType::Named("HOST.Net.Addresses".into()),
                            SpecType::Named("Error".into()),
                        ])),
                    },
                    is_static: false,
                    private: false,
                    mutable: false,
                },
            ),
            (
                "Reverse".into(),
                SpecMember {
                    ty: SpecType::Function {
                        parameters: vec![
                            SpecType::Named("HOST.Net.Address".into()),
                            SpecType::Integer(SpecIntegerType::Int32),
                        ],
                        return_type: Box::new(SpecType::Alternative(vec![
                            SpecType::String,
                            SpecType::Named("Error".into()),
                        ])),
                    },
                    is_static: false,
                    private: false,
                    mutable: false,
                },
            ),
        ]),
    );
}

#[allow(clippy::too_many_lines)]
pub(super) fn declare_9(catalog: &mut Catalog) {
    catalog.members.insert(
        "HOST.Net.Address".into(),
        BTreeMap::from([
            (
                "Parse".into(),
                SpecMember {
                    ty: SpecType::Function {
                        parameters: vec![SpecType::String],
                        return_type: Box::new(SpecType::Alternative(vec![
                            SpecType::Named("HOST.Net.Address".into()),
                            SpecType::Named("Error".into()),
                        ])),
                    },
                    is_static: true,
                    private: false,
                    mutable: false,
                },
            ),
            (
                "ToString".into(),
                SpecMember {
                    ty: SpecType::Function {
                        parameters: Vec::new(),
                        return_type: Box::new(SpecType::String),
                    },
                    is_static: false,
                    private: false,
                    mutable: false,
                },
            ),
            (
                "IsIPv4".into(),
                SpecMember {
                    ty: SpecType::Function {
                        parameters: Vec::new(),
                        return_type: Box::new(SpecType::Boolean),
                    },
                    is_static: false,
                    private: false,
                    mutable: false,
                },
            ),
            (
                "IsIPv6".into(),
                SpecMember {
                    ty: SpecType::Function {
                        parameters: Vec::new(),
                        return_type: Box::new(SpecType::Boolean),
                    },
                    is_static: false,
                    private: false,
                    mutable: false,
                },
            ),
            (
                "IsLoopback".into(),
                SpecMember {
                    ty: SpecType::Function {
                        parameters: Vec::new(),
                        return_type: Box::new(SpecType::Boolean),
                    },
                    is_static: false,
                    private: false,
                    mutable: false,
                },
            ),
            (
                "IsPrivate".into(),
                SpecMember {
                    ty: SpecType::Function {
                        parameters: Vec::new(),
                        return_type: Box::new(SpecType::Boolean),
                    },
                    is_static: false,
                    private: false,
                    mutable: false,
                },
            ),
            (
                "IsLinkLocal".into(),
                SpecMember {
                    ty: SpecType::Function {
                        parameters: Vec::new(),
                        return_type: Box::new(SpecType::Boolean),
                    },
                    is_static: false,
                    private: false,
                    mutable: false,
                },
            ),
            (
                "IsMulticast".into(),
                SpecMember {
                    ty: SpecType::Function {
                        parameters: Vec::new(),
                        return_type: Box::new(SpecType::Boolean),
                    },
                    is_static: false,
                    private: false,
                    mutable: false,
                },
            ),
        ]),
    );
}

pub(super) fn declare_10(catalog: &mut Catalog) {
    catalog.members.insert(
        "HOST.Net.Endpoint".into(),
        BTreeMap::from([
            (
                "Create".into(),
                SpecMember {
                    ty: SpecType::Function {
                        parameters: vec![
                            SpecType::Named("HOST.Net.Address".into()),
                            SpecType::Integer(SpecIntegerType::UInt16),
                        ],
                        return_type: Box::new(SpecType::Alternative(vec![
                            SpecType::Named("HOST.Net.Endpoint".into()),
                            SpecType::Named("Error".into()),
                        ])),
                    },
                    is_static: true,
                    private: false,
                    mutable: false,
                },
            ),
            (
                "Address".into(),
                SpecMember {
                    ty: SpecType::Function {
                        parameters: Vec::new(),
                        return_type: Box::new(SpecType::Named("HOST.Net.Address".into())),
                    },
                    is_static: false,
                    private: false,
                    mutable: false,
                },
            ),
            (
                "Port".into(),
                SpecMember {
                    ty: SpecType::Function {
                        parameters: Vec::new(),
                        return_type: Box::new(SpecType::Integer(SpecIntegerType::UInt16)),
                    },
                    is_static: false,
                    private: false,
                    mutable: false,
                },
            ),
        ]),
    );
}
