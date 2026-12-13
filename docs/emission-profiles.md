# Emission profiles and exit nodes

**Profile** chooses whose browser state is in use. **Exit Node** chooses where that browser makes network connections. Changing an exit node leaves the profile and tabs in place.

## Handoff

The product goal is to let people choose a profile and an exit node independently, use their existing browser profiles without installing an extension, and keep browsing responsive across devices.

The sections below describe the current branch. Remote profiles use live streaming. The desktop credential importer discovers local browser profiles and imports sign-in cookies with optional saved passwords. Complete profile import and local rendering of remote profiles remain open work.

## Open a profile

- On the desktop, open Baude’s Browser menu and choose a host. The local choice opens native Emission. A remote choice opens a window onto that host’s live Default profile. The server button changes profile owner.
- On Android, open a chat’s Browser page and use the browser button to choose the chat profile or Default on a reachable host.
- A remote Default profile requires browser write access. Opening it can start a visible window on the owner. It shares tabs and edits with anyone using that window. Closing the viewer ends the watch. Site data, cookies and saved passwords stay on the owner.

## Route traffic

Open **Exit Node** and choose a directly connected SSH host. The host must allow SSH TCP forwarding. Choose **This device** to return to the native browser’s original network. For a remote Default profile, choose **Profile host** to return to the owner’s network. The list comes from the profile owner. Changing it remotely also requires shell access. A mesh-only connection can carry a remote view, but cannot currently serve as an SSH exit.

A native route affects every tab in the current browser profile. It uses a temporary loopback proxy. Other software on the same device may be able to use that listener while it is open. Use this on trusted devices. Desktop routes require an already trusted SSH host key. Android uses the current host connection and requires a WebView with proxy override support.

On macOS 14 and later, Emission reserves loopback ports for visited localhost addresses and OAuth redirect destinations because WebKit bypasses its proxy for those addresses. The port must be free on both loopback interfaces. Up to 16 ports can be held by a route. Close the route to release them. In-page requests to unrelated loopback ports may bypass the route. The route is not a device-wide VPN.

## Import credentials

Open the native desktop hamburger menu → **Import Credentials**. A compact boxed list, following the pre-Sayonara Add Subscription chooser, shows local Chrome, Chromium, Brave, Edge and Firefox profiles. Choosing a row opens an import form for that source and the current Emission profile. **Include passwords** starts off every time. Import reads credentials only after the person presses **Import**. The result reports cookie/password counts or an actionable error. The profile selector uses regular-weight text.

Discovery reads browser metadata only. Chromium profiles use Local State display names; Firefox profiles use profiles.ini, including absolute profile paths. On macOS, the source profile roots are under Library/Application Support. Linux uses the usual .config and .mozilla roots, plus Firefox Snap and Flatpak locations. Custom Chromium user-data directories are not automatically discovered.

Sign-in cookies are included. When enabled, saved HTTPS passwords are read directly from Chromium Login Data using the browser's OS credential-store key, or from Firefox logins.json/key4.db through the installed NSS library. Firefox uses NSS's read-only initialization. Primary Password-protected Firefox vaults and unavailable NSS libraries produce an error with the CSV fallback. Supported encryption and cookie schema restrictions still apply. No source profiles are modified.

**Import password CSV…** remains available in the hamburger menu. Choose a Chrome or Firefox CSV export; delete its plaintext file after import. Only HTTPS entries are imported. The last row for a given origin and username wins. The local vault uses a key from macOS Keychain or Linux Secret Service (via secret-tool).

On a login page choose **Fill saved password…** and approve the account for the exact HTTPS origin. Emission does not submit the form. The site and any bot able to inspect that page may see filled values. Credential import does not import passkeys, browser history, bookmarks or local storage.

## Clear history

Choose **Clear history…** in the hamburger menu and confirm the named profile. It removes that Emission profile's recorded visits and autocomplete entries, including SQLite free-page/WAL cleanup. Other profiles, cookies and saved passwords are retained. Open tabs and their in-memory back/forward lists remain. New browsing creates new history.

## Implementation update

The agreed requirements include syncing locally rendered remote profiles back to their owner and importing sign-ins, saved passwords, history, bookmarks, and all site storage, including offline data. Existing terminal access provides the authorization context. This work does not introduce ACL categories or change the ACL system.

The native GTK and GPUI hamburger menus expose the credential flow above. Chromium's Unix decryption uses a small MIT-attributed adaptation of Rookie Cookies. macOS reads the selected browser's Safe Storage key from Keychain. Linux supports v10 and v11 desktop-keyring data through secret-tool. Import reports skipped partitioned or Firefox-container cookies. Saved passwords are opt-in. History, bookmarks and other site-storage import remain unfinished.

Rookie Cookies was reviewed at `cbc4a1d5e3854bb74499f756f88b9556c1d3adc7`. Its Rust source tree contains approximately 64,000 lines including tests. Its exact rusqlite 0.40.2 and libsqlite3-sys 0.38.2 dependencies differ from this workspace's rusqlite 0.43 and libsqlite3-sys 0.40. A narrow Unix cryptographic port avoids a SQLite dependency fork and retains the existing frontend and credential-store interfaces. Attribution and the upstream license are in `vendor/rookie-cookies`.

`client_core::emission::storage::{export, restore}` provides origin-scoped storage snapshots using the pinned Playwright code in `vendor/playwright-storage`. Its serializer and storage logic run through the existing Web interface in WebKit's named content world. LocalStorage, IndexedDB schema and records, and OPFS files round-trip in the macOS WKWebView fixture test. The adapter preserves cyclic values and waits for database commits. Restore validates the origin and offline paths, takes a backup for rollback, and refuses incompatible existing database schemas. It preserves destination databases absent from the snapshot.

The storage API is an integration component. It does not yet enumerate every origin in a profile, provide remote profile transport or synchronize changes back to an owner. Service-worker registrations, CacheStorage and sessionStorage remain untouched. Blob, File, CryptoKey and DataView records currently cause an explicit export error. No full-profile completion is claimed by this update.

Verification commands are `cargo test --locked --offline -p client-core --lib emission --config profile.test.debug=0`, `cargo check --locked --offline -p frontend-gpui --features runtime-shaders`, `cargo check --locked --offline -p emission-gtk --features gtk`, and `python3 tests/emission-storage/run-webkit.py` from the appropriate repository or Rust workspace directory. The WebKit test uses only synthetic data and a separate store whose website data is cleared afterward. Real source-browser credentials have not been read for testing. Linux keyring integration has not been exercised on this macOS host.


Credential-flow validation includes synthetic profile discovery, verifying that passwords-off never opens a password file, Chromium password extraction with HTTPS filtering, and history clearing across independently persisted profiles. The macOS screenshots show the actual GPUI chooser, passwords-off form, explicit opt-in state, and successful import of one synthetic Firefox sign-in cookie. No real source-browser credentials were used.

A native NSS decryption test uses a newly generated synthetic key database. Generate it with `python3 tests/emission-credentials/nss-fixture.py /private/tmp/emission-nss-fixture`, then from rust run `EMISSION_NSS_FIXTURE=/private/tmp/emission-nss-fixture cargo test --locked -p client-core --lib emission::credentials --config profile.test.debug=0 -- --include-ignored`. The fixture generator requires Firefox installed on macOS. NSS APIs are documented in [NSS initialization](https://nss-crypto.org/reference/security/nss/legacy/reference/nss_initialize/index.html) and [the public SDR header](https://fossies.org/linux/nss/nss/lib/pk11wrap/pk11sdr.h).
