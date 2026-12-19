use super::{Catalog, SpecIntegerType, SpecMember, SpecType};
use bn_types::error_codes::keyboard as kb_val;
use std::collections::BTreeMap;

/// Member name and integer value of every `HOST.Keyboard` constant (error codes and key codes).
pub(crate) const KEYBOARD_CONSTANTS: [(&str, i32); 36] = [
    (bn_catalog::keyboard::CONST_NOT_A_TTY, kb_val::NOT_A_TTY),
    (bn_catalog::keyboard::CONST_UNSUPPORTED, kb_val::UNSUPPORTED),
    (bn_catalog::keyboard::CONST_IO_ERROR, kb_val::IO_ERROR),
    (
        bn_catalog::keyboard::CONST_POLICY_DENIED,
        kb_val::POLICY_DENIED,
    ),
    (bn_catalog::keyboard::CONST_KEY_NONE, kb_val::KEY_NONE),
    (
        bn_catalog::keyboard::CONST_KEY_BACKSPACE,
        kb_val::KEY_BACKSPACE,
    ),
    (bn_catalog::keyboard::CONST_KEY_TAB, kb_val::KEY_TAB),
    (bn_catalog::keyboard::CONST_KEY_ENTER, kb_val::KEY_ENTER),
    (bn_catalog::keyboard::CONST_KEY_ESC, kb_val::KEY_ESC),
    (bn_catalog::keyboard::CONST_KEY_SPACE, kb_val::KEY_SPACE),
    (bn_catalog::keyboard::CONST_KEY_UP, kb_val::KEY_UP),
    (bn_catalog::keyboard::CONST_KEY_DOWN, kb_val::KEY_DOWN),
    (bn_catalog::keyboard::CONST_KEY_LEFT, kb_val::KEY_LEFT),
    (bn_catalog::keyboard::CONST_KEY_RIGHT, kb_val::KEY_RIGHT),
    (bn_catalog::keyboard::CONST_KEY_HOME, kb_val::KEY_HOME),
    (bn_catalog::keyboard::CONST_KEY_END, kb_val::KEY_END),
    (bn_catalog::keyboard::CONST_KEY_PAGE_UP, kb_val::KEY_PAGE_UP),
    (
        bn_catalog::keyboard::CONST_KEY_PAGE_DOWN,
        kb_val::KEY_PAGE_DOWN,
    ),
    (bn_catalog::keyboard::CONST_KEY_INSERT, kb_val::KEY_INSERT),
    (bn_catalog::keyboard::CONST_KEY_DELETE, kb_val::KEY_DELETE),
    (bn_catalog::keyboard::CONST_KEY_F1, kb_val::KEY_F1),
    (bn_catalog::keyboard::CONST_KEY_F2, kb_val::KEY_F2),
    (bn_catalog::keyboard::CONST_KEY_F3, kb_val::KEY_F3),
    (bn_catalog::keyboard::CONST_KEY_F4, kb_val::KEY_F4),
    (bn_catalog::keyboard::CONST_KEY_F5, kb_val::KEY_F5),
    (bn_catalog::keyboard::CONST_KEY_F6, kb_val::KEY_F6),
    (bn_catalog::keyboard::CONST_KEY_F7, kb_val::KEY_F7),
    (bn_catalog::keyboard::CONST_KEY_F8, kb_val::KEY_F8),
    (bn_catalog::keyboard::CONST_KEY_F9, kb_val::KEY_F9),
    (bn_catalog::keyboard::CONST_KEY_F10, kb_val::KEY_F10),
    (bn_catalog::keyboard::CONST_KEY_F11, kb_val::KEY_F11),
    (bn_catalog::keyboard::CONST_KEY_F12, kb_val::KEY_F12),
    (bn_catalog::keyboard::CONST_KEY_SHIFT, kb_val::KEY_SHIFT),
    (bn_catalog::keyboard::CONST_KEY_CTRL, kb_val::KEY_CTRL),
    (bn_catalog::keyboard::CONST_KEY_ALT, kb_val::KEY_ALT),
    (bn_catalog::keyboard::CONST_KEY_QUIT, kb_val::KEY_QUIT),
];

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
        bn_catalog::keyboard::CAPABILITY.into(),
        BTreeMap::from([
            (
                bn_catalog::keyboard::MEMBER_KEY_AVAILABLE.into(),
                member(Vec::new(), SpecType::Boolean),
            ),
            (
                bn_catalog::keyboard::MEMBER_POLL_KEY.into(),
                member(Vec::new(), SpecType::Integer(SpecIntegerType::Int32)),
            ),
            (
                bn_catalog::keyboard::MEMBER_IS_DOWN.into(),
                member(
                    vec![SpecType::Integer(SpecIntegerType::Int32)],
                    SpecType::Boolean,
                ),
            ),
            (
                bn_catalog::keyboard::MEMBER_FLUSH.into(),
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
