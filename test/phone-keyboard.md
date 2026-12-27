# Android keyboard audit

Kotlin sources below are in android/app/src/main/java/dev/baude/android in the reference checkout. Opening a text entry requests the keyboard once. Restoring focus after closing an overlay keeps it dismissed.

| Action | Kotlin behaviour and source | Blood |
|---|---|---|
| Find in chat | FindBar.kt 222 requests focus on entry | Request once on open. Next and Previous only return focus. The same applies to the shared Find bar and Memory Find. |
| Search transcripts | TranscriptSearch.kt 159 passes focus=true to Home.kt 927 | Request on open, not on returning to results. |
| Rename a chat or Bot, create or rename a group | SessionDialogs.kt 43, 60, 93 and 144 request focus on entry | Request on opening the named sidebar dialog. |
| Promote to Bot or edit Bot name | BotSettings.kt uses NameField with focus enabled | Same dialog path. |
| New chat or new session under a Bot | Home.kt 414 starts an empty draft. Screens.kt 250 requests composer focus only when reverting. | Opening the draft stays quiet. Entering a name uses the named dialog. |
| Add host, name mesh host or phone | HostMenu.kt 53, MeshVersions.kt and PhoneScreens.kt use focused NameField | Request on entry. The separate host picker stays quiet. |
| Ask Meta | MetaShell.kt 105 requests focus on opening the drawer | One request to the shell field. The full chat stays quiet. |
| Other answer to a question | Screens.kt uses NameField for the new answer | Request on choosing Other. |
| Reply to an ask from chat | Inbox.kt 1805–1865 changes Replying and displays ReplyBar above the existing composer. No focus or keyboard request. | No automatic keyboard. Tapping the composer shows it. Opening Inbox and forwarding a note also stay quiet. |
| Take a message back to edit | Screens.kt 250 requests focus on a new revert target | Request once for chat, Meta or a follow-up. Cancelling leaves the keyboard alone. |
| Feedback note | Feedback.kt 203 requests focus at launch | Request on opening the note, not on restoring it. |
| Subscription names, existing home or folder | Subscriptions.kt uses focused NameField. Sign-in codes, addresses and secrets opt out. | Request on name or folder entry only. |
| Browser | BrowserBars.kt 120 requests address focus on shortcut. BrowserPage.kt 627 focuses its separate TypeRow. | Address shortcut requests once. No separate TypeRow in Blood. Native page input stays with the page. |
| Permissions recipient | Access.kt 147 focuses after a direct tap on the editable recipient control | No matching separate recipient editor in Blood. |
| Terminal, picture viewer | Terminal.kt 200 asks for the IME on tap. ImageViewer.kt 419 focuses a non-text target. | Keep direct taps and non-text focus unchanged. |
| Sidebar, group, sort, filter, model, host, pane, speech, Inbox, Docker and Kubernetes searches | Home.kt 926–927 defaults SearchField focus to false. Header.kt, HostList.kt, PanePicker.kt, SpeechOptions.kt, Inbox.kt, DockerScreen.kt and KubeScreen.kt use that default. | Wait for a field tap. |
| Slash commands, mentions, microphone return | Screens.kt 413 and 424 restore composer focus. 452–453 shows the keyboard only if already typing before the hold. | No new keyboard request on focus restoration. |
| Meta forms, spawn prompt, sign-in or subscription codes | MetaForms.kt, SpawnAgent.kt, Logins.kt and Subscriptions.kt omit autofocus or disable it | Wait for a field tap. |
