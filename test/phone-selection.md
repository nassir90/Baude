# Android text selection

Use the disposable phone rig (1080 × 2400, 420 dpi) in light and dark. Repeat with the keyboard hidden and shown, and halfway through a long document with é and 🪔 before the target. For Memory try both a clean page and pending changes.

| Surface | Handler | Checks |
|---|---|---|
| Bot Memory, Shared docs, Record pages | Sheet and Edit | A |
| Message box, Meta, feedback, task and work drafts | Edit | A |
| Sidebar, chat and Inbox searches, settings, accounts, access, browser address, Files and Git inputs, resources, signal and record fields | Edit | A |
| Palette, frame and dialog fields | Field wrapping Edit | A |
| Sign-in fields | Android EditText | A |
| Chat, Markdown previews in Files, Git, Inbox, Tasks and Work rendered text | Page | B |
| File contents, Git diffs, resource logs | Lines | B |
| Notices, errors, captions and dialog text | Pick | B |

A. Tap and verify one caret, a visible keyboard and no highlight. Tap elsewhere and double tap a word. Hold, extend the range with a handle where available, tap inside, reselect, then tap outside. Type after tapping. Check the original words on both sides and use Back to dismiss the keyboard.

B. Tap plain text, tap elsewhere, double tap a word, hold and drag, then tap away. Check the selection is gone. Check links open on a normal tap, their menu on a hold. Where present check Copy and dismiss the menu with Back.

Run `test/phone.py sign_in memory_tap`, `test/phone.py sign_in selection_tap`, and the existing `link`, `copy`, `back_keys` and `memory_hold` parts in fresh rigs. Headless checks live in views/memory/tap_tests.blood and kit/{edit,lines,page}.
