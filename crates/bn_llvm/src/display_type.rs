use bn_types::{FloatType, Type};

pub(super) fn display_type(ty: &Type) -> String {
    match ty {
        Type::Named(name) | Type::TypeName(name) => name.clone(),
        Type::ImportedNamed { module, name } | Type::ImportedTypeName { module, name } => {
            format!("MODULE#{}.{}", module.0, name)
        }
        Type::Boolean => "BOOLEAN".into(),
        Type::Integer(kind) => bn_types::integer_type_name(*kind).into(),
        Type::IntegerLiteral(_) => "INT32".into(),
        Type::Float(FloatType::Float32) => "FLOAT32".into(),
        Type::Float(FloatType::Float64) | Type::FloatLiteral => "FLOAT64".into(),
        Type::String => "STRING".into(),
        Type::Null => "NULL".into(),
        Type::NotAvailable => "NA".into(),
        Type::EndOfFile => "EOF".into(),
        Type::HostArgs => bn_catalog::text("llvm", "msg.host_args").into(),
        Type::HostEnv => bn_catalog::text("llvm", "msg.host_env").into(),
        Type::HostConfig => bn_catalog::text("llvm", "msg.host_config").into(),
        Type::HostKeyboard => bn_catalog::text("llvm", "msg.host_keyboard").into(),
        Type::HostNativeHandle => bn_catalog::text("llvm", "msg.host_native_handle").into(),
        Type::Unknown => "UNKNOWN".into(),
        Type::HostClock => "HOST.Clock".into(),
        Type::HostRandom => "HOST.Random".into(),
        Type::HostConsole => "HOST.Console".into(),
        Type::HostFileSystem => "HOST.FileSystem".into(),
        Type::HostNet => "HOST.Net".into(),
        Type::Module(id) => format!("MODULE {}", id.0),
        Type::Alternative(alternatives) => alternatives
            .iter()
            .map(display_type)
            .collect::<Vec<_>>()
            .join(" OR "),
        Type::Function {
            parameters,
            return_type,
        } => format!(
            "FUNCTION({}) AS {}",
            parameters
                .iter()
                .map(display_type)
                .collect::<Vec<_>>()
                .join(", "),
            display_type(return_type)
        ),
        Type::Vector {
            element,
            dimensions,
        } => format!(
            "{}{}",
            display_type(element),
            dimensions
                .iter()
                .fold(String::new(), |mut name, dimension| {
                    use std::fmt::Write as _;
                    if *dimension == bn_types::RUNTIME_DIMENSION {
                        name.push_str("[]");
                    } else {
                        let _ = write!(name, "[{dimension}]");
                    }
                    name
                })
        ),
        Type::Pointer { element, length } => match length {
            bn_types::PointerLength::One => format!("POINTER TO {}", display_type(element)),
            bn_types::PointerLength::Fixed(length) => {
                format!("POINTER TO {}[{length}]", display_type(element))
            }
            bn_types::PointerLength::Dynamic => format!("POINTER TO {}[]", display_type(element)),
        },
        other => format!("{other:?}").to_uppercase(),
    }
}
