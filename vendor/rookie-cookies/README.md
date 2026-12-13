# Rookie Cookies attribution

The Chromium AES-CBC and PBKDF2 implementation in `rust/client-core/src/emission/import_crypto.rs` is adapted from [Rookie Cookies](https://github.com/teng-lin/rookie-cookies), revision `cbc4a1d5e3854bb74499f756f88b9556c1d3adc7`.

Source files are `rookie-rs/src/browser/chromium_crypto/unix.rs` and `rookie-rs/src/browser/chromium_platform_keys/shared.rs`. The MIT license is included here. The adaptation uses this workspace's AES version and existing credential-store integration. It does not include Rookie's Windows extraction machinery or browser registry.
