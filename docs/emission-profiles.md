# Emission profiles and exit nodes

**Profile** chooses whose browser state is in use. **Exit Node** chooses where that browser makes network connections. Changing an exit node leaves the profile and tabs in place.

## Handoff

The product goal is to let people choose a profile and an exit node independently, use their existing browser profiles without installing an extension, and keep browsing responsive across devices.

The sections below describe the current branch. Remote profiles use live streaming. The current Chrome and Firefox importer accepts password CSV files. Direct profile import and local rendering of remote profiles remain open work.

## Open a profile

- On the desktop, open Baude’s Browser menu and choose a host. The local choice opens native Emission. A remote choice opens a window onto that host’s live Default profile. The server button changes profile owner.
- On Android, open a chat’s Browser page and use the browser button to choose the chat profile or Default on a reachable host.
- A remote Default profile requires browser write access. Opening it can start a visible window on the owner. It shares tabs and edits with anyone using that window. Closing the viewer ends the watch. Site data, cookies and saved passwords stay on the owner.

## Route traffic

Open **Exit Node** and choose a directly connected SSH host. The host must allow SSH TCP forwarding. Choose **This device** to return to the native browser’s original network. For a remote Default profile, choose **Profile host** to return to the owner’s network. The list comes from the profile owner. Changing it remotely also requires shell access. A mesh-only connection can carry a remote view, but cannot currently serve as an SSH exit.

A native route affects every tab in the current browser profile. It uses a temporary loopback proxy. Other software on the same device may be able to use that listener while it is open. Use this on trusted devices. Desktop routes require an already trusted SSH host key. Android uses the current host connection and requires a WebView with proxy override support.

On macOS 14 and later, Emission reserves loopback ports for visited localhost addresses and OAuth redirect destinations because WebKit bypasses its proxy for those addresses. The port must be free on both loopback interfaces. Up to 16 ports can be held by a route. Close the route to release them. In-page requests to unrelated loopback ports may bypass the route. The route is not a device-wide VPN.

## Import passwords

In the native profile menu, choose **Import Chrome or Firefox passwords…** and select a password CSV exported by the browser. The export contains plaintext passwords. Delete it after import. Only HTTPS entries are imported. The last row for a given origin and username wins. The local vault uses a key from macOS Keychain, Linux Secret Service (via secret-tool), or Android Keystore.

On a login page choose **Fill saved password…** and approve the account for the exact HTTPS origin. Emission does not submit the form. The site and any bot able to inspect that page may see filled values. Password import does not import cookies, passkeys, browser history or local storage.

## Implementation update

The agreed requirements include syncing locally rendered remote profiles back to their owner and importing sign-ins, saved passwords, history, bookmarks, and all site storage, including offline data. Existing terminal access provides the authorization context. This work does not introduce ACL categories or change the ACL system.

The native GTK and GPUI profile menus now offer **Import Chrome or Firefox sign-ins…**. This reads the selected profile's cookie database. Chrome's Unix decryption uses a small MIT-attributed adaptation of Rookie Cookies. macOS reads Chrome Safe Storage from Keychain. Linux supports the standard v10 key and v11 desktop-keyring entry through secret-tool. Import reports skipped partitioned or Firefox-container cookies. These paths do not yet import saved passwords, history, bookmarks or other site storage. The existing password CSV path remains available.

Rookie Cookies was reviewed at `cbc4a1d5e3854bb74499f756f88b9556c1d3adc7`. Its Rust source tree contains approximately 64,000 lines including tests. Its exact rusqlite 0.40.2 and libsqlite3-sys 0.38.2 dependencies differ from this workspace's rusqlite 0.43 and libsqlite3-sys 0.40. A narrow Unix cryptographic port avoids a SQLite dependency fork and retains the existing frontend and credential-store interfaces. Attribution and the upstream license are in `vendor/rookie-cookies`.

`client_core::emission::storage::{export, restore}` provides origin-scoped storage snapshots using the pinned Playwright code in `vendor/playwright-storage`. Its serializer and storage logic run through the existing Web interface in WebKit's named content world. LocalStorage, IndexedDB schema and records, and OPFS files round-trip in the macOS WKWebView fixture test. The adapter preserves cyclic values and waits for database commits. Restore validates the origin and offline paths, takes a backup for rollback, and refuses incompatible existing database schemas. It preserves destination databases absent from the snapshot.

The storage API is an integration component. It does not yet enumerate every origin in a profile, provide remote profile transport or synchronize changes back to an owner. Service-worker registrations, CacheStorage and sessionStorage remain untouched. Blob, File, CryptoKey and DataView records currently cause an explicit export error. No full-profile completion is claimed by this update.

Verification commands are `cargo test --locked --offline -p client-core --lib emission --config profile.test.debug=0`, `cargo check --locked --offline -p frontend-gpui --features runtime-shaders`, `cargo check --locked --offline -p emission-gtk --features gtk`, and `python3 tests/emission-storage/run-webkit.py` from the appropriate repository or Rust workspace directory. The WebKit test uses only synthetic data and a separate store whose website data is cleared afterward. Real source-browser credentials have not been read for testing. Linux keyring integration has not been exercised on this macOS host.
