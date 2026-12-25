package dev.baude.android

import android.Manifest
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.KeyEvent
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.SideEffect
import dev.baude.android.scene.ThemePackage
import androidx.compose.runtime.mutableStateOf
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp

/** The app: the home screen (Baude's sidebar: your chats and Bots on every host), a chat with its pages, your hosts,
 * Send Feedback. */
class MainActivity : ComponentActivity() {
    private val screen = mutableStateOf<List<String>>(listOf("contacts"))
    private val feedbackCapturePending = mutableStateOf(false)
    private var feedbackReturn = listOf("contacts")
    private var feedbackRoute = listOf("feedback")

    /** The screens laid over a chat, opened with its host and session: back goes to the chat. */
    companion object {
        val OVER = setOf("feedback", "settings", "subscriptions", "changelog", "mesh", "fixes", "databases", "kubernetes", "docker", "terminal")
    }

    override fun dispatchKeyEvent(event: KeyEvent): Boolean =
        if (AddressShortcut.handle(event)) true else super.dispatchKeyEvent(event)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        Settings.load(this)
        Mesh.start(this)
        HomePrefs.load(this)
        Outbox.start() // (feedback not filed yet: tried again)
        Meta.restore() // (its conversation and journal, as they were kept; its session attached again once its host's up)
        Meta.go = { b ->
            when (b) {
                "send_feedback" -> go(listOf("feedback"))
                "home" -> go(listOf("contacts"))
            }
        }
        Update.start(this) // (a newer build on the Baude site: downloaded and offered, Update at the home screen's foot)
        val kept = savedInstanceState?.getStringArrayList("screen")
        if (kept != null && kept.isNotEmpty()) {
            screen.value = kept // (turned, or dark mode switched: where it was)
            if (kept[0] == "feedback") {
                feedbackRoute = kept
                feedbackReturn = if (kept.size >= 3) listOf("chat", kept[1], kept[2]) else listOf("contacts")
            }
        }
        else {
            if (Build.VERSION.SDK_INT >= 33) requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 1)
            opened(intent)
        }
        Shares.restore(savedInstanceState, screen.value) // (made again after the app went: what was shared)
        Inbox.openAsk = { h, id -> go(listOf("ask", h, id)) } // (an ask shown in a chat: AskInChat)
        Inbox.openChat = { h, s -> go(listOf("chat", h, s)) } // (an ask's From line: its chat)
        ThemeScene.open = { h, s -> go(listOf("chat", h, s)) } // (a present under the theme's tree, tapped: its chat)
        setContent {
            BaudeTheme(overScene = { ThemeScene.shot.value != null }) {
                val now = screen.value
                SideEffect { Telemetry.screen = now } // (the screen shown, for Telemetry: a chat's, its host and session)
                SideEffect { Telemetry.other = Panes.second.value } // (and the other pane's: its chat in front too)
                // (Hosts too: back to the home screen; something shared, not sent: back to the app it's from)
                // (Back: the pane touched last's, with two)
                BackHandler(now[0] != "contacts" || Shares.pending.value != null || feedbackCapturePending.value || Panes.second.value != null) {
                    if (feedbackCapturePending.value) { feedbackCapturePending.value = false; screen.value = feedbackRoute }
                    else if (Panes.second.value != null && Panes.active.intValue == 1) Panes.back()
                    else if (now[0] == "contacts" && Panes.second.value != null) Panes.close() // (Home up: the other pane closed)
                    else back()
                }
                Box(Modifier.fillMaxSize()) {
                VoiceHost() // (a voice call's page and its chat followed: the app's, whatever screen is up)
                // (a theme's scene, behind Home, the Inbox, an ask opened from it and a chat: drawn only while one of them is up, and not behind two panes, whose frame covers it)
                val shot = if (Panes.second.value == null) ThemeScene.shotOf(now) else null
                SideEffect { ThemeScene.shot.value = shot }
                SceneBackdrop()
                Panes.main = { screen.value }
                Panes.setMain = { screen.value = it }
                Panes.goMain = { go(it) }
                // (both panes alike: each its screen, going and back on its own; the main pane's going is the app's,
                // as a share or feedback's capture are)
                // (Meta's shell, when it's up, the screen's foot: the page lifted above it, as GPUI's drawer lifts the
                // window's content; the page leaves the keyboard's and navigation bar's room to it)
                val shell = MetaShell.open.value && now[0] != "meta"
                Column(Modifier.fillMaxSize()) {
                    Box(Modifier.weight(1f).fillMaxWidth().then(if (shell) Modifier.consumeWindowInsets(
                        androidx.compose.foundation.layout.WindowInsets.Companion.navigationBars.union(androidx.compose.foundation.layout.WindowInsets.Companion.ime)) else Modifier)) {
                        PaneFrame(main = { Route(now, ::go, ::back) }, other = { r -> Route(r, Panes::go, Panes::back) })
                    }
                    if (Dictating.pending != null) {
                        Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp).navigationBarsPadding(),
                            verticalAlignment = Alignment.CenterVertically) {
                            androidx.compose.material3.Text(Wording.Speech.pausedOpenChat,
                                Modifier.weight(1f), style = Type.caption, color = LocalBaude.current.dim)
                            Button(Wording.Speech.stop) { Dictating.cancel() }
                        }
                    }
                    if (shell) MetaShellDrawer(chatHost = if (now[0] == "chat") now[1] else null) { go(listOf("meta")) }
                }
                PanePickerSheet()
                if (feedbackCapturePending.value) Row(Modifier.align(Alignment.BottomCenter).fillMaxWidth()
                    .background(LocalBaude.current.frame).navigationBarsPadding().padding(12.dp),
                    verticalAlignment = Alignment.CenterVertically) {
                    Button(Wording.Common.cancel) { feedbackCapturePending.value = false; screen.value = feedbackRoute }
                    Box(Modifier.weight(1f))
                    Button(Wording.Feedback.capture, suggested = true) { takeFeedbackCapture() }
                }
                }
                HostKeyAsk()
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        opened(intent)
    }

    /** Opened from a Bot's notification or shortcut: its chat; from A new version is ready's Update: the install.
     * Shared to from another app: to a Bot (its shortcut in the share sheet), its chat with what's shared in it; to
     * Baude, the home screen to choose the chat. */
    private fun opened(intent: Intent?) {
        Update.opened(this, intent)
        if (intent?.action == Intent.ACTION_VIEW && intent.data != null && themeFile(intent)) { // (a .baudetheme opened)
            ThemeScene.installFrom(this, intent.data!!) { toast(it) }
            setIntent(Intent(this, MainActivity::class.java))
            go(listOf("contacts"))
            return
        }
        intent?.let(Shares::from)?.let { (shared, to) ->
            setIntent(Intent(this, MainActivity::class.java)) // (made again, as it's turned: not shared again)
            Shares.pending.value = shared
            go(if (to != null) listOf("chat", to.first, to.second) else listOf("contacts"))
            return
        }
        val host = intent?.getStringExtra("host") ?: return
        val session = intent.getStringExtra("session") ?: return
        intent.getStringExtra("butterbench")?.let { ButterBench.pending.value = it } // (the chat scrolled by a ButterBench profile)
        go(listOf("chat", host, session))
    }

    /** Whether a file opened is a theme package: its type's a theme package's, or its name ends .baudetheme. */
    private fun themeFile(intent: Intent): Boolean {
        if (intent.type == ThemePackage.MIME) return true
        val uri = intent.data ?: return false
        val name = runCatching {
            contentResolver.query(uri, arrayOf(android.provider.OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
                if (it.moveToFirst()) it.getString(0) else null
            }
        }.getOrNull() ?: uri.lastPathSegment.orEmpty()
        return name.endsWith(".baudetheme", ignoreCase = true)
    }

    /** A pane's screen (either pane's: the same screens, the same ways round them): go and back its pane's own. A screen
     * over a chat (its Settings, a host's tools…) holds the chat open under it, as the chat does. */
    @androidx.compose.runtime.Composable
    private fun Route(now: List<String>, go: (List<String>) -> Unit, back: () -> Unit) {
        val over = overChat(now)
        if (over != null) ChatHeld(over[0], over[1])
        when (now[0]) {
            "chat" -> androidx.compose.runtime.key(now[1], now[2], now.getOrNull(3)) { // (another chat: its own pages, from Chat)
                ChatShell(now[1], now[2], back, open = { h, s -> go(listOf("chat", h, s)) }, first = now.getOrNull(3) ?: "chat", // ("meta": its chat)
                    feedback = { go(listOf("feedback", now[1], now[2])) },
                    screen = { go(listOf(it, now[1], now[2])) },
                    tool = { s, h -> go(listOf(s, h, now[1], now[2])) }) // (another host's, over the chat)
            }
            "phone" -> PhoneScreen(back, open = { go(listOf("chat", "phone", it)) })
            "feedback" -> FeedbackScreen(feedbackContext(now), back, ::startFeedbackCapture)
            "settings", "subscriptions" -> SettingsScreen(back, feedback = {
                go(if (now.size == 3) listOf("feedback", now[1], now[2]) else listOf("feedback"))
            }, chat = now.drop(1), page = if (now[0] == "subscriptions") 1 else 0)
            "changelog" -> ChangelogScreen(null, back)
            "mesh" -> MeshScreen(back, open = { h, s -> go(listOf("chat", h, s)) },
                tool = { page, h -> go(listOf(page, h)) })
            "databases" -> DatabaseScreen(now[1], back)
            "kubernetes" -> KubeScreen(now[1], back)
            "docker" -> DockerScreen(now[1], back)
            "terminal", "terminal#1" -> {
                // (its shell: the route's; in the other pane, never the one the first pane shows on that host)
                val asked = if (now[0] == "terminal#1") 1 else 0
                val pane = LocalPaneIndex.current
                val them = Panes.otherThan(pane)?.takeIf { pane == 1 && it.getOrNull(1) == now[1] && it[0] in setOf("terminal", "terminal#1") }
                val slot = if (them != null && (if (them[0] == "terminal#1") 1 else 0) == asked) 1 - asked else asked
                androidx.compose.runtime.key(now[1], slot) { TerminalScreen(now[1], back, slot = slot) }
            }
            "meta" -> MetaScreen(back, open = { h, s -> go(listOf("chat", h, s, "meta")) }) // (back: to Meta)
            "shared" -> SharedScreen(back)
            "search" -> TranscriptSearchScreen(now.getOrNull(1).orEmpty(), back, open = { h, s -> go(listOf("chat", h, s)) })
            "inbox" -> InboxScreen(back, open = { h, s -> go(listOf("chat", h, s)) }, ask = { h, id -> go(listOf("ask", h, id)) })
            "ask" -> androidx.compose.runtime.key(now[1], now[2]) { AskScreen(now[1], now[2], back) }
            "fixes" -> FixesScreen(back, feedback = { go(listOf("feedback") + now.drop(1) + "fixes") })
            else -> Home(open = { h, s -> go(listOf("chat", h, s)) },
                feedback = { go(listOf("feedback")) }, phone = { go(listOf("phone")) },
                settings = { go(listOf("settings")) }, mesh = { go(listOf("mesh")) },
                changelog = { go(listOf("changelog")) }, fixes = { go(listOf("fixes")) },
                tool = { screen, host -> go(listOf(screen, host)) }, subscriptions = { go(listOf("subscriptions")) },
                inbox = { go(listOf("inbox")) }, meta = { go(listOf("meta")) }, shared = { go(listOf("shared")) },
                note = { if (Shares.pending.value != null) ShareBanner(back) })
        }
    }

    private fun go(to: List<String>) {
        val now = screen.value
        if (to[0] == "feedback" && now[0] != "feedback") {
            feedbackReturn = now
            feedbackRoute = to
            feedbackCapturePending.value = false
        }
        screen.value = if (to[0] == "contacts") listOf("contacts") else to
        if (to[0] !in OVER) Shares.returns = false // (a screen over it, and back: still the shared one)
        val shared = Shares.pending.value
        if (to[0] == "chat" && shared != null) { // (the chat chosen for what's shared)
            Shares.pending.value = null
            Shares.put(this, Mesh.openChat(to[1], to[2], hold = false), shared)
            Shares.returns = true
        }
    }

    private fun startFeedbackCapture() {
        feedbackCapturePending.value = true
        screen.value = feedbackReturn
    }

    private fun takeFeedbackCapture() {
        feedbackReturn = screen.value
        feedbackCapturePending.value = false
        window.decorView.postDelayed({
            val view = window.decorView
            if (view.width > 0 && view.height > 0) {
                val bitmap = Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)
                view.draw(Canvas(bitmap))
                FeedbackDraft.add(bitmap)
                bitmap.recycle()
            }
            screen.value = feedbackRoute
        }, 120)
    }

    private fun back() {
        val now = screen.value
        if (now[0] == "feedback") FeedbackDraft.clear()
        if (now[0] == "contacts" && Shares.pending.value != null || now[0] == "chat" && Shares.returns) {
            Shares.pending.value = null
            Shares.returns = false
            screen.value = listOf("contacts")
            moveTaskToBack(true) // (back to the app it was shared from, as a messaging app goes)
            return
        }
        screen.value = backRoute(now)
    }

    /** What Send Feedback says it's about: the screen, and a chat's session, folder and host. */
    private fun feedbackContext(now: List<String>): List<String> {
        val chat = if (now.size >= 3) now else feedbackReturn.takeIf { it.firstOrNull() == "chat" && it.size >= 3 }
        if (chat == null) return listOf("screen: " + feedbackReturn.firstOrNull().orEmpty().ifBlank { "contacts" })
        val s = Mesh.session(chat[1], chat[2])
        return listOfNotNull("screen: " + feedbackReturn.firstOrNull().orEmpty(),
            "Chat: " + (s?.bot?.let { "Bot ${it.name.orEmpty()}" }
            ?: s?.title?.ifBlank { null } ?: Wording.Common.untitled),
            "session: ${chat[2]}", s?.cwd?.ifBlank { null }?.let { "folder: $it" }, "host: ${Mesh.label(chat[1])}")
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putStringArrayList("screen", ArrayList(screen.value))
        Shares.save(outState)
    }

    override fun onStart() {
        super.onStart()
        Mesh.onScreen(true)
        Terms.onScreen(true)
        Update.resumed(this)
    }

    override fun onDestroy() {
        if (isFinishing) Dictating.cancel()
        super.onDestroy()
    }

    override fun onStop() {
        super.onStop()
        Mesh.onScreen(false)
        if (!isChangingConfigurations) Terms.onScreen(false)
    }

    override fun onResume() {
        super.onResume()
        Mesh.shown = true
        Mesh.opened.forEach { Mesh.tellSeen(it) } // (the chats open, in front again: seen, if what's read of each reaches its turn's end)
        Telemetry.resumed()
    }

    override fun onPause() {
        super.onPause()
        Mesh.shown = false
        Telemetry.paused()
    }
}

/** The chat a pane's screen is over, its host and session: [screen, host, session], or [tool, its host, host, session];
 * never Send Feedback from Ongoing Feedback's [feedback, host, session, "fixes"]'s last two. None: it's over Home. */
fun overChat(now: List<String>): List<String>? = when {
    now[0] !in MainActivity.OVER -> null
    now.last() == "fixes" -> if (now.size == 4) now.subList(1, 3) else null
    now.size == 3 -> now.subList(1, 3)
    now.size == 4 -> now.subList(2, 4)
    else -> null
}

/** Where Back goes from a pane's screen (either pane's): a screen over a chat, to it; a chat Meta opened, to Meta; an
 * ask, to the Inbox; Send Feedback from Ongoing Feedback, to it; else Home. */
fun backRoute(now: List<String>): List<String> = when {
    now[0] == "feedback" && now.last() == "fixes" -> listOf("fixes") + now.drop(1).dropLast(1)
    now[0] in MainActivity.OVER && now.size == 3 -> listOf("chat", now[1], now[2])
    now[0] in MainActivity.OVER && now.size == 4 -> listOf("chat", now[2], now[3])
    now[0] == "chat" && now.getOrNull(3) == "meta" -> listOf("meta")
    now[0] == "ask" -> listOf("inbox")
    else -> listOf("contacts")
}
