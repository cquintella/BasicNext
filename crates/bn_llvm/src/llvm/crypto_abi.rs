// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

// BNCrypto signatures for LLVM emission when BNCrypto is imported.

use crate::ir::{
    AbiType::{I32, I64, Ptr},
    Declaration, RuntimeFn,
};

macro_rules! signatures {
    ($($konst:ident = $name:literal ($($param:ident),*) -> $ret:ident;)*) => {
        $(pub(crate) const $konst: RuntimeFn<{ <[&str]>::len(&[$(stringify!($param)),*]) }> =
            RuntimeFn { name: $name, ret: $ret, params: [$($param),*] };)*
    };
}

macro_rules! declarations {
    ($($group:ident = $($konst:ident)*;)*) => {
        $(pub(crate) const $group: &[&dyn Declaration] = &[$(&$konst),*];)*
    };
}

signatures! {
    CRYPTO_ARGON2ID = "bn_rt_crypto_argon2id"(I64, I64, I64, I64, I64, Ptr) -> I32;
    CRYPTO_BYTES_FROM_HEX = "bn_rt_crypto_bytes_from_hex"(Ptr, Ptr) -> I32;
    CRYPTO_BYTES_FROM_BASE64 = "bn_rt_crypto_bytes_from_base64"(Ptr, Ptr) -> I32;
    CRYPTO_BYTES_FROM_BASE64URL = "bn_rt_crypto_bytes_from_base64url"(Ptr, Ptr) -> I32;
    CRYPTO_BYTES_FROM_TEXT = "bn_rt_crypto_bytes_from_text"(Ptr) -> I64;
    CRYPTO_BYTES_LENGTH = "bn_rt_crypto_bytes_length"(I64) -> I64;
    CRYPTO_BYTES_RELEASE = "bn_rt_crypto_bytes_release"(I64) -> I32;
    CRYPTO_BYTES_RETAIN = "bn_rt_crypto_bytes_retain"(I64) -> I32;
    CRYPTO_BYTES_TO_HEX = "bn_rt_crypto_bytes_to_hex"(I64) -> Ptr;
    CRYPTO_BYTES_TO_BASE64 = "bn_rt_crypto_bytes_to_base64"(I64) -> Ptr;
    CRYPTO_BYTES_TO_BASE64URL = "bn_rt_crypto_bytes_to_base64url"(I64) -> Ptr;
    CRYPTO_BYTES_TO_TEXT = "bn_rt_crypto_bytes_to_text"(I64, Ptr) -> I32;
    CRYPTO_BYTES_CONCAT = "bn_rt_crypto_bytes_concat"(I64, I64, Ptr) -> I32;
    CRYPTO_BYTES_ZEROIZE = "bn_rt_crypto_bytes_zeroize"(I64) -> I32;
    CRYPTO_BYTES_CONSTANT_TIME_EQUALS = "bn_rt_crypto_bytes_constant_time_equals"(I64, I64) -> I32;
    CRYPTO_SECRET_FROM_TEXT = "bn_rt_crypto_secret_from_text"(Ptr) -> I64;
    CRYPTO_SECRET_LENGTH = "bn_rt_crypto_secret_length"(I64) -> I64;
    CRYPTO_SECRET_TO_BYTES = "bn_rt_crypto_secret_to_bytes"(I64) -> I64;
    CRYPTO_SECRET_CONSTANT_TIME_EQUALS = "bn_rt_crypto_secret_constant_time_equals"(I64, I64) -> I32;
    CRYPTO_SECRET_ZEROIZE = "bn_rt_crypto_secret_zeroize"(I64) -> I32;
    CRYPTO_SECRET_RETAIN = "bn_rt_crypto_secret_retain"(I64) -> I32;
    CRYPTO_SECRET_RELEASE = "bn_rt_crypto_secret_release"(I64) -> I32;
    CRYPTO_SECRET_KEY_GENERATE = "bn_rt_crypto_secret_key_generate"(I64, Ptr, Ptr) -> I64;
    CRYPTO_SECRET_KEY_FROM_BYTES = "bn_rt_crypto_secret_key_from_bytes"(I64, Ptr, Ptr) -> I64;
    CRYPTO_SECRET_KEY_ID = "bn_rt_crypto_secret_key_id"(I64) -> Ptr;
    CRYPTO_SECRET_KEY_BITS = "bn_rt_crypto_secret_key_bits"(I64) -> I64;
    CRYPTO_SECRET_KEY_LENGTH = "bn_rt_crypto_secret_key_length"(I64) -> I64;
    CRYPTO_SECRET_KEY_PURPOSE = "bn_rt_crypto_secret_key_purpose"(I64) -> Ptr;
    CRYPTO_SECRET_KEY_ALGORITHM = "bn_rt_crypto_secret_key_algorithm"(I64) -> Ptr;
    CRYPTO_SECRET_KEY_EXPORT = "bn_rt_crypto_secret_key_export"(I64, Ptr) -> I64;
    CRYPTO_SECRET_KEY_WRAP = "bn_rt_crypto_secret_key_wrap"(I64, I64) -> I64;
    CRYPTO_SECRET_KEY_UNWRAP = "bn_rt_crypto_secret_key_unwrap"(I64, I64, I64, Ptr, Ptr) -> I64;
    CRYPTO_SECRET_KEY_ZEROIZE = "bn_rt_crypto_secret_key_zeroize"(I64) -> I32;
    CRYPTO_SECRET_KEY_RETAIN = "bn_rt_crypto_secret_key_retain"(I64) -> I32;
    CRYPTO_SECRET_KEY_RELEASE = "bn_rt_crypto_secret_key_release"(I64) -> I32;
    CRYPTO_ENCRYPT = "bn_rt_crypto_encrypt_status"(I64, I64, Ptr) -> I32;
    CRYPTO_DECRYPT = "bn_rt_crypto_decrypt_status"(I64, I64, Ptr) -> I32;
    CRYPTO_ENCRYPT_WITH = "bn_rt_crypto_encrypt_with"(I64, I64, I32, I64, I32, Ptr) -> I32;
    CRYPTO_DECRYPT_WITH = "bn_rt_crypto_decrypt_with"(I64, I64, I32, I64, Ptr) -> I32;
    CRYPTO_ENCRYPT_TEXT = "bn_rt_crypto_encrypt_text_status"(I64, Ptr, Ptr) -> I32;
    CRYPTO_DECRYPT_TEXT = "bn_rt_crypto_decrypt_text_status"(I64, I64, Ptr) -> I32;
    CRYPTO_ENCRYPT_FILE = "bn_rt_crypto_encrypt_file"(I64, Ptr, Ptr) -> I32;
    CRYPTO_DECRYPT_FILE = "bn_rt_crypto_decrypt_file"(I64, Ptr, Ptr) -> I32;
    CRYPTO_ENCRYPT_FILE_WITH_PASSWORD = "bn_rt_crypto_encrypt_file_with_password"(Ptr, Ptr, Ptr) -> I32;
    CRYPTO_DECRYPT_FILE_WITH_PASSWORD = "bn_rt_crypto_decrypt_file_with_password"(Ptr, Ptr, Ptr) -> I32;
    CRYPTO_HASH = "bn_rt_crypto_hash_handle"(I32, I64, Ptr) -> I32;
    CRYPTO_HASH_TEXT = "bn_rt_crypto_hash_text"(I32, Ptr, Ptr) -> I32;
    CRYPTO_HASH_FILE = "bn_rt_crypto_hash_file"(I32, Ptr, Ptr) -> I32;
    CRYPTO_HASH_WITH = "bn_rt_crypto_hash_with"(Ptr, I64, Ptr) -> I32;
    CRYPTO_HASH_PASSWORD = "bn_rt_crypto_hash_password"(Ptr, Ptr) -> I32;
    CRYPTO_HASH_PASSWORD_WITH = "bn_rt_crypto_hash_password_with"(Ptr, Ptr, Ptr) -> I32;
    CRYPTO_NEEDS_REHASH = "bn_rt_crypto_needs_rehash"(Ptr, Ptr) -> I32;
    CRYPTO_DERIVE_KEY = "bn_rt_crypto_derive_key"(Ptr, I64, Ptr) -> I32;
    CRYPTO_DERIVE_SUBKEY = "bn_rt_crypto_derive_subkey"(I64, Ptr, Ptr) -> I32;
    CRYPTO_VERIFY_PASSWORD = "bn_rt_crypto_verify_password"(Ptr, Ptr) -> I32;
    CRYPTO_HKDF = "bn_rt_crypto_hkdf"(I32, I64, I64, I64, I64, Ptr) -> I32;
    CRYPTO_HASHER_NEW = "bn_rt_crypto_hasher_new"(I32, Ptr) -> I32;
    CRYPTO_HASHER_NEW_WITH = "bn_rt_crypto_hasher_new_with"(Ptr, Ptr) -> I32;
    CRYPTO_HASHER_UPDATE = "bn_rt_crypto_hasher_update_handle"(I64, I64) -> I32;
    CRYPTO_HASHER_FINISH = "bn_rt_crypto_hasher_finish"(I64, Ptr) -> I32;
    CRYPTO_HASHER_RELEASE = "bn_rt_crypto_hasher_release"(I64) -> I32;
    CRYPTO_HMAC = "bn_rt_crypto_hmac"(I32, I64, I64, Ptr) -> I32;
    CRYPTO_HMAC_VERIFY = "bn_rt_crypto_hmac_verify"(I32, I64, I64, I64) -> I32;
    CRYPTO_KEM_KEYPAIR = "bn_rt_crypto_kem_keypair"(I32, Ptr) -> I32;
    CRYPTO_KEM_ENCAPSULATE = "bn_rt_crypto_kem_encapsulate"(I32, I64, Ptr) -> I32;
    CRYPTO_KEM_DECAPSULATE = "bn_rt_crypto_kem_decapsulate"(I32, I64, I64, Ptr) -> I32;
    CRYPTO_DSA_KEYPAIR = "bn_rt_crypto_dsa_keypair"(I32, Ptr) -> I32;
    CRYPTO_DSA_SIGN = "bn_rt_crypto_dsa_sign"(I32, I64, I64, Ptr) -> I32;
    CRYPTO_DSA_VERIFY = "bn_rt_crypto_dsa_verify"(I32, I64, I64, I64) -> I32;
    CRYPTO_GENERATE_KEY = "bn_rt_crypto_generate_key"(I32, Ptr) -> I32;
    CRYPTO_GENERATE_NONCE = "bn_rt_crypto_generate_nonce"(I32, Ptr) -> I32;
    CRYPTO_IMPORT_KEY = "bn_rt_crypto_import_key"(I32, I64, Ptr) -> I32;
    CRYPTO_KEY_ALGORITHM = "bn_rt_crypto_key_algorithm"(I64) -> I32;
    CRYPTO_KEY_LENGTH = "bn_rt_crypto_key_length"(I64) -> I64;
    CRYPTO_KEY_RELEASE = "bn_rt_crypto_key_release"(I64) -> I32;
    CRYPTO_KEY_RETAIN = "bn_rt_crypto_key_retain"(I64) -> I32;
    CRYPTO_KEY_ZEROIZE = "bn_rt_crypto_key_zeroize"(I64) -> I32;
    CRYPTO_KEYPAIR_GENERATE = "bn_rt_crypto_keypair_generate"(I32, Ptr) -> I32;
    CRYPTO_KEYPAIR_GENERATE_WITH = "bn_rt_crypto_keypair_generate_with"(I32, Ptr, Ptr) -> I32;
    CRYPTO_PRIVATE_SIGN = "bn_rt_crypto_private_sign"(I64, I64, Ptr) -> I32;
    CRYPTO_PUBLIC_VERIFY = "bn_rt_crypto_public_verify"(I64, I64, I64) -> I32;
    CRYPTO_SIGN_FILE = "bn_rt_crypto_sign_file"(I64, Ptr, Ptr) -> I32;
    CRYPTO_VERIFY_FILE = "bn_rt_crypto_verify_file"(I64, Ptr, I64) -> I32;
    CRYPTO_PRIVATE_EXPORT_PEM = "bn_rt_crypto_private_export_pem"(I64, I32, Ptr, Ptr) -> I32;
    CRYPTO_PRIVATE_EXPORT_PEM_PLAIN = "bn_rt_crypto_private_export_pem_plain"(I64, I32, Ptr) -> I32;
    CRYPTO_PUBLIC_EXPORT_PEM = "bn_rt_crypto_public_export_pem"(I64, Ptr) -> I32;
    CRYPTO_PUBLIC_FINGERPRINT = "bn_rt_crypto_public_fingerprint"(I64, I32, Ptr) -> I32;
    CRYPTO_LOAD_PRIVATE_KEY = "bn_rt_crypto_load_private_key"(Ptr, Ptr, Ptr) -> I32;
    CRYPTO_LOAD_PUBLIC_KEY = "bn_rt_crypto_load_public_key"(Ptr, Ptr) -> I32;
    CRYPTO_MAC_WITH = "bn_rt_crypto_mac_with"(I64, I64, Ptr, Ptr) -> I32;
    CRYPTO_VERIFY_MAC = "bn_rt_crypto_mac_verify_handle"(I64, I64, I64) -> I32;
    CRYPTO_MAC_STREAM_NEW = "bn_rt_crypto_mac_stream_new"(I64, I32, Ptr) -> I32;
    CRYPTO_MAC_STREAM_NEW_WITH = "bn_rt_crypto_mac_stream_new_with"(I64, Ptr, Ptr) -> I32;
    CRYPTO_MAC_STREAM_UPDATE = "bn_rt_crypto_mac_stream_update_handle"(I64, I64) -> I32;
    CRYPTO_MAC_STREAM_FINISH = "bn_rt_crypto_mac_stream_finish"(I64, Ptr) -> I32;
    CRYPTO_MAC_STREAM_VERIFY = "bn_rt_crypto_mac_stream_verify"(I64, I64) -> I32;
    CRYPTO_MAC_STREAM_RELEASE = "bn_rt_crypto_mac_stream_release"(I64) -> I32;
    CRYPTO_OPEN = "bn_rt_crypto_open"(I32, I64, I64, I64, I64, Ptr) -> I32;
    CRYPTO_PRIVATE_KEY_ALGORITHM = "bn_rt_crypto_private_key_algorithm"(I64) -> I32;
    CRYPTO_PRIVATE_KEY_ID = "bn_rt_crypto_private_key_id"(I64) -> Ptr;
    CRYPTO_PRIVATE_KEY_PUBLIC_KEY = "bn_rt_crypto_private_key_public_key"(I64) -> I64;
    CRYPTO_PRIVATE_KEY_RELEASE = "bn_rt_crypto_private_key_release"(I64) -> I32;
    CRYPTO_PRIVATE_KEY_RETAIN = "bn_rt_crypto_private_key_retain"(I64) -> I32;
    CRYPTO_PRIVATE_KEY_ZEROIZE = "bn_rt_crypto_private_key_zeroize"(I64) -> I32;
    CRYPTO_PUBLIC_KEY = "bn_rt_crypto_public_key"(I32, I64, Ptr) -> I32;
    CRYPTO_PUBLIC_KEY_ALGORITHM = "bn_rt_crypto_public_key_algorithm"(I64) -> I32;
    CRYPTO_PUBLIC_KEY_ID = "bn_rt_crypto_public_key_id"(I64) -> Ptr;
    CRYPTO_PUBLIC_KEY_RELEASE = "bn_rt_crypto_public_key_release"(I64) -> I32;
    CRYPTO_PUBLIC_KEY_RETAIN = "bn_rt_crypto_public_key_retain"(I64) -> I32;
    CRYPTO_RANDOM_BYTES = "bn_rt_crypto_random_bytes"(I64, Ptr) -> I32;
    CRYPTO_RANDOM_INT = "bn_rt_crypto_random_int"(I64, I64, Ptr) -> I32;
    CRYPTO_RANDOM_PASSWORD = "bn_rt_crypto_random_password"(Ptr, Ptr) -> I32;
    CRYPTO_RANDOM_TOKEN = "bn_rt_crypto_random_token"(I64, Ptr) -> I32;
    CRYPTO_RANDOM_UUID_V4 = "bn_rt_crypto_random_uuid_v4"() -> Ptr;
    CRYPTO_UUID_V7 = "bn_rt_crypto_uuid_v7"() -> Ptr;
    CRYPTO_SEAL = "bn_rt_crypto_seal"(I32, I64, I64, I64, I64, Ptr) -> I32;
    CRYPTO_SHA256 = "bn_rt_crypto_sha256"(Ptr) -> Ptr;
    CRYPTO_SHA512 = "bn_rt_crypto_sha512"(Ptr) -> Ptr;
    CRYPTO_SIGN = "bn_rt_crypto_sign"(I32, I64, I64, Ptr) -> I32;
    CRYPTO_SLICE = "bn_rt_crypto_slice"(I64, I64, I64, Ptr) -> I32;
    CRYPTO_VERIFY = "bn_rt_crypto_verify"(I32, I64, I64, I64) -> I32;
    CRYPTO_TO_PEM = "bn_rt_crypto_to_pem"(Ptr, I64) -> Ptr;
    CRYPTO_FROM_PEM = "bn_rt_crypto_from_pem"(Ptr, Ptr) -> I32;
    CRYPTO_CRC32 = "bn_rt_crypto_crc32"(I64) -> I64;
    CRYPTO_CRC32C = "bn_rt_crypto_crc32c"(I64) -> I64;
    CRYPTO_ADLER32 = "bn_rt_crypto_adler32"(I64) -> I64;
    CRYPTO_XXHASH64 = "bn_rt_crypto_xxhash64"(I64) -> I64;
    CRYPTO_VERIFY_FILE_CHECKSUM = "bn_rt_crypto_verify_file_checksum"(Ptr, Ptr) -> I32;
}

declarations! {
    CRYPTO_DECLARATIONS =
        CRYPTO_SHA256 CRYPTO_SHA512 CRYPTO_BYTES_FROM_TEXT CRYPTO_BYTES_FROM_HEX
        CRYPTO_BYTES_LENGTH CRYPTO_BYTES_TO_HEX CRYPTO_BYTES_TO_BASE64 CRYPTO_BYTES_TO_BASE64URL CRYPTO_BYTES_TO_TEXT CRYPTO_BYTES_CONCAT CRYPTO_BYTES_FROM_BASE64 CRYPTO_BYTES_FROM_BASE64URL CRYPTO_BYTES_RELEASE CRYPTO_BYTES_RETAIN CRYPTO_BYTES_ZEROIZE CRYPTO_BYTES_CONSTANT_TIME_EQUALS CRYPTO_SEAL CRYPTO_OPEN
        CRYPTO_SECRET_FROM_TEXT CRYPTO_SECRET_LENGTH CRYPTO_SECRET_TO_BYTES CRYPTO_SECRET_CONSTANT_TIME_EQUALS CRYPTO_SECRET_ZEROIZE CRYPTO_SECRET_RETAIN CRYPTO_SECRET_RELEASE
        CRYPTO_SECRET_KEY_GENERATE CRYPTO_SECRET_KEY_FROM_BYTES CRYPTO_SECRET_KEY_ID CRYPTO_SECRET_KEY_BITS CRYPTO_SECRET_KEY_LENGTH CRYPTO_SECRET_KEY_PURPOSE CRYPTO_SECRET_KEY_ALGORITHM
        CRYPTO_SECRET_KEY_EXPORT CRYPTO_SECRET_KEY_WRAP CRYPTO_SECRET_KEY_UNWRAP CRYPTO_SECRET_KEY_ZEROIZE CRYPTO_SECRET_KEY_RETAIN CRYPTO_SECRET_KEY_RELEASE
        CRYPTO_ENCRYPT CRYPTO_DECRYPT CRYPTO_ENCRYPT_WITH CRYPTO_DECRYPT_WITH CRYPTO_ENCRYPT_TEXT CRYPTO_DECRYPT_TEXT
        CRYPTO_ENCRYPT_FILE CRYPTO_DECRYPT_FILE CRYPTO_ENCRYPT_FILE_WITH_PASSWORD CRYPTO_DECRYPT_FILE_WITH_PASSWORD
        CRYPTO_HASH CRYPTO_HASH_TEXT CRYPTO_HASH_FILE CRYPTO_HASH_WITH CRYPTO_HASH_PASSWORD CRYPTO_VERIFY_PASSWORD CRYPTO_HKDF CRYPTO_HASH_PASSWORD_WITH CRYPTO_NEEDS_REHASH CRYPTO_DERIVE_KEY CRYPTO_DERIVE_SUBKEY CRYPTO_HASHER_NEW CRYPTO_HASHER_NEW_WITH CRYPTO_HASHER_UPDATE CRYPTO_HASHER_FINISH CRYPTO_HASHER_RELEASE
        CRYPTO_HMAC CRYPTO_HMAC_VERIFY CRYPTO_MAC_WITH CRYPTO_VERIFY_MAC CRYPTO_MAC_STREAM_NEW CRYPTO_MAC_STREAM_NEW_WITH CRYPTO_MAC_STREAM_UPDATE CRYPTO_MAC_STREAM_FINISH CRYPTO_MAC_STREAM_VERIFY CRYPTO_MAC_STREAM_RELEASE CRYPTO_ARGON2ID CRYPTO_PUBLIC_KEY CRYPTO_SIGN CRYPTO_VERIFY
        CRYPTO_SLICE CRYPTO_KEM_KEYPAIR CRYPTO_KEM_ENCAPSULATE CRYPTO_KEM_DECAPSULATE
        CRYPTO_DSA_KEYPAIR CRYPTO_DSA_SIGN CRYPTO_DSA_VERIFY
        CRYPTO_GENERATE_KEY CRYPTO_GENERATE_NONCE CRYPTO_IMPORT_KEY CRYPTO_KEY_ALGORITHM
        CRYPTO_KEY_LENGTH CRYPTO_KEY_RELEASE CRYPTO_KEY_RETAIN CRYPTO_KEY_ZEROIZE CRYPTO_RANDOM_BYTES
        CRYPTO_RANDOM_INT CRYPTO_RANDOM_PASSWORD CRYPTO_RANDOM_TOKEN CRYPTO_RANDOM_UUID_V4 CRYPTO_UUID_V7
        CRYPTO_TO_PEM CRYPTO_FROM_PEM CRYPTO_CRC32 CRYPTO_CRC32C CRYPTO_ADLER32 CRYPTO_XXHASH64 CRYPTO_VERIFY_FILE_CHECKSUM
        CRYPTO_KEYPAIR_GENERATE CRYPTO_KEYPAIR_GENERATE_WITH CRYPTO_PRIVATE_SIGN CRYPTO_PUBLIC_VERIFY CRYPTO_SIGN_FILE CRYPTO_VERIFY_FILE CRYPTO_PRIVATE_EXPORT_PEM CRYPTO_PRIVATE_EXPORT_PEM_PLAIN CRYPTO_PUBLIC_EXPORT_PEM CRYPTO_PUBLIC_FINGERPRINT CRYPTO_LOAD_PRIVATE_KEY CRYPTO_LOAD_PUBLIC_KEY CRYPTO_PRIVATE_KEY_ALGORITHM CRYPTO_PRIVATE_KEY_ID CRYPTO_PRIVATE_KEY_PUBLIC_KEY CRYPTO_PRIVATE_KEY_RELEASE CRYPTO_PRIVATE_KEY_RETAIN CRYPTO_PRIVATE_KEY_ZEROIZE CRYPTO_PUBLIC_KEY_ALGORITHM CRYPTO_PUBLIC_KEY_ID CRYPTO_PUBLIC_KEY_RELEASE CRYPTO_PUBLIC_KEY_RETAIN;
}
