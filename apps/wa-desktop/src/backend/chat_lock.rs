use crate::model::{ChatId, ChatSummary};
use ring::pbkdf2;
use std::collections::HashSet;
use std::num::NonZeroU32;
use waproto::whatsapp::UserPassword;
use waproto::whatsapp::user_password::transformer_arg::value::Value;
use waproto::whatsapp::user_password::{Encoding, Transformer};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeEncoding {
    Utf8,
    /// The UTF-8 bytes of an older client, each widened to a sign-extended UTF-16 unit.
    Utf8Broken,
}

/// The verifier of the secret code that opens locked chats. The code itself is never synced.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretCode {
    pub encoding: CodeEncoding,
    pub iterations: NonZeroU32,
    pub salt: Vec<u8>,
    pub digest: Vec<u8>,
}

impl std::fmt::Debug for SecretCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretCode(..)")
    }
}

impl SecretCode {
    /// WA Web only accepts PBKDF2-HMAC-SHA512 with both of its arguments.
    pub fn from_wire(password: &UserPassword) -> Option<Self> {
        if password.transformer != Some(Transformer::PBKDF2_HMAC_SHA512) {
            return None;
        }
        let argument = |name: &str| {
            password
                .transformer_arg
                .iter()
                .find(|arg| arg.key.as_deref() == Some(name))
                .and_then(|arg| arg.value.as_option())
                .and_then(|value| value.value.as_ref())
        };
        let Some(Value::AsUnsignedInteger(iterations)) = argument("iterations") else {
            return None;
        };
        let Some(Value::AsBlob(salt)) = argument("salt") else {
            return None;
        };
        let digest = password.transformed_data.as_ref()?;
        if digest.is_empty() {
            return None;
        }
        Some(Self {
            encoding: match password.encoding? {
                Encoding::UTF8 => CodeEncoding::Utf8,
                Encoding::UTF8_BROKEN => CodeEncoding::Utf8Broken,
                _ => return None,
            },
            iterations: NonZeroU32::new(*iterations)?,
            salt: salt.clone(),
            digest: digest.clone(),
        })
    }

    pub fn matches(&self, code: &str) -> bool {
        let secret: Vec<u8> = match self.encoding {
            CodeEncoding::Utf8 => code.as_bytes().to_vec(),
            CodeEncoding::Utf8Broken => code
                .bytes()
                .filter_map(|byte| {
                    let high = if byte.is_ascii() { 0 } else { 0xFF00 };
                    char::from_u32(high | u32::from(byte))
                })
                .collect::<String>()
                .into_bytes(),
        };
        pbkdf2::verify(
            pbkdf2::PBKDF2_HMAC_SHA512,
            self.iterations,
            &self.salt,
            &secret,
            &self.digest,
        )
        .is_ok()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChatLockSettings {
    /// The entry point stays hidden until the secret code is searched for.
    pub hide_entry: bool,
    pub secret_code: Option<SecretCode>,
}

/// Whether the account's locks have been read at least once. Until then no cached chat can
/// be told apart from a locked one, so none of them may be shown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LockCheck {
    #[default]
    Checking,
    Failed,
    Verified,
}

#[derive(Debug, Clone, Default)]
pub struct ChatLockSnapshot {
    pub check: LockCheck,
    pub chats: Vec<ChatSummary>,
    /// Every address a locked chat is known by, including chats with no cached row.
    pub jids: HashSet<ChatId>,
    pub settings: ChatLockSettings,
}

#[cfg(test)]
mod tests {
    use super::*;
    use waproto::protobuf::MessageField;
    use waproto::whatsapp::user_password::TransformerArg;
    use waproto::whatsapp::user_password::transformer_arg;

    // PBKDF2-HMAC-SHA512, 1000 rounds, salt "fictitious salt", computed with Python's hashlib.
    const ASCII_DIGEST: [u8; 32] = [
        211, 135, 53, 16, 16, 57, 148, 47, 71, 201, 9, 150, 77, 153, 22, 134, 220, 247, 154, 97,
        86, 80, 96, 134, 55, 184, 153, 7, 98, 117, 141, 251,
    ];
    const UTF8_DIGEST: [u8; 32] = [
        81, 207, 157, 116, 121, 116, 218, 72, 183, 129, 121, 44, 176, 102, 3, 150, 186, 125, 40,
        136, 228, 54, 81, 117, 194, 27, 170, 232, 139, 128, 83, 231,
    ];
    const BROKEN_DIGEST: [u8; 32] = [
        10, 85, 36, 143, 212, 95, 29, 141, 106, 216, 109, 30, 133, 147, 156, 83, 53, 204, 237, 2,
        25, 160, 13, 6, 164, 243, 171, 40, 165, 54, 158, 141,
    ];

    fn wire(transformer: Transformer, encoding: Encoding, digest: &[u8]) -> UserPassword {
        let argument = |key: &str, value: Value| {
            let mut wrapped = transformer_arg::Value::default();
            wrapped.value = Some(value);
            let mut arg = TransformerArg::default();
            arg.key = Some(key.to_string());
            arg.value = MessageField::some(wrapped);
            arg
        };
        let mut password = UserPassword::default();
        password.transformer = Some(transformer);
        password.encoding = Some(encoding);
        password.transformer_arg = vec![
            argument("iterations", Value::AsUnsignedInteger(1_000)),
            argument("salt", Value::AsBlob(b"fictitious salt".to_vec())),
        ];
        password.transformed_data = Some(digest.to_vec());
        password
    }

    #[test]
    fn only_the_code_the_phone_hashed_matches() {
        let cases = [
            (Encoding::UTF8, &ASCII_DIGEST, "opensesame"),
            (Encoding::UTF8, &UTF8_DIGEST, "cl\u{e9}"),
            (Encoding::UTF8_BROKEN, &BROKEN_DIGEST, "cl\u{e9}"),
        ];
        for (encoding, digest, code) in cases {
            let secret =
                SecretCode::from_wire(&wire(Transformer::PBKDF2_HMAC_SHA512, encoding, digest))
                    .expect("verifier");

            assert!(secret.matches(code), "{code}");
            assert!(!secret.matches("opensesame!"));
            assert!(!secret.matches(""));
        }
    }

    #[test]
    fn a_verifier_this_device_cannot_check_is_not_accepted() {
        for transformer in [Transformer::NONE, Transformer::PBKDF2_HMAC_SHA384] {
            let password = wire(transformer, Encoding::UTF8, &ASCII_DIGEST);
            assert_eq!(SecretCode::from_wire(&password), None);
        }
        let mut unsalted = wire(
            Transformer::PBKDF2_HMAC_SHA512,
            Encoding::UTF8,
            &ASCII_DIGEST,
        );
        unsalted.transformer_arg.pop();
        assert_eq!(SecretCode::from_wire(&unsalted), None);
        let empty = wire(Transformer::PBKDF2_HMAC_SHA512, Encoding::UTF8, &[]);
        assert_eq!(SecretCode::from_wire(&empty), None);
    }
}
