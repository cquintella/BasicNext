// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Parser and record validation for version-2 `<Module>.binding` descriptors.

use super::{
    AbiType, BINDING_FORMAT_VERSION, BindingError, BindingErrorReason, BindingTable,
    COMMENT_PREFIX, ERROR_ALTERNATIVE, FIELD_SEPARATOR, LinkKind, LinkRequirement,
    MAX_BINDING_BYTES, MEMBER_SEPARATOR, MemberBinding, NO_PARAMETERS, NativeBinding,
    PARAMETER_SEPARATOR, Platform, RECORD_ABI, RECORD_ARCHIVE, RECORD_BINDING, RECORD_DESTROY,
    RECORD_LINK, RECORD_NATIVE, RECORD_STOP, RECORD_STOP_WITHOUT_IDS, RECORD_SYMBOL, RECORD_USES,
    Receiver, RecordShape, ResultConvention, VOID_RESULT, WordCategory,
};
use crate::capability::declared_capability;

pub(super) fn parse_descriptor(text: &str) -> Result<BindingTable, BindingError> {
    if text.len() > MAX_BINDING_BYTES {
        return Err(BindingError {
            line: 0,
            reason: BindingErrorReason::TooLarge { bytes: text.len() },
        });
    }
    let mut reader = Reader::default();
    for (index, line) in text.lines().enumerate() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.trim().is_empty() || line.starts_with(COMMENT_PREFIX) {
            continue;
        }
        let fields = line.split(FIELD_SEPARATOR).collect::<Vec<_>>();
        reader.record(&fields).map_err(|reason| BindingError {
            line: index + 1,
            reason,
        })?;
    }
    reader.finish()
}

/// The state of a descriptor being read: the table so far, and whether the
/// version record has been seen.
#[derive(Default)]
struct Reader {
    table: BindingTable,
    versioned: bool,
    has_archive: bool,
}

type RecordResult = Result<(), BindingErrorReason>;
/// Reads the fields of one record into the table.
type RecordReader = fn(&mut Reader, &[&str]) -> RecordResult;

impl Reader {
    fn record(&mut self, fields: &[&str]) -> RecordResult {
        let word = fields.first().copied().unwrap_or_default();
        if !self.versioned {
            if word != RECORD_BINDING.0 {
                return Err(BindingErrorReason::MissingVersion);
            }
            check_field_count(fields, RECORD_BINDING)?;
            return self.version(fields[1]);
        }
        let records: [(RecordShape, RecordReader); 8] = [
            (RECORD_ABI, Self::abi_version),
            (RECORD_ARCHIVE, Self::archive),
            (RECORD_LINK, Self::link),
            (RECORD_SYMBOL, Self::symbol_override),
            (RECORD_DESTROY, Self::destroy_override),
            (RECORD_STOP, Self::stop_override),
            (RECORD_NATIVE, Self::native),
            (RECORD_USES, Self::uses),
        ];
        let Some((record, read)) = records.iter().find(|((name, _), _)| *name == word) else {
            return Err(BindingErrorReason::UnknownRecord {
                record: word.to_owned(),
            });
        };
        if *record != RECORD_STOP || fields.len() != RECORD_STOP_WITHOUT_IDS.1 {
            check_field_count(fields, *record)?;
        }
        read(self, fields)
    }

    fn version(&mut self, found: &str) -> RecordResult {
        match found.parse::<u32>() {
            Ok(version) if version == BINDING_FORMAT_VERSION => {
                self.table.version = version;
                self.versioned = true;
                Ok(())
            }
            _ => Err(BindingErrorReason::UnsupportedVersion {
                found: found.to_owned(),
            }),
        }
    }

    fn abi_version(&mut self, fields: &[&str]) -> RecordResult {
        if self.table.abi.is_some() {
            return Err(BindingErrorReason::DuplicateAbi);
        }
        match fields[1].parse::<u32>() {
            Ok(version) => {
                self.table.abi = Some(version);
                Ok(())
            }
            Err(_) => Err(BindingErrorReason::UnsupportedVersion {
                found: fields[1].to_owned(),
            }),
        }
    }

    fn archive(&mut self, fields: &[&str]) -> RecordResult {
        if self.has_archive {
            return Err(BindingErrorReason::DuplicateArchive);
        }
        self.table.archive = identifier(fields[1], WordCategory::Archive)?;
        self.has_archive = true;
        Ok(())
    }

    fn link(&mut self, fields: &[&str]) -> RecordResult {
        let platform = Platform::from_word(fields[1])
            .ok_or_else(|| unknown_word(fields[1], WordCategory::Platform))?;
        let kind = LinkKind::from_word(fields[2])
            .ok_or_else(|| unknown_word(fields[2], WordCategory::LinkKind))?;
        let name = identifier(fields[3], WordCategory::Symbol)?;
        self.table.link.push(LinkRequirement {
            platform,
            kind,
            name,
        });
        Ok(())
    }

    fn symbol_override(&mut self, fields: &[&str]) -> RecordResult {
        let member = member_name(fields[1])?;
        if self.table.symbol_overrides.contains_key(&member) {
            return Err(BindingErrorReason::DuplicateSymbol { name: member });
        }
        let symbol = identifier(fields[2], WordCategory::Symbol)?;
        self.table.symbol_overrides.insert(member, symbol);
        Ok(())
    }

    fn destroy_override(&mut self, fields: &[&str]) -> RecordResult {
        let class = identifier(fields[1], WordCategory::Class)?;
        if self.table.destroy_overrides.contains_key(&class) {
            return Err(BindingErrorReason::DuplicateDestroy { name: class });
        }
        let destructor = identifier(fields[2], WordCategory::Symbol)?;
        self.table.destroy_overrides.insert(class, destructor);
        Ok(())
    }

    fn stop_override(&mut self, fields: &[&str]) -> RecordResult {
        let member = member_name(fields[1])?;
        if self.table.stop_overrides.contains_key(&member) {
            return Err(BindingErrorReason::DuplicateStop { name: member });
        }
        let stops = match fields.get(2) {
            Some(ids) => parse_stop_ids(ids)?,
            None => Vec::new(),
        };
        self.table.stop_overrides.insert(member, stops);
        Ok(())
    }

    fn uses(&mut self, fields: &[&str]) -> RecordResult {
        let capability = identifier(fields[1], WordCategory::Capability)?;
        if declared_capability(&capability).is_none() {
            return Err(unknown_word(fields[1], WordCategory::Capability));
        }
        self.table.uses.push(capability);
        Ok(())
    }

    fn native(&mut self, fields: &[&str]) -> RecordResult {
        let member = member_name(fields[1])?;
        let symbol = identifier(fields[2], WordCategory::Symbol)?;
        let receiver = Receiver::from_word(fields[3])
            .ok_or_else(|| unknown_word(fields[3], WordCategory::Receiver))?;
        let parameters = parameters(fields[4])?;
        let (result, stops) = result_convention(fields[5])?;
        // A constructor makes the object, so it has no receiver; `NEW` yields
        // no `Error`, so it cannot fail: its only result is the new handle.
        let constructor =
            crate::names::classify(&member) == Some(crate::names::EmittedNameKind::Constructor);
        if constructor && receiver != Receiver::Static {
            return Err(unknown_word(fields[3], WordCategory::Receiver));
        }
        if constructor && result != ResultConvention::Value(AbiType::Handle) {
            return Err(unknown_word(fields[5], WordCategory::Result));
        }
        // A `STRUCT`, `vector`, or `region` has no return value convention.
        if matches!(
            result,
            ResultConvention::Value(AbiType::Struct | AbiType::Vector | AbiType::Region)
                | ResultConvention::ValueOrError(
                    AbiType::Struct | AbiType::Vector | AbiType::Region
                )
                | ResultConvention::ValueOrNaOrError(
                    AbiType::Struct | AbiType::Vector | AbiType::Region
                )
        ) {
            return Err(unknown_word(fields[5], WordCategory::Result));
        }
        self.insert_member(
            member,
            MemberBinding::Native(NativeBinding {
                symbol,
                parameters,
                result,
                receiver,
                stops,
                declared_parameters: Vec::new(),
                declared_result: String::new(),
            }),
        )
    }

    fn insert_member(&mut self, member: String, binding: MemberBinding) -> RecordResult {
        if self.table.members.contains_key(&member) {
            return Err(BindingErrorReason::DuplicateMember { name: member });
        }
        self.table.members.insert(member, binding);
        Ok(())
    }

    fn finish(self) -> Result<BindingTable, BindingError> {
        let reason = if !self.versioned {
            BindingErrorReason::MissingVersion
        } else if !self.has_archive {
            BindingErrorReason::MissingArchive
        } else {
            return Ok(self.table);
        };
        Err(BindingError { line: 0, reason })
    }
}

fn check_field_count(fields: &[&str], (record, expected): RecordShape) -> RecordResult {
    if fields.len() == expected {
        Ok(())
    } else {
        Err(BindingErrorReason::FieldCount {
            record: record.to_owned(),
            expected,
            found: fields.len(),
        })
    }
}

fn unknown_word(word: &str, category: WordCategory) -> BindingErrorReason {
    BindingErrorReason::UnknownWord {
        word: word.to_owned(),
        category,
    }
}

/// An ASCII identifier (`[A-Za-z_][A-Za-z0-9_]*`): a C symbol, a class or
/// an archive name.
fn is_identifier(name: &str) -> bool {
    let mut characters = name.chars();
    characters
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && characters.all(|character| character.is_ascii_alphanumeric() || character == '_')
}

fn identifier(name: &str, category: WordCategory) -> Result<String, BindingErrorReason> {
    if is_identifier(name) {
        Ok(name.to_owned())
    } else {
        Err(BindingErrorReason::InvalidName {
            name: name.to_owned(),
            category,
        })
    }
}

/// `Class.Member` or a free function's name.
fn member_name(name: &str) -> Result<String, BindingErrorReason> {
    let valid = match name.split_once(MEMBER_SEPARATOR) {
        Some((class, member)) => is_identifier(class) && is_identifier(member),
        None => is_identifier(name),
    };
    if valid {
        Ok(name.to_owned())
    } else {
        Err(BindingErrorReason::InvalidName {
            name: name.to_owned(),
            category: WordCategory::Member,
        })
    }
}

fn parameters(field: &str) -> Result<Vec<AbiType>, BindingErrorReason> {
    if field == NO_PARAMETERS {
        return Ok(Vec::new());
    }
    field
        .split(PARAMETER_SEPARATOR)
        .map(|word| AbiType::from_word(word).ok_or_else(|| unknown_word(word, WordCategory::Type)))
        .collect()
}

const NA_ALTERNATIVE: &str = "|na";
const NA_ERROR_ALTERNATIVE: &str = "|na|error";
const ERROR_NA_ALTERNATIVE: &str = "|error|na";

/// The `stop` word and the separator of its ids: `T|stop:ID+ID`.
const STOP_ALTERNATIVE: &str = "|stop:";
const STOP_SEPARATOR: char = '+';
const ALTERNATIVE_SEPARATOR: char = '|';

/// A result convention and, for `T|stop:ID+ID`, the ids it may stop with.
type ResultWord = (ResultConvention, Vec<bn_diag::DiagId>);

fn result_convention(field: &str) -> Result<ResultWord, BindingErrorReason> {
    if let Some((base, ids)) = field.split_once(STOP_ALTERNATIVE) {
        return stop_result(field, base, ids);
    }
    simple_result(field).map(|convention| (convention, Vec::new()))
}

fn parse_stop_ids(ids: &str) -> Result<Vec<bn_diag::DiagId>, BindingErrorReason> {
    let mut stops = Vec::new();
    for word in ids.split(STOP_SEPARATOR) {
        if word.is_empty() || word.contains(ALTERNATIVE_SEPARATOR) {
            return Err(unknown_word(ids, WordCategory::Diagnostic));
        }
        let id = bn_diag::DiagId::from_code(word)
            .filter(|id| bn_diag::library_stop::is_declarable(*id))
            .ok_or_else(|| unknown_word(word, WordCategory::Diagnostic))?;
        if stops.contains(&id) {
            return Err(unknown_word(ids, WordCategory::Diagnostic));
        }
        stops.push(id);
    }
    Ok(stops)
}

/// `base|stop:ids`: `void` or a value type (no `STRUCT`, `vector`, or
/// `region`: they return no value), then one or more distinct run-time
/// errors whose facts a host can fill (`bn_diag::library_stop`), or none: the
/// failures stop with `LIBRARY_CONTRACT_BROKEN`. `f64|na|stop:ids`
/// is the `FLOAT OR NA` result.
fn stop_result(field: &str, base: &str, ids: &str) -> Result<ResultWord, BindingErrorReason> {
    let malformed = || unknown_word(field, WordCategory::Result);
    let (base, not_available) = match base.strip_suffix(NA_ALTERNATIVE) {
        Some(value) => (value, true),
        None => (base, false),
    };
    let convention = if base == VOID_RESULT && !not_available {
        ResultConvention::VoidOrStop
    } else {
        let value = AbiType::from_word(base)
            .filter(|value| !matches!(value, AbiType::Struct | AbiType::Vector | AbiType::Region))
            .filter(|value| !not_available || value.may_be_na_without_error())
            .ok_or_else(malformed)?;
        if not_available {
            ResultConvention::ValueOrNa(value)
        } else {
            ResultConvention::ValueOrStop(value)
        }
    };
    if ids.is_empty() {
        return Ok((convention, Vec::new()));
    }
    let stops = parse_stop_ids(ids).map_err(|err| match err {
        BindingErrorReason::UnknownWord {
            category: WordCategory::Diagnostic,
            word,
        } if word != ids => BindingErrorReason::UnknownWord {
            word,
            category: WordCategory::Diagnostic,
        },
        _ => malformed(),
    })?;
    Ok((convention, stops))
}

fn simple_result(field: &str) -> Result<ResultConvention, BindingErrorReason> {
    if field == "error|na" || field == "na|error" {
        return Ok(ResultConvention::ErrorOrNa);
    }
    if let Some(base) = field
        .strip_suffix(NA_ERROR_ALTERNATIVE)
        .or_else(|| field.strip_suffix(ERROR_NA_ALTERNATIVE))
    {
        return AbiType::from_word(base)
            .map(ResultConvention::ValueOrNaOrError)
            .ok_or_else(|| unknown_word(field, WordCategory::Result));
    }
    if let Some(base) = field.strip_suffix(NA_ALTERNATIVE) {
        return AbiType::from_word(base)
            .filter(|value| value.may_be_na_without_error())
            .map(ResultConvention::ValueOrNa)
            .ok_or_else(|| unknown_word(field, WordCategory::Result));
    }
    let (base, fallible) = match field.strip_suffix(ERROR_ALTERNATIVE) {
        Some(base) => (base, true),
        None => (field, false),
    };
    let convention = match (base == VOID_RESULT, AbiType::from_word(base), fallible) {
        (true, _, false) => Some(ResultConvention::Void),
        (true, _, true) => Some(ResultConvention::VoidOrError),
        (false, Some(value), false) => Some(ResultConvention::Value(value)),
        (false, Some(value), true) => Some(ResultConvention::ValueOrError(value)),
        (false, None, _) => None,
    };
    convention.ok_or_else(|| unknown_word(field, WordCategory::Result))
}
