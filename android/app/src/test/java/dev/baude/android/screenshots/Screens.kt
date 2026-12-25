package dev.baude.android.screenshots

import androidx.compose.ui.graphics.graphicsLayer
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.requiredHeight
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.ui.unit.dp
import com.github.takahirom.roborazzi.captureRoboImage
import com.github.takahirom.roborazzi.captureScreenRoboImage
import dev.baude.android.Artifact
import dev.baude.android.BaudeTheme
import dev.baude.android.BotSettings
import dev.baude.android.Chat
import dev.baude.android.ChatShell
import dev.baude.android.Line
import dev.baude.android.SideQuestion
import dev.baude.android.Subagent
import dev.baude.android.Home
import dev.baude.android.HomePrefs
import dev.baude.android.Host
import dev.baude.android.Item
import dev.baude.android.Key
import dev.baude.android.Mesh
import dev.baude.android.MeshScreen
import dev.baude.android.Msg
import dev.baude.android.PhoneHost
import dev.baude.android.PhoneScreen
import dev.baude.android.Settings
import dev.baude.android.SettingsScreen
import dev.baude.android.Update
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import java.time.Duration
import java.security.KeyPairGenerator
import java.security.interfaces.ECPublicKey

/** The app's screens drawn on the JVM (Robolectric, its native graphics) with fixture data, saved as PNGs by
 * Roborazzi: a render rig, not tests (nothing's checked). ./gradlew --offline screenshots (in android/) writes
 * app/build/screenshots/<theme>/<name>.png, light and dark (LightScreens, DarkScreens). The app's own state is set
 * as a phone would have it (Mesh's hosts and sessions, Update's, Settings'), never fetched: nothing's reached over
 * the network. */
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35])
abstract class Screens(private val theme: String) {
    private lateinit var activity: ComponentActivity
    /** tests/theme_sheet.py's theme (./gradlew -PsheetTheme=NAME): one of workshop's themes, or the sample package, by
     * name (Default: none), picked for every screen, its shots in build/theme-sheet/<it>/<theme>. */
    private val sheet = System.getProperty("baude.sheetTheme").orEmpty()
    private val shots = if (sheet.isEmpty()) "build/screenshots/$theme" else "build/theme-sheet/$sheet/$theme"

    @Before fun up() {
        dev.baude.android.HomeScroll.reset()
        freshCompose()
        activity = Robolectric.buildActivity(ComponentActivity::class.java).setup().get()
        Mesh.app = activity.applicationContext
        Settings.load(activity)
        Settings.accent.value = null // (each screen from the settings a phone starts with)
        Settings.theme.value = null
        Settings.themeColours.value = null
        dev.baude.android.Themes.listed.value = emptyList()
        Settings.appearance.value = "system"
        Settings.textScale.value = 1f
        Settings.globalScale.value = 1f
        Settings.notify.value = true
        Settings.meteredUpdates.value = false
        Update.state.value = ""
        Settings.split.value = false
        Settings.panelWidth.value = null
        fixtures()
        if (sheet.isNotEmpty() && sheet != "Default") sheetTheme(sheet)
    }

    /** name picked: a theme of THEMES_JSON's, or a package in the test resources' themes/ (its skin over a night-blue
     * ground standing in for its scene, as overScene's). */
    private fun sheetTheme(name: String) {
        val listed = org.json.JSONArray(THEMES_JSON)
        val colours = (0 until listed.length()).map { listed.getJSONObject(it) }.firstOrNull { it.getString("name") == name }
        if (colours != null) {
            Settings.theme.value = name
            Settings.themeColours.value = Msg.Theme.from(colours)
            return
        }
        val ctx = androidx.test.core.app.ApplicationProvider.getApplicationContext<android.content.Context>()
        val file = javaClass.getResourceAsStream("/themes/$name.baudetheme") ?: error("no theme named $name")
        val pkg = dev.baude.android.scene.ThemePackage.install(ctx, file).getOrThrow()
        dev.baude.android.ThemeScene.active.value = pkg
        dev.baude.android.ThemeScene.skin.value = dev.baude.android.Skin.of(pkg)
        Settings.theme.value = pkg.name
        Settings.themeColours.value = dev.baude.android.ThemeScene.colours(pkg)
    }

    @After fun down() {
        // (its screen let go of: left composed, it took what the next test put in the same ask's box)
        (activity.findViewById<android.view.ViewGroup>(android.R.id.content).getChildAt(0) as? androidx.compose.ui.platform.ComposeView)
            ?.disposeComposition()
        if (sheet.isNotEmpty()) {
            dev.baude.android.ThemeScene.active.value = null
            dev.baude.android.ThemeScene.skin.value = null
        }
        PhoneHost.id = ""
        dev.baude.android.Presences.heard("h1", Msg.PresenceNow())
        Mesh.members.clear()
        dev.baude.android.HomePrefs.host.value = ""
        dev.baude.android.HomePrefs.groups.clear()
        dev.baude.android.HomePrefs.noGroups.value = false
        dev.baude.android.Meta.load(org.json.JSONObject())
        FixtureConnection.down()
        Mesh.hosts.clear()
        Mesh.sessions.clear()
        Mesh.infos.clear()
        Mesh.states.clear()
        Mesh.key.value = null
        Mesh.pictures.clear()
        Pictures.authors(emptyMap())
        dev.baude.android.Inbox.clear()
        dev.baude.android.Replies.clear()
        dev.baude.android.FeedbackDraft.clear()
    }

    @Test fun home() = render("01-home") { HomeScreen() }

    /** BaudeInternal#656: a one-line code block, wrap off: the line stops short of its corner (language, copy), never
     * under it; a short one and a wrapped one beside it. */
    @Test fun codeOneLine() = render("code-one-line") {
        androidx.compose.foundation.layout.Column(androidx.compose.ui.Modifier.padding(12.dp),
            verticalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(10.dp)) {
            dev.baude.android.CodeBlock("npx wrangler deploy --env production --config ./site/wrangler.toml --minify", "bash", wrap = false)
            dev.baude.android.CodeBlock("ls -la", "bash", wrap = false)
            dev.baude.android.CodeBlock("npx wrangler deploy --env production --config ./site/wrangler.toml --minify", "bash", wrap = true)
        }
    }

    // (a Bot's Browser page's tabs, the Bot at its tools in the first: that tab glowing inside its edge, #483)
    @Test fun browserPageAgentTab() = render("93y-browser-agent-tab") {
        androidx.compose.foundation.layout.Column(androidx.compose.ui.Modifier.fillMaxSize()
            .background(dev.baude.android.LocalBaude.current.frame)) {
            dev.baude.android.TabStrip(listOf(dev.baude.android.Shown("1", "Release notes 2.4 - Docs", false, acting = true),
                dev.baude.android.Shown("2", "Pull requests", false), dev.baude.android.Shown("3", "Changelog", false)),
                selected = "2", pick = {}, close = {}, autohide = true)
        }
    }

    // (a Bot's Browser page's tabs, three of them, the last loading: Emission's strip, as BrowserActivity's, #532)
    @Test fun browserPageTabs() = render("93x-browser-page-tabs") {
        androidx.compose.foundation.layout.Column(androidx.compose.ui.Modifier.fillMaxSize()
            .background(dev.baude.android.LocalBaude.current.frame)) {
            dev.baude.android.TabStrip(listOf(dev.baude.android.Shown("1", "Release notes 2.4 - Docs", false),
                dev.baude.android.Shown("2", "Pull requests", false), dev.baude.android.Shown("3", "Changelog", true)),
                selected = "1", pick = {}, close = {}, autohide = true)
        }
    }

    // (the Shared docs screen, from home's Shared row: BaudeInternal#448)
    @Test fun sharedScreen() = render("shared-screen") { dev.baude.android.SharedScreen({}) }

    /** A Bot's turn ended and a chat's too, not seen on any head of the mesh yet (their hosts list ended, not seen):
     * each row's dot done (blue); then seen on another head: no dot. */
    @Test fun homeTurnUnseen() = render("01-home-turn-unseen") { turnsEnded(seen = false); HomeScreen() }

    @Test fun homeTurnSeen() = render("01-home-turn-seen") { turnsEnded(seen = true); HomeScreen() }

    private fun turnsEnded(seen: Boolean) {
        workshopBot()
        val end = Msg.TurnEnd(uuid = "0e0e0e0e-0000-4000-8000-000000000001", size = 4096)
        Mesh.sessions["h1"] = Mesh.sessions.getValue("h1").map { s ->
            if (s.id != "a" && s.id != "c") s
            else Msg.Session.from(s.json().put("ended", end.json()).apply { if (seen) put("seen", end.json()) })
        }
    }

    @Test fun homeUpdate() {
        Update.state.value = "ready"
        render("02-home-update") { HomeScreen() }
    }

    @Test fun homeDownloading() {
        Update.state.value = "downloading"
        Update.progress.value = 0.4f
        render("03-home-downloading") { HomeScreen() }
    }

    @Test fun homeWrongKey() {
        Update.state.value = "wrong"
        Update.why.value = "Can't update: the new version is signed with another key"
        render("04-home-wrong-key") { HomeScreen() }
    }

    @Test fun settings() = render("05-settings") { SettingsScreen({}, {}) }

    // (Settings swiped from General toward Subscriptions, the finger still down halfway, then let go: the page it
    // settles on, the bar's raised page following)
    @Test fun settingsSwipe() {
        accountsFixture()
        show { SettingsScreen({}, {}) }
        laidOut()
        val lift = swipe(0.9f, 0.3f)
        screen("05g-settings-mid-swipe")
        lift()
        laidOut()
        screen("05h-settings-swiped")
    }

    // (Settings → Subscriptions on workshop, the host picked, which has claude: Claude's Work and Home, folders signed
    // in to with claude auth login, each card's usage read as the page is shown; Codex's Personal;
    // then an account's ⋮, Add account (the sign-in, its page's link and the code box) and Remove)
    @Test fun subscriptions() {
        accountsFixture()
        show { SettingsScreen({}, {}, page = 1) }
        laidOut()
        screen("05a-subscriptions")
        tap(dev.baude.android.Wording.Subscriptions.addSubscription) // (which kind to add: BaudeInternal#328)
        laidOut()
        withMenus("05a-subscriptions-add-kind")
    }

    // (the same page scrolled to Codex: its CLI default's and Personal's usage, each limit with its bar)
    @Test fun subscriptionsCodexUsage() {
        accountsFixture()
        show { SettingsScreen({}, {}, page = 1) }
        laidOut()
        scrollUnder("Personal")
        laidOut()
        screen("05k-subscriptions-codex-usage")
    }

    // (Settings → Subscriptions with Work's model limits under Opus and Sonnet, Home weekly only (its Week in the Week
    // column), Personal exhausted with extra usage under its own heading)
    @Test fun subscriptionsLimits() {
        accountsFixture(edges = true)
        show { SettingsScreen({}, {}, page = 1) }
        laidOut()
        screen("05z-subscriptions-limits")
    }

    // (Settings → Subscriptions opened while each card's usage read is still out: what workshop last read of each, greyed)
    @Test fun subscriptionsLastRead() {
        accountsFixture(reading = true)
        show { SettingsScreen({}, {}, page = 1) }
        laidOut()
        screen("05j-subscriptions-last-read")
    }

    // (the home screen's ⋮ with its usage row: Work's, the account a new chat on workshop takes; then, the host not
    // answering yet, its placeholder; each the menu's width written beside its picture)
    // (the usage bar at levels from empty to full: the accent throughout, for review)
    @Test fun usageLevels() {
        show {
            androidx.compose.foundation.layout.Column(androidx.compose.ui.Modifier.padding(16.dp),
                verticalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(12.dp)) {
                for (p in listOf(5, 30, 55, 70, 90, 100)) dev.baude.android.UsageMeter(p / 100.0, "$p%")
            }
        }
        laidOut()
        screen("05t-usage-levels")
    }

    @Test fun menuUsage() = menuUsageScene("05m-menu-usage", listing = true)

    @Test fun menuUsageLoading() = menuUsageScene("05n-menu-usage-loading", listing = false)

    // (the same at a 24-hour clock, and at text sizes 1.25 and 1.5, each loading and answered)
    @Test fun menuUsage24h() = menuUsageScene("05o-menu-usage-24h", listing = true, h24 = true)

    @Test fun menuUsageLoading24h() = menuUsageScene("05p-menu-usage-loading-24h", listing = false, h24 = true)

    @Test fun menuUsageText125() = menuUsageScene("05q-menu-usage-text125", listing = true, text = 1.25f)

    @Test fun menuUsageText150() = menuUsageScene("05r-menu-usage-text150", listing = true, text = 1.5f)

    @Test fun menuUsageLoadingText150() = menuUsageScene("05s-menu-usage-loading-text150", listing = false, text = 1.5f)

    private fun menuUsageScene(name: String, listing: Boolean, h24: Boolean = false, text: Float = 1f) {
        android.provider.Settings.System.putString(activity.contentResolver, android.provider.Settings.System.TIME_12_24,
            if (h24) "24" else "12")
        dev.baude.android.Settings.textScale.value = text
        (dev.baude.android.MenuUsageHosts.javaClass.getDeclaredField("hosts").apply { isAccessible = true }
            .get(dev.baude.android.MenuUsageHosts) as MutableMap<*, *>).clear()
        dev.baude.android.MenuUsageHosts.readAt.clear()
        dev.baude.android.MenuUsageHosts.listedAt.clear()
        accountsFixture(listing = listing)
        show { dev.baude.android.HomeMenu({}, {}, {}, {}, {}) }
        laidOut()
        tap(dev.baude.android.Wording.ChatHeader.menu)
        laidOut()
        withMenus(name)
        dev.baude.android.Settings.textScale.value = 1f
    }

    // (Settings → Subscriptions with Work disabled and Home disabling itself as it's exhausted: Work's card says
    // Disabled; then Work's ⋮ (Enable) and Home's (Auto Disable on Exhaustion ticked))
    @Test fun subscriptionsDisabled() {
        accountsFixture(disabled = true)
        show { SettingsScreen({}, {}, page = 1) }
        laidOut()
        screen("05u-subscriptions-disabled")
        tap("Change this account", nth = 2)
        laidOut()
        withMenus("05v-subscriptions-disabled-menu")
    }

    // (Home's ⋮ with Auto Resume on Reset ticked)
    @Test fun subscriptionsResumeMenu() {
        accountsFixture(resume = true)
        show { SettingsScreen({}, {}, page = 1) }
        laidOut()
        tap("Change this account", nth = 1)
        laidOut()
        withMenus("05x-subscriptions-resume-menu")
    }

    @Test fun subscriptionsAutoMenu() {
        accountsFixture(disabled = true)
        show { SettingsScreen({}, {}, page = 1) }
        laidOut()
        tap("Change this account", nth = 1)
        laidOut()
        withMenus("05w-subscriptions-auto-menu")
    }

    @Test fun subscriptionsMenu() {
        accountsFixture()
        show { SettingsScreen({}, {}, page = 1) }
        laidOut()
        tap("Change this account", nth = 1)
        laidOut()
        withMenus("05b-subscriptions-menu")
    }

    // (Settings → Subscriptions scrolled to Antigravity: its CLI default's and Studio's quotas as bars (no latest context) with
    // its reported cost, Lab's with no chat yet; then the CLI default's ⋮ (Disable, Auto Disable on Exhaustion, Auto Resume on Reset);
    // then Add account, Login and Folder)
    @Test fun subscriptionsAntigravity() {
        antigravityFixture()
        show { SettingsScreen({}, {}, page = 1) }
        laidOut()
        scrollUnder("Lab")
        laidOut()
        screen("05y-subscriptions-antigravity")
        tap("Change this account", nth = 3)
        laidOut()
        withMenus("05y-subscriptions-antigravity-menu")
    }

    // (a Bot's Memory page: its notes drawn as they read, headings, lists and code formatted; Edit at the top)
    @Test fun botMemoryFormatted() {
        val md = "# Owner\n\nAda works on **Garden**.\n\n## In progress\n\n- Fix the `agy` tool names\n" +
            "- Deploy the phone build\n\n> Keep updates short.\n"
        val m = dev.baude.android.MemoryState.of("h1", "a")
        m.base = md
        m.text = md
        m.seen = md
        show { dev.baude.android.MemoryPage("h1", "a", false) }
        laidOut()
        withMenus("05za-bot-memory-formatted")
    }

    // (a Bot's subchat's Memory page: its Bot's memory, BaudeInternal#400)
    @Test fun botSubchatMemory() {
        val md = "# Owner\n\nAda works on **Garden**.\n\n## In progress\n\n- Fix the `agy` tool names\n"
        val bot = "22222222-2222-4222-8222-222222222222"
        val m = dev.baude.android.MemoryState.of("h1", bot)
        m.base = md
        m.text = md
        m.seen = md
        val now = System.currentTimeMillis() / 1000.0
        Mesh.sessions["h1"] = listOf(Msg.Session(id = bot, title = "Helper", state = "idle", updated = now, said = now,
            created = now - 600, bot = Msg.BotListing(name = "Helper")),
            Msg.Session(id = "c", title = "Look into the flaky test", state = "idle", updated = now, said = now,
                created = now - 60, spawnedBy = bot, botOf = Msg.BotOf(id = bot, name = "Helper", host = "h1")))
        show { ChatShell("h1", "c", back = {}, open = { _, _ -> }, feedback = {}, first = "memory") }
        laidOut()
        screen("05zb-bot-subchat-memory")
    }

    // (an Antigravity chat's header, its permission-mode picker open: agy's modes and Bypass permissions, on Auto)
    @Test fun antigravityModes() {
        antigravityFixture()
        val now = System.currentTimeMillis() / 1000.0
        Mesh.sessions["h1"] = listOf(Msg.Session(id = "a", title = "Tidy the release notes", cwd = "/home/dev/garden",
            updated = now - 60, said = now - 60, created = now - 660, state = "idle", model = "antigravity/gemini-3.8-flash",
            mode = "auto"))
        show { androidx.compose.foundation.layout.Row { dev.baude.android.ChatControls("h1", "a", {}, { _, _ -> }) } }
        laidOut()
        tap(dev.baude.android.Wording.ChatHeader.modeTip)
        laidOut()
        withMenus("05z-antigravity-modes")
    }

    @Test fun subscriptionsAntigravityAdd() {
        antigravityFixture()
        val host = dev.baude.android.HostAccounts(Mesh.hosts.first().id)
        val login = dev.baude.android.ClaudeLogin(host, null, "antigravity").apply { name.value = "Studio" }
        show {
            SettingsScreen({}, {}, page = 1)
            dev.baude.android.ClaudeSignIn(host, null, {}, "antigravity", login)
        }
        laidOut()
        screen("05y-subscriptions-antigravity-add")
        login.existing.value = true
        login.folder.value = "~/.gemini"
        laidOut()
        screen("05y-subscriptions-antigravity-add-folder")
        login.existing.value = false
        login.active.value = true
        login.url.value = "https://accounts.google.com/o/oauth2/v2/auth?client_id=fixture&state=fixture"
        laidOut()
        screen("05y-subscriptions-antigravity-sign-in")
    }

    // (Add account (Claude) on workshop, each step: Login, Token (empty, then typed), Folder, starting, the page's link with the code
    // box, a code typed, what claude said of it, failed)
    @Test fun subscriptionsSignIn() {
        accountsFixture()
        val host = dev.baude.android.HostAccounts(Mesh.hosts.first().id)
        val login = dev.baude.android.ClaudeLogin(host, null).apply { name.value = "Work" }
        show {
            SettingsScreen({}, {}, page = 1)
            dev.baude.android.ClaudeSignIn(host, null, {}, login = login)
        }
        laidOut()
        screen("05c-subscriptions-claude-new-login")
        login.keyed.value = true
        laidOut()
        screen("05c-subscriptions-claude-token-empty")
        login.token.value = "sk-ant-oat01-fixture"
        laidOut()
        screen("05c-subscriptions-claude-token")
        login.keyed.value = false
        login.existing.value = true
        login.folder.value = "/srv/claude-work"
        laidOut()
        screen("05c-subscriptions-claude-existing")
        login.existing.value = false
        login.active.value = true
        laidOut()
        screen("05d-subscriptions-sign-in-starting")
        login.url.value = "https://claude.ai/oauth/authorize?code=true&client_id=fixture&state=fixture"
        laidOut()
        screen("05d-subscriptions-sign-in")
        login.code.value = "fixture-code"
        laidOut()
        screen("05d-subscriptions-sign-in-code")
        login.code.value = ""
        login.note.value = "Invalid code, try again"
        laidOut()
        screen("05d-subscriptions-sign-in-invalid")
        login.active.value = false
        login.url.value = null
        login.note.value = null
        login.failed.value = "Login failed: Invalid code"
        laidOut()
        screen("05d-subscriptions-sign-in-failed")
        tap("Folder") // (the dialog's own button back in place of Try Again)
        laidOut()
        screen("05d-subscriptions-sign-in-failed-then-folder")
    }

    // (Add account (Codex) on workshop: the sign-in's card at each step as the host says it: the browser's, waiting
    // and then its page's link with the box for the address the browser ended on; that address not taken; the device
    // code's, waiting and then with its code; signed in; failed)
    @Test fun subscriptionsCodexSignIn() {
        accountsFixture()
        val host = dev.baude.android.HostAccounts(Mesh.hosts.first().id)
        val login = dev.baude.android.CodexLogin(host, null).apply { name.value = "Work" }
        show {
            SettingsScreen({}, {}, page = 1)
            dev.baude.android.CodexSignIn(host, null, "Work", {}, login)
        }
        laidOut()
        screen("05k-codex-new-login")
        login.keyed.value = true
        login.token.value = "sk-proj-fixture-not-a-real-key"
        laidOut()
        screen("05k-codex-token")
        login.keyed.value = false
        login.existing.value = true
        login.home.value = "/srv/codex-work"
        laidOut()
        screen("05k-codex-existing")
        login.existing.value = false
        login.login.value = Msg.ChatLogin(state = "signing_in", method = "browser")
        laidOut()
        screen("05k-codex-browser-waiting")
        login.login.value = Msg.ChatLogin(state = "signing_in", method = "browser", port = 1455,
            url = "https://auth.openai.com/oauth/authorize?response_type=code&client_id=app_fixture&redirect_uri=http%3A%2F%2F127.0.0.1%3A1455%2Fauth%2Fcallback&state=st4te")
        laidOut()
        screen("05l-codex-browser-paste")
        login.address.value = "https://chatgpt.com/"
        login.note.value = "That isn't the address the browser ended on after signing in"
        laidOut()
        screen("05m-codex-browser-wrong-address")
        login.address.value = ""
        login.note.value = null
        login.login.value = Msg.ChatLogin(state = "signing_in", method = "device")
        laidOut()
        screen("05n-codex-device-waiting")
        login.login.value = Msg.ChatLogin(state = "signing_in", method = "device", url = "https://auth.openai.com/codex/device", code = "KQ7M-3XWPD")
        laidOut()
        screen("05o-codex-device-code")
        login.login.value = Msg.ChatLogin(state = "signed_in", method = "browser", who = "personal@example.com")
        laidOut()
        screen("05p-codex-signed-in")
        login.login.value = Msg.ChatLogin(state = "failed", method = "browser",
            reason = "Error logging in: OAuth callback error: access_denied")
        laidOut()
        screen("05q-codex-failed")
    }

    // (Claude's chat Sign in card, to compare with Codex's: the page's link and the code box)
    @Test fun chatLoginCard() {
        accountsFixture()
        val login = dev.baude.android.Login(Mesh.hosts.first().id, "s1", null, null, emptyList()).apply {
            stage.value = "starting"
        }
        render("05r-chat-login-card-starting") {
            androidx.compose.foundation.layout.Box(androidx.compose.ui.Modifier.padding(16.dp)) {
                dev.baude.android.LoginCard(login)
            }
        }
        login.stage.value = "page"
        login.url.value = "https://claude.ai/oauth/authorize?code=true&client_id=fixture"
        laidOut()
        activity.window.decorView.captureRoboImage("$shots/05r-chat-login-card.png")
    }

    @Test fun subscriptionsRemove() {
        accountsFixture()
        show { SettingsScreen({}, {}, page = 1) }
        laidOut()
        tap("Change this account", nth = 2) // (the ledger's rows by name: the two CLI defaults, then Home)
        tap("Remove")
        screen("05e-subscriptions-remove")
    }

    // (Settings → Subscriptions on a host without codex: Codex's section scrolled to, its Dependencies row in Add account's place)
    @Test fun subscriptionsNoCodex() {
        noCodexFixture()
        show { SettingsScreen({}, {}, page = 1) }
        laidOut()
        scrollUnder("Personal")
        laidOut()
        screen("05i-subscriptions-no-codex")
    }

    // (setup-token accounts: Personal's usage as its chats' turns last said it, with when; Spare's before its first turn)
    @Test fun subscriptionsTokenUsage() {
        tokenAccountsFixture(usage = true)
        show { SettingsScreen({}, {}, page = 1) }
        laidOut()
        screen("05t-subscriptions-token-usage")
    }

    // (the home screen's ⋮ with a setup-token account's usage row: its limits, then when its chats' turns last said them)
    @Test fun menuUsageToken() {
        (dev.baude.android.MenuUsageHosts.javaClass.getDeclaredField("hosts").apply { isAccessible = true }
            .get(dev.baude.android.MenuUsageHosts) as MutableMap<*, *>).clear()
        dev.baude.android.MenuUsageHosts.readAt.clear()
        dev.baude.android.MenuUsageHosts.listedAt.clear()
        tokenAccountsFixture(usage = true)
        show { dev.baude.android.HomeMenu({}, {}, {}, {}, {}) }
        laidOut()
        tap(dev.baude.android.Wording.ChatHeader.menu)
        laidOut()
        withMenus("05u-menu-usage-token")
    }

    @Test fun subscriptionsToken() {
        tokenAccountsFixture()
        show { SettingsScreen({}, {}, page = 1) }
        laidOut()
        tap("Change this account")
        tap("Replace Token")
        screen("05c-subscriptions-token")
    }

    // (a host without kubectl or Docker, its own commands for them (a Debian host's): what Kubernetes and Database
    // Schemas show in their place, and Settings → Dependencies, the host's list under what needs each: Ollama running,
    // gh signed out, a kubeconfig with no context)
    @Test fun missingKubectl() {
        missingFixture()
        show { dev.baude.android.KubeScreen(Mesh.hosts.first().id, {}) }
        laidOut()
        screen("40a-missing-kubectl")
    }

    @Test fun missingDocker() {
        missingFixture()
        show { dev.baude.android.DatabaseScreen(Mesh.hosts.first().id, {}) }
        laidOut()
        screen("40b-missing-docker")
    }

    // (☰ → Docker on workshop: colima's running containers (a Compose project, shop, and a redis), a row inspected as
    // YAML, the categories, and Remove asked first)
    @Test fun docker() {
        dockerFixture()
        show { dev.baude.android.DockerScreen(Mesh.hosts.first().id, {}) }
        laidOut()
        screen("41a-docker")
    }

    @Test fun dockerInspect() {
        dockerFixture()
        show { dev.baude.android.DockerScreen(Mesh.hosts.first().id, {}) }
        laidOut()
        tap("shop-api-1")
        laidOut()
        screen("41b-docker-inspect")
    }

    @Test fun dockerCategories() {
        dockerFixture()
        show { dev.baude.android.DockerScreen(Mesh.hosts.first().id, {}) }
        laidOut()
        tap(dev.baude.android.Wording.Browser.back)
        laidOut()
        screen("41c-docker-categories")
    }

    @Test fun dockerRemove() {
        dockerFixture()
        show { dev.baude.android.DockerScreen(Mesh.hosts.first().id, {}) }
        laidOut()
        tap(dev.baude.android.Wording.Common.remove)
        laidOut()
        tap(dev.baude.android.Wording.Common.remove, nth = 4)
        laidOut()
        screen("41d-docker-remove")
    }

    @Test fun dependencies() {
        missingFixture()
        show { SettingsScreen({}, {}, page = 2) }
        laidOut()
        screen("40c-dependencies")
        scrollUnder("Claude Code") // (its end: Multiplex, Emission, Signal)
        laidOut()
        screen("40c2-dependencies-end")
    }

    // (Settings → Telemetry on a host: its turns' tokens by day over a year, the models used, its machine and its
    // processes now and line profiling, as it answers telemetry_read; made-up numbers, the same every run)
    @Test fun telemetry() {
        telemetryFixture()
        show { SettingsScreen({}, {}, page = 3) }
        laidOut()
        screen("40d-telemetry")
    }

    // (the same page's models, the first opened: its tokens, a row each kind)
    @Test fun telemetryModels() {
        telemetryFixture()
        show { SettingsScreen({}, {}, page = 3) }
        laidOut()
        scrollUnder("Opus 4.7", 900f) // (to Models)
        tap(dev.baude.android.modelName("claude-opus-4-7", emptyList()).orEmpty())
        laidOut()
        screen("40d2-telemetry-models")
    }

    // (the same page's Local Models, under Machine: each model loaded there, one copy with its memory, opened to the
    // chats on it, each with its context and the cache it holds: #527)
    @Test fun telemetryLocalModels() {
        telemetryFixture()
        show { SettingsScreen({}, {}, page = 3) }
        laidOut()
        scrollToTop("Local Models", 600f)
        laidOut()
        screen("40j-telemetry-local-models")
    }

    // (the same page's foot: its machine and its processes now, line profiling and its top lines)
    @Test fun telemetryFoot() {
        telemetryFixture()
        show {
            androidx.compose.foundation.layout.Box(androidx.compose.ui.Modifier.fillMaxSize()
                .wrapContentHeight(androidx.compose.ui.Alignment.Bottom, unbounded = true).requiredHeight(1500.dp)) {
                dev.baude.android.TelemetryPage()
            }
        }
        laidOut()
        screen("40e-telemetry-foot")
    }

    // (the same page's Most Used and Slowest: what the user used most, what took longest each time)
    @Test fun telemetryCounts() {
        telemetryFixture()
        show {
            androidx.compose.foundation.layout.Box(androidx.compose.ui.Modifier.fillMaxSize()
                .wrapContentHeight(androidx.compose.ui.Alignment.Bottom, unbounded = true).requiredHeight(2400.dp)) {
                dev.baude.android.TelemetryPage()
            }
        }
        laidOut()
        screen("40h-telemetry-counts")
    }

    // (the same page's Errors, the latest opened: what was on screen, the screens before it, the code it ran)
    @Test fun telemetryErrors() {
        telemetryFixture()
        show {
            androidx.compose.foundation.layout.Box(androidx.compose.ui.Modifier.fillMaxSize()
                .wrapContentHeight(androidx.compose.ui.Alignment.Bottom, unbounded = true).requiredHeight(1380.dp)) {
                dev.baude.android.TelemetryPage()
            }
        }
        laidOut()
        tap("input: the server isn't there")
        laidOut()
        screen("40g-telemetry-errors")
    }

    // (the same page's Connections: its links' latest drops, failed tries and comebacks, how and what the phone was doing)
    @Test fun telemetryLinks() {
        telemetryFixture()
        show {
            androidx.compose.foundation.layout.Box(androidx.compose.ui.Modifier.fillMaxSize()
                .wrapContentHeight(androidx.compose.ui.Alignment.Bottom, unbounded = true).requiredHeight(2900.dp)) {
                dev.baude.android.TelemetryPage()
            }
        }
        laidOut()
        screen("40i-telemetry-links")
    }

    // (the same page's Memory: each process's memory and objects as its latest snapshot has them, Baude's
    // opened to what grew most over the last 10 minutes, then its totals; Trace Memory off)
    @Test fun telemetryMemory() {
        telemetryFixture(memory = true)
        val shift = androidx.compose.runtime.mutableStateOf(0f) // (the page moved up to its Memory)
        show {
            androidx.compose.foundation.layout.Box(androidx.compose.ui.Modifier.fillMaxSize()
                .wrapContentHeight(androidx.compose.ui.Alignment.Top, unbounded = true).requiredHeight(5000.dp)
                .graphicsLayer { translationY = -shift.value }) {
                dev.baude.android.TelemetryPage()
            }
        }
        laidOut()
        tap(dev.baude.android.Wording.MeshVersions.baude)
        laidOut()
        shift.value = topOf(dev.baude.android.Wording.Telemetry.traceMemory) - 260f
        androidx.compose.runtime.snapshots.Snapshot.sendApplyNotifications()
        laidOut()
        screen("40j-telemetry-memory")
    }

    /** Where the first thing on screen with these words is, from the top of its window, in pixels. */
    private fun topOf(text: String): Float {
        fun roots(v: android.view.View): List<androidx.compose.ui.node.RootForTest> = when (v) {
            is androidx.compose.ui.node.RootForTest -> listOf(v)
            is android.view.ViewGroup -> (0 until v.childCount).flatMap { roots(v.getChildAt(it)) }
            else -> emptyList()
        }
        fun all(n: androidx.compose.ui.semantics.SemanticsNode): List<androidx.compose.ui.semantics.SemanticsNode> =
            listOf(n) + n.children.flatMap { all(it) }
        return windows().flatMap(::roots).flatMap { all(it.semanticsOwner.unmergedRootSemanticsNode) }.first { n ->
            n.config.getOrElse(androidx.compose.ui.semantics.SemanticsProperties.Text) { emptyList() }.any { it.text == text }
        }.positionInRoot.y // (unclipped: boundsInRoot is cut to what shows)
    }

    // ---- operators: Ada (you), Sam and Mina, made up

    private val ada = "11111111-1111-8111-8111-111111111111"
    private val sam = "22222222-2222-8222-8222-222222222222"
    private val mina = "33333333-3333-8333-8333-333333333333"

    /** workshop in a mesh of three operators, you Ada (its machine's); it answers access, access_explain and usage as a
     * host with the ladder does. */
    private fun operatorsFixture(answer: (org.json.JSONObject) -> org.json.JSONObject? = { null }) {
        val pictures = mapOf("a".repeat(64) to Pictures.portrait(0xFFBFD9F2.toInt(), 0xFFF1C9A5.toInt(), 0xFF2F5D8C.toInt(), 0xFF5A3825.toInt()),
            "b".repeat(64) to Pictures.portrait(0xFFF6D3B3.toInt(), 0xFF9A6B4B.toInt(), 0xFFB5521F.toInt(), 0xFF1E1A18.toInt()),
            "c".repeat(64) to Pictures.portrait(0xFFC9EADF.toInt(), 0xFFE2B48F.toInt(), 0xFF1F7F6C.toInt(), 0xFF2B2140.toInt()))
        for ((hash, p) in pictures) dev.baude.android.Operators.putPicture(hash, p)
        val people = listOf(
            Msg.Operator(id = ada, name = "Ada", color = "#257DE0", picture = "a".repeat(64), machines = listOf("h1")),
            Msg.Operator(id = sam, name = "Sam", color = "#F47230", picture = "b".repeat(64), machines = listOf("m2")),
            Msg.Operator(id = mina, name = "Mina", color = "#00B894", picture = "c".repeat(64), machines = listOf("m3")))
        val c = FixtureConnection.up(activity, Mesh.hosts.first(), answer = answer)
        val had = c.info!!
        c.info = Msg.Info(id = had.id, name = had.name, home = had.home, init = had.init, operator = ada, mesh = Msg.MeshView(operators = people))
        for ((id, name) in listOf("m2" to "orchard", "m3" to "harbour")) Mesh.members[id] = Msg.Member(id = id, name = name) to null
        Mesh.tick.value++
    }

    private fun present(vararg who: Triple<String, String, Boolean>) = dev.baude.android.Presences.heard("h1",
        Msg.PresenceNow(people = who.mapIndexed { i, (id, sid, typing) -> Msg.Presence(operator = id, member = "m$i", client = "baude",
            session = sid, typing = typing, since = 1000 + i) }))

    private fun from(id: String, name: String) = Msg.StoredSender.from(org.json.JSONObject().put("kind", "operator").put("operator", id).put("name", name))

    /** A chat three people write in. */
    private fun shared(sid: String = "a"): Chat {
        // (no other scene's chat, nor what was left in its box)
        Mesh.opened.removeAll { it.sid == sid }
        Mesh.drafts.remove("h1/$sid")
        val chat = Mesh.openChat("h1", sid)
        chat.lines.clear()
        chat.draft.value = null
        chat.lines.addAll(listOf(
            Line("you", "Tidy the release notes for 0.9: group them by area and drop the internal ones.", uuid = "u1"),
            Line("bot", "Grouped by area, without the three internal refactors:\n\n**Sync**\n- Uploads resume after a dropped connection\n- Faster first sync on large folders\n\n**Settings**\n- A larger default size on phones"),
            Line("you", "Put the upload fix first. It's what people asked for.", uuid = "u2"),
            Line("bot", "Moved it to the top of **Sync**."),
            Line("you", "Could you link each item to its PR too?", uuid = "u3"),
            Line("bot", "Each item now links to its pull request. Two had none, so I left those as they were."),
            Line("you", "Great, write it to `CHANGELOG.md`.", uuid = "u4"),
        ))
        chat.senders["u1"] = from(ada, "Ada")
        chat.senders["u2"] = from(sam, "Sam")
        chat.senders["u3"] = from(mina, "Mina")
        chat.senders["u4"] = from(ada, "Ada")
        chat.loaded.value = true
        return chat
    }

    @Test fun operatorsChat() {
        operatorsFixture()
        shared()
        present(Triple(sam, "a", true), Triple(mina, "a", false), Triple(ada, "a", false))
        render("60a-operators-chat") { ChatShell("h1", "a", back = {}, open = { _, _ -> }, feedback = {}, first = "chat") }
    }

    private fun can(level: String, sid: String = "a") { Mesh.sessions["h1"] = Mesh.sessions["h1"].orEmpty().map {
        if (it.id == sid) Msg.Session.from(it.json().put("can", level).put("state", "idle")) else it } }

    @Test fun operatorsReadOnly() {
        operatorsFixture()
        can("read")
        shared()
        render("60b-operators-read-only") { ChatShell("h1", "a", back = {}, open = { _, _ -> }, feedback = {}, first = "chat") }
    }

    @Test fun operatorsAsk() {
        operatorsFixture()
        can("ask", "b") // (a chat of its own: what's written stays in its box)
        shared("b").draft.value = "Which PR fixed the uploads?"
        render("60c-operators-ask") { ChatShell("h1", "b", back = {}, open = { _, _ -> }, feedback = {}, first = "chat") }
    }

    @Test fun operatorsHome() {
        operatorsFixture()
        present(Triple(sam, "a", false), Triple(mina, "a", false), Triple(mina, "c", false), Triple(sam, "d", false))
        render("60d-operators-home") { HomeScreen() }
    }

    private fun state(vararg grants: Pair<String, String>) = org.json.JSONObject().put("host", "workshop").put("owner", ada)
        .put("grants", org.json.JSONArray(grants.map { (w, l) -> org.json.JSONObject().put("who", w).put("level", l) }))
        .put("operators", org.json.JSONArray(listOf(ada to "Ada", sam to "Sam", mina to "Mina").map { (id, n) -> org.json.JSONObject().put("id", id).put("name", n) }))
        .put("machines", org.json.JSONArray(listOf(org.json.JSONObject().put("id", "m9").put("name", "den"))))
        .put("level", "host_write").put("editable", true)

    /** Its answers: Sam has Baude Read; a change tried says what it'd give them. */
    private fun ladder(m: org.json.JSONObject): org.json.JSONObject? {
        val now = System.currentTimeMillis() / 1000.0
        fun change(id: String, who: String, was: String?, to: String?, ago: Double, undoes: String? = null, session: String? = null) =
            org.json.JSONObject().put("id", id).put("at", now - ago).put("by", ada).put("who", who).put("was", was ?: org.json.JSONObject.NULL)
                .put("now", to ?: org.json.JSONObject.NULL).apply { undoes?.let { put("undoes", it) }; session?.let { put("session", it).put("title", "Tidy the release notes") } }
        val chat = m.str("session")
        return when (m.optString("op")) {
            "access" -> org.json.JSONObject().put("op", "access").put("state", state("operator:$sam" to "baude_read", "operators" to "none")).apply {
                if (chat != null) put("session", chat).put("chat", org.json.JSONObject().put("only", false)
                    .put("shares", org.json.JSONArray(listOf(org.json.JSONObject().put("who", "operator:$sam").put("level", "ask")))))
                    .put("log", org.json.JSONArray(listOf(change("c4", "operator:$sam", null, "ask", 7_200.0, session = "a"))))
                else put("log", org.json.JSONArray(listOf(change("c3", "operator:$mina", "host_write", null, 1_800.0, undoes = "c2"),
                    change("c2", "operator:$mina", null, "host_write", 2_400.0), change("c1", "operator:$sam", null, "baude_read", 90_000.0))))
            }
            "access_explain" -> org.json.JSONObject().put("op", "access_explained").put("host", "workshop").put("people", org.json.JSONArray())
                .put("changes", org.json.JSONArray(listOf(org.json.JSONObject().put("who", "operator:$sam").put("name", "Sam")
                    .put("was", "baude_read").put("now", "baude_write").put("gains", org.json.JSONArray(
                        if (chat != null) listOf(dev.baude.android.Wording.Access.canShareWrite)
                        else listOf(dev.baude.android.Wording.Access.canHostRead, dev.baude.android.Wording.Access.canBaudeWrite)))
                    .put("loses", org.json.JSONArray()))))
                .put("warnings", org.json.JSONArray(listOf(dev.baude.android.Wording.Access.warnPayer(owner = "Ada"))))
            else -> null
        }
    }
    private fun org.json.JSONObject.str(k: String) = if (isNull(k)) null else optString(k)

    @Test fun access() {
        operatorsFixture(::ladder)
        show { SettingsScreen({}, {}, page = 4) }
        laidOut()
        screen("40g-access")
    }

    // (Sam's level opened: the five, each with what it means)
    @Test fun accessOpen() {
        operatorsFixture(::ladder)
        show { SettingsScreen({}, {}, page = 4) }
        laidOut()
        tap("Sam")
        layOut()
        screen("40g-access-open")
    }

    // (Sam's level picked, not applied: what it'd do under their row)
    @Test fun accessTried() {
        operatorsFixture(::ladder)
        show { SettingsScreen({}, {}, page = 4) }
        laidOut()
        tap("Sam")
        layOut()
        tap(dev.baude.android.Wording.Access.levelBaudeWrite)
        laidOut()
        screen("40g-access-tried")
    }

    @Test fun chatAccess() {
        operatorsFixture(::ladder)
        show { dev.baude.android.ChatAccess(Item("h1", Mesh.sessions.getValue("h1")[0], 0)) {} }
        laidOut()
        screen("40h-chat-share")
    }

    // (Write picked for Sam: what it lends, before it's applied)
    @Test fun chatAccessTried() {
        operatorsFixture(::ladder)
        show { dev.baude.android.ChatAccess(Item("h1", Mesh.sessions.getValue("h1")[0], 0)) {} }
        laidOut()
        tap("Sam")
        layOut()
        tap(dev.baude.android.Wording.Access.shareWrite)
        laidOut()
        screen("40h-chat-share-tried")
    }

    // (Meta's row for who may do what, as show setting:access draws it under a reply)
    @Test fun metaAccess() {
        operatorsFixture(::ladder)
        dev.baude.android.Meta.host.value = Mesh.hosts.first().id
        show { dev.baude.android.MetaBoxed(listOf(Unit)) { dev.baude.android.MetaSet.ALL.getValue("access").row(null, null) } }
        laidOut()
        screen("40i-meta-access")
    }

    @Test fun operatorPage() {
        operatorsFixture()
        show { SettingsScreen({}, {}, page = 5) }
        laidOut()
        screen("60e-operator")
        tap(dev.baude.android.Wording.BotMemory.edit)
        laidOut()
        screen("60f-operator-edit")
    }

    @Test fun usage() {
        operatorsFixture { m ->
            if (m.optString("op") != "telemetry_read") return@operatorsFixture null
            val rng = java.util.Random(11)
            val today = java.time.LocalDate.now()
            val minute = System.currentTimeMillis() / 60_000 * 60
            fun day(back: Long, n: Int) = org.json.JSONObject().put("day", today.minusDays(back).toString()).put("turns", 3).put("tokens", n * 9L).put("cache_read", n * 8L)
            fun days(scale: Int) = org.json.JSONArray((0L until 300L).filter { rng.nextDouble() < 0.7 }.map { day(it, scale / 2 + rng.nextInt(scale)) })
            val rate = (0 until 60).flatMap { i -> listOf(ada to 9_000, sam to 6_000, mina to 3_500).mapNotNull { (who, scale) ->
                val going = when (who) { ada -> i % 23 < 15; sam -> i in 12..44; else -> i > 30 }
                if (!going) null else org.json.JSONObject().put("at", minute - (59 - i) * 60).put("operator", who).put("tokens", scale / 3 + rng.nextInt(scale)) } }
            org.json.JSONObject().put("op", "telemetry_read").put("host", "h1").put("usage", org.json.JSONObject()
                .put("days", org.json.JSONArray()).put("models", org.json.JSONArray()).put("combos", org.json.JSONArray())
                .put("operators", org.json.JSONArray(listOf(ada to 420_000, sam to 510_000, mina to 160_000).map { (who, scale) ->
                    org.json.JSONObject().put("operator", who).put("days", days(scale)) }))
                .put("rate", org.json.JSONArray(rate)))
        }
        show { SettingsScreen({}, {}, page = 6) }
        laidOut()
        assert(nodes().any { n -> n.config.getOrElse(androidx.compose.ui.semantics.SemanticsProperties.Text) { emptyList() }.any { it.text == "Mina" } }) {
            "the figures aren't drawn" } // (an error while it's composed isn't the test's: only its picture would show it)
        screen("60g-usage")
    }

    private fun telemetryFixture(memory: Boolean = false) {
        FixtureConnection.up(activity, Mesh.hosts.first()) { m ->
            if (m.optString("op") != "telemetry_read") return@up null
            val now = System.currentTimeMillis() / 1000.0
            val rng = java.util.Random(7)
            val state = org.json.JSONObject().put("on", true).put("line_profiler", true).put("line_profiling", true)
                .put("machine", true)
                .apply { if (memory) put("trace_memory", false) }
                .put("profiling", org.json.JSONArray(listOf(org.json.JSONObject().put("app", "host").put("default", true)
                    .put("functions", org.json.JSONArray(listOf("daemon_core::telemetry::sample"))))))
            val out = org.json.JSONObject().put("op", "telemetry_read").put("req", m.opt("req")).put("host", Mesh.hosts.first().id)
                .put("state", state)
            when (m.optJSONArray("what")?.optString(0)) {
                "usage" -> {
                    val today = java.time.LocalDate.now()
                    // (a turn's tokens each kind apart: input, cache writes, cache reads, output, and older turns'
                    // input with their cache in it; tokens all of them)
                    fun counts(o: org.json.JSONObject, vararg n: Long) = o.apply {
                        listOf("input", "cache_write", "cache_read", "output", "input_with_cache").forEachIndexed { i, k -> put(k, n[i]) }
                        put("tokens", n.sum())
                    }
                    val days = (0 until 370).filter { rng.nextDouble() < if (it > 120) 0.35 else 0.75 }.reversed().map {
                        val o = org.json.JSONObject().put("day", today.minusDays(it.toLong()).toString()).put("turns", 1 + rng.nextInt(9))
                        val out = 500L + rng.nextInt(30_000)
                        if (it > 30) counts(o, 0, 0, 0, out, 50_000L + rng.nextInt(4_000_000))
                        else counts(o, 200L + rng.nextInt(20_000), 5_000L + rng.nextInt(80_000), 50_000L + rng.nextInt(4_000_000), out, 0)
                    }
                    fun model(name: String, effort: String?, turns: Int, vararg n: Long) = counts(org.json.JSONObject().put("model", name)
                        .put("effort", effort ?: org.json.JSONObject.NULL).put("turns", turns), *n)
                    out.put("usage", org.json.JSONObject().put("days", org.json.JSONArray(days))
                        .put("models", org.json.JSONArray(listOf(model("claude-opus-4-7", null, 600, 734_700, 3_300_000, 140_300_000, 8_600_000, 221_900_000),
                            model("claude-sonnet-4-6", null, 222, 210_000, 1_100_000, 48_000_000, 3_100_000, 81_000_000),
                            model("gpt-5.4-codex", null, 70, 120_000, 0, 9_800_000, 1_500_000, 22_000_000))))
                        .put("combos", org.json.JSONArray(listOf(model("claude-opus-4-7", "high", 451, 550_000, 2_400_000, 100_000_000, 6_400_000, 160_000_000)))))
                }
                "counted" -> out.put("counted", org.json.JSONArray(listOf(
                    listOf("phone", "screen", "Composer.region", 41, 9340.0), listOf("baude", "part", "Composer.region/send button", 212, 3.4),
                    listOf("baude", "screen", "Telemetry.dialog", 9, 410.0), listOf("phone", "part", "Settings.dialog|copy:telemetry.collect", 3, 0.02),
                    listOf("record", "menu", "RecordMenu.menu/Settings", 12, 0.9), listOf("host", "op", "input", 233, 1.2),
                    listOf("baude", "part", "Sidebar.region/New session button", 17, 6.1), listOf("host", "op", "transcript", 88, 10.4),
                    listOf("baude", "callback", "windowview.WindowView.load_history", 30, 8.7),
                    listOf("baude", "callback", "windowview.WindowView.load_history_and_scroll_to_the_message_the_user_was_reading", 4, 2.1)).map { (app, kind, name, n, sec) ->
                    org.json.JSONObject().put("app", app).put("kind", kind).put("name", name).put("count", n).put("seconds", sec) }))
                "errors" -> out.put("errors", org.json.JSONArray(listOf(
                    org.json.JSONObject().put("app", "phone").put("kind", "send").put("fingerprint", "send:input:#")
                        .put("type", "input").put("message", "the server isn't there").put("count", 3)
                        .put("first", now - 7200).put("last", now - 240).put("commit", "1cb8c6ad0f3e").put("wire", 43)
                        .put("wire_op", "input").put("screen", "Composer.region").put("file", "Header.kt").put("line", 378)
                        .put("function", "HeaderKt.sendLine").put("stack", org.json.JSONArray(listOf(
                            "Handler.java:959 Handler.dispatchMessage", "Header.kt:377 HeaderKt\$sendLine\$1.invoke",
                            "Header.kt:378 HeaderKt.sendLine")))
                        .put("crumbs", org.json.JSONArray(listOf(
                            org.json.JSONObject().put("at", now - 420).put("action", "open").put("screen", "Sidebar.region"),
                            org.json.JSONObject().put("at", now - 300).put("action", "open").put("screen", "Composer.region"),
                            org.json.JSONObject().put("at", now - 262).put("action", "click").put("screen", "Composer.region").put("part", "send button")))),
                    org.json.JSONObject().put("app", "baude").put("kind", "callback")
                        .put("fingerprint", "callback:KeyError@windowdrafts.py:done").put("type", "KeyError")
                        .put("message", "'rev'").put("count", 1).put("first", now - 5400).put("last", now - 5400)
                        .put("file", "windowdrafts.py").put("line", 331).put("function", "done").put("commit", "1cb8c6ad0f3e")
                        .put("wire", 43).put("screen", "Composer.region").put("part", "send button")
                        .put("stack", org.json.JSONArray()).put("crumbs", org.json.JSONArray()))))
                "links" -> out.put("links", org.json.JSONArray(listOf(
                    org.json.JSONObject().put("at", now - 3000).put("kind", "screen_off").put("screen", false),
                    org.json.JSONObject().put("at", now - 2400).put("kind", "down").put("host", "h1").put("name", "Studio")
                        .put("place", "lan").put("reason", "silent").put("cause", "frozen").put("up_seconds", 4210.0),
                    org.json.JSONObject().put("at", now - 2390).put("kind", "failed").put("host", "h1").put("name", "Studio")
                        .put("place", "lan").put("reason", "timeout").put("cause", "idle").put("attempts", 1)
                        .put("error", "com.jcraft.jsch.JSchException: timeout: socket is not established"),
                    org.json.JSONObject().put("at", now - 600).put("kind", "screen_on").put("screen", true),
                    org.json.JSONObject().put("at", now - 590).put("kind", "up").put("host", "h1").put("name", "Studio")
                        .put("place", "lan").put("down_seconds", 1810.0).put("attempts", 3),
                    org.json.JSONObject().put("at", now - 200).put("kind", "down").put("host", "mesh:m1").put("name", "Laptop")
                        .put("place", "relay").put("reason", "eof").put("cause", "network_changed").put("up_seconds", 390.0))
                    .map { it.put("app", "phone") }))
                "events" -> out.put("events", org.json.JSONArray(listOf("chat_opened", "chat_front", "turn_sent", "turn_ended",
                    "chat_left").mapIndexed { i, k -> org.json.JSONObject().put("at", now - 900 + i * 60).put("app", "baude")
                        .put("kind", k).put("host", Mesh.hosts.first().id).put("session", "c1a7e4f0-0000-4000-8000-000000000001")
                        .apply { if (k == "turn_ended") put("seconds", 131.4) } }))
                "memory" -> if (memory) { // (the host's process, Baude's and Record's: a snapshot each 30 seconds over the last
                    // 10 minutes, as tests/scenes_telemetry.py's)
                    val grow = mapOf("baude" to listOf(listOf("dict", 182_000, 90, 240), listOf("list", 96_000, 40, 120),
                        listOf("windowview.ChatItem", 4_100, 12, 3), listOf("gi.repository.Gtk.Label", 2_900, 8, 2),
                        listOf("function", 41_000, 120, 0), listOf("tuple", 60_000, 64, 0), listOf("cell", 22_000, 48, 1)),
                        "record" to listOf(listOf("dict", 64_000, 90, 0), listOf("recordstore.Entry", 12_500, 200, 25),
                            listOf("list", 30_000, 40, 0)),
                        "host" to listOf(listOf("dict", 40_000, 90, 0), listOf("list", 21_000, 40, 0)))
                    out.put("memory", org.json.JSONArray((0 until 20).flatMap { i ->
                        listOf(Triple("host", 101, 148L shl 20), Triple("baude", 102, 612L shl 20), Triple("record", 103, 288L shl 20)).map { (app, pid, rss) ->
                            val held = grow.getValue(app).map { (n, c, b, d) -> org.json.JSONObject().put("name", n as String)
                                .put("count", (c as Int) + i * (d as Int)).put("bytes", (c + i * d).toLong() * (b as Int))
                                .put("count_change", if (i > 0) d else org.json.JSONObject.NULL)
                                .put("bytes_change", if (i > 0) d * b else org.json.JSONObject.NULL) }
                            org.json.JSONObject().put("at", now - 600 + i * 30).put("app", app).put("pid", pid).put("took", 0.04)
                                .put("objects", grow.getValue(app).sumOf { (_, c, _, d) -> (c as Int) + i * (d as Int) })
                                .put("totals", org.json.JSONArray(listOf(
                                    org.json.JSONObject().put("name", "rss").put("bytes", rss + if (app == "baude") i * (3L shl 20) else 0L),
                                    org.json.JSONObject().put("name", "footprint").put("bytes", rss - (40L shl 20)),
                                    org.json.JSONObject().put("name", "malloc").put("bytes", rss / 3))))
                                .put("held", org.json.JSONArray(held))
                        }
                    }))
                }
                "metrics" -> out.put("metrics", org.json.JSONArray(listOf(org.json.JSONObject().put("at", now)
                    .put("load", org.json.JSONArray(listOf(2.41, 2.10, 1.98))).put("memory_total", 17_179_869_184L)
                    .put("memory_used", 11_811_160_064L)
                    .put("swap_total", 3_221_225_472L).put("swap_used", 1_288_490_188L).put("memory_pressure", "normal")
                    .put("disk_total", 494_332_366_848L).put("disk_used", 374_833_721_344L).put("disk_read", 3_355_443L)
                    .put("disk_write", 1_153_433L).put("battery", 84).put("battery_charging", false) // (#549)
                    .put("memory_stall", org.json.JSONObject.NULL).put("procs", org.json.JSONArray(listOf(
                        org.json.JSONObject().put("app", "host").put("pid", 101).put("cpu", 1.4).put("rss", 148_897_792L),
                        org.json.JSONObject().put("app", "baude").put("pid", 102).put("cpu", 6.2).put("rss", 642_777_088L),
                        org.json.JSONObject().put("app", "record").put("pid", 103).put("cpu", 0.3).put("rss", 231_735_296L),
                        org.json.JSONObject().put("app", "emission").put("pid", 104).put("cpu", 3.8).put("rss", 412_090_368L),
                        org.json.JSONObject().put("app", "emission").put("pid", 106).put("cpu", 1.1).put("rss", 389_021_696L),
                        org.json.JSONObject().put("app", "multiplex").put("pid", 105).put("cpu", 0.6).put("rss", 98_566_144L)))))))
                "local_models" -> { // (MLX's server holding Qwen3 8B, two chats on it, one at a turn; Ollama's qwen3:30b)
                    fun chat(id: String, title: String, tokens: Long, cache: Long) = org.json.JSONObject().put("session", id)
                        .put("title", title).put("tokens", tokens).put("cache", cache)
                    out.put("local_models", org.json.JSONArray(listOf(
                        org.json.JSONObject().put("provider", "mlx").put("model", "mlx-qwen3-8b").put("name", "Qwen3 8B")
                            .put("bytes", 5_800_722_432L).put("vram", org.json.JSONObject.NULL).put("chats", org.json.JSONArray(listOf(
                                chat("c1a7e4f0-0000-4000-8000-000000000001", "Fix the login bug", 25_500, 905_969_664),
                                chat("5be2d913-0000-4000-8000-000000000002", "Write the release notes", 18_200, 0)))),
                        org.json.JSONObject().put("provider", "ollama").put("model", "ollama/qwen3:30b").put("name", "qwen3:30b")
                            .put("bytes", 19_873_652_736L).put("vram", 19_873_652_736L).put("chats", org.json.JSONArray(listOf(
                                chat("9d0c2b77-0000-4000-8000-000000000003", "Summarise the crash logs", 7_900, 776_601_600))))
                    )))
                }
                "profiles" -> out.put("profiles", org.json.JSONArray(listOf(org.json.JSONObject().put("at", now - 30)
                    .put("from", now - 60).put("app", "host").put("lines", org.json.JSONArray(listOf(
                        org.json.JSONObject().put("file", "daemon-core/src/telemetry.rs").put("line", 271).put("function", "sample")
                            .put("code", "let stats = proc_stats(&pids);").put("hits", 120).put("seconds", 0.912),
                        org.json.JSONObject().put("file", "daemon-core/src/machine.rs").put("line", 131).put("function", "mac_memory")
                            .put("code", "if unsafe { host_statistics64(host, 4, vm, &mut count) } == 0 {")
                            .put("hits", 120).put("seconds", 0.402)))),
                    org.json.JSONObject().put("at", now - 30).put("from", now - 60).put("app", "record").put("lines", org.json.JSONArray(listOf(
                        org.json.JSONObject().put("file", "recordstore.py").put("line", 498).put("function", "take")
                            .put("code", "self.merged_page(mine, theirs, was)").put("hits", 41).put("seconds", 0.164)))))))
            }
            out
        }
    }

    private fun dockerFixture() {
        fun j(vararg kv: Pair<String, Any?>) = org.json.JSONObject().apply { for ((k, v) in kv) put(k, v ?: org.json.JSONObject.NULL) }
        fun a(vararg v: Any?) = org.json.JSONArray(v.toList())
        val shell = a("docker", "--context", "colima", "exec", "-it", "x", "sh")
        fun ctr(name: String, image: String, status: String, tone: String, ports: String, project: String, age: String, secs: Int,
                running: Boolean = true) = j("id" to name, "name" to name, "cells" to a(name, image, status, ports, project, age),
            "keys" to a(name, image, status, ports, project, secs), "tones" to a("", "", tone, "", "", ""), "tips" to a("", "", "", "", "", ""),
            "actions" to (if (running) a("stop", "restart", "remove") else a("start", "remove")), "logs" to true,
            "shell" to if (running) shell else a(), "running" to running)
        val rows = a(ctr("shop-api-1", "shop/api:1.4", "Up 2 hours", "ok", "0.0.0.0:8080->80/tcp", "shop", "2h05m", 7500),
            ctr("shop-db-1", "postgres:16", "Up 2 hours (healthy)", "ok", "5432/tcp", "shop", "2h06m", 7560),
            ctr("shop-worker-1", "shop/worker:1.4", "Restarting (1) 4 seconds ago", "warn", "", "shop", "2h05m", 7500),
            ctr("cache", "redis:7", "Up 3 days", "ok", "6379/tcp", "", "3d", 264000))
        fun page(t: String, k: String, w: String) = j("title" to t, "key" to k, "what" to w)
        val sections = a(j("title" to "Containers", "icon" to "baude-kube-workloads-symbolic",
                "pages" to a(page("Running", "running", "running containers"), page("All", "containers", "containers"))),
            j("title" to "Images", "icon" to "package-x-generic-symbolic", "pages" to a(page("Images", "images", "images"))),
            j("title" to "Volumes", "icon" to "baude-kube-storage-symbolic", "pages" to a(page("Volumes", "volumes", "volumes"))),
            j("title" to "Networks", "icon" to "baude-kube-network-symbolic", "pages" to a(page("Networks", "networks", "networks"))),
            j("title" to "Compose Projects", "icon" to "view-grid-symbolic", "pages" to a(page("Compose Projects", "compose", "Compose projects"))))
        val cols = a(j("title" to "Name", "kind" to "name"), j("title" to "Image"), j("title" to "Status", "kind" to "status"),
            j("title" to "Ports"), j("title" to "Project"), j("title" to "Age", "kind" to "age"))
        val yaml = "- Id: 3f9c2a1b7d4e8f60\n  Name: /shop-api-1\n  State:\n    Status: running\n    Running: true\n" +
            "  Config:\n    Image: shop/api:1.4\n    Env:\n      - \"PORT=80\"\n    Labels:\n      com.docker.compose.project: shop\n"
        FixtureConnection.up(activity, Mesh.hosts.first()) { m ->
            if (m.optString("op") != "docker") null
            else org.json.JSONObject().put("op", "docker").put("req", m.opt("req")).put("what", m.optString("what")).apply {
                when (m.optString("what")) {
                    "contexts" -> put("contexts", a(j("name" to "colima", "current" to true), j("name" to "default", "current" to false)))
                        .put("sections", sections)
                    "list" -> put("columns", cols).put("rows", rows)
                    "inspect" -> put("text", yaml).put("file", "inspect.yaml")
                }
            }
        }
        Mesh.app.getSharedPreferences("settings", android.content.Context.MODE_PRIVATE).edit().putString("docker_inspect", "yaml").apply()
    }

    private fun missingFixture() {
        fun dep(key: String, name: String, present: Boolean, fix: String?, group: String? = null,
                ready: String = dev.baude.android.Wording.Deps.installed) = org.json.JSONObject().put("dep", key).put("name", name)
            .put("where", "host").put("present", present).put("fix", fix ?: org.json.JSONObject.NULL).put("group", group ?: org.json.JSONObject.NULL)
            .put("ready", if (present) ready else org.json.JSONObject.NULL)
        val kubectl = dep("kubectl", "kubectl", false, "sudo snap install kubectl --classic")
        val docker = dep("docker", "Docker", false, "sudo apt install docker.io")
        FixtureConnection.up(activity, Mesh.hosts.first()) { m ->
            val r = org.json.JSONObject().put("op", m.optString("op")).put("req", m.opt("req"))
            when (m.optString("op")) {
                "kube" -> r.put("what", m.optString("what")).put("missing", kubectl)
                "databases" -> r.put("what", m.optString("what")).put("missing", docker)
                "deps" -> r.put("deps", org.json.JSONArray(listOf(
                    dep("claude", "Claude Code", true, "curl -fsSL https://claude.ai/install.sh | bash", "deps.providers"),
                    dep("codex", "Codex CLI", false, "npm install -g @openai/codex", "deps.providers"),
                    dep("ollama", "Ollama", true, "curl -fsSL https://ollama.com/install.sh | sh", "deps.providers",
                        dev.baude.android.Wording.Deps.runningModels(n = 2)),
                    dep("git", "Git", true, "sudo apt install git", "deps.git_github"),
                    dep("gh", "GitHub CLI", true, "sudo apt install gh", "deps.git_github"),
                    dep("gh_auth", "GitHub Account", false, "gh auth login", "deps.git_github").put("check", true),
                    dep("kubectl", "kubectl", true, "sudo snap install kubectl --classic", "window.kubernetes"),
                    dep("kubeconfig", "kubeconfig", false, null, "window.kubernetes").put("check", true)
                        .put("link", "https://kubernetes.io/docs/concepts/configuration/organize-cluster-access-kubeconfig/"),
                    docker.put("group", "window.database_schemas"),
                    dep("xvfb", "Xvfb", true, "sudo apt install xvfb", "deps.multiplex"),
                    dep("webkit", "WebKitGTK", true, "sudo apt install libwebkit2gtk-4.1-0", "mesh_versions.emission").put("where", "app"),
                    dep("node", "Node.js", true, "sudo apt install nodejs npm", "side_panel.signal").put("where", "app"))))
                "deciders" -> r.put("what", "list").put("deciders", org.json.JSONArray(listOf( // (one answering, one not)
                    org.json.JSONObject().put("value", "triage").put("id", "triage").put("name", "Triage")
                        .put("url", "http://127.0.0.1:8000").put("reachable", true).put("model", "strands-decider-E2B-gemma4-v2-2611"),
                    org.json.JSONObject().put("value", "review").put("id", "review").put("name", "Review")
                        .put("url", "http://127.0.0.1:8009").put("reachable", false).put("error", "isn't running at http://127.0.0.1:8009"))))
                else -> null
            }
        }
    }

    /** workshop's accounts; reading: each usage read left unanswered, the host's last reading of each in every answer. */
    private fun accountsFixture(reading: Boolean = false, listing: Boolean = true, disabled: Boolean = false,
                                resume: Boolean = false, edges: Boolean = false) {
        FixtureConnection.up(activity, Mesh.hosts.first()) { m ->
            if (m.optString("op") != "accounts" || (reading && m.optString("what") == "usage") ||
                (!listing && m.optString("what") == "list")) null
            else org.json.JSONObject().put("op", "accounts").put("req", m.opt("req")).put("what", m.optString("what"))
                .put("accounts", org.json.JSONArray(listOf(HOME_ACCOUNT, WORK,
                    org.json.JSONObject().put("id", "p1").put("provider", "codex").put("name", "Personal").put("kind", "profile"))))
                .put("defaults", org.json.JSONObject().put("claude", "w1").put("codex", "")).put("claude_cli", true).put("codex_usage", true)
                .apply {
                    if (disabled) put("disabled", org.json.JSONArray(listOf("w1"))).put("auto_disable", org.json.JSONArray(listOf("h2")))
                    if (resume) put("auto_resume", org.json.JSONArray(listOf("h2")))
                    fun limit(key: String, percent: Int, h: Int) = org.json.JSONObject().put("name", key.replace('_', ' '))
                        .put("key", key).put("percent", percent).put("resets", System.currentTimeMillis() / 1000 + h * 3600 + 720)
                    fun limits(id: String): org.json.JSONArray {
                        if (edges) when (id) { // (a Claude model's own limits, a weekly-only plan, extra usage)
                            "w1" -> return org.json.JSONArray(listOf(limit("five_hour", 40, 2), limit("seven_day", 55, 50),
                                limit("seven_day_opus", 70, 50), limit("seven_day_sonnet", 20, 50)))
                            "h2" -> return org.json.JSONArray(listOf(limit("seven_day", 35, 80)))
                            "p1" -> return org.json.JSONArray(listOf(limit("five_hour", 100, 1), limit("seven_day", 80, 30),
                                limit("seven_day_overage", 15, 30)))
                        }
                        val (five, seven) = mapOf("w1" to (25 to 40), "h2" to (72 to 18), "codex" to (37 to 61),
                            "p1" to (8 to 3))[id] ?: (5 to 12)
                        return org.json.JSONArray(listOf(
                            org.json.JSONObject().put("name", "Five hour").put("key", "five_hour").put("percent", five)
                                .put("resets", System.currentTimeMillis() / 1000 + 3 * 3600 + 720),
                            org.json.JSONObject().put("name", "Seven day").put("key", "seven_day").put("percent", seven)
                                .put("resets", System.currentTimeMillis() / 1000 + 3 * 86400 + 5 * 3600)))
                    }
                    if (m.optString("what") == "usage") put("usage", limits(m.optString("id")
                        .ifEmpty { if (m.optString("provider") == "codex") "codex" else "" }))
                    if (reading) put("last_usage", org.json.JSONObject().apply {
                        for (id in listOf("", "w1", "h2")) put(id, org.json.JSONObject().put("usage", limits(id))
                            .put("read", System.currentTimeMillis() / 1000 - 600))
                    })
                }
        }
    }

    /** Antigravity's CLI default and two accounts beside Claude's Work: the CLI default's usage as the list tracked it,
     * Studio's as its read says it, Lab's with nothing reported yet. */
    private fun antigravityFixture() {
        fun tracked(used: Int, size: Int, cost: Double?) = org.json.JSONObject().put("context_used", used)
            .put("context_size", size).put("cost_usd", cost ?: org.json.JSONObject.NULL).put("sessions", 2)
            .put("seen", System.currentTimeMillis() / 1000 - 300)
        FixtureConnection.up(activity, Mesh.hosts.first()) { m ->
            if (m.optString("op") != "accounts") null
            else org.json.JSONObject().put("op", "accounts").put("req", m.opt("req")).put("what", m.optString("what"))
                .put("accounts", org.json.JSONArray(listOf(WORK,
                    org.json.JSONObject().put("id", "g1").put("provider", "antigravity").put("name", "Studio").put("kind", "profile"),
                    org.json.JSONObject().put("id", "g2").put("provider", "antigravity").put("name", "Lab").put("kind", "profile"))))
                .put("defaults", org.json.JSONObject().put("claude", "w1").put("codex", "").put("antigravity", "g1"))
                .put("claude_cli", true).put("antigravity_cli", true).put("codex_usage", true)
                .put("antigravity_usage", org.json.JSONObject().put("antigravity", tracked(18_204, 1_048_576, 0.0312))
                    .put("g1", tracked(40_000, 200_000, 0.4)))
                .apply {
                    if (m.optString("what") != "usage") return@apply
                    when (m.optString("provider").takeIf { m.optString("id").isEmpty() } ?: m.optString("id")) {
                        "antigravity" -> put("tracked", tracked(18_204, 1_048_576, 0.0312))
                        "g1" -> put("tracked", tracked(43_820, 200_000, 0.4127))
                        "g2" -> put("tracked", org.json.JSONObject.NULL)
                        else -> put("usage", org.json.JSONArray(listOf(
                            org.json.JSONObject().put("name", "Five hour").put("key", "five_hour").put("percent", 25)
                                .put("resets", System.currentTimeMillis() / 1000 + 3 * 3600))))
                    }
                }
        }
    }

    private fun noCodexFixture() {
        FixtureConnection.up(activity, Mesh.hosts.first()) { m ->
            if (m.optString("op") != "accounts") null
            else org.json.JSONObject().put("op", "accounts").put("req", m.opt("req")).put("what", m.optString("what"))
                .put("accounts", org.json.JSONArray(listOf(HOME_ACCOUNT, WORK,
                    org.json.JSONObject().put("id", "p1").put("provider", "codex").put("name", "Personal").put("kind", "profile"))))
                .put("defaults", org.json.JSONObject().put("claude", "w1").put("codex", "")).put("claude_cli", true)
                .put("missing", org.json.JSONObject().put("codex", org.json.JSONObject().put("dep", "codex").put("name", "Codex CLI")
                    .put("where", "host").put("present", false).put("fix", "npm install -g @openai/codex").put("group", "deps.providers")
                    .put("link", "https://github.com/openai/codex").put("check", false).put("ready", org.json.JSONObject.NULL)))
        }
    }

    /** usage: a second token account (Spare) too, and each one's usage answered as its host says a setup token's: Personal's
     * as its chats' turns last said it, 4 minutes ago; Spare's, with no turn yet, nothing. */
    private fun tokenAccountsFixture(usage: Boolean = false) {
        FixtureConnection.up(activity, Mesh.hosts.first()) { m ->
            if (m.optString("op") != "accounts") null
            else org.json.JSONObject().put("op", "accounts").put("req", m.opt("req")).put("what", m.optString("what"))
                .put("accounts", org.json.JSONArray(listOf(
                    org.json.JSONObject().put("id", "t1").put("provider", "claude").put("name", "Personal").put("kind", "token")) +
                    (if (usage) listOf(org.json.JSONObject().put("id", "t2").put("provider", "claude").put("name", "Spare")
                        .put("kind", "token")) else emptyList())))
                .put("defaults", org.json.JSONObject().put("claude", "t1").put("codex", "")).put("claude_cli", false)
                .apply {
                    val now = System.currentTimeMillis() / 1000
                    if (usage && m.optString("what") == "usage" && m.optString("id") == "t1") put("usage", org.json.JSONArray(listOf(
                        org.json.JSONObject().put("name", "Five hour").put("key", "five_hour").put("percent", 42).put("resets", now + 3 * 3600),
                        org.json.JSONObject().put("name", "Seven day").put("key", "seven_day").put("percent", 17).put("resets", now + 4 * 86400))))
                        .put("as_of", now - 240)
                    else if (usage && m.optString("what") == "usage") put("usage", org.json.JSONObject.NULL).put("after_turn", true)
                }
        }
    }

    @Test fun mesh() {
        versionsFixture()
        render("06-mesh") { MeshScreen(back = {}) }
    }

    @Test fun meshRename() {
        versionsFixture()
        show { MeshScreen(back = {}) }
        tap("Menu")
        tap("Rename")
        screen("06-mesh-rename")
    }

    @Test fun meshRemove() {
        versionsFixture()
        show { MeshScreen(back = {}) }
        tap("Menu")
        tap("Remove")
        screen("06-mesh-remove")
    }

    @Test fun spawnAgentHosts() {
        versionsFixture()
        spawnForm()
        tap("workshop")
        laidOut()
        withMenus("19-spawn-agent-hosts")
    }

    @Test fun newSessionOpens() = newChat("92-new-session") { tap("New session") }

    @Test fun folderPlusOpens() = newChat("93-folder-plus") { tap("New session in ~/garden, on workshop") }

    /** A new chat's first message sent: it's the host's from then on (no longer a draft), and listed at home. */
    @Test fun newChatFirstMessage() {
        newChat("96-new-chat-written") { tap("New session in ~/garden, on workshop") }
        val chat = Mesh.openChat("h1", "n")
        chat.draft.value = "Tidy the changelog for 2.4"
        settle()
        tap("Send")
        val s = Mesh.sessions["h1"].orEmpty()
        Mesh.sessions["h1"] = s.map { if (it.id == "n") Msg.Session.from(it.json().put("draft", false)
            .put("title", "Tidy the changelog for 2.4").put("said", System.currentTimeMillis() / 1000.0)) else it }
        settle()
        activity.window.decorView.captureRoboImage("$shots/97-new-chat-sent.png")
        chat.draft.value = "/new" // (a new chat on workshop, in this one's folder)
        settle()
        tap("Send")
        laidOut()
        activity.window.decorView.captureRoboImage("$shots/99-slash-new.png")
        Mesh.closeAll()
        render("98-new-chat-listed") { HomeScreen() }
    }

    /** Home, its new chat asked for (how: a tap), the host starting it as a draft ("n", in the folder asked for), and
     * the chat that's opened at once. */
    private fun newChat(name: String, how: () -> Unit) {
        val now = System.currentTimeMillis() / 1000.0
        val folders = mapOf("/home/dev" to listOf("garden", "notes", ".config"), "/home/dev/garden" to listOf("docs", "src", "tests"))
        var made = 0
        FixtureConnection.up(activity, Mesh.hosts[0]) { m ->
            if (m.optString("op") == "list_dir") return@up folders[m.optString("path").trimEnd('/')]?.let { names ->
                org.json.JSONObject().put("op", "dir").put("path", m.optString("path")).put("entries",
                    org.json.JSONArray(names.map { org.json.JSONObject().put("name", it).put("dir", true) } +
                        org.json.JSONObject().put("name", "README.md").put("dir", false)))
            } ?: org.json.JSONObject().put("op", "dir").put("path", m.optString("path")).put("error", "No such folder")
            if (m.optString("op") != "start") return@up null
            val id = if (made++ == 0) "n" else "n$made"
            println("start ${m.optString("cwd")}: $id, model ${m.opt("model")}, effort ${m.opt("effort")}, spawned_by " +
                "${m.opt("spawned_by")}") // (where and how it was asked to start: the run's output says)
            val s = Msg.Session(id = id, cwd = m.optString("cwd"), created = now, updated = now, state = "idle",
                mode = "auto", draft = true, group = m.optString("group"), model = m.optString("model").ifBlank { null },
                effort = m.optString("effort").ifBlank { null }, spawnedBy = m.optString("spawned_by").ifBlank { null })
            Mesh.sessions["h1"] = Mesh.sessions["h1"].orEmpty() + s
            org.json.JSONObject().put("op", "started").put("session", org.json.JSONObject().put("id", id)
                .put("cwd", m.optString("cwd")).put("draft", true))
        }
        val opened = androidx.compose.runtime.mutableStateOf<Pair<String, String>?>(null)
        show {
            val at = opened.value
            if (at == null) Home(open = { h, s -> opened.value = h to s }, feedback = {})
            else androidx.compose.runtime.key(at) {
                ChatShell(at.first, at.second, back = {}, open = { h, s -> opened.value = h to s }, feedback = {}) }
        }
        how()
        settle()
        laidOut()
        activity.window.decorView.captureRoboImage("$shots/$name.png")
    }

    @Test fun phone() {
        phoneFixture()
        render("40-phone") { PhoneScreen({}, open = {}) }
    }

    @Test fun homePhone() {
        phoneFixture()
        HomePrefs.pick("phone")
        render("41-home-phone") { HomeScreen() }
    }

    @Test fun makeBot() { // (a chat on workshop, its row's Promote: the Bot's name, its chat's title to keep or type over)
        show { BotSettings(Item("h1", Mesh.sessions.getValue("h1")[1], 0)) {} }
        screen("42-make-bot")
    }

    // (people's and Bots' pictures, each set into the page under Avatar's shade)
    @Test fun picturesHome() {
        phoneFixture()
        botPictures()
        HomePrefs.load(activity) // (its saved host read first, so it doesn't take back the one picked)
        HomePrefs.pick("phone")
        render("43-pictures-home") { HomeScreen() }
    }

    @Test fun picturesPhone() {
        phoneFixture()
        botPictures()
        render("44-pictures-phone") { PhoneScreen({}, open = {}) }
    }

    // (This phone's Name and Key Material, Add Host, and a host's key to trust)
    // ---- the Inbox (Inbox.page.json, InboxAsk.page.json): five asks of workshop's tasks, from Juniper's and Fern's

    @Test fun inboxRow() = render("inbox-1-row") { inboxFixture(); HomeScreen() }

    @Test @Config(qualifiers = "+h3300dp") fun inboxList() {
        inboxFixture()
        show { dev.baude.android.InboxScreen({}, { _, _ -> }, { _, _ -> }) }
        laidOut()
        screen("inbox-2-list")
    }

    // (the Inbox's Pictures: every picture in its asks, two to a row, under a heading for each day, BaudeInternal#491)
    @Test @Config(qualifiers = "+h1600dp") fun inboxPictures() {
        inboxFixture()
        dev.baude.android.HomePrefs.inboxPictures.value = true
        show { dev.baude.android.InboxScreen({}, { _, _ -> }, { _, _ -> }) }
        laidOut()
        screen("inbox-pictures")
        dev.baude.android.HomePrefs.inboxPictures.value = false
    }

    @Test fun inboxWaiting() {
        inboxFixture()
        dev.baude.android.Inbox.clear()
        val now = System.currentTimeMillis() / 1000.0
        Mesh.sessions["h1"] = listOf(
            Msg.Session(id = "p", title = "Write the release notes for 2.4", state = "waiting", said = now,
                asks = listOf(Msg.Ask(requestId = "perm-inbox", tool = "Bash",
                    input = org.json.JSONObject().put("description", "Merge PR into main")
                        .put("command", "git merge --ff-only")))),
            Msg.Session(id = "c", title = "List the files in the build folder", state = "idle", cut = now - 60,
                said = now - 60))
        show { dev.baude.android.InboxScreen({}, { _, _ -> }, { _, _ -> }) }
        laidOut()
        screen("inbox-waiting")
    }

    // (Running: a working chat with what it's doing under its row, its latest tool calls, the older dimmed: #492)
    @Test fun inboxRunningDoing() {
        inboxFixture()
        dev.baude.android.Inbox.clear()
        val now = System.currentTimeMillis() / 1000.0
        Mesh.sessions["h1"] = listOf(
            Msg.Session(id = "r", title = "Speed up the tokenizer's hot loop", state = "working", said = now,
                doing = listOf(org.json.JSONObject().put("text", "Ran cargo bench --bench tokenize").put("at", now - 20),
                    org.json.JSONObject().put("text", "Edit fast.rs").put("at", now)),
                peeks = org.json.JSONArray().put("browser").put("terminal")))
        val shot = java.io.ByteArrayOutputStream().also { out -> // (its browser's page, as peek gives it: a JPEG)
            android.graphics.Bitmap.createBitmap(240, 150, android.graphics.Bitmap.Config.ARGB_8888).apply {
                eraseColor(0xFF2F5D3A.toInt())
                android.graphics.Canvas(this).drawRect(20f, 40f, 140f, 110f, android.graphics.Paint().apply { color = 0xFFF5EFE0.toInt() })
            }.compress(android.graphics.Bitmap.CompressFormat.JPEG, 90, out)
        }.toByteArray()
        dev.baude.android.Inbox.peeked["h1/r"] = org.json.JSONObject()
            .put("op", "peek").put("session", "r")
            .put("browser", org.json.JSONObject().put("jpeg", android.util.Base64.encodeToString(shot, android.util.Base64.NO_WRAP)).put("w", 240).put("h", 150))
            .put("terminal", org.json.JSONArray().put("$ cargo bench --bench tokenize").put("tokenize  time: [2.12 s 2.14 s]").put("change: -29.1%"))
        show { dev.baude.android.InboxScreen({}, { _, _ -> }, { _, _ -> }) }
        laidOut()
        screen("inbox-running-doing")
    }

    // ---- a theme package's skin over its scene (the sample, Lanterns, given postcards, foil and Home's cards; the
    // scene itself, GL, isn't drawn here: a night-blue ground stands in for it)
    private fun overScene(content: @Composable () -> Unit) {
        val ctx = androidx.test.core.app.ApplicationProvider.getApplicationContext<android.content.Context>()
        val pkg = dev.baude.android.scene.ThemePackage.install(ctx, javaClass.getResourceAsStream("/themes/Lanterns.baudetheme")!!).getOrThrow()
        dev.baude.android.ThemeScene.active.value = pkg
        dev.baude.android.Settings.theme.value = pkg.name // (picked: BaudeTheme's load keeps it)
        val skin = dev.baude.android.Skin(pkg, org.json.JSONObject(
            """{"surfaces": {"toolCard": "postcard", "inbox": "foil", "bot": "postcard"}, "cards": {"leaf": ["note", "tag", "kraft"]}}"""))
        show {
            androidx.compose.foundation.layout.Box(androidx.compose.ui.Modifier.fillMaxSize()
                .then(androidx.compose.ui.Modifier.background(androidx.compose.ui.graphics.Color(0xFF13234F)))) {
                androidx.compose.runtime.CompositionLocalProvider(dev.baude.android.LocalSkin provides skin) { content() }
            }
        }
    }

    @Test @Config(qualifiers = "+h1300dp") fun inboxOverScene() {
        inboxFixture()
        overScene { dev.baude.android.InboxScreen({}, { _, _ -> }, { _, _ -> }) }
        laidOut()
        screen("inbox-over-scene")
        dev.baude.android.ThemeScene.active.value = null; dev.baude.android.Settings.theme.value = null
    }

    // (an ask opened from the Inbox over the scene: on the skin's frosted pane, its bar see-through, as a chat's pages)
    @Test @Config(qualifiers = "+h1300dp") fun askOverScene() {
        inboxFixture()
        overScene { dev.baude.android.AskScreen("h1", "deploy", {}) }
        laidOut()
        screen("ask-over-scene")
        dev.baude.android.ThemeScene.active.value = null; dev.baude.android.Settings.theme.value = null
    }

    // (an ask with a table on its postcard, in the Inbox over the scene: the table on the paper's field fill, #555)
    @Test @Config(qualifiers = "+h1300dp") fun tableOverScene() {
        inboxFixture()
        dev.baude.android.Inbox.asks["h1"] = dev.baude.android.Inbox.asks.getValue("h1").filter { it.id == "review" }
        overScene { dev.baude.android.InboxScreen({}, { _, _ -> }, { _, _ -> }) }
        laidOut()
        tap(dev.baude.android.Wording.Git.showMore)
        laidOut()
        screen("table-over-scene")
        dev.baude.android.ThemeScene.active.value = null; dev.baude.android.Settings.theme.value = null
    }

    @Test @Config(qualifiers = "+h1600dp") fun homeOverScene() {
        fixtures()
        val now = System.currentTimeMillis() / 1000.0
        val h = Mesh.sessions.keys.first()
        val list = Mesh.sessions.getValue(h)
        val parent = list.first { it.bot == null }
        Mesh.sessions[h] = list + listOf(
            Msg.Session(id = "kid1", title = "Check the session cookie", cwd = parent.cwd, spawnedBy = parent.id, updated = now - 50, said = now - 50),
            Msg.Session(id = "kid2", title = "Write a redirect test", cwd = parent.cwd, spawnedBy = parent.id, updated = now - 40, said = now - 40))
        overScene { HomeScreen() }
        laidOut()
        screen("home-over-scene")
        dev.baude.android.ThemeScene.active.value = null; dev.baude.android.Settings.theme.value = null
    }

    // (BaudeInternal#648: a sub-Bot (Release QA, a Bot Juniper made) under its Bot: its picture small before its name)
    @Test fun homeSubBot() {
        fixtures()
        val now = System.currentTimeMillis() / 1000.0
        Mesh.sessions["h1"] = listOf(
            Msg.Session(id = "j", title = "Juniper", cwd = "/home/dev/garden", updated = now - 30, said = now - 30, created = now - 6000,
                state = "idle", model = "opus", mode = "default", bot = Msg.BotListing(name = "Juniper")),
            Msg.Session(id = "q", title = "Release QA", cwd = "/home/dev/garden", updated = now - 40, said = now - 40, created = now - 3000,
                state = "idle", model = "opus", mode = "default", spawnedBy = "j", bot = Msg.BotListing(name = "Release QA")),
            Msg.Session(id = "j1", title = "Summarise yesterday's logs", cwd = "/home/dev/garden", spawnedBy = "j", updated = now - 50,
                said = now - 50, created = now - 110, state = "idle"))
        Mesh.pictures["h1/j/null"] = Pictures.portrait(0xFFFFFFFF.toInt(), 0xFFC68B59.toInt(), 0xFF8DE6B1.toInt(), 0xFF5A3A22.toInt())
        Mesh.pictures["h1/q/null"] = Pictures.identicon(7, 0xFF4B7BEC.toInt())
        render("01-home-sub-bot") { HomeScreen() }
    }

    // (BaudeInternal#455: Home's Bot cards under Christmas's skin (its cards and papers; the textures and scene left
    // out), each Bot on its own paper, trim and ornament)
    @Test @Config(qualifiers = "+h2100dp") fun christmasBots() {
        fixtures()
        val now = System.currentTimeMillis() / 1000.0
        fun bot(id: String, name: String, ago: Double) = Msg.Session(id = id, title = name, cwd = "/home/dev/garden", updated = now - ago,
            said = now - ago, created = now - ago - 6000, state = "idle", model = "opus", mode = "default", bot = Msg.BotListing(name = name))
        fun kid(id: String, title: String, by: String, ago: Double) = Msg.Session(id = id, title = title, cwd = "/home/dev/garden",
            spawnedBy = by, updated = now - ago, said = now - ago, created = now - ago - 60, state = "idle")
        val bots = listOf(bot("j", "Juniper", 30.0), bot("q", "Release QA", 60.0), bot("f", "Fern", 90.0), bot("h", "Helper", 120.0), bot("m", "Moss", 150.0))
        Mesh.sessions["h1"] = bots + listOf(kid("j1", "Summarise yesterday's logs", "j", 40.0), kid("j2", "Tidy the changelog", "j", 50.0),
            kid("q1", "Check 2.5's install on the Pi", "q", 70.0), kid("q2", "Re-run the smoke tests", "q", 80.0),
            kid("f1", "Fix the flaky upload", "f", 100.0), kid("h1k", "Look into the flaky test", "h", 130.0), kid("h2k", "Write the changelog", "h", 140.0))
        Mesh.pictures["h1/j/null"] = Pictures.portrait(0xFFFFFFFF.toInt(), 0xFFC68B59.toInt(), 0xFF8DE6B1.toInt(), 0xFF5A3A22.toInt())
        Mesh.pictures["h1/q/null"] = Pictures.identicon(7, 0xFF4B7BEC.toInt())
        Mesh.pictures["h1/f/null"] = Pictures.portrait(0xFF1D1D20.toInt(), 0xFFE0B48A.toInt(), 0xFFD9472B.toInt(), 0xFF141414.toInt())
        Mesh.pictures["h1/h/null"] = Pictures.identicon(11, 0xFF8A3FD1.toInt())
        Mesh.pictures["h1/m/null"] = Pictures.identicon(3, 0xFF1F9D63.toInt())
        val ctx = androidx.test.core.app.ApplicationProvider.getApplicationContext<android.content.Context>()
        val pkg = dev.baude.android.scene.ThemePackage.install(ctx, javaClass.getResourceAsStream("/themes/Lanterns.baudetheme")!!).getOrThrow()
        dev.baude.android.ThemeScene.active.value = pkg
        dev.baude.android.Settings.theme.value = pkg.name
        val skin = dev.baude.android.Skin(pkg, org.json.JSONObject("""{"ink": "#f6f1e6", "gold": "#ffd36b",
            "postcard": {"paper": "#f6eedb", "ink": "#2a1d14", "dim": "#7a6a58", "stamp": "#c8261d", "stampInk": "#ffe9b0", "radius": 4},
            "kraft": {"paper": "#c4a074", "ink": "#3a2614", "dim": "#6b5034", "twine": "#e3c99a", "radius": 3},
            "surfaces": {"bot": "postcard", "folder": "kraft", "inbox": "foil", "toolCard": "postcard"},
            "cards": {"bot": "greeting", "group": "postcard", "big": "letter", "leaf": ["note", "tag", "kraft", "ticket", "airmail", "evergreen"]}}"""))
        show {
            androidx.compose.foundation.layout.Box(androidx.compose.ui.Modifier.fillMaxSize()
                .then(androidx.compose.ui.Modifier.background(androidx.compose.ui.graphics.Color(0xFF13234F)))) {
                androidx.compose.runtime.CompositionLocalProvider(dev.baude.android.LocalSkin provides skin) { HomeScreen() }
            }
        }
        laidOut()
        screen("455-phone")
        dev.baude.android.ThemeScene.active.value = null; dev.baude.android.Settings.theme.value = null
    }

    // (BaudeInternal#399: Dismissed folded till it's opened, then a heading for each day)
    private fun dismissedFixture() {
        inboxFixture()
        val now = System.currentTimeMillis() / 1000.0
        val gone = dev.baude.android.Inbox.asks.getValue("h1").take(3).zip(listOf(5_000.0, 100_000.0, 260_000.0)).mapIndexed { i, (a, ago) ->
            Msg.InboxAsk.from(a.json().put("id", "gone$i").put("status", "answered").put("at", now - ago)
                .put("answer", org.json.JSONObject().put("button", if (i == 0) -2 else 0).put("label", "Approve").put("values", org.json.JSONObject())
                    .put("dismissed", i == 0).put("at", now - ago + 60)))
        }
        dev.baude.android.Inbox.asks["h1"] = dev.baude.android.Inbox.asks.getValue("h1").take(1) + gone
    }

    @Test @Config(qualifiers = "+h1300dp") fun inboxDismissedFolded() {
        dev.baude.android.HomePrefs.inboxOpen.value = false
        dismissedFixture()
        show { dev.baude.android.InboxScreen({}, { _, _ -> }, { _, _ -> }) }
        laidOut()
        screen("inbox-6-dismissed-folded")
    }

    @Test @Config(qualifiers = "+h1300dp") fun inboxDismissedOpen() {
        dev.baude.android.HomePrefs.inboxOpen.value = false
        dismissedFixture()
        show { dev.baude.android.InboxScreen({}, { _, _ -> }, { _, _ -> }) }
        laidOut()
        tap(dev.baude.android.Wording.Inbox.dismissed)
        laidOut()
        screen("inbox-7-dismissed")
        dev.baude.android.HomePrefs.inboxOpen.value = false
    }

    @Test @Config(qualifiers = "+h1300dp") fun inboxMarkdownBubble() {
        dev.baude.android.HomePrefs.inboxOpen.value = false
        dismissedFixture()
        val asks = dev.baude.android.Inbox.asks.getValue("h1").toMutableList()
        val done = asks[1]
        asks[1] = Msg.InboxAsk.from(done.json().put("answer", done.answer!!.json()
            .put("text", "**Reviewed** the changes:\n- Added a chart\n- Fixed the empty week")))
        dev.baude.android.Inbox.asks["h1"] = asks
        show { dev.baude.android.InboxScreen({}, { _, _ -> }, { _, _ -> }) }
        laidOut()
        tap(dev.baude.android.Wording.Inbox.dismissed)
        laidOut()
        screen("inbox-markdown-bubble")
        dev.baude.android.HomePrefs.inboxOpen.value = false
    }

    @Test @Config(qualifiers = "+h1300dp") fun inboxAsk() {
        inboxFixture()
        show { dev.baude.android.AskScreen("h1", "deploy", {}) }
        laidOut()
        screen("inbox-3-ask")
    }

    // (an ask's thread (#478): what you asked under it, as a bubble, and the asking Bot's reply (reply_ask) as a normal
    // thread's message: its name over its text, no bubble; the ask waiting on your press again)
    @Test @Config(qualifiers = "+h1600dp") fun inboxAskThreadReply() {
        inboxFixture()
        val asks = dev.baude.android.Inbox.asks.getValue("h1").toMutableList()
        val i = asks.indexOfFirst { it.id == "deploy" }
        val at = (asks[i].versions!!.last().at?.toDouble() ?: 0.0) + 60
        asks[i] = Msg.InboxAsk.from(asks[i].json().put("comments", org.json.JSONArray()
            .put(org.json.JSONObject().put("id", "q").put("text", "Does 2.5 include the /cart change, or is that still on staging only?")
                .put("at", at).put("pending", false))
            .put(org.json.JSONObject().put("id", "r").put("by", "Juniper").put("at", at + 30).put("pending", false)
                .put("text", "Yes: `/cart`'s free delivery over £30 is in 2.5. Staging has had it since 08:10 with no errors."))))
        dev.baude.android.Inbox.asks["h1"] = asks
        show { dev.baude.android.AskScreen("h1", "deploy", {}) }
        laidOut()
        screen("inbox-ask-thread-reply")
    }

    // (BaudeInternal#754: a reply whose answer was lost (its host had it, then the link went), shown under the ask as not
    // confirmed; the link back, sent again by its id, and taken once)
    @Test @Config(qualifiers = "+h1300dp") fun inboxReplyLost() {
        inboxFixture()
        val said = replies { null }
        var closed = 0
        show { dev.baude.android.AskScreen("h1", "deploy", { closed++ }) }
        reply("Buy oat milk")
        screen("inbox-reply-lost")
        println("lost: sent ${said.size}, box '${dev.baude.android.Inbox.draft("h1", "deploy").value}', on screen ${shows("Buy oat milk")}, closed $closed")
        assertEquals(1 to true, said.size to shows("Buy oat milk"))
        linkBack()
        println("back: sent ${said.map { it.optString("id") }}, on screen ${shows("Buy oat milk")}, closed $closed")
        assertEquals(2, said.size)
        assertEquals(1, said.map { it.getString("id") }.toSet().size)
        assertEquals(listOf(false, true), listOf(shows("Buy oat milk"), closed == 1))
    }

    // (cancelled while the link's down: back in the box with its file, not sent again)
    @Test @Config(qualifiers = "+h1300dp") fun inboxReplyCancelled() {
        inboxFixture()
        val said = replies { null }
        show { dev.baude.android.AskScreen("h1", "deploy", {}) }
        dev.baude.android.Inbox.files("h1", "deploy").add(dev.baude.android.Picked("list.pdf", "application/pdf", byteArrayOf(1, 2)))
        reply("Buy oat milk")
        assertEquals(0, dev.baude.android.Inbox.files("h1", "deploy").size)
        tap(dev.baude.android.Wording.Common.cancel)
        laidOut()
        screen("inbox-reply-cancelled")
        linkBack()
        assertEquals("Buy oat milk", dev.baude.android.Inbox.draft("h1", "deploy").value)
        assertEquals(listOf("list.pdf"), dev.baude.android.Inbox.files("h1", "deploy").map { it.name })
        assertEquals(1, said.size)
    }

    // (the app ended before the host was back: started again, still shown, with its file, and sent by the same id)
    @Test @Config(qualifiers = "+h1300dp") fun inboxReplyKept() {
        inboxFixture()
        val said = replies { null }
        show { dev.baude.android.AskScreen("h1", "deploy", {}) }
        dev.baude.android.Inbox.files("h1", "deploy").add(dev.baude.android.Picked("list.pdf", "application/pdf", byteArrayOf(1, 2)))
        reply("Buy oat milk")
        reply("And bread")
        dev.baude.android.Replies.start(activity.filesDir)
        laidOut()
        assertEquals(listOf(true, true), listOf(shows("Buy oat milk"), shows("And bread")))
        linkBack()
        assertEquals(listOf("Buy oat milk", "Buy oat milk", "And bread"), said.map { it.getString("text") })
        assertEquals(said[0].getString("id"), said[1].getString("id"))
        assertEquals(1, said[1].getJSONArray("attachments").length())
        assertEquals(0, java.io.File(activity.filesDir, "replies").list()!!.size)
    }

    // (two cancelled, back in the order they were written, after what's in the box, though it has the same word in it; one
    // left when its host's taken off the phone: gone from the disk too)
    @Test @Config(qualifiers = "+h1300dp") fun inboxRepliesCancelled() {
        inboxFixture()
        val said = replies { null }
        show { dev.baude.android.AskScreen("h1", "deploy", {}) }
        for (t in listOf("no", "wait", "third")) reply(t)
        dev.baude.android.Inbox.incoming("h1", "deploy").value = "not yet"
        for (i in 0 until 50) if (!written("not yet")) laidOut()
        for (t in listOf("no", "wait")) {
            dev.baude.android.Replies.cancel(dev.baude.android.Replies.of("h1", "deploy").first { it.text == t })
            sent() // (the one behind it tried, its host still away)
        }
        for (i in 0 until 50) if (!written("not yet\n\nno\n\nwait")) laidOut()
        assertEquals("not yet\n\nno\n\nwait", dev.baude.android.Inbox.draft("h1", "deploy").value)
        dev.baude.android.Replies.forget("h1")
        linkBack()
        assertEquals(1, said.size)
        dev.baude.android.Replies.start(activity.filesDir)
        assertEquals(0, dev.baude.android.Replies.of("h1", "deploy").size)
    }

    // (written in its chat's box (Reply on the ask): shown in the chat; cancelled, back in that box, still a reply to it)
    @Test fun inboxReplyFromChat() {
        inboxFixture()
        val said = replies { null }
        dev.baude.android.Queue.setDraft("h1/a", null)
        val chat = Mesh.openChat("h1", "a")
        fill(chat)
        dev.baude.android.Replying.chats["h1/a"] = dev.baude.android.Replying.To("h1", "deploy", "Deploy site to prod?")
        show { ChatShell("h1", "a", back = {}, open = { _, _ -> }, feedback = {}, first = "chat") }
        dev.baude.android.Replying.send(chat, "Buy oat milk")
        sent()
        assertEquals(listOf(true, null, 1), listOf(shows("Buy oat milk"), dev.baude.android.Replying.of(chat), said.size))
        screen("inbox-reply-from-chat")
        tap(dev.baude.android.Wording.Common.cancel)
        for (i in 0 until 50) if (!written("Buy oat milk")) laidOut()
        assertEquals(listOf(true, "deploy"), listOf(written("Buy oat milk"), dev.baude.android.Replying.of(chat)?.ask))
        linkBack()
        assertEquals(1, said.size)
    }

    // (sent again to a host that says no, or to one that would take it twice: back in the box)
    @Test @Config(qualifiers = "+h1300dp") fun inboxReplyRefused() {
        for (old in listOf(false, true)) {
            inboxFixture()
            val said = replies(once = !old) { Msg.Error(error = "no longer waiting").json() }
            show { dev.baude.android.AskScreen("h1", "deploy", {}) }
            reply("Buy oat milk")
                assertEquals(!old, shows(dev.baude.android.Wording.Unanswered.lost(host = "workshop")))
            linkBack()
            assertEquals("Buy oat milk", dev.baude.android.Inbox.draft("h1", "deploy").value)
            assertEquals(if (old) 1 else 2, said.size)
            assertEquals(!old, said[0].has("id"))
            dev.baude.android.Inbox.clear()
        }
    }

    private var linked = false

    /** What h1 is sent for its asks: the first with its answer lost, none till its link's back, then each taken (or as
     * then says). */
    private fun replies(once: Boolean = true, then: (org.json.JSONObject) -> org.json.JSONObject?): List<org.json.JSONObject> {
        linked = false
        val said = ArrayList<org.json.JSONObject>()
        val c = FixtureConnection.up(activity, Mesh.hosts.first { it.id == "h1" }) { m ->
            if (m.optString("op") != dev.baude.android.Op.INBOX_SAY) null
            else {
                if (!linked && said.isNotEmpty()) Msg.Error(error = dev.baude.android.Connection.NOT_CONNECTED).json()
                else {
                    said.add(m)
                    if (!linked) Msg.Error(error = dev.baude.android.Connection.WENT).json()
                    else then(m) ?: org.json.JSONObject().put("op", "ok")
                }
            }
        }
        c.info = Msg.Info.from(c.info!!.json().put("takes_once", once))
        dev.baude.android.Replies.clear()
        java.io.File(activity.filesDir, "replies").deleteRecursively()
        dev.baude.android.Replies.start(activity.filesDir)
        return said
    }

    private fun reply(text: String) {
        dev.baude.android.Inbox.incoming("h1", "deploy").value = text
        for (i in 0 until 50) if (!written(text)) laidOut()
        laidOut()
        tap(dev.baude.android.Wording.Inbox.sendTo(bot = "Juniper"))
        sent()
    }

    private fun written(text: String) = nodes().any { it.config.getOrElse(androidx.compose.ui.semantics.SemanticsProperties.EditableText) { androidx.compose.ui.text.AnnotatedString("") }.text == text }

    private fun shows(text: String) = nodes().any { n ->
        n.config.getOrElse(androidx.compose.ui.semantics.SemanticsProperties.Text) { emptyList() }.any { text in it.text }
    }

    /** Each asked of its host, and answered (kept and encoded on a thread of its own first). */
    private fun sent() {
        for (i in 0 until 100) {
            laidOut()
            if (dev.baude.android.Replies.idle) return
            Thread.sleep(20)
        }
        error("still being sent")
    }

    private fun linkBack() {
        linked = true
        for (l in Mesh.listeners.toList()) l("h1", org.json.JSONObject().put("op", "connected"))
        sent()
    }

    @Test @Config(qualifiers = "+h1300dp") fun inboxAskRoute() {
        inboxFixture()
        show { dev.baude.android.AskScreen("h1", "deploy", {}) }
        laidOut()
        tap(dev.baude.android.Wording.Inbox.forwardMenu)  // (Forward…, as Route to… was: #436)
        layOut()
        withMenus("inbox-4-route")
    }

    @Test @Config(qualifiers = "+h1300dp") fun inboxAskProposal() {
        inboxFixture(proposal = true)
        show { dev.baude.android.AskScreen("h1", "limit", {}) }
        laidOut()
        screen("inbox-5-proposal")
    }

    // (an ask's thread (the owner's): Show Thread History opened at its foot, its earlier versions under Changes |
    // Whole, drawn as Record draws a change, and what you wrote between them as bubbles)
    private fun threadAsk() {
        inboxFixture()
        val now = System.currentTimeMillis() / 1000.0
        val what = listOf("first draft", "fixed the empty week", "Mondays start the week", "added refunds")
        val versions = what.mapIndexed { i, w ->
            Msg.InboxVersion(at = now - (what.size - i) * 600.0, title = "Review #131: Orders chart",
                body = "### #131 Orders chart, v${i + 1}\n\nWhat changed: **$w**.\n\n+${40 + i * 7} −${9 + i} in ${3 + i} files.",
                pictures = emptyList(), buttons = listOf(Msg.InboxButton(label = "Merge", style = "green"),
                    Msg.InboxButton(label = "Ask Bot to fix")), form = emptyList())
        }
        val comments = listOf("The week should start on Monday.", "Refunds are missing from the totals.").mapIndexed { i, t ->
            org.json.JSONObject().put("id", "c$i").put("text", t).put("at", now - (what.size - 1 - i) * 600.0 + 60).put("pending", false)
        }
        dev.baude.android.Inbox.asks["h1"] = listOf(Msg.InboxAsk(id = "thread", session = "j", bot = "Juniper", task = "t-thread",
            taskName = "Review pull requests", run = "r-thread", at = now - 2_400.0, status = "waiting", versions = versions,
            comments = comments))
        show { dev.baude.android.AskScreen("h1", "thread", {}) }
        laidOut()
        tap("▸ " + dev.baude.android.Wording.Inbox.threadHistory)
        laidOut()
    }

    @Test @Config(qualifiers = "+h2200dp") fun inboxThreadChanges() {
        threadAsk()
        screen("inbox-thread-changes")
    }

    @Test @Config(qualifiers = "+h2200dp") fun inboxThreadWhole() {
        threadAsk()
        tap(dev.baude.android.Wording.Inbox.whole)
        laidOut()
        screen("inbox-thread-whole")
    }

    // (a Bot's memory with pending changes and its review controls at the bottom)
    @Test fun botMemoryChange() {
        val seen = "# Owner\n\nAda works on **Garden**.\n\n## In progress\n\n- Fix the `agy` tool names\n- Deploy the phone build\n"
        val text = "# Owner\n\nAda works on **Garden** and **Baude**.\n\n## In progress\n\n- Fix the `agy` tool names\n" +
            "- Deploy the phone build on Fridays\n- Review the Inbox thread\n"
        val m = dev.baude.android.MemoryState.of("h1", "a")
        m.base = text
        m.text = text
        m.seen = seen
        val d = dev.baude.android.DocsState.of("h1", "a")
        d.pages = listOf("Deploys", "Guides", "Guides:Style", "Home", "Old", "People")
        d.files = d.pages.toSet()
        d.marks = mapOf("Deploys" to "added", "Guides:Style" to "edited", "Old" to "removed", "People" to "moved")
        show { dev.baude.android.MemoryPage("h1", "a", false) }
        laidOut()
        screen("05zb-bot-memory-change")
        tap(dev.baude.android.Wording.BotMemory.allDocs)
        laidOut()
        screen("05zb-bot-memory-tree")
        tap(dev.baude.android.Wording.BotMemory.allDocs)
        laidOut()
        tap(dev.baude.android.Wording.BotMemory.nextChange)
        laidOut()
        tap(dev.baude.android.Wording.BotMemory.accept)
        org.junit.Assert.assertEquals(1, m.pending.size)
    }

    @Test @Config(qualifiers = "+h1300dp") fun inboxAskPictureButtons() {
        inboxFixture()
        show { dev.baude.android.AskScreen("h1", "logo", {}) }
        laidOut()
        screen("inbox-10-picture-buttons")
    }

    /** The logo ask's first picture button's picture tapped: the large view, its pictures in the ask's order; then a
     * swipe to the next. */
    @Test fun inboxAskPictureViewer() {
        inboxFixture()
        dev.baude.android.Viewer.flyMs = 0
        show { dev.baude.android.AskScreen("h1", "logo", {}) }
        laidOut()
        val shot = windows().flatMap(::composeRoots).flatMap { semanticsUnder(it.semanticsOwner.rootSemanticsNode) }.firstOrNull { n ->
            n.config.contains(androidx.compose.ui.semantics.SemanticsProperties.Role) && n.config[androidx.compose.ui.semantics.SemanticsProperties.Role] == androidx.compose.ui.semantics.Role.Image &&
                n.config.contains(androidx.compose.ui.semantics.SemanticsActions.OnClick)
        } ?: error("no picture to tap")
        shot.config[androidx.compose.ui.semantics.SemanticsActions.OnClick].action!!.invoke()
        androidx.compose.runtime.snapshots.Snapshot.sendApplyNotifications()
        settle()
        laidOut()
        screen("inbox-11-picture-viewer")
        swipe(0.8f, 0.2f)()
        laidOut()
        screen("inbox-12-picture-viewer-next")
        dev.baude.android.Viewer.state.value = null
    }

    /** The tour ask (its body's picture, then a portrait video; picture buttons of both) opened: the video framed at its
     * own shape, no bars beside it. */
    @Test @Config(qualifiers = "+h1600dp") fun inboxAskVideo() {
        inboxFixture(only = "tour")
        show { dev.baude.android.AskScreen("h1", "tour", {}) }
        laidOut()
        screen("inbox-17-video")
    }

    /** The tour ask's body picture tapped, then a swipe on: the large view on its video, playing in place. */
    @Test fun inboxAskVideoViewer() {
        inboxFixture(only = "tour")
        dev.baude.android.Viewer.flyMs = 0
        show { dev.baude.android.AskScreen("h1", "tour", {}) }
        laidOut()
        val shot = windows().flatMap(::composeRoots).flatMap { semanticsUnder(it.semanticsOwner.rootSemanticsNode) }.firstOrNull { n ->
            n.config.contains(androidx.compose.ui.semantics.SemanticsProperties.Role) && n.config[androidx.compose.ui.semantics.SemanticsProperties.Role] == androidx.compose.ui.semantics.Role.Image &&
                n.config.contains(androidx.compose.ui.semantics.SemanticsActions.OnClick)
        } ?: error("no picture to tap")
        shot.config[androidx.compose.ui.semantics.SemanticsActions.OnClick].action!!.invoke()
        androidx.compose.runtime.snapshots.Snapshot.sendApplyNotifications()
        settle()
        laidOut()
        val st = dev.baude.android.Viewer.state.value ?: error("no large view")
        org.junit.Assert.assertEquals("the ask's picture and video, once each", listOf(false, true), st.items.map { it.video })
        swipe(0.8f, 0.2f)()
        laidOut()
        org.junit.Assert.assertEquals(1, st.index)
        screen("inbox-18-video-viewer")
        dev.baude.android.Viewer.state.value = null
    }

    /** A frame for the fixture's clip, as MediaMetadataRetriever gives it (Robolectric's, fed): the coffee app's Menu. */
    private fun posterFor(key: String) {
        val path = dev.baude.android.clipFile(activity.cacheDir, key).path
        for ((k, v) in listOf(android.media.MediaMetadataRetriever.METADATA_KEY_VIDEO_WIDTH to "720", android.media.MediaMetadataRetriever.METADATA_KEY_VIDEO_HEIGHT to "1480"))
            org.robolectric.shadows.ShadowMediaMetadataRetriever.addMetadata(path, k, v)
        val b = android.graphics.Bitmap.createBitmap(360, 740, android.graphics.Bitmap.Config.ARGB_8888)
        val cv = android.graphics.Canvas(b)
        val p = android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG)
        cv.drawColor(0xFFFFFAF2.toInt())
        for (i in 0 until 6) {
            val y = 150f + i * 112 - 60
            p.color = 0xFFFFFFFF.toInt(); cv.drawRoundRect(20f, y, 340f, y + 96, 16f, 16f, p)
            p.color = 0xFF2B3A55.toInt(); cv.drawRoundRect(36f, y + 16, 100f, y + 80, 12f, 12f, p)
            p.color = 0xFFE3DCCF.toInt(); cv.drawRoundRect(116f, y + 24, 286f, y + 36, 6f, 6f, p); cv.drawRoundRect(116f, y + 50, 236f, y + 62, 6f, 6f, p)
        }
        p.color = 0xFF2B3A55.toInt(); cv.drawRect(0f, 0f, 360f, 120f, p)
        p.color = 0xFFFFFFFF.toInt(); p.textSize = 30f; p.isFakeBoldText = true; cv.drawText("Menu", 24f, 76f, p)
        p.color = 0x8CD9472B.toInt(); cv.drawCircle(270f, 420f, 26f, p)
        p.color = 0xFF2B3A55.toInt(); cv.drawRoundRect(40f, 656f, 320f, 708f, 26f, 26f, p)
        org.robolectric.shadows.ShadowMediaMetadataRetriever.addFrame(org.robolectric.shadows.util.DataSource.toDataSource(path), 0, b)
    }

    private fun composeRoots(v: android.view.View): List<androidx.compose.ui.node.RootForTest> = when (v) {
        is androidx.compose.ui.node.RootForTest -> listOf(v)
        is android.view.ViewGroup -> (0 until v.childCount).flatMap { composeRoots(v.getChildAt(it)) }
        else -> emptyList()
    }

    private fun semanticsUnder(n: androidx.compose.ui.semantics.SemanticsNode): List<androidx.compose.ui.semantics.SemanticsNode> =
        listOf(n) + n.children.flatMap { semanticsUnder(it) }

    @Test @Config(qualifiers = "+h3300dp") fun inboxStoppedList() {
        inboxFixture(stopped = true)
        show { dev.baude.android.InboxScreen({}, { _, _ -> }, { _, _ -> }) }
        laidOut()
        screen("inbox-7-stopped-list")
    }

    @Test @Config(qualifiers = "+h1300dp") fun inboxStoppedAsk() {
        inboxFixture(stopped = true)
        show { dev.baude.android.AskScreen("h1", "deploy", {}) }
        laidOut()
        screen("inbox-8-stopped-ask")
    }

    @Test @Config(qualifiers = "+h1500dp") fun inboxChatAsk() {
        inboxFixture(chat = true)
        show { dev.baude.android.AskScreen("h1", "chat", {}) }
        laidOut()
        screen("inbox-13-chat-ask")
    }

    @Test @Config(qualifiers = "+h3300dp") fun inboxChatList() {
        inboxFixture(chat = true)
        show { dev.baude.android.InboxScreen({}, { _, _ -> }, { _, _ -> }) }
        laidOut()
        screen("inbox-14-chat-list")
    }

    // (a cut ask's pictures a taste in a row by its Show more: three landscape, four portrait, picture buttons'
    // plain while it's cut; Show more pressed: all of it, as before)
    private fun previews(key: String, opened: Boolean) {
        inboxFixture(only = key)
        show { dev.baude.android.InboxScreen({}, { _, _ -> }, { _, _ -> }) }
        laidOut()
        if (opened) {
            tap(dev.baude.android.Wording.Git.showMore)
            laidOut()
        }
        screen("inbox-previews-$key${if (opened) "-opened" else ""}")
    }

    @Test @Config(qualifiers = "+h1100dp") fun inboxPreviewsDigest() = previews("digest", false)
    @Test @Config(qualifiers = "+h1600dp") fun inboxPreviewsDigestOpened() = previews("digest", true)
    @Test @Config(qualifiers = "+h1100dp") fun inboxPreviewsScreens() = previews("screens", false)
    @Test @Config(qualifiers = "+h3000dp") fun inboxPreviewsScreensOpened() = previews("screens", true)
    @Test @Config(qualifiers = "+h1100dp") fun inboxPreviewsLogo() = previews("logo", false)
    @Test @Config(qualifiers = "+h1600dp") fun inboxPreviewsLogoOpened() = previews("logo", true)

    // (asks shown in the chats that made them: no sender (#397); a short one whole, no Show more (#396); one with
    // pictures cut, Show more under it)
    @Test @Config(qualifiers = "+h1600dp") fun inboxAskInChat() {
        inboxFixture(chat = true)
        show {
            androidx.compose.foundation.layout.Column(androidx.compose.ui.Modifier.padding(16.dp),
                verticalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(16.dp)) {
                dev.baude.android.AskInChat("chat")
                dev.baude.android.AskInChat("logo")
                dev.baude.android.AskInChat("limit") // (text and buttons only: whole)
            }
        }
        laidOut()
        screen("inbox-16-ask-in-chat")
    }

    @Test @Config(qualifiers = "+h1500dp") fun inboxChatStopped() {
        inboxFixture(chat = true, stopped = true)
        show { dev.baude.android.AskScreen("h1", "chat", {}) }
        laidOut()
        screen("inbox-15-chat-stopped")
    }

    // (what was written in a stopped ask's box, its chat archived: kept, shown, not sendable, BaudeInternal#406)
    @Test @Config(qualifiers = "+h1500dp") fun inboxChatStoppedDraft() {
        inboxFixture(chat = true, stopped = true)
        dev.baude.android.Inbox.draft("h1", "chat").value = "Go with the second layout, and keep the old name for now"
        show { dev.baude.android.AskScreen("h1", "chat", {}) }
        laidOut()
        screen("inbox-15b-chat-stopped-draft")
    }

    // (the chat last open archived, and the Bot subchat it came from: listed under their Bot, greyed, BaudeInternal#406)
    @Test fun homeArchivedOpen() {
        val now = System.currentTimeMillis() / 1000.0
        val bot = "22222222-2222-4222-8222-222222222222"
        fun s(id: String, title: String, ago: Double, by: String? = null, archived: Boolean? = null) =
            Msg.Session(id = id, title = title, cwd = "/home/dev/garden", updated = now - ago, said = now - ago,
                created = now - ago - 600, state = "idle", spawnedBy = by, archived = archived)
        Mesh.sessions["h1"] = Mesh.sessions.getValue("h1") + listOf(
            Msg.Session(id = bot, title = "Helper", cwd = "/home/dev/garden", state = "idle", updated = now - 30,
                said = now - 30, created = now - 6000, bot = Msg.BotListing(name = "Helper")),
            s("sub", "Look into the flaky test", 900.0, by = bot, archived = true),
            s("subsub", "Bisect the upload timeouts", 600.0, by = "sub", archived = true),
            s("live", "Write the changelog", 300.0, by = bot))
        Mesh.lastOpen = "h1" to "subsub"
        try { render("01-home-archived-open") { HomeScreen() } } finally { Mesh.lastOpen = null }
    }

    @Test fun inboxEmpty() = render("inbox-9-empty") {
        Mesh.sessions["h1"] = Mesh.sessions.getValue("h1").map { Msg.Session.from(it.json().put("state", "idle")) }
        dev.baude.android.InboxScreen({}, { _, _ -> }, { _, _ -> })
    }

    @Test fun inboxAskedAgainAfterReconnect() {
        val asked = ArrayList<String>()
        val c = FixtureConnection(activity, Mesh.hosts.first()) { m -> asked.add(m.optString("op")); null }
        dev.baude.android.Inbox.clear()
        dev.baude.android.Inbox.listed(c)
        dev.baude.android.Inbox.listed(c)
        check(asked == listOf("inbox")) { "$asked" }
        dev.baude.android.Inbox.down(c)
        dev.baude.android.Inbox.listed(c)
        check(asked == listOf("inbox", "inbox")) { "$asked" }
    }

    /** workshop's Bots Juniper and Fern (Fern at a turn), "Fix the flaky upload" asking to run Bash, and five asks of
     * their tasks (the desktop's example asks: a deploy with its home page, a review with a note to write, three logos to
     * pick, a morning digest and a limit's six coloured buttons and its form); stopped: the deploy one's task gone;
     * proposal: Opus's answer to the limit one, ready. Their pictures are scratch-BI-289's fixtures where build/inbox-fix
     * has them (copied there by hand: never kept), else a flat colour of their size. */
    private fun inboxFixture(stopped: Boolean = false, proposal: Boolean = false, chat: Boolean = false, only: String? = null) {
        val now = System.currentTimeMillis() / 1000.0
        val dir = java.io.File("build/inbox-fix")
        val sizes = mapOf("tea-after.png" to (1920 to 1200), "dash-after.png" to (1920 to 1200), "week.png" to (2200 to 600),
            "logo-a.png" to (720 to 720), "logo-b.png" to (720 to 720), "logo-c.png" to (720 to 720),
            "meter-work.png" to (600 to 80), "meter-home.png" to (600 to 80), "meter-team.png" to (600 to 80),
            "use-work.png" to (600 to 168), "use-home.png" to (600 to 168), "use-team.png" to (600 to 168),
            "timings.png" to (2400 to 660), "app-tour.mp4" to (720 to 1480)) + (1..5).associate { "app-$it.png" to (720 to 1480) }
        fun mime(name: String) = if (name.endsWith(".mp4")) "video/mp4" else "image/png"
        fun bytes(name: String): ByteArray {
            java.io.File(dir, name).takeIf { it.exists() }?.let { return it.readBytes() }
            if (name.endsWith(".mp4")) return dev.baude.android.fakeMp4(sizes.getValue(name).first, sizes.getValue(name).second)
            val (w, h) = sizes.getValue(name)
            val b = android.graphics.Bitmap.createBitmap(w / 4, h / 4, android.graphics.Bitmap.Config.ARGB_8888)
            b.eraseColor(0xFF8FA8C0.toInt())
            return java.io.ByteArrayOutputStream().also { b.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it) }.toByteArray()
        }
        FixtureConnection.down()
        val workshop = Mesh.hosts.first { it.id == "h1" }
        FixtureConnection.up(activity, workshop) { msg ->
            if (msg.optString("op") != dev.baude.android.Op.INBOX_PICTURE) null
            else org.json.JSONObject().put("op", dev.baude.android.Op.INBOX_PICTURE_DATA).put("req", msg.opt("req"))
                .put("mime", mime(msg.optString("name"))).put("data", java.util.Base64.getEncoder().encodeToString(bytes(msg.optString("name"))))
        }
        fun bot(id: String, name: String, state: String, ago: Double) = Msg.Session(id = id, title = name, cwd = "/home/dev/$id",
            updated = now - ago, said = now - ago, created = now - 90_000, state = state, model = "opus", effort = "high",
            mode = "default", bot = Msg.BotListing(name = name))
        val rest = Mesh.sessions.getValue("h1").map {
            if (it.id == "d") Msg.Session.from(it.json().put("asks", org.json.JSONArray().put(org.json.JSONObject()
                .put("request_id", "r1").put("tool", "Bash").put("input", org.json.JSONObject())))) else it
        }
        Mesh.sessions["h1"] = listOf(bot("j", "Juniper", "idle", 30.0), bot("f", "Fern", "working", 90.0)) + rest +
            (if (chat) listOf(Msg.Session(id = "t", title = "Speed up the tokenizer's hot loop", cwd = "/home/dev/parser",
                updated = now - 20, said = now - 20, created = now - 9_000, state = "idle", model = "opus", effort = "high",
                mode = "default")) else emptyList())
        Mesh.pictures["h1/j/null"] = Pictures.portrait(0xFFFFFFFF.toInt(), 0xFFC68B59.toInt(), 0xFF8DE6B1.toInt(), 0xFF5A3A22.toInt())
        posterFor("h1/tour/1/app-tour.mp4")
        fun pic(name: String) = Msg.InboxPicture(name = name, mime = mime(name), size = 1000,
                width = sizes.getValue(name).first, height = sizes.getValue(name).second)
        fun field(name: String, type: String, label: String, default: Any? = null) =
            Msg.TaskField(name = name, label = label, type = type, default = default)
        fun button(label: String, style: String? = null, picture: String? = null) = Msg.InboxButton(label = label, style = style, picture = picture)
        fun ask(id: String, bot: String, task: String, title: String, ago: Double, body: String, buttons: List<Msg.InboxButton>,
                pictures: List<String> = emptyList(), form: List<Msg.TaskField> = emptyList(), versions: Int = 1,
                status: String = "waiting", proposal: Msg.InboxProposal? = null) = Msg.InboxAsk(id = id,
            session = if (bot == "Juniper") "j" else "f", bot = bot, task = "t-$id", taskName = task, run = "r-$id", at = now - ago,
            status = status, proposal = proposal, versions = (1..versions).map { n ->
                Msg.InboxVersion(at = now - ago - (versions - n) * 3_600.0, title = title, body = body,
                    pictures = pictures.map(::pic), buttons = buttons, form = form)
            })
        val deploy = ask("deploy", "Juniper", "Deploy site", "Deploy site: deploy 2.5 to production?", 4_000.0, """### Deploy site to prod?

Staging has run **2.5** since 08:10 with no errors. This is its home page:

![home, staging](tea-after.png)

Approve to put it on production; deny to keep 2.4 there. Changed routes:
- `/` new hero and product cards
- `/subscriptions` new page
- `/about` moved to `/journal/about`
- `/cart` free delivery over £30
""", listOf(button("Approve", "primary"), button("Deny", "red")), listOf("tea-after.png"), status = if (stopped) "stopped" else "waiting")
        val review = ask("review", "Fern", "Review pull requests", "Review #128: Add an orders chart", 1_200.0, """### #128 Add an orders chart to the dashboard

Replaces the Recent orders list on Overview with a bar chart of orders per day, and moves the list to Orders. **v2** fixes the empty-week case from v1. +214 −61 in 7 files.

![overview, after](dash-after.png)

One test still fails:

| Test | Result |
|---|---|
| chart renders 7 days | ✓ passed |
| chart with no orders | ✓ passed |
| **chart in a time zone east of UTC** | **✗ failed**: Sunday counted twice |
""", listOf(button("Merge", "green"), button("Ask Bot to fix"), button("Close", "red")), listOf("dash-after.png"),
            emptyList(), versions = 2)
        val logo = ask("logo", "Fern", "Kestrel logo", "Kestrel logo: which direction?", 600.0, """### Which logo?

Three directions for Kestrel Coffee's new sign and cups. Pick one and I'll make the full set (cup, sign, favicon).
""", listOf(button("A · Badge with the bird", picture = "logo-a.png"), button("B · Bean and wordmark", picture = "logo-b.png"),
            button("C · App-style monogram", picture = "logo-c.png"), button("None, try again")),
            listOf("logo-a.png", "logo-b.png", "logo-c.png"))
        val digest = ask("digest", "Juniper", "Morning digest", "Morning digest, Thursday", 6_000.0, """### Morning digest, Thursday

Work ran out this morning; Home and Team have plenty left.

![used this week](week.png)

| Subscription | Used this week | Resets | Last 7 days |
|---|---|---|---|
| Work | **100%** | Fri 06:00 | ![Work, last 7 days](use-work.png) |
| Home | 41% | Mon 06:00 | ![Home, last 7 days](use-home.png) |
| Team | 17% | Mon 06:00 | ![Team, last 7 days](use-team.png) |
""", listOf(button("Rerun failed", "primary"), button("Snooze to 13:00", "yellow"), button("Dismiss")),
            listOf("week.png", "use-work.png", "use-home.png", "use-team.png"), versions = 5)
        val limit = ask("limit", "Juniper", "Budget guard", "Work is at 100%: bill extra usage?", 2_400.0, """### Work is at 100% and would bill extra usage

Work's weekly limit ran out at 09:12. Three chats are running on it; they stop at their next message unless you choose.

| Subscription | Used this week | | Resets |
|---|---|---|---|
| Work | **100%** | ![Work, 100%](meter-work.png) | Fri 06:00 (in 21 h) |
| Home | 41% | ![Home, 41%](meter-home.png) | Mon 06:00 |
| Team | 17% | ![Team, 17%](meter-team.png) | Mon 06:00 |
""", listOf(button("Continue on overage", "orange"), button("Switch these chats to Home", "primary"),
            button("Switch these chats to Team", "blue"), button("Pause until Work resets on Friday", "slate"),
            button("Keep the tokenizer chat on overage, pause the rest", "purple"), button("Stop all three chats", "red")),
            listOf("meter-work.png", "meter-home.png", "meter-team.png"),
            listOf(field("cap", "number", "Spend cap (£)", 20), field("notify", "bool", "Notify me", true)),
            proposal = if (proposal) Msg.InboxProposal(model = "opus", name = "Opus 5.5", status = "ready", button = 1,
                values = org.json.JSONObject().put("cap", 0).put("notify", true),
                text = "Home has 59% left this week and resets Monday; nothing needs Work's overage today.") else null)
        // (a chat's own ask: its model's, raised with its chat's tools, no task)
        val tokenizer = Msg.InboxAsk(id = "chat", session = "t", chat = "Speed up the tokenizer's hot loop", at = now - 20,
            status = if (stopped) "stopped" else "waiting", versions = listOf(Msg.InboxVersion(at = now - 20,
                title = "Tokenizer: keep the merge rewrite?", body = """### The hot loop is 2.4× faster

I rewrote byte-pair merging to work on one flat array instead of a list of strings, and split on whitespace with a lookup table. Every test passes; this is 1 GB of the docs corpus, before and after:

![seconds per stage](timings.png)

| Stage | Before | After |
|---|---|---|
| split on whitespace | 3.6 s | **1.1 s** |
| merge byte pairs | 6.8 s | **2.4 s** |
| map to ids | 1.7 s | **0.6 s** |
""", pictures = listOf(pic("timings.png")),
                buttons = listOf(button("Keep it and open a pull request", "green"), button("Try a SIMD split too", "blue"),
                    button("Revert", "red")),
                form = listOf(field("branch", "text", "Branch", "tokenizer-flat-merge"),
                    field("bench", "bool", "Run the full benchmark first", true)))))
        val screens = ask("screens", "Fern", "Store listing", "Kestrel app: store screenshots ready?", 1_800.0, """### Store screenshots ready?

Five screens for the Kestrel Coffee app's store listing, at the phone's size.

![Menu](app-1.png)

![Your cup](app-2.png)

![Rewards](app-3.png)

![Shops](app-4.png)

![Account](app-5.png)

Upload them to replace the listing's screenshots, or have me redo them.
""", listOf(button("Upload these", "primary"), button("Redo them")), (1..5).map { "app-$it.png" })
        val tour = ask("tour", "Fern", "Store listing", "Kestrel app: walkthrough video for the listing?", 900.0, """### Walkthrough for the store listing

The Menu screen, and a short recording of it scrolling, at the phone's size.

![Menu](app-1.png)

![Menu, scrolling](app-tour.mp4)

Which one leads the listing?
""", listOf(button("Lead with the video", picture = "app-tour.mp4"), button("Lead with the screenshot", picture = "app-1.png"),
            button("Redo both")), listOf("app-1.png", "app-tour.mp4"))
        dev.baude.android.Inbox.clear()
        if (only != null) {
            dev.baude.android.Inbox.asks["h1"] = listOf(deploy, review, logo, digest, screens, tour).filter { it.id == only }
            return
        }
        dev.baude.android.Inbox.asks["h1"] = listOf(deploy, review, logo, digest, Msg.InboxAsk.from(limit.json().apply { remove("proposal") })) +
            (if (chat) listOf(tokenizer) else emptyList())
        if (proposal) dev.baude.android.Inbox.changed("h1", Msg.InboxChanged(ask = limit))
    }

    @Test fun addHost() {
        show { dev.baude.android.AddHost(done = {}) }
        screen("45-add-host")
    }

    @Test fun phoneNewKey() {
        phoneFixture()
        show { PhoneScreen({}, open = {}) }
        tap(dev.baude.android.Wording.PhoneKeys.newKey)
        screen("46-phone-new-key")
    }

    @Test fun phoneRename() {
        phoneFixture()
        show { PhoneScreen({}, open = {}) }
        tap(dev.baude.android.Wording.Common.name)
        screen("47-phone-rename")
    }

    @Test fun hostKey() {
        val c = Mesh.conn("h1")!!
        c.state = "key"
        c.shown = dev.baude.android.ShownKey("ssh-ed25519", HOST_KEY)
        show { dev.baude.android.HostKeyAsk() }
        screen("48-host-key")
    }

    @Test fun picturesChat() {
        val bot = workshopBot()
        fill(Mesh.openChat("h1", bot.id.orEmpty()))
        render("45-pictures-chat") { ChatShell("h1", bot.id.orEmpty(), back = {}, open = { _, _ -> }, feedback = {}, first = "chat") }
    }

    @Test fun picturesBotSettings() {
        val bot = workshopBot()
        show { BotSettings(Item("h1", bot, 0)) {} }
        screen("46-pictures-bot-settings")
    }

    /** The Git page on the parity rig's repository (its recorded answers), rowan-lee's picture a portrait as GitHub gives it, ada's none (initials). */
    @Test fun picturesGit() {
        val fixtures = java.io.File("../../tests/parity/fixtures")
        val home = org.json.JSONObject(java.io.File(fixtures, "sessions.json").readText()).getJSONObject("host").getString("home")
        val answers = org.json.JSONObject(java.io.File(fixtures, "git-answers.json").readText()).getJSONObject("answers")
        FixtureConnection.up(activity, Mesh.hosts.first(), home) { msg ->
            val reply = org.json.JSONObject().put("op", "git").put("req", msg.opt("req")).put("what", msg.optString("what"))
            if (msg.optString("op") != "git") null else when (msg.optString("what")) {
                "page" -> org.json.JSONObject(answers.getJSONObject("page").toString().replace("@HOME@", home))
                    .put("op", "git").put("req", msg.opt("req"))
                "pulls" -> reply.put("repo", org.json.JSONObject.NULL).put("prs", org.json.JSONObject.NULL).put("gh", false)
                "log" -> reply.put("commits", org.json.JSONArray()).put("skip", 0).put("more", false)
                else -> null
            }
        }
        val now = System.currentTimeMillis() / 1000.0
        Mesh.sessions["h1"] = listOf(Msg.Session(id = "a", title = "Tidy the release notes", cwd = "$home/garden",
            updated = now - 60, said = now - 60, created = now - 660, state = "idle", model = "opus", effort = "high", mode = "default"))
        Pictures.authors(mapOf(
            "41000001+rowan-lee@users.noreply.github.com" to Pictures.portrait(0xFF2E3440.toInt(), 0xFFD9A47E.toInt(),
                0xFF6F8396.toInt(), 0xFF3B2A1E.toInt())))
        dev.baude.android.GitPages.prepare("h1", "a", null, false)
        show { ChatShell("h1", "a", back = {}, open = { _, _ -> }, feedback = {}, first = "git") }
        val st = dev.baude.android.GitPages.of("h1", "a")
        repeat(20) { if (st.commits.isEmpty()) settle() }
        repeat(3) {
            androidx.compose.runtime.snapshots.Snapshot.sendApplyNotifications()
            settle()
        }
        activity.window.decorView.captureRoboImage("$shots/47-pictures-git.png")
    }

    /** The Git page on the chat's own branch, its pull request open (gh signed in): Auto-fix's toggle under it, off,
     * then on as its host lists it. */
    @Test fun gitAutofixOff() = gitAutofix("48-git-autofix-off", false)
    @Test fun gitAutofixOn() = gitAutofix("49-git-autofix-on", true)

    private fun gitAutofix(name: String, on: Boolean) {
        val fixtures = java.io.File("../../tests/parity/fixtures")
        val home = org.json.JSONObject(java.io.File(fixtures, "sessions.json").readText()).getJSONObject("host").getString("home")
        val answers = org.json.JSONObject(java.io.File(fixtures, "git-answers.json").readText()).getJSONObject("answers")
        val branch = "fix/upload-retry"
        FixtureConnection.up(activity, Mesh.hosts.first(), home) { msg ->
            val reply = org.json.JSONObject().put("op", "git").put("req", msg.opt("req")).put("what", msg.optString("what"))
            if (msg.optString("op") != "git") null else when (msg.optString("what")) {
                "page" -> org.json.JSONObject(answers.getJSONObject("page").toString().replace("@HOME@", home))
                    .put("op", "git").put("req", msg.opt("req")).put("picked", org.json.JSONArray().put(branch))
                    .put("branch", org.json.JSONObject().put("name", branch).put("upstream", "origin/$branch")
                        .put("ahead", 0).put("behind", 0).put("gone", false))
                "pulls" -> reply.put("repo", "garden-dev/garden").put("prs", org.json.JSONArray()).put("gh", true)
                    .put("signed_in", true).put("pr", org.json.JSONObject().put("number", 42).put("title", "Retry uploads that time out")
                        .put("state", "open").put("url", "https://github.com/garden-dev/garden/pull/42").put("head", org.json.JSONObject.NULL))
                "log" -> reply.put("commits", org.json.JSONArray()).put("skip", 0).put("more", false)
                else -> null
            }
        }
        val now = System.currentTimeMillis() / 1000.0
        Mesh.sessions["h1"] = listOf(Msg.Session(id = "a", title = "Tidy the release notes", cwd = "$home/garden",
            updated = now - 60, said = now - 60, created = now - 660, state = "idle", model = "opus", effort = "high", mode = "default",
            autofix = if (on) Msg.AutofixPull(repo = "garden-dev/garden", number = 42, url = "https://github.com/garden-dev/garden/pull/42",
                title = "Retry uploads that time out") else null))
        dev.baude.android.GitPages.prepare("h1", "a", listOf(branch), false)
        show { ChatShell("h1", "a", back = {}, open = { _, _ -> }, feedback = {}, first = "git") }
        val st = dev.baude.android.GitPages.of("h1", "a")
        repeat(20) { if (st.commits.isEmpty() || st.pr == null) settle() }
        repeat(3) {
            androidx.compose.runtime.snapshots.Snapshot.sendApplyNotifications()
            settle()
        }
        screen(name)
    }

    /** The phone's two Bots: Juniper's picture a portrait on a dark ground, Fern with none (initials). */
    private fun botPictures() {
        Mesh.pictures["phone/p-a/null"] = Pictures.portrait(0xFF1D1D20.toInt(), 0xFFE0B48A.toInt(), 0xFF3A3A40.toInt(), 0xFF141414.toInt())
    }

    /** workshop's first chat a Bot, Juniper, with its picture: a portrait on white. */
    private fun workshopBot(): Msg.Session {
        val was = Mesh.sessions.getValue("h1")
        val a = was[0]
        val bot = Msg.Session(id = a.id, title = a.title, cwd = a.cwd, updated = a.updated, said = a.said, created = a.created,
            state = "idle", model = a.model, effort = a.effort, mode = a.mode, bot = Msg.BotListing(name = "Juniper"))
        Mesh.sessions["h1"] = listOf(bot) + was.drop(1)
        Mesh.pictures["h1/${a.id}/null"] = Pictures.portrait(0xFFFFFFFF.toInt(), 0xFFC68B59.toInt(), 0xFF8DE6B1.toInt(), 0xFF5A3A22.toInt())
        return bot
    }

    /** This phone as a host of its own, named pocket: its connection up, two Bots of its own and a chat with no Bot name, and one in its
     * trash. */
    private fun phoneFixture() {
        PhoneHost.name = "pocket"
        val root = java.io.File(activity.filesDir, "phone")
        PhoneHost::class.java.getDeclaredField("root").apply { isAccessible = true }.set(PhoneHost, root)
        java.io.File(root, "trash/t1").apply { mkdirs() }.resolve("meta.json").writeText(org.json.JSONObject()
            .put("id", "t1").put("title", "Plan the allotment").put("model", "qwen3:8b").put("trashed", 1.0)
            .put("bot", org.json.JSONObject().put("name", "Moss")).toString())
        FixturePhone.up(activity, "pocket")
        val now = System.currentTimeMillis() / 1000.0
        fun s(id: String, name: String, title: String, ago: Double, state: String = "idle") =
            Msg.Session(id = id, title = title, cwd = "/data/phone/agents/$id", updated = now - ago, said = now - ago,
                created = now - ago - 600, state = state, model = "qwen3:8b", mode = "default", bot = Msg.BotListing(name = name))
        Mesh.sessions["phone"] = listOf(s("p-a", "Juniper", "Shopping list for Saturday", 120.0, "working"),
            s("p-b", "Fern", "Read the bus timetable", 5_400.0),
            Msg.Session(id = "p-c", title = "Sort the seed packets", cwd = "/data/phone/agents/p-c", updated = now - 9_000.0,
                said = now - 9_000.0, created = now - 9_600.0, state = "idle", model = "qwen3:8b", mode = "default"))
    }

    /** The mesh as workshop says it is: it, and two members on older code (one 45 commits behind, one whose count
     * it can't make), with the apps on each, and this phone; one not reached now; and lantern, a host of yours that
     * isn't up. */
    private fun versionsFixture() {
        val newest = "6be704e2dc23f0730cc73e2586db5561b1f4cd77"
        val older = "795a6cfd98c7e2517c183787ae4631ae75d39ff5"
        val oldest = "98a4827dd47ec7d67f3e36bb7b2064b91a652bc3"
        val day = 86_400L
        val made = 1_795_247_995L
        fun head(client: String, commit: String?, at: Long?, behind: Long?) =
            Msg.Head(client = client, commit = commit, made = at, behind = behind)
        PhoneHost.id = "p1"
        Mesh.states["h1"] = Mesh.conn("h1")!!
        Mesh.infos["h1"] = Msg.Info(id = "h1", name = "workshop", host = "workshop.local", commit = newest, made = made,
            behind = 0, heads = listOf(head("baude", newest, made, 0)),
            mesh = Msg.MeshView(newest = newest, members = listOf(
                Msg.Member(id = "m1", name = "studio", host = "studio.local", commit = older, made = made - day, behind = 45,
                    heads = listOf(head("record", older, made - day, 45), head("emission", newest, made, 0))),
                Msg.Member(id = "m2", name = "attic", host = "attic.local", commit = oldest, made = made - 3 * day,
                    behind = null, heads = listOf(head("baude", null, null, null))),
                Msg.Member(id = "p1", name = "Phone", host = "Phone", dial = false, commit = older, made = made - day, behind = 45),
            ), gone = listOf(Msg.Gone(id = "m3", name = "cellar"))))
        val lantern = Host(id = "h2", name = "lantern", user = "dev", address = "lantern.example")
        Mesh.hosts.add(lantern)
        FixtureConnection.up(activity, lantern).state = "down"
    }

    @Test fun settingsPicked() {
        Settings.accent.value = "green"
        Settings.meteredUpdates.value = true
        Settings.textScale.value = 1.2f
        render("06-settings-green-larger") { SettingsScreen({}, {}) }
    }

    // (themes on workshop, as its host works them out (the desktop's scenes_themes.py's three): Settings → Theme
    // under Sepia, its list open; Home under Midnight; a chat under Forest)
    @Test fun themeSettings() {
        themed("Sepia")
        show { SettingsScreen({}, {}) }
        laidOut()
        tap(dev.baude.android.Wording.SharedSettings.theme)
        laidOut()
        screen("41a-theme-settings")
    }

    @Test fun themeHome() {
        themed("Midnight")
        render("41b-theme-midnight-home") { HomeScreen() }
    }

    @Test fun themeChat() {
        themed("Forest")
        fill(Mesh.openChat("h1", "a"))
        render("41c-theme-forest-chat") { ChatShell("h1", "a", back = {}, open = { _, _ -> }, feedback = {}, first = "chat") }
    }

    // (Accent Colour under Sepia, whose accent is its own: at System, the theme's accent drawn and System's dot in it;
    // at Red, Red drawn over it)
    @Test fun themeAccentSystem() {
        themed("Sepia")
        show { SettingsScreen({}, {}) }
        laidOut()
        tap(dev.baude.android.Wording.SharedSettings.accentColour)
        laidOut()
        screen("41d-theme-accent-system")
    }

    @Test fun themeAccentPicked() {
        themed("Sepia")
        Settings.accent.value = "red"
        show { SettingsScreen({}, {}) }
        laidOut()
        tap(dev.baude.android.Wording.SharedSettings.accentColour)
        laidOut()
        screen("41e-theme-accent-picked")
    }

    private fun themed(name: String) {
        val listed = org.json.JSONArray(THEMES_JSON)
        FixtureConnection.up(activity, Mesh.hosts.first()) { m ->
            if (m.optString("op") != "themes") null
            else org.json.JSONObject().put("op", "themes").put("req", m.opt("req")).put("themes", listed)
        }
        val picked = (0 until listed.length()).map { listed.getJSONObject(it) }.first { it.getString("name") == name }
        Settings.theme.value = name
        Settings.themeColours.value = Msg.Theme.from(picked)
    }

    @Test fun homeLarger() {
        Settings.globalScale.value = 1.3f
        render("07-home-global-scale") { HomeScreen() }
    }

    @Test fun settingsDark() {
        Settings.appearance.value = if (theme == "light") "dark" else "light" // (against the phone's)
        Settings.accent.value = "orange"
        render("08-settings-appearance-pinned") { SettingsScreen({}, {}) }
    }

    /** Chats nested under the ones that forked or started them, two deep, with siblings after them (so a parent's
     * line runs past a child's subtree to its last child). */
    @Test fun homeNested() {
        val now = System.currentTimeMillis() / 1000.0
        fun s(id: String, title: String, cwd: String, ago: Double, fork: String? = null, by: String? = null,
              state: String = "idle") = Msg.Session(id = id, title = title, cwd = cwd, updated = now - ago, said = now - ago,
            created = now - ago - 600, state = state, forkFrom = fork, spawnedBy = by)
        Mesh.sessions["h1"] = listOf(
            s("a", "Tidy the release notes", "/home/dev/garden", 60.0, state = "working"),
            s("a1", "Check the changelog links", "/home/dev/garden", 120.0, by = "a"),
            s("a1x", "Read the old tags", "/home/dev/garden", 130.0, by = "a1"),
            s("a1y", "List the broken links", "/home/dev/garden", 140.0, by = "a1"),
            s("a2", "Shorter release notes", "/home/dev/garden", 300.0, fork = "a"),
            s("b", "Why the build is slow", "/home/dev/garden", 3_600.0),
            s("c", "Draft the README", "/home/dev/lantern", 7_200.0),
            s("c1", "README, plainer", "/home/dev/lantern", 7_300.0, fork = "c"),
            s("d", "Fix the flaky upload", "/home/dev/lantern", 86_400.0, state = "waiting"),
        )
        render("09-home-nested") { HomeScreen() }
    }

    /** workshop can't be reached: its chats listed as they were last seen, dimmed and marked. */
    @Test fun homeHostDown() {
        Mesh.conn("h1")!!.state = "down"
        render("09b-home-host-down") { HomeScreen() }
    }

    // (Claude Desktop's chats on workshop, as its host lists them (desktop): the Desktop group, apart and first; its
    // ⋮, Desktop first among the groups; one open while Desktop's writing it: said, and no text box)
    private fun desktopChats() {
        val now = System.currentTimeMillis() / 1000.0
        fun d(id: String, title: String, cwd: String, ago: Double, fork: String? = null) = Msg.Session.from(
            Msg.Session(id = id, title = title, cwd = cwd, updated = now - ago, said = now - ago, created = now - ago - 600,
                state = "stopped", forkFrom = fork).json().put("desktop", true).put("taken_up", false))
        Mesh.sessions["h1"] = Mesh.sessions["h1"].orEmpty() + listOf(
            d("k1", "Plan the onboarding flow", "/home/dev/garden", 1_800.0),
            d("k2", "Onboarding, shorter", "/home/dev/garden", 2_400.0, fork = "k1"),
            d("k3", "Review the pricing page", "/home/dev/lantern", 90_000.0),
        )
    }

    @Test fun homeDesktop() {
        desktopChats()
        render("01d-home-desktop") { HomeScreen() }
    }

    @Test fun homeDesktopGroups() {
        desktopChats()
        show { HomeScreen() }
        tap(dev.baude.android.Wording.Sidebar.groupByTip)
        layOut()
        screen("01e-home-desktop-groups")
    }

    @Test fun homeGroupsClicked() {
        desktopChats()
        show { HomeScreen() }
        tap(dev.baude.android.Wording.Sidebar.groupByTip)
        layOut()
        screen("01f-home-groups-all")
        tap(dev.baude.android.Wording.Sidebar.desktopGroup, nth = 1) // (a group's check, every one listed; the first is
        // the list's Desktop heading)
        layOut()
        screen("01f-home-groups-one-clicked")
        tap(dev.baude.android.Wording.Sidebar.groups)
        layOut()
        screen("01f-home-groups-groups-clicked")
        tap(dev.baude.android.Wording.Sidebar.groups) // (again, every one listed)
        layOut()
        screen("01f-home-groups-groups-again")
    }

    @Test fun chatDesktopElsewhere() {
        Mesh.sessions["h1"] = Mesh.sessions["h1"].orEmpty().map {
            if (it.id == "a") Msg.Session.from(it.json().put("desktop", true).put("elsewhere", true).put("state", "stopped")) else it
        }
        fill(Mesh.openChat("h1", "a"))
        render("10e-chat-desktop-elsewhere") { ChatShell("h1", "a", back = {}, open = { _, _ -> }, feedback = {}, first = "chat") }
    }

    @Test fun homeSessionMenu() { // (a chat's long-press menu, on a host that's up)
        show { HomeScreen() }
        tap("Why the build is slow", long = true)
        layOut()
        screen("09c-home-session-menu")
    }

    @Test fun homeCodexSessionMenu() { // (a Codex chat's long-press menu: Promote too)
        Mesh.sessions["h1"] = Mesh.sessions["h1"].orEmpty().map {
            if (it.title == "Why the build is slow") Msg.Session.from(it.json().put("model", "codex/default")) else it
        }
        show { HomeScreen() }
        tap("Why the build is slow", long = true)
        layOut()
        screen("09c-home-codex-session-menu")
    }

    // (a Bot's long-press menu: Rotate after Bot Settings; then, rotated, its new chat empty, and a search finding its past
    // thread under Archived)
    @Test fun homeBotMenu() {
        workshopBot()
        show { HomeScreen() }
        tap("Juniper", long = true)
        layOut()
        screen("09d-home-bot-menu")
    }

    // (a Bot's New session: its host starts a draft under it, in its folder, and the blank chat's opened at once)
    @Test fun homeBotNewSession() {
        workshopBot()
        newChat("09g-home-bot-new-session") {
            tap("Juniper", long = true)
            layOut()
            tap("New session", nth = 1)
        }
    }

    // (that Bot's new chat, Codex picked in its header before anything's sent: a new draft on it, still under the Bot)
    @Test fun homeBotNewSessionCodex() {
        workshopBot()
        newChat("09h-home-bot-new-session-codex") {
            val conn = Mesh.conn("h1")!!
            val init = org.json.JSONObject(conn.info!!.init!!.toString())
            init.getJSONArray("models").put(org.json.JSONObject().put("value", "codex/gpt-5.4").put("displayName", "GPT-5.4")
                .put("supportsEffort", true).put("supportedEffortLevels", org.json.JSONArray(listOf("low", "medium", "high"))))
            conn.info = Msg.Info(id = "h1", name = "workshop", home = "/home/dev", init = init,
                models = (0 until init.getJSONArray("models").length()).map { Msg.ListedModel.from(init.getJSONArray("models").getJSONObject(it)) })
            tap("Juniper", long = true)
            layOut()
            tap("New session", nth = 1)
            laidOut()
            tap("Opus 5.5")
            laidOut()
            tap("GPT-5.4")
        }
    }

    @Test fun homeBotThreadSearch() {
        rotatedBot()
        show { HomeScreen() }
        typeIn("Juniper")
        screen("09e-home-bot-thread-search")
    }

    @Test fun chatBotRotated() {
        val bot = rotatedBot()
        Mesh.openChat("h1", bot.id.orEmpty())
        render("10f-chat-bot-rotated") { ChatShell("h1", bot.id.orEmpty(), back = {}, open = { _, _ -> }, feedback = {}, first = "chat") }
    }

    /** workshop's Juniper rotated: a new, empty chat, its past one archived as "Juniper / <its title>". */
    private fun rotatedBot(): Msg.Session {
        val bot = workshopBot()
        val now = System.currentTimeMillis() / 1000.0
        val thread = Msg.Session(id = "a0", title = "Juniper / ${bot.title}", cwd = bot.cwd, updated = now - 120, said = now - 120,
            created = bot.created, state = "stopped", model = bot.model, effort = bot.effort, mode = bot.mode, archived = true)
        val fresh = bot.json().put("rotated", now).put("said", now).put("prompts", 0).put("size", 0)
        fresh.remove("title")
        val rotated = Msg.Session.from(fresh)
        Mesh.sessions["h1"] = listOf(rotated) + Mesh.sessions.getValue("h1").drop(1) + thread
        return rotated
    }

    // (a new chat on workshop on Antigravity's model, nothing sent yet: its context meter says no window till its
    // session says one)
    @Test fun chatAntigravityFresh() {
        val first = Mesh.sessions.getValue("h1").first()
        val fresh = first.json().put("id", "g").put("model", "antigravity/default").put("prompts", 0).put("size", 0)
        fresh.remove("title")
        fresh.remove("context")
        Mesh.sessions["h1"] = listOf(Msg.Session.from(fresh)) + Mesh.sessions.getValue("h1")
        Mesh.openChat("h1", "g")
        render("10g-chat-antigravity-fresh") { ChatShell("h1", "g", back = {}, open = { _, _ -> }, feedback = {}, first = "chat") }
    }

    // (a chat open on workshop, which is up: each of its pages, as its bottom bar switches to them)
    private fun checkVoiceControls() {
        check(nodes().none { node ->
            node.config.getOrElse(androidx.compose.ui.semantics.SemanticsProperties.Text) { emptyList() }
                .any { it.text == "Auto" }
        })
    }

    @Test fun voiceCall() {
        val chat = Mesh.openChat("h1", "a")
        fill(chat)
        chat.draftRestoring = true
        chat.draft.value = "Keep the draft separate from the call."
        org.robolectric.Shadows.shadowOf(activity.application).grantPermissions(android.Manifest.permission.RECORD_AUDIO)
        org.robolectric.shadows.ShadowSpeechRecognizer.setIsOnDeviceRecognitionAvailable(true)
        show { ChatShell("h1", "a", back = {}, open = { _, _ -> }, feedback = {}, first = "chat") }
        dev.baude.android.Voice.start(activity, chat, chat.hostId)
        try {
            val call = checkNotNull(dev.baude.android.Voice.call)
            call.heard = "Could you also group the fixes by area?"
            laidOut()
            checkVoiceControls()
            activity.window.decorView.captureRoboImage("$shots/voice-call.png")
        } finally {
            dev.baude.android.Voice.stop()
        }
    }

    @Test fun voiceDraft() {
        val chat = Mesh.openChat("h1", "a")
        fill(chat)
        chat.draft.value = (1..14).joinToString("\n") { "Note $it. Keep this in the draft." }
        show { ChatShell("h1", "a", back = {}, open = { _, _ -> }, feedback = {}, first = "chat") }
        org.robolectric.Shadows.shadowOf(activity.application).grantPermissions(android.Manifest.permission.RECORD_AUDIO)
        org.robolectric.shadows.ShadowSpeechRecognizer.setIsOnDeviceRecognitionAvailable(true)
        tap(dev.baude.android.Wording.Common.send, dictate = true)
        val listener = checkNotNull(dev.baude.android.Dictating.now)
        listener.onPartialResults(android.os.Bundle().apply {
            putStringArrayList(android.speech.SpeechRecognizer.RESULTS_RECOGNITION, arrayListOf("Last words."))
        })
        laidOut()
        check(chat.typed.endsWith("Last words."))
        val viewport = nodes().first { n ->
            n.config.contains(androidx.compose.ui.semantics.SemanticsProperties.VerticalScrollAxisRange) &&
                n.children.any { child -> child.config.getOrElse(
                    androidx.compose.ui.semantics.SemanticsProperties.EditableText) { androidx.compose.ui.text.AnnotatedString("") }.text.endsWith("Last words.") }
        }
        val range = viewport.config[androidx.compose.ui.semantics.SemanticsProperties.VerticalScrollAxisRange]
        check(range.maxValue() > 0 && range.reverseScrolling && range.value() == 0f)
        checkVoiceControls()
        activity.window.decorView.captureRoboImage("$shots/voice-draft.png")
        dev.baude.android.Dictating.cancel()
    }

    /** BaudeInternal#806: the chat's box in every state of voice, drawn with nothing in it and with a draft that ends at
     * its buttons. In none of them is the box or its text anywhere but where the same words are with voice off. */
    @Test fun voiceStates() {
        org.robolectric.Shadows.shadowOf(activity.application).grantPermissions(android.Manifest.permission.RECORD_AUDIO)
        org.robolectric.shadows.ShadowSpeechRecognizer.setIsOnDeviceRecognitionAvailable(true)
        Mesh.sessions["h1"] = Mesh.sessions.getValue("h1").map { if (it.id == "a") Msg.Session.from(it.json().put("state", "idle")) else it }
        val chat = Mesh.openChat("h1", "a")
        fill(chat)
        show { ChatShell("h1", "a", back = {}, open = { _, _ -> }, feedback = {}, first = "chat") }
        val draft = "Put the sync fixes first, then settings, and"
        val words = "then thank everyone who sent one in."
        fun field() = nodes().single { it.config.contains(androidx.compose.ui.semantics.SemanticsProperties.EditableText) }
        fun place() = field().let { "${it.positionInRoot} ${it.size}" }
        fun type(text: String) {
            field().config[androidx.compose.ui.semantics.SemanticsActions.SetText].action!!
                .invoke(androidx.compose.ui.text.AnnotatedString(text))
            laidOut()
        }
        fun heard(text: String) = android.os.Bundle().apply {
            putStringArrayList(android.speech.SpeechRecognizer.RESULTS_RECOGNITION, arrayListOf(text))
        }
        fun dictate(): dev.baude.android.Dictation {
            val label = if (field().config[androidx.compose.ui.semantics.SemanticsProperties.EditableText].text.isEmpty())
                dev.baude.android.Wording.Voice.startTip else dev.baude.android.Wording.Common.send
            tap(label, dictate = true)
            return checkNotNull(dev.baude.android.Dictating.now)
        }
        val moved = mutableListOf<String>()
        for ((prefix, text) in listOf("" to "", "draft-" to draft)) {
            var rest = ""
            fun frame() {
                androidx.compose.runtime.snapshots.Snapshot.sendApplyNotifications()
                org.robolectric.Shadows.shadowOf(android.os.Looper.getMainLooper()).idleFor(Duration.ofMillis(16))
                for (v in windows()) if (v.width > 0 && v.height > 0)
                    v.draw(android.graphics.Canvas(android.graphics.Bitmap.createBitmap(v.width, v.height, android.graphics.Bitmap.Config.ARGB_8888)))
            }
            // (soon: laid out with the clock where it is, for what a moment changes)
            fun state(name: String, soon: Boolean = false) {
                if (!soon) laidOut() else repeat(2) { frame() }
                if (place() != rest) moved += "$prefix$name: $rest -> ${place()}"
                // (not Roborazzi's, which waits for a screen at rest: a held button never is)
                java.io.File("$shots/voice-states").mkdirs()
                withMenus("voice-states/$prefix$name")
            }
            type(text)
            rest = place()
            state("idle")
            // (the button held, at Dictate: a finger down and the clock moved on)
            val button = nodes().single { n -> n.config.getOrElse(androidx.compose.ui.semantics.SemanticsProperties.ContentDescription) { emptyList() }
                .any { it == if (text.isEmpty()) dev.baude.android.Wording.Voice.startTip else dev.baude.android.Wording.Common.send } }.boundsInRoot.center
            val at = android.os.SystemClock.uptimeMillis()
            fun finger(action: Int) = activity.window.decorView.dispatchTouchEvent(
                android.view.MotionEvent.obtain(at, android.os.SystemClock.uptimeMillis(), action, button.x, button.y, 0))
            finger(android.view.MotionEvent.ACTION_DOWN)
            fun held() = android.os.SystemClock.uptimeMillis() - at
            fun open() = nodes().any { n -> n.config.getOrElse(androidx.compose.ui.semantics.SemanticsProperties.Text) { emptyList() }.any { it.text == "Dictate" } }
            while (held() < dev.baude.android.Hold.DICTATE + 170 || (!open() && held() < dev.baude.android.Hold.CALL - 100)) frame()
            check(open()) { "${prefix}hold: the chip never opened, held ${held()} ms" }
            state("hold", soon = true)
            // (taken away by the system, not let go: no microphone, and no call)
            finger(android.view.MotionEvent.ACTION_CANCEL)
            laidOut()
            if (dev.baude.android.Dictating.now != null || dev.baude.android.Voice.call != null) {
                moved += "${prefix}hold: taken away by the system, it started the microphone"
                dev.baude.android.Dictating.cancel()
                dev.baude.android.Voice.stop()
                laidOut()
            }
            var d = dictate()
            state("starting")
            d.onReadyForSpeech(null)
            state("listening")
            d.togglePause()
            state("paused")
            dev.baude.android.Dictating.cancel()
            // (the same words typed, voice off: what the box is like with them in it)
            val said = if (text.isEmpty()) words else "$text $words"
            type(said)
            val after = place()
            type(text)
            d = dictate()
            d.onReadyForSpeech(null)
            d.onPartialResults(heard(words))
            val before = rest
            rest = after
            state("words")
            d.finish {} // (as Send, with nothing sent: its last words still to come)
            state("sending", soon = true)
            dev.baude.android.Dictating.cancel()
            type(text)
            rest = before
            d = dictate()
            d.onReadyForSpeech(null)
            d.onError(android.speech.SpeechRecognizer.ERROR_AUDIO)
            state("error")
            dev.baude.android.Voice.start(activity, chat, chat.hostId)
            val call = checkNotNull(dev.baude.android.Voice.call)
            check(!call.receiving || call.state == "Listening")
            call.state = "Connecting Codex…" // (a host's own first word of it)
            check(!call.receiving)
            state("call-starting")
            call.state = "Listening"
            state("call-listening")
            call.heard = "Could you also group the fixes by area and then put the ones about sync at the top?"
            state("call-words")
            dev.baude.android.Voice.stop()
            settle()
        }
        assertEquals("what voice did to the box", "", moved.joinToString("\n"))
    }

    @Test fun chat() = chatAt("10-chat", "chat")

    @Test fun refusedLiveMode() {
        Mesh.sessions["h1"] = Mesh.sessions["h1"].orEmpty().map {
            if (it.id == "a") Msg.Session.from(it.json().put("mode", "bypassPermissions")
                .put("next_permission_mode", "plan")) else it
        }
        val chat = Mesh.openChat("h1", "a")
        fill(chat)
        val pick = dev.baude.android.ModePick("plan", "bypassPermissions", "claude")
        chat.chrome.modePick = pick
        pick.finish(chat.chrome, Mesh.session("h1", "a"), dev.baude.android.Wording.ChatHeader.agentDeclined)
        render("10-permission-refused") { ChatShell("h1", "a", back = {}, open = { _, _ -> }, feedback = {}, first = "chat") }
    }

    @Test fun deliveryOnHold() {
        Mesh.sessions["h1"] = Mesh.sessions["h1"].orEmpty().map {
            if (it.id == "a") Msg.Session.from(it.json().put("mode", "bypassPermissions")
                .put("delivery_hold", "Inbox replies from “Build machine in the second flo…” and “Review machine in the downstair…” on hold. The senders need different permissions")) else it
        }
        val chat = Mesh.openChat("h1", "a")
        fill(chat)
        render("10-delivery-hold") { ChatShell("h1", "a", back = {}, open = { _, _ -> }, feedback = {}, first = "chat") }
    }

    @Test fun savedPermissionWithError() {
        Mesh.sessions["h1"] = Mesh.sessions["h1"].orEmpty().map {
            if (it.id == "a") Msg.Session.from(it.json().put("mode", "default")
                .put("next_permission_mode", "bypassPermissions")) else it
        }
        val chat = Mesh.openChat("h1", "a")
        fill(chat)
        chat.said.value = dev.baude.android.Wording.ChatTurns.couldntRevert(why = dev.baude.android.Wording.HostStatus.noAnswer)
        render("10-permission-saved") { ChatShell("h1", "a", back = {}, open = { _, _ -> }, feedback = {}, first = "chat") }
    }

    /** The chat with the phone's text at a size whose line is taller than the box's buttons. */
    @Test fun chatLargerText() {
        Settings.textScale.value = 2.0f
        chatAt("10b-chat-larger-text", "chat")
    }

    /** The same with two lines written in the box. */
    @Test fun chatLargerTextTyped() {
        Settings.textScale.value = 2.0f
        val chat = Mesh.openChat("h1", "a")
        fill(chat)
        chat.draft.value = "Group them by area\nand link each item to its PR"
        render("10c-chat-larger-text-typed") { ChatShell("h1", "a", back = {}, open = { _, _ -> }, feedback = {}, first = "chat") }
    }
    /** An archived chat open, its ☰ open: no text box, Read-only session checked and greyed. */
    @Test fun chatArchived() {
        Mesh.sessions["h1"] = Mesh.sessions["h1"].orEmpty().map { if (it.id == "a") Msg.Session.from(it.json().put("archived", true)) else it }
        fill(Mesh.openChat("h1", "a"))
        show { ChatShell("h1", "a", back = {}, open = { _, _ -> }, feedback = {}, first = "chat") }
        tap("Menu")
        layOut()
        screen("10d-chat-archived")
    }
    /** A chat its host lets this phone only read, a permission asked in it, its ☰ open: no text box, the ask's buttons
     * greyed, Read-only session checked and greyed. */
    @Test fun chatReadOnlyMember() {
        val chat = Mesh.openChat("h1", "a")
        fill(chat)
        chat.chrome.writes.value = false
        chat.asks.add(dev.baude.android.Ask("perm-ro", "Bash", org.json.JSONObject().put("command", "make release"), null))
        show { ChatShell("h1", "a", back = {}, open = { _, _ -> }, feedback = {}, first = "chat") }
        laidOut()
        screen("10e-chat-read-only-member")
        tap("Menu")
        layOut()
        screen("10f-chat-read-only-member-menu")
    }
    /** Initials centred in their circles at every size a picture's drawn at, one letter and two. */
    @Test fun avatarInitials() = render("90-avatar-initials") {
        androidx.compose.foundation.layout.Column(androidx.compose.ui.Modifier.padding(16.dp),
            verticalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(8.dp)) {
            for (size in listOf(16, 18, 20, 24, 32, 48)) androidx.compose.foundation.layout.Row(
                horizontalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(8.dp)) {
                for (n in listOf("Release QA", "Fern", "Morning digest", "Juniper")) dev.baude.android.Avatar(n, null, size.dp)
            }
        }
    }
    /** A message between agents, the same bubble at both ends (BaudeInternal#427): this chat's message_chat to another
     * at the left, "to" it at its top; one it was sent "from" another at the right; a long one cut, Show more. */
    @Test fun chatAgentMessages() {
        val chat = Mesh.openChat("h1", "a")
        settle()
        chat.lines.clear()
        val other = Mesh.sessions["h1"]?.firstOrNull { it.id != "a" }?.id ?: "b"
        dev.baude.android.took(chat.calls, chat.lines, Line("call", "", said = org.json.JSONObject().put("id", "m1")
            .put("name", "mcp__mesh__message_chat").put("input", org.json.JSONObject().put("session", other)
                .put("text", "Can you check the roadmap's Q1 dates against the release calendar?").put("wait", false))))
        chat.calls.byId.getValue("m1").result("{\"sent\": true}", false, emptyList())
        chat.lines.add(Line("you", "Can you re-run the nightly build with profiling on and send me the slowest five steps? ".repeat(10), "u1"))
        chat.senders["u1"] = Msg.StoredSender(kind = "bot", name = "Juniper", host = "h1", session = other)
        render("10h-chat-agent-messages") { ChatShell("h1", "a", back = {}, open = { _, _ -> }, feedback = {}, first = "chat") }
    }
    /** A message to another chat that couldn't be sent (#572): its bubble as ever, "couldn't send" on its line, why
     * under it, once, in the error colour; not a red card naming the chat again. */
    @Test fun chatAgentMessageFailed() {
        val chat = Mesh.openChat("h1", "a")
        settle()
        chat.lines.clear()
        val other = Mesh.sessions["h1"]?.firstOrNull { it.id != "a" }?.id ?: "b"
        dev.baude.android.took(chat.calls, chat.lines, Line("call", "", said = org.json.JSONObject().put("id", "m2")
            .put("name", "mcp__mesh__message_chat").put("input", org.json.JSONObject().put("session", other)
                .put("text", "Can you check the roadmap's Q1 dates against the release calendar?"))))
        chat.calls.byId.getValue("m2").result("lost the connection to the host before it answered", true, emptyList())
        render("10i-chat-agent-message-failed") { ChatShell("h1", "a", back = {}, open = { _, _ -> }, feedback = {}, first = "chat") }
    }
    /** MCP tools named: a ToolSearch loading the mesh's tools (its input open), a mesh tool's card, and a Slack
     * connector's tool asking to run, the host's info saying how its tools are named. */
    @Test fun chatMcpNames() {
        Mesh.infos["h1"] = Msg.Info.from(org.json.JSONObject().put("id", "h1").put("name", "workshop").put("tool_names",
            org.json.JSONObject().put("servers", org.json.JSONObject().put("mesh", "Mesh").put("claude_ai_Slack", "Slack"))))
        val chat = Mesh.openChat("h1", "a")
        settle()
        chat.lines.clear()
        fun call(id: String, name: String, input: org.json.JSONObject) = dev.baude.android.took(chat.calls, chat.lines,
            Line("call", "", said = org.json.JSONObject().put("id", id).put("name", name).put("input", input)))
        chat.lines.add(Line("you", "Which of my tasks ran today? Post it to the team channel."))
        call("ts", "ToolSearch", org.json.JSONObject().put("query", "select:mcp__mesh__tasks,mcp__mesh__task_run").put("max_results", 2))
        call("mt", "mcp__mesh__tasks", org.json.JSONObject().put("bot", "a1b2c3"))
        val post = org.json.JSONObject().put("channel_id", "C024BE91L").put("message", "Two tasks ran today: nightly tests and the weekly report.")
        call("sl", "mcp__claude_ai_Slack__slack_send_message", post)
        chat.calls.byId.getValue("ts").result("Loaded 2 tools", false, emptyList())
        chat.calls.byId.getValue("mt").result("[]", false, emptyList())
        chat.calls.byId.getValue("ts").inputOpen = true
        chat.calls.opened["ts"] = true
        chat.asks.add(dev.baude.android.Ask("perm-sl", "mcp__claude_ai_Slack__slack_send_message", post, "sl"))
        show { ChatShell("h1", "a", back = {}, open = { _, _ -> }, feedback = {}, first = "chat") }
        laidOut()
        screen("10g-chat-mcp-names")
    }
    @Test fun chatMeta() = render("11-chat-meta") { dev.baude.android.MetaScreen({}, { _, _ -> }) } // (Meta on its own, from Home: #428)
    @Test fun chatSubagents() = chatAt("12-chat-subagents", "agents")
    // (Meta's forms, cards in its conversation: one brought up, filled by Meta, submitted; another scrolled past,
    // pinned at the top, its long-press menu, and unpinned)
    @Test fun metaForms() {
        val m = dev.baude.android.Meta
        val tools = dev.baude.android.MetaTools
        m.host.value = "h1"
        m.chat.hostId = "h1"
        fun asked(text: String) = m.chat.lines.add(Line("you", text, java.util.UUID.randomUUID().toString()))
        fun called(name: String, args: org.json.JSONObject): String {
            val key = "c${m.calls.size + 1}"
            val call = dev.baude.android.MetaCall(key, key, "mcp__meta__$name", args)
            m.calls[key] = call
            m.chat.lines.add(Line("metacall", key))
            var said = ""
            tools.call(name, args, call) { t, e -> said = t; call.state = if (e) "error" else "done"; call.result = t }
            androidx.compose.runtime.snapshots.Snapshot.sendApplyNotifications() // (what it changed: composed again)
            settle()
            return said
        }
        HomePrefs.made.clear()
        asked("Make a group for the seedling chats")
        called("open_form", org.json.JSONObject().put("form", "new_group"))
        val id = tools.forms.keys.first()
        val chat = Mesh.openChat("h1", "a")
        fill(chat)
        show { dev.baude.android.MetaScreen({}, { _, _ -> }) }
        screen("100-meta-form-open")
        called("fill_form", org.json.JSONObject().put("id", id).put("values", org.json.JSONObject().put("name", "Seedlings")))
        m.chat.lines.add(Line("bot", "The form is up with the name. Press Create to make it."))
        androidx.compose.runtime.snapshots.Snapshot.sendApplyNotifications()
        settle()
        screen("101-meta-form-filled")
        tap(dev.baude.android.Wording.Common.create)
        screen("102-meta-form-submitted")
        asked("Start a chat on workshop to plan the watering")
        called("open_form", org.json.JSONObject().put("form", "spawn_agent").put("values",
            org.json.JSONObject().put("prompt", "Plan the watering for the garden")))
        for (i in 1..10) m.chat.lines.add(Line("bot", "Pick where it runs and press Start. The folder is the one last used " +
            "on workshop, and the group is left empty, so it's listed with no group. ($i)"))
        androidx.compose.runtime.snapshots.Snapshot.sendApplyNotifications()
        laidOut() // (followed to its end, as a chat read to its end is)
        screen("103-meta-form-pinned")
        longPress(dev.baude.android.Wording.Meta.unpin)
        laidOut()
        withMenus("104-meta-form-pin-menu")
        tap(dev.baude.android.Wording.Meta.unpin)
        screen("105-meta-form-unpinned")
    }

    @Test fun chatProcesses() = chatAt("13-chat-processes", "processes")
    @Test fun chatSideQuestions() = chatAt("14-chat-side-questions", "btw")
    @Test fun chatArtifacts() = chatAt("15-chat-artifacts", "artifacts")

    /** A Codex chat that made a ChatGPT Site, and linked a Claude artifact: what it said, and both on its Artifacts page
     * (BaudeInternal#812). */
    @Test fun chatSite() = siteAt("15-chat-site", "chat")
    @Test fun chatSiteArtifacts() = siteAt("15-chat-site-artifacts", "artifacts")

    private fun siteAt(name: String, page: String) {
        val site = "https://garden-planner-12.example-0001.chatgpt.site"
        fun row(type: String, block: org.json.JSONObject) = org.json.JSONObject().put("type", type).put("uuid", "u${block.hashCode()}")
            .put("message", org.json.JSONObject().put("content", org.json.JSONArray().put(block)))
        fun call(id: String, action: String, input: org.json.JSONObject, said: String) = listOf(
            row("assistant", org.json.JSONObject().put("type", "tool_use").put("id", id).put("name", "mcp__codex_apps__sites.$action").put("input", input)),
            row("user", org.json.JSONObject().put("type", "tool_result").put("tool_use_id", id).put("content", said)))
        val rows = call("s1", "create_site", org.json.JSONObject().put("title", "Garden planner").put("slug", "garden-planner-12"), "Site created.") +
            call("s2", "get_deployment_status", org.json.JSONObject(), "Site URL: $site") +
            row("assistant", org.json.JSONObject().put("type", "text").put("text", "Your planner is up: $site\n\n- [Plan the beds]($site/beds.html) by week\n" +
                "- [Open the planner]($site) on any device\n\nIt uses the figures in https://claude.ai/artifact/harvest-by-week"))
        val chat = Mesh.openChat("h1", "a")
        chat.lines.add(Line("you", "Make my garden planner a ChatGPT Site"))
        for (line in dev.baude.android.parse(rows.joinToString("\n", postfix = "\n").toByteArray())) {
            Mesh.noted(chat, line)
            if (line.kind == "bot") chat.lines.add(line)
        }
        render(name) { ChatShell("h1", "a", back = {}, open = { _, _ -> }, feedback = {}, first = page) }
    }
    @Test fun chatFiles() = chatAt("16-chat-files", "files")
    @Test fun chatGit() = chatAt("17-chat-git", "git")
    @Test fun chatSignal() = chatAt("18-chat-signal", "signal")

    /** A Bot's page changed on the phone and by the Bot: both versions, what differs in them marked. */
    private fun docConflict(name: String) {
        val lines = listOf("# Release plan", "", "Ship the phone build on Friday.") +
            (1..24).map { "Step $it of the checklist is the same in both." } + listOf("", "Ask Ada before the announcement.")
        val d = dev.baude.android.DocsState.of("h1", "conflict")
        d.pages = listOf("Home", "Plan")
        d.doc = "Plan"
        d.refresh {}
        val page = d.current!!
        page.accept(dev.baude.android.DocVersion(lines.joinToString("\n"), lines.joinToString("\n"), "1"))
        page.text = lines.joinToString("\n").replace("Friday", "Monday").replace("Ask Ada", "Ask Ada and Grace")
        page.seen = page.text
        page.edits = 1
        page.conflict = dev.baude.android.DocVersion(lines.joinToString("\n").replace("Friday", "Thursday") + "\nThe notes are in Work.", "", "2", "edited")
        show { dev.baude.android.MemoryPage("h1", "conflict", false) }
        repeat(10) { Thread.sleep(20); laidOut() } // (what differs is found off the main thread)
        page.saving = false // (asked of the host again as the page shows, which there's none of here to answer)
        laidOut()
        screen(name)
    }
    @Test fun botDocConflict() = docConflict("05zc-bot-doc-conflict")
    @Test @Config(qualifiers = "+land") fun botDocConflictLand() = docConflict("05zd-bot-doc-conflict-land")

    // (the phone turned on its side: the chat, and Meta, their pickers in the bar; then side by side, the bar's
    // side panel toggle pressed: Meta, or the Subagents page, beside the chat)
    @Test @Config(qualifiers = "+land") fun landChat() = chatAt("30-land-chat", "chat")
    @Test @Config(qualifiers = "+land") fun landMeta() = render("31-land-meta") { dev.baude.android.MetaScreen({}, { _, _ -> }) }
    @Test @Config(qualifiers = "+land") fun landSplit() = chatAt("32-land-split-meta", "chat", split = true)
    @Test @Config(qualifiers = "+land") fun landSplitAgents() = chatAt("33-land-split-subagents", "agents", split = true)
    @Test @Config(qualifiers = "+land") fun landSplitInset() { // (3-button navigation down the right edge, a camera hole at the left)
        insets = androidx.core.graphics.Insets.of(72, 0, 144, 0)
        chatAt("35-land-split-side-insets", "chat", split = true)
    }
    @Test @Config(qualifiers = "+land") fun landSplitWider() { // (the rule dragged left: the pages wider)
        Settings.panelWidth.value = 420f
        chatAt("34-land-split-dragged", "processes", split = true)
    }

    // (a turn on workshop whose sign-in ran out, as claude says it: its card in place of the error, then signing in
    // again from it: the sign-in page's link, then signed in, with Send again)
    @Test fun chatLoginExpired() = loginAt("19a-chat-login-expired")
    @Test fun chatLoginPage() = loginAt("19b-chat-login-page", then = { stage.value = "page"; url.value = "https://claude.ai/oauth/authorize?code=true" })
    @Test fun chatLoginSigned() = loginAt("19c-chat-login-signed", then = { stage.value = "signed"; said.value = "ada@example.com (Example Org · team)" })

    // (signed in while another turn runs: its claude there started again once that turn's over, not under it)
    @Test fun chatLoginSignedWorking() = loginAt("19d-chat-login-signed-working", working = true) {
        stage.value = "signed"; said.value = "ada@example.com (Example Org · team)"
    }

    // (a chat under workshop's Claude account Work whose turn failed to sign in: Sign in, which signs in to Work's own
    // folder there, not the CLI's own sign-in)
    @Test fun chatLoginAccount() = loginAt("19e-chat-login-account", account = true)

    private fun loginAt(name: String, working: Boolean = false, account: Boolean = false,
                        then: dev.baude.android.Login.() -> Unit = {}) {
        if (account) Mesh.sessions["h1"] = Mesh.sessions["h1"].orEmpty().map {
            if (it.id == "b") Msg.Session.from(it.json().put("account", WORK)) else it
        }
        val chat = Mesh.openChat("h1", "b")
        if (working) chat.thinking.value = true
        val asked = "Why is the release build twice as slow as last week's?"
        chat.lines.addAll(listOf(Line("you", asked), Line("error", EXPIRED)))
        chat.chrome.turnSent = asked to emptyList() // (sent from this phone)
        val said = org.json.JSONObject().put("type", "result").put("subtype", "success").put("is_error", true)
            .put("result", EXPIRED)
        dev.baude.android.chrome(chat)("h1", org.json.JSONObject().put("op", "claude").put("session", "b").put("msg", said))
        chat.lines.mapNotNull { dev.baude.android.Logins.all[it.text].takeIf { _ -> it.kind == "login" } }.forEach { it.then() }
        render(name) { ChatShell("h1", "b", back = {}, open = { _, _ -> }, feedback = {}, first = "chat") }
    }

    // (Claude's own events in a turn, as its host passes them on: a commit and a push it saw, a commit in another
    // folder, its background agents stopped, a notification, a warning, and events a chat says nothing of; each said
    // as claude_events has it, no raw names; then notes the chat makes itself)
    @Test fun chatClaudeEvents() {
        val chat = Mesh.openChat("h1", "b")
        chat.lines.add(Line("you", "Fix the login timeout, commit it and push the branch."))
        fun event(subtype: String, vararg fields: Pair<String, String>) {
            val said = org.json.JSONObject().put("type", "system").put("subtype", subtype)
            for ((k, v) in fields) said.put(k, v)
            dev.baude.android.chrome(chat)("h1", org.json.JSONObject().put("op", "claude").put("session", "b").put("msg", said))
        }
        event("vcs_state_changed", "kind" to "commit", "branch" to "fix/login-timeout")
        event("vcs_state_changed", "kind" to "push", "branch" to "fix/login-timeout")
        event("vcs_state_changed", "kind" to "commit", "branch" to "docs/readme", "cwd" to "/work/docs-tree")
        event("agents_killed")
        event("notification", "text" to "Fast mode is off until 5pm")
        event("permission_retry", "content" to "Retrying Bash with the permission you gave", "level" to "warning")
        event("instruction_size_warning", "content" to "", "level" to "warning")
        event("hook_progress", "content" to "Running the pre-commit hook", "level" to "info")
        event("made_up_event")
        chat.lines.add(Line("bot", "Committed the fix and pushed the branch."))
        chat.lines.add(Line("note", dev.baude.android.Wording.ChatHeader.modelNote(name = "Opus 4.7")))
        chat.lines.add(Line("note", dev.baude.android.Wording.ToolCalls.deniedTool(tool = "Bash")))
        chat.lines.add(Line("note", dev.baude.android.Wording.ChatNotes.interrupted))
        render("19f-chat-claude-events") { ChatShell("h1", "b", back = {}, open = { _, _ -> }, feedback = {}, first = "chat") }
    }

    // (the chat's model button pressed: Claude's models, workshop's own Ollama models, and studio's, another member of
    // the mesh: its Ollama models, one of them workshop's too, its MLX model and its Apple model; more than fit)
    @Test fun chatModelPicker() {
        meshModels()
        val chat = Mesh.openChat("h1", "a")
        fill(chat)
        show { ChatShell("h1", "a", back = {}, open = { _, _ -> }, feedback = {}) }
        tap("Opus 5.5")
        laidOut()
        withMenus("20-chat-model-picker")
        scrollUnder("Qwen") // (the list's end: the mesh's others)
        laidOut()
        withMenus("21-chat-model-picker-end")
    }

    // (a chat on Antigravity's Claude Opus 5.5, its model button pressed: Claude's models, Codex's and Antigravity's, every
    // Antigravity one under Antigravity with its logo, whatever it's called)
    @Test fun chatModelPickerAntigravity() {
        val conn = Mesh.conn("h1")!!
        val init = org.json.JSONObject(conn.info!!.init!!.toString())
        val listed = init.getJSONArray("models")
        for ((value, name) in listOf("default" to "Default (recommended)", "codex/default" to "Codex (default model)",
                "codex/gpt-5.4-codex" to "GPT 5.4 Codex", "codex/gpt-5.4" to "GPT 5.4",
                "antigravity/default" to "Antigravity (default model)", "antigravity/gemini-4-hydrogen" to "Gemini 4 Hydrogen",
                "antigravity/gemini-3.8-flash" to "Gemini 3.8 Flash", "antigravity/gemini-pro-orchestrator" to "Gemini Pro Orchestrator",
                "antigravity/claude-opus-5-5" to "Claude Opus 5.5"))
            listed.put(org.json.JSONObject().put("value", value).put("displayName", name))
        conn.info = Msg.Info(id = "h1", name = "workshop", home = "/home/dev", init = init,
            models = (0 until listed.length()).map { Msg.ListedModel.from(listed.getJSONObject(it)) })
        Mesh.sessions["h1"] = Mesh.sessions["h1"].orEmpty().map {
            if (it.id == "a") Msg.Session.from(it.json().put("model", "antigravity/claude-opus-5-5")) else it }
        val chat = Mesh.openChat("h1", "a")
        fill(chat)
        show { ChatShell("h1", "a", back = {}, open = { _, _ -> }, feedback = {}) }
        tap("Claude Opus 5.5")
        laidOut()
        withMenus("20a-chat-model-picker-antigravity")
    }

    // (a chat on Claude's model whose host keeps two Claude subscriptions, Personal (the chat's) and Work: the provider
    // picker beside the model lists them by name, pressed)
    @Test fun chatSubscriptions() {
        val chat = Mesh.openChat("h1", "a")
        fill(chat)
        val subs = listOf(Msg.Account(id = "w1", provider = "claude", name = "Work Account", kind = "folder"))
        dev.baude.android.HostSubscriptions.listed["h1"] = subs
        show { ChatShell("h1", "a", back = {}, open = { _, _ -> }, feedback = {}) }
        laidOut()
        screen("20s-chat-subscriptions")
        tap("CLI default")
        laidOut()
        withMenus("20t-chat-subscriptions-open")
    }

    // (a chat on Work Account, disabled on its host: the banner says so, its send button off)
    @Test fun chatSubscriptionDisabled() {
        val chat = Mesh.openChat("h1", "a")
        fill(chat)
        val subs = listOf(Msg.Account(id = "w1", provider = "claude", name = "Work Account", kind = "folder"))
        dev.baude.android.HostSubscriptions.listed["h1"] = subs
        Mesh.sessions["h1"] = Mesh.sessions["h1"].orEmpty().map {
            if (it.id == "a") Msg.Session.from(it.json().put("account", subs[0].json()).put("account_disabled", true).put("state", "idle")) else it }
        chat.busy.value = false
        chat.thinking.value = false
        show { ChatShell("h1", "a", back = {}, open = { _, _ -> }, feedback = {}) }
        laidOut()
        screen("20v-chat-subscription-disabled")
    }

    // (a chat whose turn the five-hour limit stopped, on a subscription that resumes it: when, and Cancel, at its end)
    @Test fun chatLimitResume() {
        val chat = Mesh.openChat("h1", "a")
        chat.lines.addAll(listOf(Line("you", "Refactor the parser into a tokenizer and a parser"),
            Line("bot", "You've hit your 5-hour limit · resets 4:08pm (Europe/Dublin)")))
        val at = java.time.LocalDate.now().atTime(16, 9).atZone(java.time.ZoneId.systemDefault()).toEpochSecond()
        Mesh.sessions["h1"] = Mesh.sessions["h1"].orEmpty().map {
            if (it.id == "a") Msg.Session.from(it.json().put("resume_at", at).put("state", "idle")) else it }
        chat.busy.value = false
        chat.thinking.value = false
        show { ChatShell("h1", "a", back = {}, open = { _, _ -> }, feedback = {}) }
        laidOut()
        screen("20w-chat-limit-resume")
    }

    // (the same chat on the added account: CLI default still listed, to go back to)
    @Test fun chatSubscriptionsOnAccount() {
        val chat = Mesh.openChat("h1", "a")
        fill(chat)
        val subs = listOf(Msg.Account(id = "w1", provider = "claude", name = "Work Account", kind = "folder"))
        dev.baude.android.HostSubscriptions.listed["h1"] = subs
        Mesh.sessions["h1"] = Mesh.sessions["h1"].orEmpty().map {
            if (it.id == "a") Msg.Session.from(it.json().put("account", subs[0].json())) else it }
        show { ChatShell("h1", "a", back = {}, open = { _, _ -> }, feedback = {}) }
        laidOut()
        tap("Work Account")
        laidOut()
        withMenus("20u-chat-subscriptions-on-account")
    }

    // (Settings → Meta's Intelligence, and the New session dialog's model, pressed: the menu under the button or, with
    // less room there than the list takes, over it; then Meta's Intelligence card as the page's last row, the list above it)
    @Test fun metaModelPicker() {
        meshModels()
        dev.baude.android.Meta.host.value = "h1"
        show { SettingsScreen({}, {}) }
        tap("Haiku 4.5")
        laidOut()
        withMenus("22-settings-meta-intelligence")
    }

    @Test fun spawnAgentModelPicker() {
        meshModels()
        spawnForm()
        tap("Its default model")
        laidOut()
        withMenus("23-spawn-agent-model-picker")
    }

    @Test fun metaCardModelPicker() {
        meshModels()
        dev.baude.android.Meta.host.value = "h1"
        val pane = dev.baude.android.MenuPane()
        show {
            androidx.compose.runtime.CompositionLocalProvider(dev.baude.android.LocalMenuPane provides pane) {
                androidx.compose.foundation.layout.Box(androidx.compose.ui.Modifier.fillMaxSize()) {
                    androidx.compose.foundation.layout.Column(androidx.compose.ui.Modifier.align(androidx.compose.ui.Alignment.BottomCenter)
                        .padding(bottom = 100.dp)) {
                        dev.baude.android.BoxedList(listOf(Unit), "") { dev.baude.android.IntelligenceRow() }
                    }
                    dev.baude.android.MenuPaneLayer(pane)
                }
            }
        }
        tap("Haiku 4.5")
        laidOut()
        withMenus("24-meta-card-model-picker")
    }

    /** What scrolls around text (a list with it in) scrolled to its end. */
    private fun scrollUnder(text: String, by: Float = 100_000f) {
        fun roots(v: android.view.View): List<androidx.compose.ui.node.RootForTest> = when (v) {
            is androidx.compose.ui.node.RootForTest -> listOf(v)
            is android.view.ViewGroup -> (0 until v.childCount).flatMap { roots(v.getChildAt(it)) }
            else -> emptyList()
        }
        fun all(n: androidx.compose.ui.semantics.SemanticsNode): List<androidx.compose.ui.semantics.SemanticsNode> =
            listOf(n) + n.children.flatMap { all(it) }
        val list = windows().flatMap(::roots).flatMap { all(it.semanticsOwner.unmergedRootSemanticsNode) }.last { n ->
            n.config.contains(androidx.compose.ui.semantics.SemanticsActions.ScrollBy) && all(n).any {
                it.config.getOrElse(androidx.compose.ui.semantics.SemanticsProperties.Text) { emptyList() }.any { t -> t.text == text }
            }
        }
        list.config[androidx.compose.ui.semantics.SemanticsActions.ScrollBy].action!!.invoke(0f, by)
        settle()
    }

    /** Scrolled so the text's top is near the top of the screen (scrollUnder, by as far as it is from there). */
    private fun scrollToTop(text: String, above: Float = 200f) {
        fun roots(v: android.view.View): List<androidx.compose.ui.node.RootForTest> = when (v) {
            is androidx.compose.ui.node.RootForTest -> listOf(v)
            is android.view.ViewGroup -> (0 until v.childCount).flatMap { roots(v.getChildAt(it)) }
            else -> emptyList()
        }
        fun all(n: androidx.compose.ui.semantics.SemanticsNode): List<androidx.compose.ui.semantics.SemanticsNode> =
            listOf(n) + n.children.flatMap { all(it) }
        val top = windows().flatMap(::roots).flatMap { all(it.semanticsOwner.unmergedRootSemanticsNode) }.first { n ->
            n.config.getOrElse(androidx.compose.ui.semantics.SemanticsProperties.Text) { emptyList() }.any { it.text == text }
        }.positionInRoot.y // (unclipped: boundsInRoot is cut to what shows)
        scrollUnder(text, top - above)
    }

    /** The windows up now (the screen's, and a menu's over it), as WindowManager has them, the screen's first. */
    private fun windows(): List<android.view.View> {
        val wm = Class.forName("android.view.WindowManagerGlobal").getMethod("getInstance").invoke(null)
        @Suppress("UNCHECKED_CAST")
        val views = wm.javaClass.getDeclaredField("mViews").apply { isAccessible = true }.get(wm) as List<android.view.View>
        return views.drop(views.indexOf(activity.window.decorView))
    }

    /** Each window laid out and composed again till what its layout says (where a pane or a menu goes) has been read:
     * the rig lays a window out only as it's drawn. */
    private fun laidOut() = repeat(3) {
        for (v in windows()) if (v.width > 0 && v.height > 0)
            v.draw(android.graphics.Canvas(android.graphics.Bitmap.createBitmap(v.width, v.height, android.graphics.Bitmap.Config.ARGB_8888)))
        androidx.compose.runtime.snapshots.Snapshot.sendApplyNotifications()
        settle()
    }

    /** The screen with the menus that are up drawn over it, each where its window is. */
    private fun withMenus(name: String) {
        val root = activity.window.decorView
        val bitmap = android.graphics.Bitmap.createBitmap(root.width, root.height, android.graphics.Bitmap.Config.ARGB_8888)
        val canvas = android.graphics.Canvas(bitmap)
        for (v in windows()) {
            val lp = v.layoutParams as? android.view.WindowManager.LayoutParams
            canvas.save()
            if (v !== root && lp != null) canvas.translate(lp.x.toFloat(), lp.y.toFloat())
            v.draw(canvas)
            canvas.restore()
        }
        java.io.File("$shots").mkdirs()
        java.io.File("$shots/$name.png").outputStream().use {
            bitmap.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it)
        }
    }

    /** workshop's own Ollama (eight models), and studio in its mesh: an Ollama (llama3.2:3b, gpt-oss:20b, and
     * qwen3:8b, as workshop has it), MLX (a Mistral) and Apple's model. */
    private fun meshModels() {
        val conn = Mesh.conn("h1")!!
        fun m(value: String, id: String? = null, name: String = id ?: value, window: Long? = null) =
            Msg.ProviderModel(value = value, id = id, displayName = name, window = window)
        val own = listOf("qwen3:8b" to 40960L, "qwen3:30b" to 40960L, "gemma3:4b" to 32768L, "gemma3:12b" to 32768L,
            "llama3.1:8b" to 131072L, "deepseek-r1:8b" to 131072L, "mistral:7b" to 32768L, "phi4:14b" to 16384L)
            .map { (id, w) -> m("ollama/$id", id, window = w) }
        val init = conn.info!!.init!!
        val listed = org.json.JSONArray(init.getJSONArray("models").toString())
        for (x in own) listed.put(org.json.JSONObject().put("value", x.value).put("displayName", x.displayName))
        val studio = Msg.Member(id = "5c0ffee0-0000-4000-8000-000000000002", name = "studio", providers = listOf(
            Msg.Provider(id = "ollama", kind = "ollama", name = "Ollama", http = true, models = listOf(
                m("llama3.2:3b", "llama3.2:3b", window = 131072), m("gpt-oss:20b", "gpt-oss:20b", window = 131072),
                m("qwen3:8b", "qwen3:8b", window = 40960))),
            Msg.Provider(id = "mlx", kind = "mlx", name = "MLX", http = false, models = listOf(
                m("mlx-community/Mistral-7B-Instruct-v0.3-4bit", name = "Mistral-7B-Instruct-v0.3-4bit"))),
            Msg.Provider(id = "apple", kind = "apple", name = "Apple", http = false, models = listOf(
                m("apple", name = "Apple Foundation Model")))))
        conn.info = Msg.Info(id = "h1", name = "workshop", home = "/home/dev", init = org.json.JSONObject(init.toString())
            .put("models", listed), models = (0 until listed.length()).map { Msg.ListedModel.from(listed.getJSONObject(it)) },
            providers = listOf(Msg.Provider(id = "ollama", kind = "ollama", name = "Ollama", http = true, models = own)),
            mesh = Msg.MeshView(members = listOf(Msg.Member(id = "h1", name = "workshop"), studio)))
    }

    /** The launcher's icon (mipmap ic_launcher, made of schema/icons/apps), as a launcher draws it: in its colours, then
     * themed (Android 13's: its monochrome layer on the system palette's colours, as Launcher3 takes them), each at
     * 192 px on the theme's background. */
    @Test fun launcherIcon() {
        val icon = activity.getDrawable(dev.baude.android.R.mipmap.ic_launcher) as android.graphics.drawable.AdaptiveIconDrawable
        val dark = theme == "dark"
        val bg = activity.getColor(if (dark) android.R.color.system_neutral1_800 else android.R.color.system_accent1_100)
        val fg = activity.getColor(if (dark) android.R.color.system_accent1_100 else android.R.color.system_neutral2_700)
        val themed = android.graphics.drawable.AdaptiveIconDrawable(android.graphics.drawable.ColorDrawable(bg),
            icon.monochrome!!.mutate().apply { setTint(fg) })
        val (px, gap) = 192 to 32
        val bitmap = android.graphics.Bitmap.createBitmap(2 * px + 3 * gap, px + 2 * gap, android.graphics.Bitmap.Config.ARGB_8888)
        val canvas = android.graphics.Canvas(bitmap)
        canvas.drawColor(if (dark) 0xFF242424.toInt() else 0xFFFAFAFA.toInt())
        for ((i, d) in listOf(icon, themed).withIndex()) {
            d.setBounds(gap + i * (px + gap), gap, gap + i * (px + gap) + px, gap + px)
            d.draw(canvas)
        }
        java.io.File("$shots").mkdirs()
        java.io.File("$shots/42-launcher-icon.png").outputStream().use {
            bitmap.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it)
        }
    }

    /** The fixture chat ("Tidy the release notes") open at page, its host up: what was said in it, its subagents,
     * side questions and artifacts. */
    private fun chatAt(name: String, page: String, split: Boolean = false) {
        val chat = Mesh.openChat("h1", "a")
        fill(chat)
        if (!split) return render(name) { ChatShell("h1", "a", back = {}, open = { _, _ -> }, feedback = {}, first = page) }
        show { ChatShell("h1", "a", back = {}, open = { _, _ -> }, feedback = {}, first = page) }
        tap(dev.baude.android.Wording.SidePanel.toggleTip)
        activity.window.decorView.captureRoboImage("$shots/$name.png")
    }

    private fun fill(chat: Chat) {
        chat.lines.addAll(listOf(
            Line("you", "Tidy the release notes for 0.9: group them by area and drop the internal ones."),
            Line("tool", "Read CHANGELOG.md"),
            Line("tool", "Bash git log --oneline v0.8..HEAD"),
            Line("bot", "Here's a tidier draft, grouped by area:\n\n**Sync**\n- Uploads resume after a dropped " +
                "connection\n- Faster first sync on large folders\n\n**Settings**\n- A larger default size on phones\n\n" +
                "I left out the three internal refactors. Want me to write it to `CHANGELOG.md`?"),
            Line("you", "Yes, and link each item to its PR."),
            Line("tool", "Edit CHANGELOG.md"),
        ))
        chat.agents.addAll(listOf(
            Subagent("t1", "Find each item's PR", "general-purpose", "Match each changelog line to its pull request")
                .apply { activity.value = "Searching merged pull requests" },
            Subagent("t2", "Check the links", "general-purpose", "Open every link in the notes").apply { status.value = "completed" },
            Subagent("t3", "Spell-check the notes", "general-purpose", "Spell-check CHANGELOG.md").apply { status.value = "failed" },
        ))
        chat.btw.addAll(listOf(
            SideQuestion("Is 0.9 a minor or a patch release?").apply {
                status.value = "done"
                thread.add(Line("bot", "Minor: it adds resumable uploads, a new feature."))
            },
            SideQuestion("Which PRs touched sync?").apply { status.value = "running" },
        ))
        chat.artifacts.addAll(listOf(
            Artifact("https://claude.ai/artifact/release-notes", "Release notes 0.9", icon = "doc",
                description = "The notes as they'll be published"),
            Artifact("https://claude.ai/artifact/sync-times", "First sync times", icon = "chart",
                description = "Before and after, by folder size"),
        ))
    }

    /** A message of yours tapped: its revert button beside its last line. Then a queued one tapped: its ✕, ↑ and
     * revert beside its last line. */
    @Test fun chatMessageTapped() = messageTapped("")

    /** The same with the phone's text at its larger size. */
    @Test fun chatMessageTappedLarger() {
        Settings.textScale.value = 1.3f
        messageTapped("-larger")
    }

    private fun messageTapped(suffix: String) {
        val chat = Mesh.openChat("h1", "a")
        chat.lines.addAll(listOf(
            Line("you", "Tidy the release notes for 0.9.", uuid = "u1"),
            Line("bot", "Here's a tidier draft, grouped by area. Want me to write it to `CHANGELOG.md`?"),
            Line("you", "Yes, and link each item to its PR. Keep the sync items first, then settings, and leave the " +
                "internal refactors out.", uuid = "u2"),
            Line("tool", "Edit CHANGELOG.md"),
        ))
        chat.loaded.value = true
        chat.queued.add(dev.baude.android.Queued("Then tag the release as v0.9.0 and push the tag.", emptyList()))
        show { ChatShell("h1", "a", back = {}, open = { _, _ -> }, feedback = {}) }
        press("Keep the sync items first")
        repeat(20) { frame() } // (the buttons' fade finished)
        activity.window.decorView.captureRoboImage("$shots/40-chat-message-tapped$suffix.png")
        press("Then tag the release")
        repeat(20) { frame() }
        activity.window.decorView.captureRoboImage("$shots/41-chat-queued-tapped$suffix.png")
    }

    /** A chat opened again whose draft's pictures can't be read any more: said, and what was queued with them waiting. */
    @Test fun chatQueuePictureLost() {
        val chat = Mesh.openChat("h1", "a")
        chat.lines.addAll(listOf(Line("you", "Tidy the release notes for 0.9.", uuid = "u1"),
            Line("bot", "Here's a tidier draft, grouped by area. Want me to write it to `CHANGELOG.md`?")))
        chat.loaded.value = true
        val why = dev.baude.android.unreadable("Screenshot 1.png")
        chat.said.value = why
        chat.queued.add(dev.baude.android.Queued("", emptyList(), "q1", offline = true, failed = why))
        chat.queued.add(dev.baude.android.Queued("Is this the page you mean?", emptyList(), "q2", offline = true, failed = why))
        show { ChatShell("h1", "a", back = {}, open = { _, _ -> }, feedback = {}) }
        repeat(20) { frame() }
        activity.window.decorView.captureRoboImage("$shots/52-chat-queue-picture-lost.png")
    }

    /** A chat at a turn with two messages queued under it, another chat opened, then the first again: its queue as it
     * was left. */
    @Test fun chatQueueKept() {
        val sid = androidx.compose.runtime.mutableStateOf("a")
        queueThenLeave(sid)
        switch(sid, "a")
        chatSoFar(Mesh.open!!)
        repeat(20) { frame() }
        activity.window.decorView.captureRoboImage("$shots/50-chat-queue-kept.png")
    }

    /** The same, its turn then ending while the other chat's open (its host lists it idle): what was queued sent to it
     * then (by the input its host takes), and in its conversation as it's opened again. */
    @Test fun chatQueueSentElsewhere() {
        val sent = ArrayList<org.json.JSONObject>()
        FixtureConnection.up(activity, Mesh.hosts.first()) { m ->
            if (m.optString("op") == "input" && m.optJSONObject("msg")?.optString("type") == "user")
                org.json.JSONObject().put("op", "accepted").also { sent.add(m) } else null }
        val sid = androidx.compose.runtime.mutableStateOf("a")
        queueThenLeave(sid)
        val listed = org.json.JSONObject().put("op", "sessions").put("sessions", org.json.JSONArray(Mesh.sessions["h1"]!!.map {
            it.json().apply { if (it.id == "a") put("state", "idle") } }))
        Mesh::class.java.getDeclaredMethod("heard", dev.baude.android.Connection::class.java, org.json.JSONObject::class.java)
            .apply { isAccessible = true }.invoke(Mesh, Mesh.states["h1"], listed)
        repeat(10) {
            settle()
            Thread.sleep(100) // (the message made off the main thread)
        }
        switch(sid, "a")
        val chat = Mesh.open!!
        chatSoFar(chat)
        for (m in sent) { // (as its transcript has it now)
            val blocks = m.getJSONObject("msg").getJSONObject("message").getJSONArray("content")
            val text = (0 until blocks.length()).map { blocks.getJSONObject(it) }.filter { it.optString("type") == "text" }
                .joinToString("\n\n") { it.optString("text") }
            chat.lines.add(Line("you", text, uuid = m.getJSONObject("msg").optString("uuid")))
            chat.lines.add(Line("bot", "On it: done."))
        }
        repeat(20) { frame() }
        activity.window.decorView.captureRoboImage("$shots/50b-chat-queue-sent-elsewhere.png")
    }

    /** A chat at a turn with two messages another head queued (its host's queue, given as it's attached): drawn under
     * it as queued here; then one taken out on the phone (its ✕), dropped from its host's queue too. */
    @Test fun chatQueueFromHost() {
        val ops = ArrayList<org.json.JSONObject>()
        fun turn(id: String, text: String) = org.json.JSONObject().put("id", id).put("text", text).put("content", text)
        val queue = org.json.JSONObject().put("rev", 2).put("upto", org.json.JSONObject.NULL).put("turns", org.json.JSONArray(listOf(
            turn("6b0e3a4c-1d2f-4a5b-8c9d-0e1f2a3b4c5d", "Then tag the release as v0.9.0."),
            turn("7c1f4b5d-2e3a-4b6c-9d0e-1f2a3b4c5d6e", "And push the tag to origin."))))
        FixtureConnection.up(activity, Mesh.hosts.first()) { m ->
            ops.add(m)
            when (m.optString("op")) {
                "attach" -> org.json.JSONObject().put("op", "attached").put("writes", true).put("queue", queue)
                    .put("session", Mesh.sessions["h1"]!!.first { it.id == "a" }.json().put("state", "working"))
                else -> null
            }
        }
        Mesh.drafts.clear()
        show { ChatShell("h1", "a", back = {}, open = { _, _ -> }, feedback = {}) }
        chatSoFar(Mesh.open!!)
        repeat(20) { frame() }
        activity.window.decorView.captureRoboImage("$shots/50c-chat-queue-from-host.png")
        Mesh.open!!.queued.firstOrNull()?.let { dev.baude.android.Queue.drop(Mesh.open!!, it) }
        repeat(20) { frame() }
        activity.window.decorView.captureRoboImage("$shots/50d-chat-queue-from-host-dropped.png")
    }

    /** Chat a's conversation as its host has it: a long turn begun. */
    private fun chatSoFar(chat: Chat) {
        chat.lines.addAll(listOf(Line("you", "Tidy the release notes for 0.9.", uuid = "u1"),
            Line("bot", "Going through the notes now.")))
        chat.loaded.value = true
    }

    /** Chat a open (sid's), at a turn, two messages sent meanwhile (queued under it), then chat b opened. */
    private fun queueThenLeave(sid: androidx.compose.runtime.MutableState<String>) {
        Mesh.drafts.clear() // (none another screen left)
        show { androidx.compose.runtime.key(sid.value) { ChatShell("h1", sid.value, back = {}, open = { _, _ -> }, feedback = {}) } }
        val chat = Mesh.open!!
        chatSoFar(chat)
        dev.baude.android.Queue.submit(chat, true, "Then tag the release as v0.9.0.", emptyList())
        dev.baude.android.Queue.submit(chat, true, "And push the tag to origin.", emptyList())
        repeat(10) { frame() }
        switch(sid, "b")
    }

    /** The chat shown (sid's) switched to another, as opening it from the list does. */
    private fun switch(sid: androidx.compose.runtime.MutableState<String>, to: String) {
        sid.value = to
        androidx.compose.runtime.snapshots.Snapshot.sendApplyNotifications()
        settle()
        check(Mesh.open?.sid == to) { "chat $to not open" }
    }

    /** A long chat opened for the first time, its transcript read in parts as a host sends it, a picture you sent
     * near its end read a moment after it's drawn, taking its size then: open at its end. */
    @Test fun chatOpened() {
        val chat = Mesh.openChat("h1", "b")
        show { ChatShell("h1", "b", back = {}, open = { _, _ -> }, feedback = {}) }
        for (part in longChat().chunked(12)) {
            chat.lines.addAll(part)
            androidx.compose.runtime.snapshots.Snapshot.sendApplyNotifications()
            repeat(3) { frame() }
        }
        chat.loaded.value = true
        androidx.compose.runtime.snapshots.Snapshot.sendApplyNotifications()
        repeat(60) { frame() }
        Thread.sleep(1500) // (the picture read meanwhile, off the main thread)
        repeat(30) { frame() }
        activity.window.decorView.captureRoboImage("$shots/42-chat-opened.png")
    }

    /** The long chat scrolled up by a drag, left for the home screen, and opened again: where it was left. */
    @Test fun chatReopened() {
        val chat = Mesh.openChat("h1", "b")
        chat.lines.addAll(longChat())
        chat.loaded.value = true
        show { ChatShell("h1", "b", back = {}, open = { _, _ -> }, feedback = {}) }
        repeat(30) { frame() }
        drag(from = 0.3f, to = 0.75f)
        drag(from = 0.3f, to = 0.75f)
        activity.window.decorView.captureRoboImage("$shots/43-chat-left.png")
        show { HomeScreen() }
        Mesh.closeAll()
        val again = Mesh.openChat("h1", "b")
        again.lines.addAll(longChat())
        again.loaded.value = true
        show { ChatShell("h1", "b", back = {}, open = { _, _ -> }, feedback = {}) }
        repeat(30) { frame() }
        activity.window.decorView.captureRoboImage("$shots/43-chat-reopened.png")
    }

    /** At the end, lines come in and the drag that interrupts their glide ends at the end again: a reply streaming
     * after that is still followed. */
    @Test fun chatFollowAfterInterrupt() {
        Mesh.closeAll()
        dev.baude.android.ChatPlaces.keep("h1/b", androidx.compose.foundation.lazy.LazyListState(), true) // (none kept: opened at its end)
        val chat = Mesh.openChat("h1", "b")
        chat.lines.addAll(longChat())
        chat.loaded.value = true
        show { ChatShell("h1", "b", back = {}, open = { _, _ -> }, feedback = {}) }
        repeat(90) { frame() }
        chat.lines.addAll((1..3).map { Line("bot", "A late line $it: the profile shows the same plugins again, in the same order.") })
        repeat(3) { frame() }
        drag(from = 0.5f, to = 0.55f)
        repeat(6) { drag(from = 0.7f, to = 0.15f) }
        chat.stream.parts.add(dev.baude.android.StreamPart("text").apply {
            text = (1..12).joinToString("\n\n") { "Streamed paragraph $it of the reply, which keeps on growing below." }
        })
        repeat(60) { frame() }
        activity.window.decorView.captureRoboImage("$shots/46-chat-follow-after-interrupt.png")
    }

    /** The long chat scrolled up to its first lines with more of its transcript before them, the host slow to send
     * it: what's before them asked for and not come yet, the host failing it (asked again a little later, the spinner
     * still up), then come and put above, what was in view left there. */
    @Test fun chatEarlier() {
        Mesh.closeAll()
        dev.baude.android.ChatPlaces.keep("h1/b", androidx.compose.foundation.lazy.LazyListState(), true) // (none kept: opened at its end)
        val asked = ArrayList<Pair<org.json.JSONObject, (org.json.JSONObject) -> Unit>>()
        val earlier = (1..12).joinToString("") { i ->
            org.json.JSONObject().put("type", "user").put("uuid", "e$i").put("message", org.json.JSONObject().put("role", "user")
                .put("content", "Earlier question $i about the build cache.")).toString() + "\n" +
            org.json.JSONObject().put("type", "assistant").put("uuid", "r$i").put("message", org.json.JSONObject().put("role", "assistant")
                .put("content", org.json.JSONArray().put(org.json.JSONObject().put("type", "text")
                    .put("text", "Earlier answer $i: the cache key changes whenever a plugin's version does.")))).toString() + "\n"
        }.toByteArray()
        val c = FixtureConnection.up(activity, Mesh.hosts.first()) { null }
        val slow = object : dev.baude.android.Connection(activity, dev.baude.android.Place.Direct(Mesh.hosts.first()), identify = { _, _ -> },
            route = { null }, heard = { _, _ -> }, changed = {}) {
            init { state = "up"; info = c.info }
            override fun start() {}
            override fun stop() {}
            override fun send(msg: org.json.JSONObject) = true
            override fun request(msg: org.json.JSONObject, then: (org.json.JSONObject) -> Unit) { asked.add(msg to then) }
        }
        @Suppress("UNCHECKED_CAST")
        (Mesh::class.java.getDeclaredField("conns").apply { isAccessible = true }.get(Mesh) as HashMap<String, dev.baude.android.Connection>)["h1"] = slow
        val chat = Mesh.openChat("h1", "b")
        chat.lines.addAll(longChat())
        chat.start = earlier.size.toLong()
        chat.earlier.value = true
        chat.loaded.value = true
        show { ChatShell("h1", "b", back = {}, open = { _, _ -> }, feedback = {}) }
        repeat(60) { frame() }
        repeat(14) { drag(from = 0.25f, to = 0.85f) }
        repeat(30) { frame() }
        activity.window.decorView.captureRoboImage("$shots/47b-chat-earlier-reading.png")
        fun earlierAsks() = asked.filter { it.first.optString("op") == "transcript" && it.first.has("limit") }
        val first = earlierAsks().size
        earlierAsks().last().second(org.json.JSONObject().put("op", "error").put("error", "not connected"))
        repeat(30) { frame() }
        activity.window.decorView.captureRoboImage("$shots/47c-chat-earlier-failed.png")
        org.robolectric.Shadows.shadowOf(android.os.Looper.getMainLooper()).idleFor(java.time.Duration.ofSeconds(2))
        check(earlierAsks().size == first + 1) { "asked again after a failure: ${earlierAsks().size - first}" }
        val (msg, then) = earlierAsks().last()
        then(org.json.JSONObject().put("op", "transcript").put("offset", msg.optLong("offset"))
            .put("data", java.util.Base64.getEncoder().encodeToString(earlier)).put("next", earlier.size).put("size", earlier.size + 1000))
        repeat(30) { frame() }
        activity.window.decorView.captureRoboImage("$shots/47d-chat-earlier-read.png")
    }

    /** The long chat flung back through as what's before its lines is put above them: what's in view stays where it
     * was, and the fling goes on. */
    @Test fun chatFlungAsEarlierComes() {
        Mesh.closeAll()
        dev.baude.android.ChatPlaces.keep("h1/b", androidx.compose.foundation.lazy.LazyListState(), true)
        val chat = Mesh.openChat("h1", "b")
        chat.lines.addAll(longChat())
        chat.loaded.value = true
        show { ChatShell("h1", "b", back = {}, open = { _, _ -> }, feedback = {}) }
        repeat(60) { frame() }
        val hook = chat.prepended!!
        val list = hook.javaClass.declaredFields.onEach { it.isAccessible = true }.firstNotNullOf { it.get(hook) as? androidx.compose.foundation.lazy.LazyListState }
        val root = activity.window.decorView
        val looper = org.robolectric.Shadows.shadowOf(android.os.Looper.getMainLooper())
        val t = android.os.SystemClock.uptimeMillis()
        fun touch(what: Int, y: Float) = root.dispatchTouchEvent(android.view.MotionEvent.obtain(t, android.os.SystemClock.uptimeMillis(), what,
            root.width / 2f, root.height * y, 0))
        touch(android.view.MotionEvent.ACTION_DOWN, 0.3f)
        for (k in 1..5) { looper.idleFor(java.time.Duration.ofMillis(16)); touch(android.view.MotionEvent.ACTION_MOVE, 0.3f + 0.04f * k) }
        touch(android.view.MotionEvent.ACTION_UP, 0.5f)
        repeat(4) { frame() }
        check(list.isScrollInProgress && list.firstVisibleItemIndex > 1) { "not flung: at ${list.firstVisibleItemIndex}" }
        val was = list.firstVisibleItemIndex
        val n = 30
        chat.lines.addAll(0, (1..n).map { Line("bot", "Earlier answer $it.") })
        hook(n, false)
        frame()
        check(list.firstVisibleItemIndex in was + n - 3..was + n) { "moved from $was to ${list.firstVisibleItemIndex}" }
        repeat(3) { frame() }
        check(list.isScrollInProgress) { "the fling was cut short" }
        repeat(60) { frame() }
        check(list.firstVisibleItemIndex < was + n - 1) { "no further than ${list.firstVisibleItemIndex}" }
    }

    /** A code block scrolled by a finger, then what you send: the end comes into view. */
    @Test fun chatCodeScrolledThenSend() {
        Mesh.closeAll()
        dev.baude.android.ChatPlaces.keep("h1/b", androidx.compose.foundation.lazy.LazyListState(), true) // (none kept: opened at its end)
        val chat = Mesh.openChat("h1", "b")
        chat.lines.addAll(longChat().takeLast(4))
        chat.lines.add(Line("bot", "```\n" + (1..80).joinToString("\n") { "line $it of the build log" } + "\n```"))
        chat.loaded.value = true
        show { ChatShell("h1", "b", back = {}, open = { _, _ -> }, feedback = {}) }
        repeat(60) { frame() }
        drag(from = 0.6f, to = 0.4f)
        chat.lines.addAll((1..4).map { Line("bot", "A reply line $it, after the log.") })
        repeat(60) { frame() }
        activity.window.decorView.captureRoboImage("$shots/47-chat-code-scrolled-then-more.png")
    }

    /** The long chat left scrolled up, opened again while its host is down (no lines): its end, then the lines
     * arrive and it's put back where it was left. */
    @Test fun chatReopenedHostDown() {
        Mesh.closeAll()
        dev.baude.android.ChatPlaces.keep("h1/b", androidx.compose.foundation.lazy.LazyListState(), true) // (none kept: opened at its end)
        val chat = Mesh.openChat("h1", "b")
        chat.lines.addAll(longChat())
        chat.loaded.value = true
        show { ChatShell("h1", "b", back = {}, open = { _, _ -> }, feedback = {}) }
        repeat(30) { frame() }
        drag(from = 0.3f, to = 0.75f)
        drag(from = 0.3f, to = 0.75f)
        activity.window.decorView.captureRoboImage("$shots/48-chat-left-again.png")
        show { HomeScreen() }
        Mesh.closeAll()
        val again = Mesh.openChat("h1", "b")
        again.loaded.value = true
        show { ChatShell("h1", "b", back = {}, open = { _, _ -> }, feedback = {}) }
        repeat(150) { frame() }
        activity.window.decorView.captureRoboImage("$shots/48b-chat-reopened-host-down.png")
        again.lines.addAll(longChat())
        repeat(30) { frame() }
        activity.window.decorView.captureRoboImage("$shots/49-chat-reopened-host-back.png")
    }

    /** Send Feedback: the note box with its flat + icon button at the bottom right, text kept clear of it. */
    @Test fun sendFeedback() {
        dev.baude.android.FeedbackDraft.clear()
        dev.baude.android.FeedbackDraft.text = "The bottom bar wraps onto two lines when the keyboard opens on a narrow screen."
        render("51-send-feedback") { dev.baude.android.FeedbackScreen(listOf("screen: contacts"), back = {}) }
    }

    /** The keyboard up, then partway down past the bottom bar (as it is mid-way through going down): the keyboard
     * drawn as a grey block where it is, which the rig doesn't draw. */
    @Test fun chatKeyboard() {
        val chat = Mesh.openChat("h1", "a")
        fill(chat)
        show { ChatShell("h1", "a", back = {}, open = { _, _ -> }, feedback = {}) }
        for ((name, dp) in listOf("44-chat-keyboard-up" to 300, "45-chat-keyboard-going-down" to 40)) {
            val px = (dp * activity.resources.displayMetrics.density).toInt()
            val w = androidx.core.view.WindowInsetsCompat.Builder()
                .setInsets(androidx.core.view.WindowInsetsCompat.Type.ime(), androidx.core.graphics.Insets.of(0, 0, 0, px))
                .setVisible(androidx.core.view.WindowInsetsCompat.Type.ime(), true).build()
            fun give(v: android.view.View) {
                androidx.core.view.ViewCompat.dispatchApplyWindowInsets(v, w)
                if (v is android.view.ViewGroup) for (k in 0 until v.childCount) give(v.getChildAt(k))
            }
            give(activity.window.decorView)
            repeat(20) { frame() }
            val v = activity.window.decorView
            val bitmap = android.graphics.Bitmap.createBitmap(v.width, v.height, android.graphics.Bitmap.Config.ARGB_8888)
            val canvas = android.graphics.Canvas(bitmap)
            v.draw(canvas)
            canvas.drawRect(0f, (v.height - px).toFloat(), v.width.toFloat(), v.height.toFloat(),
                android.graphics.Paint().apply { color = android.graphics.Color.rgb(120, 120, 128) })
            java.io.File("$shots").mkdirs()
            java.io.File("$shots/$name.png").outputStream().use {
                bitmap.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it)
            }
        }
    }

    private fun longChat(): List<Line> = (1..18).flatMap { i -> listOf(
        Line("you", "Step $i: check the build on the release branch and say what's slow.", uuid = "s$i"),
        Line("tool", "Bash ./gradlew assemble --profile"),
        Line("bot", "Step $i done. Configuration took most of the time: the plugins resolve their dependencies on " +
            "every run. Caching the configuration would save about a third of it."),
    ) } + Line("you", "Here's the profile from my machine.", uuid = "pic",
        files = listOf(dev.baude.android.Sent("image", "profile.png", "image/png", dev.baude.android.HeldPicture(picture())))) +
        Line("bot", "Thanks: the same three plugins stand out there too.")

    /** A frame as a phone draws one: its time passed, then what changed laid out and drawn (the rig lays out only
     * when it's drawn). */
    private fun frame() {
        org.robolectric.Shadows.shadowOf(android.os.Looper.getMainLooper()).idleFor(java.time.Duration.ofMillis(16))
        val v = activity.window.decorView
        v.draw(android.graphics.Canvas(android.graphics.Bitmap.createBitmap(v.width, v.height, android.graphics.Bitmap.Config.ARGB_8888)))
    }

    /** A small picture, as a message's attachment has one (base64 PNG). */
    private fun picture(): String {
        val b = android.graphics.Bitmap.createBitmap(3000, 3000, android.graphics.Bitmap.Config.ARGB_8888)
        android.graphics.Canvas(b).apply { // (a phone camera's size: read a moment after its message is drawn)
            drawColor(android.graphics.Color.rgb(80, 120, 200))
            drawCircle(1500f, 1500f, 940f, android.graphics.Paint().apply { color = android.graphics.Color.rgb(240, 200, 80) })
        }
        val out = java.io.ByteArrayOutputStream()
        b.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, out)
        return java.util.Base64.getEncoder().encodeToString(out.toByteArray())
    }

    /** Where the words text are on screen (the first that has them), as Compose's semantics have them. */
    private fun where(text: String): android.graphics.RectF {
        fun roots(v: android.view.View): List<androidx.compose.ui.node.RootForTest> = when (v) {
            is androidx.compose.ui.node.RootForTest -> listOf(v)
            is android.view.ViewGroup -> (0 until v.childCount).flatMap { roots(v.getChildAt(it)) }
            else -> emptyList()
        }
        fun all(n: androidx.compose.ui.semantics.SemanticsNode): List<androidx.compose.ui.semantics.SemanticsNode> =
            listOf(n) + n.children.flatMap { all(it) }
        val node = roots(activity.window.decorView).flatMap { all(it.semanticsOwner.unmergedRootSemanticsNode) }.first { n ->
            n.config.getOrElse(androidx.compose.ui.semantics.SemanticsProperties.Text) { emptyList() }.any { text in it.text }
        }
        val b = node.boundsInWindow
        return android.graphics.RectF(b.left, b.top, b.right, b.bottom)
    }

    /** A finger put down on the words text and lifted (held: for a long press). */
    private fun press(text: String, held: Boolean = false) {
        val r = where(text)
        val root = activity.window.decorView
        val t = android.os.SystemClock.uptimeMillis()
        root.dispatchTouchEvent(android.view.MotionEvent.obtain(t, t, android.view.MotionEvent.ACTION_DOWN, r.centerX(), r.centerY(), 0))
        org.robolectric.Shadows.shadowOf(android.os.Looper.getMainLooper()).idleFor(java.time.Duration.ofMillis(if (held) 700 else 60))
        val u = android.os.SystemClock.uptimeMillis()
        root.dispatchTouchEvent(android.view.MotionEvent.obtain(t, u, android.view.MotionEvent.ACTION_UP, r.centerX(), r.centerY(), 0))
        settle()
    }

    /** A finger dragged down the middle of the screen, from and to fractions of its height, then let go still. */
    private fun drag(from: Float, to: Float) {
        val root = activity.window.decorView
        val x = root.width / 2f
        val t = android.os.SystemClock.uptimeMillis()
        val looper = org.robolectric.Shadows.shadowOf(android.os.Looper.getMainLooper())
        root.dispatchTouchEvent(android.view.MotionEvent.obtain(t, t, android.view.MotionEvent.ACTION_DOWN, x, root.height * from, 0))
        for (k in 1..20) {
            looper.idleFor(java.time.Duration.ofMillis(16))
            val y = root.height * (from + (to - from) * k / 20f)
            root.dispatchTouchEvent(android.view.MotionEvent.obtain(t, android.os.SystemClock.uptimeMillis(),
                android.view.MotionEvent.ACTION_MOVE, x, y, 0))
        }
        looper.idleFor(java.time.Duration.ofMillis(300))
        root.dispatchTouchEvent(android.view.MotionEvent.obtain(t, android.os.SystemClock.uptimeMillis(),
            android.view.MotionEvent.ACTION_UP, x, root.height * to, 0))
        settle()
    }

    /** A finger dragged across the middle of the screen, from and to fractions of its width, and held there; what's
     * given back lifts it. */
    private fun swipe(from: Float, to: Float): () -> Unit {
        val root = activity.window.decorView
        val y = root.height / 2f
        val t = android.os.SystemClock.uptimeMillis()
        val looper = org.robolectric.Shadows.shadowOf(android.os.Looper.getMainLooper())
        root.dispatchTouchEvent(android.view.MotionEvent.obtain(t, t, android.view.MotionEvent.ACTION_DOWN, root.width * from, y, 0))
        for (k in 1..20) {
            looper.idleFor(java.time.Duration.ofMillis(16))
            root.dispatchTouchEvent(android.view.MotionEvent.obtain(t, android.os.SystemClock.uptimeMillis(),
                android.view.MotionEvent.ACTION_MOVE, root.width * (from + (to - from) * k / 20f), y, 0))
        }
        looper.idleFor(java.time.Duration.ofMillis(300))
        laidOut()
        return {
            root.dispatchTouchEvent(android.view.MotionEvent.obtain(t, android.os.SystemClock.uptimeMillis(),
                android.view.MotionEvent.ACTION_UP, root.width * to, y, 0))
            settle()
        }
    }

    @Composable
    private fun HomeScreen() = Home(open = { _, _ -> }, feedback = {})

    private fun render(name: String, screen: @Composable () -> Unit) {
        show(screen)
        activity.window.decorView.captureRoboImage("$shots/$name.png")
    }

    /** What's on the screen, its dialogs too. */
    private fun screen(name: String) = captureScreenRoboImage("$shots/$name.png")

    /** Every window laid out again: a menu opened with nothing else on screen changing is placed (its anchor's
     * position known) only once its window's laid out, and drawn only then. */
    private fun layOut() {
        val wm = Class.forName("android.view.WindowManagerGlobal").getMethod("getInstance").invoke(null)
        @Suppress("UNCHECKED_CAST")
        val views = wm.javaClass.getDeclaredField("mViews").apply { isAccessible = true }.get(wm) as List<android.view.View>
        fun roots(v: android.view.View): List<androidx.compose.ui.node.RootForTest> = when (v) {
            is androidx.compose.ui.node.RootForTest -> listOf(v)
            is android.view.ViewGroup -> (0 until v.childCount).flatMap { roots(v.getChildAt(it)) }
            else -> emptyList()
        }
        views.flatMap(::roots).forEach { it.measureAndLayoutForTest() }
        settle()
    }

    /** The menu that's up (a window of its own), alone. */
    private fun menu(name: String) {
        val wm = Class.forName("android.view.WindowManagerGlobal").getMethod("getInstance").invoke(null)
        @Suppress("UNCHECKED_CAST")
        val views = wm.javaClass.getDeclaredField("mViews").apply { isAccessible = true }.get(wm) as List<android.view.View>
        val v = views.last()
        val bitmap = android.graphics.Bitmap.createBitmap(v.width, v.height, android.graphics.Bitmap.Config.ARGB_8888)
        v.draw(android.graphics.Canvas(bitmap))
        java.io.File("$shots").mkdirs()
        java.io.File("$shots/$name.png").outputStream().use {
            bitmap.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it)
        }
    }

    /** The nth thing on screen (its dialogs and menus too) whose words or description are label tapped, as Compose's
     * semantics have it (its click action; long: its long-press). */
    private fun nodes(): List<androidx.compose.ui.semantics.SemanticsNode> {
        val wm = Class.forName("android.view.WindowManagerGlobal").getMethod("getInstance").invoke(null)
        @Suppress("UNCHECKED_CAST")
        val views = wm.javaClass.getDeclaredField("mViews").apply { isAccessible = true }.get(wm) as List<android.view.View>
        fun roots(v: android.view.View): List<androidx.compose.ui.node.RootForTest> = when (v) {
            is androidx.compose.ui.node.RootForTest -> listOf(v)
            is android.view.ViewGroup -> (0 until v.childCount).flatMap { roots(v.getChildAt(it)) }
            else -> emptyList()
        }
        fun all(n: androidx.compose.ui.semantics.SemanticsNode): List<androidx.compose.ui.semantics.SemanticsNode> =
            listOf(n) + n.children.flatMap { all(it) }
        return views.drop(views.indexOf(activity.window.decorView)).flatMap(::roots)
            .flatMap { all(it.semanticsOwner.rootSemanticsNode) }
    }

    private fun tap(label: String, nth: Int = 0, long: Boolean = false, dictate: Boolean = false) {
        val act = if (long) androidx.compose.ui.semantics.SemanticsActions.OnLongClick else androidx.compose.ui.semantics.SemanticsActions.OnClick
        fun hits() = nodes().filter { n ->
                val c = n.config
                c.contains(act) &&
                    (c.getOrElse(androidx.compose.ui.semantics.SemanticsProperties.Text) { emptyList() }.any { it.text == label } ||
                        c.getOrElse(androidx.compose.ui.semantics.SemanticsProperties.ContentDescription) { emptyList() }.contains(label))
            }
        repeat(20) { if (hits().size <= nth) settle() } // (a menu that's opening: once it's up)
        val node = hits()[nth]
        if (dictate) node.config[androidx.compose.ui.semantics.SemanticsActions.CustomActions].first { it.label == "Dictate" }.action()
        else node.config[act].action!!.invoke()
        androidx.compose.runtime.snapshots.Snapshot.sendApplyNotifications() // (what it changed: composed again)
        settle()
    }

    /** The first thing on screen whose words end with ending tapped (a count's in them: "<n> more"). */
    private fun tapEnding(ending: String) {
        val act = androidx.compose.ui.semantics.SemanticsActions.OnClick
        fun roots(v: android.view.View): List<androidx.compose.ui.node.RootForTest> = when (v) {
            is androidx.compose.ui.node.RootForTest -> listOf(v)
            is android.view.ViewGroup -> (0 until v.childCount).flatMap { roots(v.getChildAt(it)) }
            else -> emptyList()
        }
        fun all(n: androidx.compose.ui.semantics.SemanticsNode): List<androidx.compose.ui.semantics.SemanticsNode> =
            listOf(n) + n.children.flatMap { all(it) }
        windows().flatMap(::roots).flatMap { all(it.semanticsOwner.rootSemanticsNode) }.first { n ->
            n.config.contains(act) && n.config.getOrElse(androidx.compose.ui.semantics.SemanticsProperties.Text) { emptyList() }
                .any { it.text.endsWith(ending) }
        }.config[act].action!!.invoke()
        androidx.compose.runtime.snapshots.Snapshot.sendApplyNotifications()
        settle()
    }

    /** What on screen has a long-press labelled label (its OnLongClick's), long-pressed. */
    private fun longPress(label: String) {
        fun roots(v: android.view.View): List<androidx.compose.ui.node.RootForTest> = when (v) {
            is androidx.compose.ui.node.RootForTest -> listOf(v)
            is android.view.ViewGroup -> (0 until v.childCount).flatMap { roots(v.getChildAt(it)) }
            else -> emptyList()
        }
        fun all(n: androidx.compose.ui.semantics.SemanticsNode): List<androidx.compose.ui.semantics.SemanticsNode> =
            listOf(n) + n.children.flatMap { all(it) }
        val act = androidx.compose.ui.semantics.SemanticsActions.OnLongClick
        windows().flatMap(::roots).flatMap { all(it.semanticsOwner.rootSemanticsNode) }
            .first { it.config.contains(act) && it.config[act].label == label }.config[act].action!!.invoke()
        androidx.compose.runtime.snapshots.Snapshot.sendApplyNotifications()
        settle()
    }

    /** A key pressed and let go in the window on top (a dialog's, if one's up), as a keyboard would. */
    private fun press(code: Int) {
        val top = windows().last()
        top.dispatchKeyEvent(android.view.KeyEvent(android.view.KeyEvent.ACTION_DOWN, code))
        top.dispatchKeyEvent(android.view.KeyEvent(android.view.KeyEvent.ACTION_UP, code))
        androidx.compose.runtime.snapshots.Snapshot.sendApplyNotifications()
        settle()
    }

    /** typed put in the box on screen (its dialog's, if one's up), as typing it would. */
    private fun typeIn(typed: String) {
        val wm = Class.forName("android.view.WindowManagerGlobal").getMethod("getInstance").invoke(null)
        @Suppress("UNCHECKED_CAST")
        val views = wm.javaClass.getDeclaredField("mViews").apply { isAccessible = true }.get(wm) as List<android.view.View>
        fun roots(v: android.view.View): List<androidx.compose.ui.node.RootForTest> = when (v) {
            is androidx.compose.ui.node.RootForTest -> listOf(v)
            is android.view.ViewGroup -> (0 until v.childCount).flatMap { roots(v.getChildAt(it)) }
            else -> emptyList()
        }
        fun all(n: androidx.compose.ui.semantics.SemanticsNode): List<androidx.compose.ui.semantics.SemanticsNode> =
            listOf(n) + n.children.flatMap { all(it) }
        val box = views.drop(views.indexOf(activity.window.decorView)).flatMap(::roots)
            .flatMap { all(it.semanticsOwner.rootSemanticsNode) }
            .last { it.config.contains(androidx.compose.ui.semantics.SemanticsActions.SetText) }
        box.config[androidx.compose.ui.semantics.SemanticsActions.SetText].action!!.invoke(androidx.compose.ui.text.AnnotatedString(typed))
        androidx.compose.runtime.snapshots.Snapshot.sendApplyNotifications()
        settle()
    }

    private var insets: androidx.core.graphics.Insets? = null

    /** Meta's form for starting a chat, empty, as its card in Meta's conversation draws it. */
    private fun spawnForm() {
        dev.baude.android.MetaTools.forms["f1"] = org.json.JSONObject().put("id", "f1").put("form", "spawn_agent")
            .put("values", org.json.JSONObject()).put("state", "open")
        show { androidx.compose.foundation.layout.Column(androidx.compose.ui.Modifier.padding(12.dp)) { dev.baude.android.MetaFormCard("f1") } }
    }

    private fun show(screen: @Composable () -> Unit) {
        activity.setContent {
            BaudeTheme {
                if (sheet.isEmpty() || dev.baude.android.ThemeScene.active.value == null) screen()
                else androidx.compose.foundation.layout.Box(androidx.compose.ui.Modifier.fillMaxSize()
                    .background(androidx.compose.ui.graphics.Color(0xFF13234F))) { screen() }
            }
        }
        settle()
        insets?.let { i -> // (fake system bars at the sides)
            val w = androidx.core.view.WindowInsetsCompat.Builder()
                .setInsets(androidx.core.view.WindowInsetsCompat.Type.systemBars(), i).build()
            fun give(v: android.view.View) {
                androidx.core.view.ViewCompat.dispatchApplyWindowInsets(v, w)
                if (v is android.view.ViewGroup) for (k in 0 until v.childCount) give(v.getChildAt(k))
            }
            give(activity.window.decorView)
        }
        settle()
    }

    /** Two hosts of fixture names, and their sessions, as a phone that's connected to them lists them. */
    private fun fixtures() {
        val pair = KeyPairGenerator.getInstance("EC").apply { initialize(256) }.generateKeyPair()
        Mesh.key.value = Key(pair.private, pair.public as ECPublicKey)
        val workshop = Host(id = "h1", name = "workshop", user = "dev", address = "workshop.example")
        Mesh.hosts.add(workshop)
        FixtureConnection.up(activity, workshop) // (up, never reached)
        val now = System.currentTimeMillis() / 1000.0
        fun s(id: String, title: String, cwd: String, ago: Double, state: String = "idle") =
            Msg.Session(id = id, title = title, cwd = cwd, updated = now - ago, said = now - ago, created = now - ago - 600,
                state = state, model = "opus", effort = "high", mode = "default")
        Mesh.sessions["h1"] = listOf(
            s("a", "Tidy the release notes", "/home/dev/garden", 60.0, "working"),
            s("b", "Why the build is slow", "/home/dev/garden", 3_600.0),
            s("c", "Draft the README", "/home/dev/lantern", 7_200.0),
            s("d", "Fix the flaky upload", "/home/dev/lantern", 86_400.0, "waiting"),
            s("e", "Sketch the settings page", "/home/dev/lantern", 172_800.0),
        )
    }
}

/** A host's ed25519 key, as ssh sends it: string "ssh-ed25519", string its 32 bytes. */
private val HOST_KEY = byteArrayOf(0, 0, 0, 11) + "ssh-ed25519".toByteArray() + byteArrayOf(0, 0, 0, 32) +
    ByteArray(32) { (it * 37 + 11).toByte() }

/** Claude accounts on workshop (Settings → Subscriptions). */
private val WORK = org.json.JSONObject().put("id", "w1").put("provider", "claude").put("name", "Work").put("kind", "folder")
private val HOME_ACCOUNT = org.json.JSONObject().put("id", "h2").put("provider", "claude").put("name", "Home").put("kind", "folder")

/** The themes workshop's host lists. */
private const val THEMES_JSON = """[{"name":"Forest","css":"","light":{"baude.frame":"#dde8d9","baude.inside":"#f6faf3","baude.raised":"#1f33200f","libadwaita.sidebar_bg_color":"#dde8d9","libadwaita.view_bg_color":"#f6faf3","libadwaita.window_bg_color":"#e7efe3","libadwaita.window_fg_color":"#1f3320","libadwaita.view_fg_color":"#1f3320","libadwaita.accent_bg_color":"#3a8a4a","libadwaita.dialog_bg_color":"#f6faf3"},"dark":{"baude.frame":"#1a2419","baude.inside":"#121a12","baude.raised":"#dbe9d60f","libadwaita.sidebar_bg_color":"#1a2419","libadwaita.view_bg_color":"#121a12","libadwaita.window_bg_color":"#162015","libadwaita.window_fg_color":"#dbe9d6","libadwaita.view_fg_color":"#dbe9d6","libadwaita.accent_bg_color":"#3f8f4f","libadwaita.dialog_bg_color":"#1a2419"}},{"name":"Midnight","css":".user-bubble { border-radius: 4px; }\n","light":{"baude.frame":"#dfe6f3","baude.inside":"#f5f8fd","baude.raised":"#1b25400f","libadwaita.sidebar_bg_color":"#dfe6f3","libadwaita.view_bg_color":"#f5f8fd","libadwaita.window_bg_color":"#e8eef8","libadwaita.window_fg_color":"#1b2540","libadwaita.view_fg_color":"#1b2540","libadwaita.accent_bg_color":"#2f6fdb","libadwaita.dialog_bg_color":"#f5f8fd"},"dark":{"baude.frame":"#141b2d","baude.inside":"#0d1220","baude.raised":"#dbe4f50f","libadwaita.sidebar_bg_color":"#141b2d","libadwaita.view_bg_color":"#0d1220","libadwaita.window_bg_color":"#111827","libadwaita.window_fg_color":"#dbe4f5","libadwaita.view_fg_color":"#dbe4f5","libadwaita.accent_bg_color":"#2a8fa6","libadwaita.dialog_bg_color":"#141b2d"}},{"name":"Sepia","css":"","light":{"baude.frame":"#ede3cf","baude.inside":"#fbf6ea","baude.raised":"#3b2f220f","libadwaita.sidebar_bg_color":"#ede3cf","libadwaita.view_bg_color":"#fbf6ea","libadwaita.window_bg_color":"#f3ead7","libadwaita.window_fg_color":"#3b2f22","libadwaita.view_fg_color":"#3b2f22","libadwaita.accent_bg_color":"#b5651d","libadwaita.dialog_bg_color":"#fbf6ea"},"dark":{"baude.frame":"#2b241c","baude.inside":"#1f1a14","baude.raised":"#efe3cc0f","libadwaita.sidebar_bg_color":"#2b241c","libadwaita.view_bg_color":"#1f1a14","libadwaita.window_bg_color":"#261f18","libadwaita.window_fg_color":"#efe3cc","libadwaita.view_fg_color":"#efe3cc","libadwaita.accent_bg_color":"#c07a30","libadwaita.dialog_bg_color":"#2b241c"}}]"""

/** What claude says when its sign-in has run out and can't be renewed. */
private const val EXPIRED = "Failed to authenticate: this login reached its time limit and cannot be renewed. Run " +
    "`claude auth login` to sign in again, or use `claude setup-token` and set CLAUDE_CODE_OAUTH_TOKEN for unattended jobs"

@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w411dp-h891dp-notnight-xxhdpi")
class LightScreens : Screens("light")

@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w411dp-h891dp-night-xxhdpi")
class DarkScreens : Screens("dark")

