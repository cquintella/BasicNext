#![allow(clippy::wildcard_imports)]
use super::runtime::{is_bndata_function, is_bool_vector, is_float_vector, is_string_vector};
use super::*;

#[allow(clippy::too_many_arguments, clippy::trivially_copy_pass_by_ref)]
pub(crate) fn call_instruction_supported(
    module: &Module,
    function: &Function,
    instruction: &Instruction,
    callee: &ValueId,
    arguments: &[ValueId],
    values: &HashMap<ValueId, Type>,
    functions: &HashMap<ValueId, &str>,
    strings: &[(ValueId, String)],
    module_functions: &std::collections::HashSet<&str>,
) -> Result<bool, LoweringError> {
    Ok(match functions.get(callee).copied() {
        Some(bn_ir::names::FOR_CONDITION) => for_condition_supported(arguments, values),
        Some(bn_ir::names::FOR_FITS) => for_fits_supported(arguments, values),
        Some(bn_ir::names::STOPPING | bn_ir::names::STOP_CODE) => arguments.is_empty(),
        Some("HOST.Random.Seed") => arguments.len() == 1,
        Some("HOST.Random.Random") => arguments.is_empty(),
        Some(name) if is_bn_rt_host_call(name) => bn_rt_call_supported(name, arguments, values),
        Some(name)
            if name.ends_with(".Queue.Concurrent")
                || name.ends_with(".Queue.Serial")
                || name.ends_with(".Queue.Auto")
                || name.ends_with(".Queue.Join")
                || name.ends_with(".Queue.Close")
                || name.ends_with(".Ticket.Close")
                || name.ends_with(".Ticket.Id")
                || name.ends_with(".Ticket.Status")
                || name.ends_with(".Ticket.Wait")
                || name.ends_with(".Ticket.Cancel")
                || name.ends_with(".Ticket.Error")
                || name.ends_with(".Ticket.IsDone")
                || name.ends_with(".Group.New")
                || name.ends_with(".Group.Enter")
                || name.ends_with(".Group.Leave")
                || name.ends_with(".Group.Wait")
                || name.ends_with(".Barrier.New")
                || name.ends_with(".Barrier.Wait")
                || name.ends_with(".Semaphore.New")
                || name.ends_with(".Semaphore.Acquire")
                || name.ends_with(".Semaphore.Release")
                || name.ends_with(".Mutex.New")
                || name.ends_with(".Mutex.Lock")
                || name.ends_with(".Mutex.Unlock") =>
        {
            arguments.iter().all(|argument| {
                values
                    .get(argument)
                    .is_some_and(|ty| llvm_type(ty).is_some())
            })
        }
        Some(name) if bnmath_method(module, name).is_some() => bnmath_call_supported(
            bnmath_method(module, name).unwrap_or(name),
            arguments,
            values,
        ),
        #[cfg(feature = "json")]
        Some(name) if bnjson_member(module, name).is_some() => {
            let doc = |argument: &ValueId| {
                values
                    .get(argument)
                    .is_some_and(|ty| carries_bnjson(module, ty))
            };
            let string = |argument: &ValueId| values.get(argument) == Some(&Type::String);
            let integer = |argument: &ValueId| {
                values
                    .get(argument)
                    .and_then(llvm_type)
                    .is_some_and(|ty| ty.is_integer())
            };
            let float = |argument: &ValueId| {
                matches!(
                    values.get(argument),
                    Some(Type::Float(_) | Type::FloatLiteral)
                )
            };
            let boolean = |argument: &ValueId| values.get(argument) == Some(&Type::Boolean);
            match bnjson_member(module, name).unwrap_or(name) {
                "Object" | "Array" => arguments.is_empty(),
                "Kind" | "Length" | "Clone" | "AppendNull" | "Stringify" => {
                    arguments.len() == 1 && doc(&arguments[0])
                }
                "Parse" => arguments.len() == 1 && string(&arguments[0]),
                "Has" | "GetString" | "GetInteger" | "GetFloat" | "GetBoolean" | "GetJson"
                | "SetNull" => arguments.len() == 2 && doc(&arguments[0]) && string(&arguments[1]),
                "SetString" => {
                    arguments.len() == 3
                        && doc(&arguments[0])
                        && string(&arguments[1])
                        && string(&arguments[2])
                }
                "SetInteger" => {
                    arguments.len() == 3
                        && doc(&arguments[0])
                        && string(&arguments[1])
                        && integer(&arguments[2])
                }
                "SetFloat" => {
                    arguments.len() == 3
                        && doc(&arguments[0])
                        && string(&arguments[1])
                        && float(&arguments[2])
                }
                "SetBoolean" => {
                    arguments.len() == 3
                        && doc(&arguments[0])
                        && string(&arguments[1])
                        && boolean(&arguments[2])
                }
                "SetJson" => {
                    arguments.len() == 3
                        && doc(&arguments[0])
                        && string(&arguments[1])
                        && doc(&arguments[2])
                }
                "AppendString" => {
                    arguments.len() == 2 && doc(&arguments[0]) && string(&arguments[1])
                }
                "AppendInteger" => {
                    arguments.len() == 2 && doc(&arguments[0]) && integer(&arguments[1])
                }
                "AppendFloat" => arguments.len() == 2 && doc(&arguments[0]) && float(&arguments[1]),
                "AppendBoolean" => {
                    arguments.len() == 2 && doc(&arguments[0]) && boolean(&arguments[1])
                }
                "AppendJson" => arguments.len() == 2 && doc(&arguments[0]) && doc(&arguments[1]),
                "GetStringAt" | "GetIntegerAt" | "GetFloatAt" | "GetBooleanAt" | "GetJsonAt"
                | "SetNullAt" => {
                    arguments.len() == 2 && doc(&arguments[0]) && integer(&arguments[1])
                }
                "SetStringAt" => {
                    arguments.len() == 3
                        && doc(&arguments[0])
                        && integer(&arguments[1])
                        && string(&arguments[2])
                }
                "SetIntegerAt" => {
                    arguments.len() == 3
                        && doc(&arguments[0])
                        && integer(&arguments[1])
                        && integer(&arguments[2])
                }
                "SetFloatAt" => {
                    arguments.len() == 3
                        && doc(&arguments[0])
                        && integer(&arguments[1])
                        && float(&arguments[2])
                }
                "SetBooleanAt" => {
                    arguments.len() == 3
                        && doc(&arguments[0])
                        && integer(&arguments[1])
                        && boolean(&arguments[2])
                }
                "SetJsonAt" => {
                    arguments.len() == 3
                        && doc(&arguments[0])
                        && integer(&arguments[1])
                        && doc(&arguments[2])
                }
                _ => false,
            }
        }
        Some(name) if bncrypto_method(module, name).is_some() => {
            match bncrypto_method(module, name).unwrap_or(name) {
                "SealAesGcm" | "OpenAesGcm" | "SealChaCha20" | "OpenChaCha20" => {
                    arguments.len() == 4
                        && values.get(&arguments[0]).is_some_and(|ty| {
                            carries_bncrypto_key(module, ty) || carries_bncrypto_bytes(module, ty)
                        })
                        && arguments[1..].iter().all(|argument| {
                            values
                                .get(argument)
                                .is_some_and(|ty| carries_bncrypto_bytes(module, ty))
                        })
                }
                "Slice" => {
                    arguments.len() == 3
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| carries_bncrypto_bytes(module, ty))
                        && arguments[1..].iter().all(|argument| {
                            values
                                .get(argument)
                                .and_then(llvm_type)
                                .is_some_and(|ty| ty.is_integer())
                        })
                }
                "MlKemKeypair" | "MlDsaKeypair" => {
                    arguments.len() == 1
                        && values.get(&arguments[0]).is_some_and(|ty| {
                            carries_bncrypto_key(module, ty) || carries_bncrypto_bytes(module, ty)
                        })
                }
                "MlKemEncapsulate" => {
                    arguments.len() == 1
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| carries_bncrypto_bytes(module, ty))
                }
                "MlKemDecapsulate" | "MlDsaSign" => {
                    arguments.len() == 2
                        && values.get(&arguments[0]).is_some_and(|ty| {
                            carries_bncrypto_key(module, ty) || carries_bncrypto_bytes(module, ty)
                        })
                        && values
                            .get(&arguments[1])
                            .is_some_and(|ty| carries_bncrypto_bytes(module, ty))
                }
                "MlDsaVerify" => {
                    arguments.len() == 3
                        && arguments.iter().all(|argument| {
                            values
                                .get(argument)
                                .is_some_and(|ty| carries_bncrypto_bytes(module, ty))
                        })
                }
                "Ed25519PublicKey" | "EcdsaP256PublicKey" => {
                    arguments.len() == 1
                        && values.get(&arguments[0]).is_some_and(|ty| {
                            carries_bncrypto_key(module, ty) || carries_bncrypto_bytes(module, ty)
                        })
                }
                "Ed25519Sign" | "EcdsaP256Sign" => {
                    arguments.len() == 2
                        && values.get(&arguments[0]).is_some_and(|ty| {
                            carries_bncrypto_key(module, ty) || carries_bncrypto_bytes(module, ty)
                        })
                        && values
                            .get(&arguments[1])
                            .is_some_and(|ty| carries_bncrypto_bytes(module, ty))
                }
                "Ed25519Verify" | "EcdsaP256Verify" => {
                    arguments.len() == 3
                        && arguments.iter().all(|argument| {
                            values
                                .get(argument)
                                .is_some_and(|ty| carries_bncrypto_bytes(module, ty))
                        })
                }
                "HmacSha256" => {
                    arguments.len() == 2
                        && values.get(&arguments[0]).is_some_and(|ty| {
                            carries_bncrypto_key(module, ty) || carries_bncrypto_bytes(module, ty)
                        })
                        && values
                            .get(&arguments[1])
                            .is_some_and(|ty| carries_bncrypto_bytes(module, ty))
                }
                "VerifyHmacSha256" => {
                    arguments.len() == 3
                        && values.get(&arguments[0]).is_some_and(|ty| {
                            carries_bncrypto_key(module, ty) || carries_bncrypto_bytes(module, ty)
                        })
                        && values
                            .get(&arguments[1])
                            .is_some_and(|ty| carries_bncrypto_bytes(module, ty))
                        && values
                            .get(&arguments[2])
                            .is_some_and(|ty| carries_bncrypto_bytes(module, ty))
                }
                "Argon2id" => {
                    arguments.len() == 5
                        && arguments[..2].iter().all(|argument| {
                            values
                                .get(argument)
                                .is_some_and(|ty| carries_bncrypto_bytes(module, ty))
                        })
                        && arguments[2..].iter().all(|argument| {
                            values
                                .get(argument)
                                .and_then(llvm_type)
                                .is_some_and(|ty| ty.is_integer())
                        })
                }
                "RandomBytes" | "GenerateNonce" | "GenerateKey" => {
                    arguments.len() == 1
                        && values
                            .get(&arguments[0])
                            .and_then(llvm_type)
                            .is_some_and(|ty| ty.is_integer())
                }
                "ImportKey" => {
                    arguments.len() == 2
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| carries_bncrypto_bytes(module, ty))
                        && values
                            .get(&arguments[1])
                            .and_then(llvm_type)
                            .is_some_and(|ty| ty.is_integer())
                }
                "Algorithm" => {
                    arguments.len() == 1
                        && values.get(&arguments[0]).is_some_and(|ty| {
                            carries_bncrypto_key(module, ty)
                                || carries_bncrypto_secret_key(module, ty)
                                || carries_bncrypto_public_key(module, ty)
                                || carries_bncrypto_private_key(module, ty)
                        })
                }
                "Zeroize" => {
                    arguments.len() == 1
                        && values.get(&arguments[0]).is_some_and(|ty| {
                            carries_bncrypto_key(module, ty)
                                || carries_bncrypto_bytes(module, ty)
                                || carries_bncrypto_secret(module, ty)
                                || carries_bncrypto_secret_key(module, ty)
                                || carries_bncrypto_private_key(module, ty)
                        })
                }
                "ConstantTimeEquals" => {
                    arguments.len() == 2
                        && arguments.iter().all(|argument| {
                            values.get(argument).is_some_and(|ty| {
                                carries_bncrypto_bytes(module, ty)
                                    || carries_bncrypto_secret(module, ty)
                            })
                        })
                }
                "NewSecret" | "SecretFromText" => {
                    arguments.len() == 1
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| *ty == Type::String)
                }
                "ToBytes" => {
                    arguments.len() == 1
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| carries_bncrypto_secret(module, ty))
                }
                "NewKeyPair" => arguments.is_empty(),
                "NewKeyPairFor" => {
                    arguments.len() == 1
                        && values.get(&arguments[0]).is_some_and(|ty| {
                            matches!(ty, Type::Integer(_) | Type::IntegerLiteral(_))
                        })
                }
                "NewKeyPairWith" => arguments.len() == 1,
                "Sign" | "SignFile" => {
                    arguments.len() == 2
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| carries_bncrypto_private_key(module, ty))
                }
                "VerifyFile" => {
                    arguments.len() == 3
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| carries_bncrypto_public_key(module, ty))
                        && values
                            .get(&arguments[2])
                            .is_some_and(|ty| carries_bncrypto_bytes(module, ty))
                }
                "ExportPem" => {
                    (arguments.len() == 1
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| carries_bncrypto_public_key(module, ty)))
                        || (arguments.len() == 3
                            && values
                                .get(&arguments[0])
                                .is_some_and(|ty| carries_bncrypto_private_key(module, ty))
                            && values.get(&arguments[1]).is_some_and(|ty| {
                                matches!(ty, Type::Integer(_) | Type::IntegerLiteral(_))
                            })
                            && values.get(&arguments[2]) == Some(&Type::String))
                }
                "ExportPemUnencrypted" => {
                    arguments.len() == 2
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| carries_bncrypto_private_key(module, ty))
                        && values.get(&arguments[1]).is_some_and(|ty| {
                            matches!(ty, Type::Integer(_) | Type::IntegerLiteral(_))
                        })
                }
                "Fingerprint" => {
                    arguments.len() == 2
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| carries_bncrypto_public_key(module, ty))
                        && values.get(&arguments[1]).is_some_and(|ty| {
                            matches!(ty, Type::Integer(_) | Type::IntegerLiteral(_))
                        })
                }
                "LoadPrivateKey" => {
                    arguments.len() == 2 && values.get(&arguments[0]) == Some(&Type::String)
                }
                "LoadPublicKey" => {
                    arguments.len() == 1 && values.get(&arguments[0]) == Some(&Type::String)
                }
                "PublicKey" => {
                    arguments.len() == 1
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| carries_bncrypto_private_key(module, ty))
                }
                "NewSecretKey" => arguments.is_empty(),
                "NewSecretKeyWith" => arguments.len() == 1,
                "SecretKeyFromBytes" => {
                    arguments.len() == 2
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| carries_bncrypto_bytes(module, ty))
                }
                "WrapKey" => {
                    arguments.len() == 2
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| carries_bncrypto_secret_key(module, ty))
                        && values
                            .get(&arguments[1])
                            .is_some_and(|ty| carries_bncrypto_secret_key(module, ty))
                }
                "UnwrapKey" => {
                    arguments.len() == 2
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| carries_bncrypto_secret_key(module, ty))
                        && values
                            .get(&arguments[1])
                            .is_some_and(|ty| carries_bncrypto_bytes(module, ty))
                }
                "UnwrapKeyWith" => {
                    arguments.len() == 3
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| carries_bncrypto_secret_key(module, ty))
                        && values
                            .get(&arguments[1])
                            .is_some_and(|ty| carries_bncrypto_bytes(module, ty))
                }
                "Id" => {
                    arguments.len() == 1
                        && values.get(&arguments[0]).is_some_and(|ty| {
                            carries_bncrypto_secret_key(module, ty)
                                || carries_bncrypto_public_key(module, ty)
                                || carries_bncrypto_private_key(module, ty)
                        })
                }
                "Bits" | "Purpose" => {
                    arguments.len() == 1
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| carries_bncrypto_secret_key(module, ty))
                }
                "ExportSecret" => {
                    (arguments.len() == 1 || arguments.len() == 2)
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| carries_bncrypto_secret_key(module, ty))
                }
                "Encrypt" => {
                    arguments.len() == 2
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| carries_bncrypto_secret_key(module, ty))
                        && values
                            .get(&arguments[1])
                            .is_some_and(|ty| carries_bncrypto_bytes(module, ty))
                }
                "Decrypt" => {
                    arguments.len() == 2
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| carries_bncrypto_secret_key(module, ty))
                        && values
                            .get(&arguments[1])
                            .is_some_and(|ty| carries_bncrypto_bytes(module, ty))
                }
                // The second operand is the `PasswordOptions` record the lowering reads.
                "HashPasswordWith" | "NeedsRehash" => {
                    arguments.len() == 2
                        && values.get(&arguments[0]) == Some(&Type::String)
                        && values
                            .get(&arguments[1])
                            .is_some_and(|ty| crate::layout::struct_owner(module, ty).is_some())
                }
                "DeriveKey" => {
                    arguments.len() == 2
                        && values.get(&arguments[0]) == Some(&Type::String)
                        && values
                            .get(&arguments[1])
                            .is_some_and(|ty| carries_bncrypto_bytes(module, ty))
                }
                "DeriveSubkey" => {
                    arguments.len() == 2
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| carries_bncrypto_secret_key(module, ty))
                        && values.get(&arguments[1]) == Some(&Type::String)
                }
                // The third operand is the `AeadOptions` record the lowering reads.
                "EncryptWith" | "DecryptWith" => {
                    arguments.len() == 3
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| carries_bncrypto_secret_key(module, ty))
                        && values
                            .get(&arguments[1])
                            .is_some_and(|ty| carries_bncrypto_bytes(module, ty))
                        && values
                            .get(&arguments[2])
                            .is_some_and(|ty| crate::layout::struct_owner(module, ty).is_some())
                }
                "EncryptText" => {
                    arguments.len() == 2
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| carries_bncrypto_secret_key(module, ty))
                        && values
                            .get(&arguments[1])
                            .is_some_and(|ty| *ty == Type::String)
                }
                "DecryptText" => {
                    arguments.len() == 2
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| carries_bncrypto_secret_key(module, ty))
                        && values
                            .get(&arguments[1])
                            .is_some_and(|ty| *ty == Type::String)
                }
                "EncryptFileWithPassword" | "DecryptFileWithPassword" => {
                    arguments.len() == 3
                        && arguments
                            .iter()
                            .all(|argument| values.get(argument) == Some(&Type::String))
                }
                "EncryptFile" | "DecryptFile" => {
                    arguments.len() == 3
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| carries_bncrypto_secret_key(module, ty))
                        && values
                            .get(&arguments[1])
                            .is_some_and(|ty| *ty == Type::String)
                        && values
                            .get(&arguments[2])
                            .is_some_and(|ty| *ty == Type::String)
                }
                "Hash" => {
                    arguments.len() == 1
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| carries_bncrypto_bytes(module, ty))
                }
                "HashText" => {
                    arguments.len() == 1
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| *ty == Type::String)
                }
                "HashFile" => {
                    arguments.len() == 1
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| *ty == Type::String)
                }
                "HashWith" => {
                    arguments.len() == 2
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| carries_bncrypto_bytes(module, ty))
                }
                "Mac" => arguments.len() == 2,
                "VerifyMac" => arguments.len() == 3,
                "MacWith" => arguments.len() == 3,
                "HashPassword" => arguments.len() == 1,
                "VerifyPassword" => arguments.len() == 2,
                "Hkdf" => arguments.len() == 4,
                "New" | "NewWith" => arguments.len() == 1 || arguments.len() == 2,
                "Update" => {
                    arguments.len() == 2
                        && values
                            .get(&arguments[1])
                            .is_some_and(|ty| carries_bncrypto_bytes(module, ty))
                }
                "Finish" => arguments.len() == 1,
                "Verify" => {
                    arguments.len() == 2
                        || (arguments.len() == 3
                            && values
                                .get(&arguments[0])
                                .is_some_and(|ty| carries_bncrypto_public_key(module, ty))
                            && values
                                .get(&arguments[1])
                                .is_some_and(|ty| carries_bncrypto_bytes(module, ty))
                            && values
                                .get(&arguments[2])
                                .is_some_and(|ty| carries_bncrypto_bytes(module, ty)))
                }
                "RandomInt" => {
                    arguments.len() == 2
                        && arguments.iter().all(|argument| {
                            values
                                .get(argument)
                                .and_then(llvm_type)
                                .is_some_and(|ty| ty.is_integer())
                        })
                }
                "RandomToken" => {
                    arguments.len() == 1
                        && values
                            .get(&arguments[0])
                            .and_then(llvm_type)
                            .is_some_and(|ty| ty.is_integer())
                }
                "RandomUuidV4" | "UuidV7" => arguments.is_empty(),
                "RandomPassword" => {
                    arguments.len() == 1
                        && values
                            .get(&arguments[0])
                            .and_then(llvm_type)
                            .is_some_and(|ty| ty == LlvmType::Ptr)
                }
                "ToText" | "ToBase64" | "ToBase64Url" => {
                    arguments.len() == 1
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| carries_bncrypto_bytes(module, ty))
                }
                "FromBase64" | "FromBase64Url" => {
                    arguments.len() == 1
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| *ty == Type::String)
                }
                "Concat" => {
                    arguments.len() == 2
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| carries_bncrypto_bytes(module, ty))
                        && values
                            .get(&arguments[1])
                            .is_some_and(|ty| carries_bncrypto_bytes(module, ty))
                }
                "ToPem" => {
                    arguments.len() == 2
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| *ty == Type::String)
                        && values
                            .get(&arguments[1])
                            .is_some_and(|ty| carries_bncrypto_bytes(module, ty))
                }
                "FromPem" => {
                    arguments.len() == 1
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| *ty == Type::String)
                }
                "Crc32" | "Crc32c" | "Adler32" | "XxHash64" => {
                    arguments.len() == 1
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| carries_bncrypto_bytes(module, ty))
                }
                "VerifyFileChecksum" => {
                    arguments.len() == 2
                        && values
                            .get(&arguments[0])
                            .is_some_and(|ty| *ty == Type::String)
                        && values
                            .get(&arguments[1])
                            .is_some_and(|ty| *ty == Type::String)
                }
                method => {
                    arguments.len() == 1
                        && values.get(&arguments[0]).is_some_and(|ty| match method {
                            "Length" => {
                                carries_bncrypto_bytes(module, ty)
                                    || carries_bncrypto_key(module, ty)
                                    || carries_bncrypto_secret(module, ty)
                                    || carries_bncrypto_secret_key(module, ty)
                            }
                            "ToHex" | "ToText" | "ToBase64" | "ToBase64Url" => {
                                carries_bncrypto_bytes(module, ty)
                            }
                            _ => *ty == Type::String,
                        })
                }
            }
        }
        Some(name) if bncompress_method(module, name).is_some() => {
            let bytes = |argument: &ValueId| {
                values
                    .get(argument)
                    .is_some_and(|ty| carries_bncompress_bytes(module, ty))
            };
            let zip = |argument: &ValueId| {
                values
                    .get(argument)
                    .is_some_and(|ty| carries_bncompress_zip(module, ty))
            };
            let string = |argument: &ValueId| values.get(argument) == Some(&Type::String);
            let integer = |argument: &ValueId| {
                values
                    .get(argument)
                    .and_then(llvm_type)
                    .is_some_and(|ty| ty.is_integer())
            };
            match bncompress_method(module, name).unwrap_or(name) {
                "Deflate" | "Inflate" | "Gzip" | "Gunzip" | "InflateText" | "GunzipText" => {
                    arguments.len() == 1 && bytes(&arguments[0])
                }
                "DeflateText" | "GzipText" | "FromText" | "FromHex" => {
                    arguments.len() == 1 && string(&arguments[0])
                }
                "Length" | "ToHex" | "ToText" => arguments.len() == 1 && bytes(&arguments[0]),
                "Create" | "Open" => arguments.len() == 1 && string(&arguments[0]),
                "Close" | "EntryCount" => arguments.len() == 1 && zip(&arguments[0]),
                "ExtractAll" | "ExtractText" | "ExtractBytes" => {
                    arguments.len() == 2 && zip(&arguments[0]) && string(&arguments[1])
                }
                "EntryName" => arguments.len() == 2 && zip(&arguments[0]) && integer(&arguments[1]),
                "AddFile" | "AddText" | "AddStoredText" | "ExtractFile" => {
                    arguments.len() == 3
                        && zip(&arguments[0])
                        && string(&arguments[1])
                        && string(&arguments[2])
                }
                "AddBytes" | "AddStoredBytes" => {
                    arguments.len() == 3
                        && zip(&arguments[0])
                        && string(&arguments[1])
                        && bytes(&arguments[2])
                }
                _ => false,
            }
        }
        #[cfg(feature = "sqlite")]
        Some(name) if bnsqlite_method(module, name).is_some() => sqlite_call_supported(
            bnsqlite_method(module, name).unwrap_or(name),
            arguments,
            values,
            module,
        ),
        Some(name) if bnffi_method(module, name).is_some() => true,
        Some(name) if is_bndata_dataframe_call(module, name) => {
            matches!(
                bndata_dataframe_method(name),
                Some("constructor") if arguments.len() == 1
            ) || matches!(
                bndata_dataframe_method(name),
                Some("row_count" | "column_count") if arguments.len() == 1
            ) || matches!(
                bndata_dataframe_method(name),
                Some("add_integer_column") if arguments.len() == 3
                    && values.get(&arguments[1]) == Some(&Type::String)
                    && values.get(&arguments[2]).is_some_and(is_int_vector)
            ) || matches!(
                bndata_dataframe_method(name),
                Some("add_string_column") if arguments.len() == 3
                    && values.get(&arguments[1]) == Some(&Type::String)
                    && values.get(&arguments[2]).is_some_and(is_string_vector)
            ) || matches!(
                bndata_dataframe_method(name),
                Some("add_float_column") if arguments.len() == 3
                    && values.get(&arguments[1]) == Some(&Type::String)
                    && values.get(&arguments[2]).is_some_and(is_float_vector)
            ) || matches!(
                bndata_dataframe_method(name),
                Some("add_boolean_column") if arguments.len() == 3
                    && values.get(&arguments[1]) == Some(&Type::String)
                    && values.get(&arguments[2]).is_some_and(is_bool_vector)
            ) || matches!(
                bndata_dataframe_method(name),
                Some("column_name") if arguments.len() == 2
                    && values.get(&arguments[1]).and_then(llvm_type).is_some_and(|ty| ty.is_integer())
            ) || matches!(
                bndata_dataframe_method(name),
                Some("set_label") if arguments.len() == 3
                    && values.get(&arguments[1]) == Some(&Type::String)
                    && values.get(&arguments[2]) == Some(&Type::String)
            ) || matches!(
                bndata_dataframe_method(name),
                Some("get_string" | "get_integer" | "get_float" | "get_boolean") if arguments.len() == 3
                    && values.get(&arguments[1]).and_then(llvm_type).is_some_and(|ty| ty.is_integer())
                    && values.get(&arguments[2]).is_some_and(|ty| {
                        *ty == Type::String || llvm_type(ty) == Some(crate::layout::handle_result_ty())
                    })
            ) || matches!(
                bndata_dataframe_method(name),
                    Some("mean" | "median" | "quartile1" | "quartile3" | "mode" | "stdev" | "variance" | "range" | "min" | "max") if arguments.len() == 2
                    && values.get(&arguments[1]).is_some_and(|ty| {
                        *ty == Type::String || llvm_type(ty) == Some(crate::layout::handle_result_ty())
                    })
            ) || matches!(
                bndata_dataframe_method(name),
                Some("zscore") if arguments.len() == 2
                    && values.get(&arguments[1]).is_some_and(|ty| {
                        *ty == Type::String || llvm_type(ty) == Some(crate::layout::handle_result_ty())
                    })
            ) || matches!(
                bndata_dataframe_method(name),
                Some("copy_integer" | "copy_float") if arguments.len() == 3
                    && values.get(&arguments[1]) == Some(&Type::String)
                    && matches!(values.get(&arguments[2]), Some(Type::Pointer { .. }))
            ) || matches!(
                bndata_dataframe_method(name),
                Some("select") if arguments.len() == 3
                    && matches!(values.get(&arguments[1]), Some(Type::Vector { .. }))
                    && matches!(values.get(&arguments[2]), Some(Type::Vector { .. }))
            ) || matches!(
                bndata_dataframe_method(name),
                Some("slice") if arguments.len() == 5
                    && arguments[1..].iter().all(|argument| values.get(argument).and_then(llvm_type).is_some_and(|ty| ty.is_integer()))
            ) || matches!(
                bndata_dataframe_method(name),
                Some("transpose") if arguments.len() == 1
            ) || matches!(
                bndata_dataframe_method(name),
                Some("append_rows" | "append_columns") if arguments.len() == 2
            ) || matches!(
                bndata_dataframe_method(name),
                Some("join" | "left_join" | "right_join" | "full_join") if arguments.len() == 4
                    && values.get(&arguments[2]) == Some(&Type::String)
                    && values.get(&arguments[3]) == Some(&Type::String)
            ) || matches!(
                bndata_dataframe_method(name),
                Some("convert_integer" | "convert_float") if arguments.len() == 2
                    && values.get(&arguments[1]) == Some(&Type::String)
            ) || matches!(
                bndata_dataframe_method(name),
                Some("count_na") if arguments.len() == 2
                    && values.get(&arguments[1]) == Some(&Type::String)
            ) || matches!(
                bndata_dataframe_method(name),
                Some("drop_na") if arguments.len() == 1
            ) || matches!(
                bndata_dataframe_method(name),
                Some("fill_na") if arguments.len() == 3
                    && values.get(&arguments[1]) == Some(&Type::String)
                    && values.get(&arguments[2]).and_then(llvm_type).is_some_and(|ty| ty.is_integer() || ty.is_floating())
            )
        }
        Some(name) if is_bndata_function(name) => {
            (name.ends_with("ReadCSV") && arguments.len() == 3)
                || (name.ends_with("WriteCSV") && arguments.len() == 4)
        }
        Some(name) if bnlog_method(module, name).is_some() => {
            bnlog_arguments_supported(module, bnlog_method(module, name), arguments, values)
        }
        Some(name) if native_call::native_binding(module, name).is_some() => {
            let lowered = native_call::native_binding(module, name).is_some_and(|binding| {
                native_call::call_arity_matches(name, binding, arguments.len())
                    && native_call::lowering_supported(binding)
            });
            if !lowered {
                return Err(unsupported_instruction(
                    module,
                    function,
                    instruction,
                    &unsupported_call_detail(module, name),
                ));
            }
            true
        }
        Some("TimeZone.Parse") => {
            arguments.len() == 1
                && strings.iter().any(|(value, text)| {
                    Some(value) == arguments.first() && bn_types::text::is_timezone_id(text)
                })
        }
        Some("Date.Parse" | "Time.Parse" | "Timestamp.Parse") => {
            arguments.len() == 1 && values.get(&arguments[0]) == Some(&Type::String)
        }
        Some("Timestamp.Format") => {
            arguments.len() == 1
                && values
                    .get(&arguments[0])
                    .is_some_and(|ty| matches!(ty, Type::Integer(_) | Type::IntegerLiteral(_)))
        }
        Some("TimeZone.Offset" | "TimeZone.IsDST") => {
            arguments.len() == 2
                && values
                    .get(&arguments[0])
                    .is_some_and(|ty| matches!(ty, Type::Named(name) if name == "TIMEZONE"))
                && values
                    .get(&arguments[1])
                    .is_some_and(|ty| matches!(ty, Type::Integer(_) | Type::IntegerLiteral(_)))
        }
        Some("Timestamp.AtZone") => {
            arguments.len() == 2
                && values
                    .get(&arguments[0])
                    .is_some_and(|ty| matches!(ty, Type::Integer(_) | Type::IntegerLiteral(_)))
                && values
                    .get(&arguments[1])
                    .is_some_and(|ty| matches!(ty, Type::Named(name) if name == "TIMEZONE"))
        }
        Some("Timestamp.FromLocal") => {
            arguments.len() == 3
                && values
                    .get(&arguments[0])
                    .is_some_and(|ty| matches!(ty, Type::Named(name) if name == "DATE"))
                && values
                    .get(&arguments[1])
                    .is_some_and(|ty| matches!(ty, Type::Named(name) if name == "TIME"))
                && values
                    .get(&arguments[2])
                    .is_some_and(|ty| matches!(ty, Type::Named(name) if name == "TIMEZONE"))
        }
        Some("ASC") => arguments.len() == 1 && values.get(&arguments[0]) == Some(&Type::String),
        Some("TOLOWER" | "TOUPPER") => {
            arguments.len() == 1 && values.get(&arguments[0]) == Some(&Type::String)
        }
        Some("CHAR") => {
            arguments.len() == 1
                && values
                    .get(&arguments[0])
                    .is_some_and(|ty| matches!(ty, Type::Integer(_) | Type::IntegerLiteral(_)))
        }
        Some(name) if module_functions.contains(name.strip_prefix("@super:").unwrap_or(name)) => {
            arguments.iter().all(|argument| {
                values
                    .get(argument)
                    .is_some_and(|ty| llvm_type(ty).is_some() || is_void_type(ty))
            })
        }
        Some(name) if interface_call_targets(module, name).is_some() => {
            arguments.iter().all(|argument| {
                values
                    .get(argument)
                    .is_some_and(|ty| llvm_type(ty).is_some() || is_void_type(ty))
            })
        }
        Some(name) => {
            return Err(unsupported_instruction(
                module,
                function,
                instruction,
                &unsupported_call_detail(module, name),
            ));
        }
        None => {
            matches!(values.get(callee), Some(Type::Function { parameters, .. })
                if parameters.len() == arguments.len()
                    && arguments.iter().all(|argument| values.get(argument).and_then(llvm_type).is_some()))
        }
    })
}

/// A call to `Interface.Method`: the implementations a receiver of that
/// interface can reach, one per class (`bn_ir::dispatch::dispatch_targets`).
/// `None` when `name` is not an interface method or nothing implements it.
pub(crate) fn interface_call_targets<'a>(
    module: &'a Module,
    name: &str,
) -> Option<Vec<(&'a str, &'a str)>> {
    let (interface, method) = name.rsplit_once('.')?;
    if !module.interfaces.contains(interface) {
        return None;
    }
    let targets = bn_ir::dispatch::dispatch_targets(module, interface, method);
    (!targets.is_empty()).then_some(targets)
}
