// Turns the C ABI structs of `bn_abi_layout` into a C header. Build scripts
// include this file; it is not a crate.

use std::collections::BTreeMap;
use std::fmt::Write as _;

struct Field {
    name: String,
    ty: String,
}

struct Record {
    name: String,
    fields: Vec<Field>,
}

fn write_header(code: &mut String, args: std::fmt::Arguments<'_>) {
    code.write_fmt(args).expect("format the header");
}

fn generate_header(source: &str) -> String {
    let aliases = function_aliases(source);
    let records = records(source);
    let functions = exported_functions(source);
    assert!(!records.is_empty(), "bn_abi_layout declares no ABI struct");
    assert!(
        !functions.is_empty(),
        "ABI sources declare no exported C function"
    );
    let mut header =
        String::from("/* Generated from crates/bn_abi_layout/src/lib.rs. Do not edit. */\n");
    header.push_str("#ifndef BN_ABI_H\n#define BN_ABI_H\n\n");
    header.push_str("#include <stddef.h>\n");
    header.push_str("#include <stdint.h>\n\n");
    write_constants(&mut header, source);
    header.push_str("typedef void (*BnLibraryDestructor)(void *);\ntypedef void (*BnCopyEndAction)(uint64_t);\n\n");
    for record in &records {
        write_header(
            &mut header,
            format_args!("typedef struct {} {{\n", record.name),
        );
        for field in &record.fields {
            write_header(
                &mut header,
                format_args!("    {};\n", field_declaration(field, &aliases)),
            );
        }
        write_header(&mut header, format_args!("}} {};\n\n", record.name));
    }
    header.push_str(
        "/* Whether a host of ABI version `host` serves a library built for `library`. */\n\
         #define BN_ABI_SERVED_BY(host, library) \\\n\
         \x20   ((library) == (host) || ((library) >= 1u && (library) <= (host)))\n\
         #define BN_HOST_SLOT_END(field) \\\n\
         \x20   ((uint32_t)(offsetof(bn_host_v1, field) + sizeof(((const bn_host_v1 *)0)->field)))\n\
         #define BN_HOST_HAS_SLOT(ctx, field) \\\n\
         \x20   ((ctx) != NULL && BN_ABI_SERVED_BY((ctx)->abi_version, BN_ABI_VERSION) && \\\n\
         \x20    (ctx)->size >= (uint32_t)sizeof(bn_ctx) && (ctx)->host != NULL && \\\n\
         \x20    BN_ABI_SERVED_BY((ctx)->host->abi_version, BN_ABI_VERSION) && \\\n\
         \x20    (ctx)->host->size >= BN_HOST_SLOT_END(field) && (ctx)->host->field != NULL)\n\n",
    );
    for function in &functions {
        write_header(&mut header, format_args!("{function};\n"));
    }
    write_layout_macros(&mut header, &records);
    header.push_str("\n#endif\n");
    header
}

/// The ABI version and the `i32` constants of the ABI, with the value the Rust
/// source gives them. A name without the `BN_` prefix gets it.
fn write_constants(header: &mut String, source: &str) {
    for line in source.lines() {
        let Some((name, rest)) = line
            .strip_prefix("pub const ")
            .and_then(|rest| rest.split_once(": "))
        else {
            continue;
        };
        let Some((ty, value)) = rest
            .strip_suffix(';')
            .and_then(|rest| rest.split_once(" = "))
        else {
            continue;
        };
        if name == "ABI_VERSION" {
            write_header(header, format_args!("#define BN_ABI_VERSION {value}u\n"));
        } else if ty == "i32" {
            let prefix = if name.starts_with("BN_") { "" } else { "BN_" };
            write_header(header, format_args!("#define {prefix}{name} ({value})\n"));
        }
    }
    header.push('\n');
}

fn records(source: &str) -> Vec<Record> {
    let mut found = Vec::new();
    let mut lines = source.lines();
    while let Some(line) = lines.next() {
        let Some(name) = line.trim().strip_prefix("pub struct ") else {
            continue;
        };
        let Some(name) = name.strip_suffix(" {") else {
            continue;
        };
        let mut fields = Vec::new();
        for body in lines.by_ref() {
            let body = body.trim();
            if body.starts_with('}') {
                break;
            }
            let Some(rest) = body.strip_prefix("pub ") else {
                continue;
            };
            let Some((name, ty)) = rest.split_once(':') else {
                continue;
            };
            fields.push(Field {
                name: name.trim().to_owned(),
                ty: ty.trim().trim_end_matches(',').to_owned(),
            });
        }
        found.push(Record {
            name: name.to_owned(),
            fields,
        });
    }
    found
}

fn function_aliases(source: &str) -> BTreeMap<String, String> {
    let mut aliases = BTreeMap::new();
    let mut lines = source.lines();
    while let Some(line) = lines.next() {
        let Some(rest) = line.trim().strip_prefix("pub type ") else {
            continue;
        };
        let mut statement = rest.to_owned();
        while !statement.contains(';') {
            let Some(next) = lines.next() else {
                break;
            };
            statement.push(' ');
            statement.push_str(next.trim());
        }
        let Some((name, rhs)) = statement.split_once(" = ") else {
            continue;
        };
        let Some(rhs) = rhs.trim().strip_prefix("extern \"C\" fn(") else {
            continue;
        };
        let Some((arguments, yielded)) = rhs.split_once(") -> ") else {
            continue;
        };
        let yielded = yielded.trim().trim_end_matches(';');
        let mut declaration = c_type(yielded);
        declaration.push_str(" (*{name})(");
        declaration.push_str(&c_parameters(arguments));
        declaration.push(')');
        drop(aliases.insert(name.trim().to_owned(), declaration));
    }
    aliases
}

fn field_declaration(field: &Field, aliases: &BTreeMap<String, String>) -> String {
    if let Some(template) = aliases.get(&field.ty) {
        return template.replace("{name}", &field.name);
    }
    if let Some(inner) = field.ty.strip_prefix('[').and_then(|s| s.strip_suffix(']'))
        && let Some((elem, count)) = inner.split_once(';')
    {
        return format!("{} {}[{}]", c_type(elem.trim()), field.name, count.trim());
    }
    let mut declaration = c_type(&field.ty);
    declaration.push(' ');
    declaration.push_str(&field.name);
    declaration
}

fn c_parameters(arguments: &str) -> String {
    if arguments.is_empty() {
        return "void".to_owned();
    }
    let mut rendered = String::new();
    for (index, argument) in arguments.split(',').enumerate() {
        if index > 0 {
            rendered.push_str(", ");
        }
        rendered.push_str(&c_type(argument.trim()));
    }
    rendered
}

fn exported_functions(source: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut lines = source.lines();
    let mut in_extern_c = false;
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if trimmed == "extern \"C\" {" || trimmed == "unsafe extern \"C\" {" {
            in_extern_c = true;
            continue;
        }
        if in_extern_c && trimmed == "}" {
            in_extern_c = false;
            continue;
        }
        let (rest, terminator) = if let Some(rest) = trimmed.strip_prefix("pub extern \"C\" fn ") {
            (rest, '{')
        } else if in_extern_c && let Some(rest) = trimmed.strip_prefix("pub fn ") {
            (rest, ';')
        } else {
            continue;
        };
        let mut signature = rest.to_owned();
        while !signature.contains(terminator) {
            let Some(next) = lines.next() else {
                break;
            };
            signature.push(' ');
            signature.push_str(next.trim());
        }
        let Some((signature, _)) = signature.split_once(terminator) else {
            continue;
        };
        let Some((name, rest)) = signature.trim().split_once('(') else {
            continue;
        };
        let Some((arguments, yielded)) = rest.split_once(") -> ") else {
            continue;
        };
        let mut prototype = c_type(yielded.trim());
        prototype.push(' ');
        prototype.push_str(name.trim());
        prototype.push('(');
        prototype.push_str(&c_named_parameters(arguments));
        prototype.push(')');
        found.push(prototype);
    }
    found
}

fn c_named_parameters(arguments: &str) -> String {
    let mut rendered = String::new();
    for raw in arguments.split(',') {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((name, ty)) = trimmed.split_once(':') else {
            panic!("ABI function parameter lacks a type: {trimmed}");
        };
        if !rendered.is_empty() {
            rendered.push_str(", ");
        }
        let c_ty = c_type(ty.trim());
        rendered.push_str(&c_ty);
        if !c_ty.ends_with('*') {
            rendered.push(' ');
        }
        rendered.push_str(name.trim());
    }
    if rendered.is_empty() {
        "void".to_owned()
    } else {
        rendered
    }
}

fn c_type(ty: &str) -> String {
    match ty {
        "u8" => "uint8_t",
        "i32" => "int32_t",
        "u32" => "uint32_t",
        "i64" => "int64_t",
        "u64" => "uint64_t",
        "*mut c_void" => "void *",
        "*const c_void" => "const void *",
        "*mut c_char" => "char *",
        "*const c_char" => "const char *",
        "*const u8" => "const uint8_t *",
        "*mut u8" => "uint8_t *",
        "*mut *const u8" => "const uint8_t **",
        "*mut *mut c_char" => "char **",
        "*const u32" => "const uint32_t *",
        "*mut u32" => "uint32_t *",
        "*mut i64" => "int64_t *",
        "*mut u64" => "uint64_t *",
        "*const u64" => "const uint64_t *",
        "*const bn_host_v1" => "const bn_host_v1 *",
        "*mut bn_host_v1" => "bn_host_v1 *",
        "*mut bn_report" => "bn_report *",
        "*const bn_report" => "const bn_report *",
        "*const bn_ctx" => "const bn_ctx *",
        "*mut bn_ctx" => "bn_ctx *",
        "BnLibraryDestructor" | "Option<BnLibraryDestructor>" => "BnLibraryDestructor",
        "Option<BnCopyEndAction>" => "BnCopyEndAction",
        other => panic!("no C spelling for ABI type {other}"),
    }
    .to_owned()
}

fn write_layout_macros(header: &mut String, records: &[Record]) {
    header.push('\n');
    for record in records {
        write_header(
            header,
            format_args!(
                "struct bn_align_{} {{ char byte; {} value; }};\n",
                record.name, record.name
            ),
        );
    }
    let mut entries = Vec::new();
    for record in records {
        entries.push(format!("(uint32_t)sizeof({})", record.name));
        entries.push(format!(
            "(uint32_t)offsetof(struct bn_align_{}, value)",
            record.name
        ));
        for field in &record.fields {
            entries.push(format!(
                "(uint32_t)offsetof({}, {})",
                record.name, field.name
            ));
        }
    }
    write_header(
        header,
        format_args!("\n#define BN_ABI_LAYOUT_COUNT {}u\n", entries.len()),
    );
    header.push_str("#define BN_ABI_C_LAYOUT_VALUES \\\n");
    for (index, entry) in entries.iter().enumerate() {
        if index + 1 < entries.len() {
            write_header(header, format_args!("    {entry}, \\\n"));
        } else {
            write_header(header, format_args!("    {entry}\n"));
        }
    }
}
