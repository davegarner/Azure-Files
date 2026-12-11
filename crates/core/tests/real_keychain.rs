//! Exercises the real OS credential store (Windows Credential Manager / macOS
//! Keychain). Ignored by default; run with:
//!   cargo test -p azure-blob-core --test real_keychain -- --ignored

use azure_blob_core::secrets::{self, SecretKind};

#[test]
#[ignore]
fn long_secret_roundtrips_in_real_store() {
    secrets::init_platform_store().expect("platform store");
    let id = format!("selftest-{}", azure_blob_core::accounts::new_account_id());
    // Longer than the Windows single-credential limit (~1280 UTF-16 chars).
    let value: String = (0..4000).map(|i| char::from(b'A' + (i % 26) as u8)).collect();

    secrets::set(&id, SecretKind::RefreshToken, &value).expect("set");
    let got = secrets::get(&id, SecretKind::RefreshToken).expect("get");
    secrets::delete_all(&id).expect("cleanup");

    assert_eq!(got.as_deref(), Some(value.as_str()));
    assert_eq!(secrets::get(&id, SecretKind::RefreshToken).expect("get after delete"), None);
}
