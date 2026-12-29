//! The error every command returns to the UI.

use azure_blob_core::{accounts::AccountError, ops::OpError, storage::TransferError, StorageError};
use serde::Serialize;

/// `code` drives UI behaviour (e.g. show "Sign in"); `message` is shown.
#[derive(Debug, Serialize)]
pub struct CommandError {
    code: &'static str,
    message: String,
}

impl CommandError {
    pub fn invalid(m: impl Into<String>) -> Self {
        Self { code: "invalid_input", message: m.into() }
    }
    pub fn sign_in(m: impl Into<String>) -> Self {
        Self { code: "sign_in_required", message: m.into() }
    }
    pub fn internal(m: impl ToString) -> Self {
        Self { code: "internal", message: m.to_string() }
    }
}

/// An expired sign-in asks the user to sign in; the rest is a storage error.
impl From<StorageError> for CommandError {
    fn from(e: StorageError) -> Self {
        if e.is_auth() {
            return Self::sign_in(e.to_string());
        }
        Self { code: "storage", message: e.to_string() }
    }
}

impl From<AccountError> for CommandError {
    fn from(e: AccountError) -> Self {
        match e {
            AccountError::Invalid(m) => Self::invalid(m),
            AccountError::SignIn(m) => Self::sign_in(m),
            AccountError::Storage(e) => e.into(),
            AccountError::Internal(m) => Self::internal(m),
        }
    }
}

impl From<OpError> for CommandError {
    fn from(e: OpError) -> Self {
        match e {
            OpError::Invalid(m) => Self::invalid(m),
            OpError::Storage(e) => e.into(),
        }
    }
}

impl From<TransferError> for CommandError {
    fn from(e: TransferError) -> Self {
        if e.is_auth() {
            return Self::sign_in(e.to_string());
        }
        Self::internal(e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use azure_blob_core::ErrorKind;

    #[test]
    fn auth_failures_ask_for_sign_in_whatever_layer_they_come_from() {
        let auth = || StorageError::new(ErrorKind::Auth, "expired");
        for e in [
            CommandError::from(auth()),
            AccountError::Storage(auth()).into(),
            AccountError::SignIn("expired".into()).into(),
            OpError::Storage(auth()).into(),
            TransferError::Storage(auth()).into(),
        ] {
            assert_eq!((e.code, e.message.as_str()), ("sign_in_required", "expired"));
        }
    }

    #[test]
    fn other_failures_keep_their_code_and_message() {
        let busy = || StorageError::other("busy");
        let code = |e: CommandError| (e.code, e.message);
        assert_eq!(code(busy().into()), ("storage", "busy".into()));
        assert_eq!(code(OpError::Invalid("bad".into()).into()), ("invalid_input", "bad".into()));
        assert_eq!(code(AccountError::Internal("keychain".into()).into()), ("internal", "keychain".into()));
        // Planning a transfer reports storage failures as internal.
        assert_eq!(code(TransferError::Storage(busy()).into()), ("internal", "busy".into()));
    }
}
