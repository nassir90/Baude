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
