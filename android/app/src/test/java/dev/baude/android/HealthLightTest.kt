package dev.baude.android

import dev.baude.android.screenshots.FixtureConnection
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneOffset
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class HealthLightTest {

    @Before
    fun setUp() {
        Mesh.app = RuntimeEnvironment.getApplication()
        HealthNotices.clear()
        FixtureConnection.down()
        Mesh.hosts.clear()
        Mesh.infos.clear()
    }

    @After
    fun tearDown() {
        HealthNotices.clear()
        FixtureConnection.down()
        Mesh.hosts.clear()
        Mesh.infos.clear()
    }

    @Test
    fun noticesNewestFirstAndCapped() {
        HealthNotices.record("   ", 1_000L)
        for (i in 1..40) HealthNotices.record("Notice $i", i * 1_000L)
        val recent = HealthNotices.recent()
        assertEquals(HealthNotices.RECENT_MOST, recent.size)
        assertEquals("Notice 40", recent.first().text)
        assertEquals("Notice 11", recent.last().text)
    }

    @Test
    fun toastLogsUnlessDisabled() {
        toast("Filed in repo")
        toast("Tooltip hint", long = true, log = false)
        val recent = HealthNotices.recent()
        assertEquals(1, recent.size)
        assertEquals("Filed in repo", recent.first().text)
    }

    @Test
    fun noticesAndUsageAlertsThreadSafe() {
        val threads = 8
        val pool = Executors.newFixedThreadPool(threads)
        val ready = CountDownLatch(threads)
        val go = CountDownLatch(1)
        val done = CountDownLatch(threads)
        val alert = Msg.UsageAlert(key = "thread-test-${System.nanoTime()}", name = "Work", window = "seven_day", percent = 96.0, resets = 1_800_000_000L, chats = 2)
        val info = Msg.Info(id = "h1", name = "workshop", usageAlerts = listOf(alert))
        for (t in 0 until threads) {
            pool.execute {
                ready.countDown()
                go.await(5, TimeUnit.SECONDS)
                UsageAlerts.listed("h1", info)
                done.countDown()
            }
        }
        assertTrue(ready.await(5, TimeUnit.SECONDS))
        go.countDown()
        assertTrue(done.await(5, TimeUnit.SECONDS))
        pool.shutdown()
        assertEquals(1, HealthNotices.recent().size)
    }

    @Test
    fun reachedHealthOrdersWarningsFirst() {
        val ctx = RuntimeEnvironment.getApplication()
        val healthy = Host(id = "h1", name = "alpha", user = "dev", address = "alpha.example")
        val warned = Host(id = "h2", name = "zeta", user = "dev", address = "zeta.example")
        val silent = Host(id = "h3", name = "beta", user = "dev", address = "beta.example")
        val c1 = FixtureConnection.up(ctx, healthy)
        val c2 = FixtureConnection.up(ctx, warned)
        val c3 = FixtureConnection.up(ctx, silent)
        c1.info = Msg.Info(id = "h1", name = "alpha", health = Msg.Health(
            items = emptyList(),
            memory = JSONObject().put("host", 512L shl 20).put("agents", 1L shl 30).put("total", 16L shl 30),
        ))
        c2.info = Msg.Info(id = "h2", name = "zeta", health = Msg.Health(
            items = listOf(Msg.HealthItem(kind = "memory", level = "warning")),
            memory = JSONObject().put("host", 1L shl 30).put("agents", 4L shl 30).put("total", 8L shl 30),
        ))
        c3.info = Msg.Info(id = "h3", name = "beta", health = Msg.Health(items = emptyList(), memory = JSONObject().put("total", 0)))
        val got = reachedHealth()
        assertEquals(listOf("h2", "h1"), got.map { it.id })
    }

    @Test
    fun formatTimes() {
        val utc = ZoneOffset.UTC
        val t1 = Instant.parse("2026-12-03T09:05:00Z")
        val t2 = Instant.parse("2026-12-01T21:42:00Z")
        assertEquals("09:05", formatOomTime(t1.epochSecond, utc))
        assertEquals("09:05", formatNoticeWhen(t1.toEpochMilli(), today = LocalDate.of(2026, 12, 3), zone = utc))
        assertEquals("1 Dec, 21:42", formatNoticeWhen(t2.toEpochMilli(), today = LocalDate.of(2026, 12, 3), zone = utc))
    }
}
