//! Adapted from Rookie Cookies (MIT), pinned in vendor/rookie-cookies/README.md.
use aes::cipher::{BlockDecryptMut, KeyIvInit, block_padding::Pkcs7};
use zeroize::Zeroizing;

pub fn derive(password: &[u8], rounds: u32) -> Zeroizing<[u8; 16]> {
    let mut key = Zeroizing::new([0; 16]);
    pbkdf2::pbkdf2_hmac::<sha1::Sha1>(password, b"saltysalt", rounds, &mut *key);
    key
}

pub fn decrypt(bytes: &[u8], key: &[u8; 16]) -> Result<Zeroizing<Vec<u8>>, String> {
    if !(bytes.starts_with(b"v10") || bytes.starts_with(b"v11")) {
        return Err("Unsupported Chrome encryption version".into());
    }
    let mut plain = Zeroizing::new(bytes[3..].to_vec());
    let n = cbc::Decryptor::<aes::Aes128>::new(key.into(), (&[b' '; 16]).into())
        .decrypt_padded_mut::<Pkcs7>(&mut plain)
        .map_err(|_| "Cannot decrypt Chrome data with this credential-store key")?
        .len();
    plain.truncate(n);
    Ok(plain)
}

pub struct ChromeKey {
    key: Option<Zeroizing<[u8; 16]>>,
    brand: String,
}
impl ChromeKey {
    pub fn new() -> Self {
        Self::for_browser("Chrome")
    }
    pub fn for_browser(brand: &str) -> Self { Self { key: None, brand: brand.into() } }
    pub fn decrypt(&mut self, bytes: &[u8]) -> Result<Vec<u8>, String> {
        #[cfg(target_os = "macos")]
        {
            if !bytes.starts_with(b"v10") {
                return Err("Unsupported Chrome encryption version on macOS".into());
            }
            if self.key.is_none() {
                let password = Zeroizing::new(
                    security_framework::passwords::get_generic_password(
                        &format!("{} Safe Storage", self.brand),
                        &self.brand,
                    )
                    .map_err(|_| "Cannot unlock Chrome Safe Storage in Keychain")?,
                );
                self.key = Some(derive(&password, 1003));
            }
        }
        #[cfg(target_os = "linux")]
        {
            if bytes.starts_with(b"v10") {
                return decrypt(bytes, &derive(b"peanuts", 1)).map(|v| v.to_vec());
            }
            if !bytes.starts_with(b"v11") {
                return Err("Unsupported Chrome encryption version on Linux".into());
            }
            if self.key.is_none() {
                let application = match self.brand.as_str() { "Microsoft Edge" => "microsoft-edge".into(), other => other.to_lowercase() };
                let result = std::process::Command::new("secret-tool")
                    .args(["lookup", "application", &application])
                    .output()
                    .map_err(
                        |_| "Chrome import needs secret-tool and an unlocked desktop keyring",
                    )?;
                if !result.status.success() {
                    return Err("Cannot unlock Chrome's desktop keyring entry".into());
                }
                let mut password = Zeroizing::new(result.stdout);
                if password.last() == Some(&b'\n') {
                    password.pop();
                }
                self.key = Some(derive(&password, 1));
            }
        }
        let key = self
            .key
            .as_ref()
            .ok_or("Chrome credential import is unavailable on this platform")?;
        decrypt(bytes, key).map(|v| v.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rookie_known_answer() {
        let key = [
            0xaf, 0x0f, 0x76, 0x2a, 0xaf, 0x6d, 0x7d, 0x11, 0x58, 0x1b, 0x7a, 0xa8, 0xce, 0x72,
            0x18, 0xde,
        ];
        let ciphertext = [
            0x76, 0x31, 0x30, 0xbf, 0x08, 0x6d, 0x20, 0x56, 0x86, 0x1a, 0x80, 0xde, 0x82, 0x5f,
            0xc9, 0x35, 0x86, 0x86, 0x30, 0x64, 0x4f, 0x2c, 0xa1, 0x87, 0x45, 0x02, 0x13, 0xae,
            0x66, 0x81, 0xb4, 0xd6, 0x43, 0xd1, 0x9b, 0x25, 0x81, 0xc8, 0x5c, 0x88, 0x78, 0xc1,
            0xbc, 0x97, 0xe7, 0x26, 0xa1, 0x0e, 0x51, 0xea, 0x77,
        ];
        assert_eq!(
            &*decrypt(&ciphertext, &key).unwrap(),
            &(0u8..32).collect::<Vec<_>>()
        );
        assert!(decrypt(b"v10invalid", &key).is_err());
        assert!(decrypt(b"v20invalid", &key).is_err());
    }
}
