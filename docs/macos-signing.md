# Signing Baude's notifier on macOS

Baude posts macOS notifications through a small notifier app, `Baude Notifier.app`, kept in
`~/.local/state/baude/notifier/`. Through it a notification shows Baude's name and logo, an Open button that opens the
chat, and a Bot's picture. Its program is compiled from `tools/notifier/main.swift` when Baude is built
(`rust/frontend-gpui/build.rs`) and comes inside Baude, so your Mac needs no compiler for it. Baude makes the app from it
for the first notification, and again when the source or the certificate changes. Record has one of its own beside it,
`Record Notifier.app`, made and signed the same way.

It works without this page: with no certificate, Baude signs the notifier ad hoc, on your Mac. An ad hoc signature is
different each time the notifier changes. In a test on macOS 27 an app allowed quiet notifications was still allowed
them with a new ad hoc signature; that macOS always keeps the permission isn't something we can promise. To give the
notifier the same signer every time, make a certificate on your Mac, once, from a checkout of Baude:

```bash
tools/macos-sign.sh
```

It prints each thing it makes. Run it again any time: it makes nothing a second time, and signs the notifier that's
there. Baude signs with it from its next start on.

A notification the notifier can't show (you haven't allowed them yet, or turned them off) comes from Script Editor
instead, with no picture and no Open.

## What it makes

All of it is in `~/.local/state/baude/signing/` (the folder is mode 0700):

- `signing.keychain-db`: a keychain of its own, holding one certificate, "Baude Local Code Signing", and its private
  key. It isn't your login keychain. `security create-keychain` adds every keychain it makes to your keychain search
  list, so the tool writes that list briefly and puts the list it read just before back at once; after that the
  keychain isn't in it, and `codesign` is pointed at the file directly. The keychain is locked again as soon as the
  tool has signed, and locks itself after five minutes and when the Mac sleeps.
- `signing.password`: the random password that unlocks that keychain (mode 0600). A file beside the keychain rather
  than an item in your login keychain, so that making and using the certificate never writes to or prompts from your
  login keychain. Any process running as you can read it, the same as the rest of your home folder.
- `signing.identity`, only if you sign with your own identity instead (below): the identity you named.

The certificate is self-signed: RSA 3072, for code signing only, valid for ten years. The private key is made on your
Mac by `openssl` and goes straight into that keychain.

## What it is and isn't

It is a signer that stays the same each time the notifier is made again, so macOS can know it as the same app and
remember that you allowed its notifications.

It isn't trusted for anything else, by macOS or by anyone. It isn't an Apple Developer ID, it isn't notarized, and it
doesn't vouch for Baude to Gatekeeper, on this Mac or any other. It isn't added to any trust settings, so nothing
accepts it for TLS, mail or installers.

It isn't a lock against programs you run. Any process running as you can read `signing.password`, unlock the keychain
and silently sign an app that macOS treats as your notifier, and that app inherits the notification permission you
gave it: it can post notifications as Baude. That's what the certificate is worth to someone who already
runs code as you, and why it's kept to that one use.

It stays on your Mac: nothing is uploaded or sent anywhere, and Baude never copies it to a host or the phone.

**Never share the private key**, `signing.keychain-db` or `signing.password`. Whoever has them can sign an app that macOS
will treat as your notifier. Don't commit them, back them up to a shared place, or copy them to another Mac; on another
Mac, run the tool there to make that Mac's own.

## What macOS asks

- The first time Baude has something to say, macOS asks whether **Baude** may send notifications. Choose Allow. If you
  leave the question, macOS counts it as a no. You can change it any time in System Settings → Notifications. Record asks
  the same for itself, the first time Meta answers while you're elsewhere.
- Nothing else: the tool doesn't ask for your password, doesn't touch the login keychain and doesn't change any trust
  settings. The keychain search list is written only for the moment described above.

If you remove the certificate and make a new one, the notifier's signature changes and macOS may ask again.

## Checking it

```bash
# the certificate and its key, in its own keychain (it shows as CSSMERR_TP_NOT_TRUSTED: self-signed, as it should be)
security find-identity ~/.local/state/baude/signing/signing.keychain-db

# its SHA-1, as the tool uses it
tools/macos-sign.sh --identity

# the notifier's signature: Authority=Baude Local Code Signing (Signature=adhoc without a certificate), flags=0x10000(runtime) (the hardened runtime)
codesign -dv ~/.local/state/baude/notifier/"Baude Notifier.app"
codesign --verify --strict --verbose ~/.local/state/baude/notifier/"Baude Notifier.app"

# your keychain search list: the signing keychain isn't in it
security list-keychains -d user
```

## Removing it

```bash
tools/macos-sign.sh --remove                 # deletes signing.keychain-db, signing.password and signing.identity
rm -rf ~/.local/state/baude/notifier         # the notifier app
```

Baude makes the notifier again, signed ad hoc, for its next notification. To have none from it, turn Baude off in
System Settings → Notifications; they come from Script Editor then.

## Signing with your own Apple Developer ID instead

If you have an Apple Developer account, you can sign the notifier with your Developer ID Application certificate
from your own keychain, and the tool makes nothing. It checks that the identity is a valid code-signing identity in
your keychains, and keeps its name in `signing.identity`:

```bash
security find-identity -v -p codesigning          # find your identity's name or SHA-1
export BAUDE_SIGN_IDENTITY="Developer ID Application: Your Name (TEAMID)"
tools/macos-sign.sh
```

Baude signs the notifier itself, with the kept identity whether or not that start sees `BAUDE_SIGN_IDENTITY`, so the
signer doesn't change with how Baude was started. To go back to the certificate made on
your Mac, run `tools/macos-sign.sh --remove` and then `tools/macos-sign.sh`. The first time `codesign` uses that key,
macOS asks whether codesign may use it; choose Always Allow for codesign only.

If signing fails, Baude says why on its standard error, posts that notification through Script Editor and tries again
for the next.
