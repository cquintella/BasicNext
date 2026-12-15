use super::{Catalog, SpecIntegerType, SpecMember, SpecType};
use std::collections::BTreeMap;

pub(super) fn declare_keyboard(catalog: &mut Catalog) {
    let member = |parameters, result| SpecMember {
        ty: SpecType::Function {
            parameters,
            return_type: Box::new(SpecType::Alternative(vec![
                result,
                SpecType::Named("Error".into()),
            ])),
        },
        is_static: false,
        private: false,
        mutable: false,
    };
    catalog.members.insert(
        bn_types::HOST_KEYBOARD.into(),
        BTreeMap::from([
            ("KeyAvailable".into(), member(Vec::new(), SpecType::Boolean)),
            (
                "PollKey".into(),
                member(Vec::new(), SpecType::Integer(SpecIntegerType::Int32)),
            ),
            (
                "IsDown".into(),
                member(
                    vec![SpecType::Integer(SpecIntegerType::Int32)],
                    SpecType::Boolean,
                ),
            ),
            (
                "Flush".into(),
                member(Vec::new(), SpecType::Named("VOID".into())),
            ),
        ]),
    );
}

pub(super) fn declare_config(catalog: &mut Catalog) {
    let member = |parameters, result| SpecMember {
        ty: SpecType::Function {
            parameters,
            return_type: Box::new(SpecType::Alternative(vec![
                result,
                SpecType::Named("Error".into()),
            ])),
        },
        is_static: false,
        private: false,
        mutable: false,
    };
    catalog.members.insert(
        bn_types::HOST_CONFIG.into(),
        BTreeMap::from([
            (
                "Get".into(),
                member(vec![SpecType::String], SpecType::String),
            ),
            (
                "Set".into(),
                member(
                    vec![SpecType::String, SpecType::String],
                    SpecType::Named("VOID".into()),
                ),
            ),
        ]),
    );
}

pub(super) fn declare_env(catalog: &mut Catalog) {
    catalog.members.insert(
        "HOST.Env".into(),
        BTreeMap::from([
            (
                "Get".into(),
                SpecMember {
                    ty: SpecType::Function {
                        parameters: vec![SpecType::String],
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
            (
                "Has".into(),
                SpecMember {
                    ty: SpecType::Function {
                        parameters: vec![SpecType::String],
                        return_type: Box::new(SpecType::Alternative(vec![
                            SpecType::Boolean,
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
