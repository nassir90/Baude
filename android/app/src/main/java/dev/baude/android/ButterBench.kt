package dev.baude.android

import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.layout.onPlaced
import java.io.File
import kotlin.math.PI
import kotlinx.coroutines.flow.first
import kotlin.math.cos
import kotlin.math.exp
import kotlin.math.floor
import kotlin.math.max
import kotlin.math.min

/** ButterBench on the phone (rust/parity/butterbench: the desktop heads' scroll probe, the same profiles and the same
 * judge, analyze.py): a chat opened with the intent's "butterbench" extra (a profile: steady, slow, fast, varying,
 * fling, wheel, or steady:V:S…) is scrolled by that profile, one step a frame from the frame clock, in dp (the desktop's
 * px), and each frame's time, the scroll asked for so far, and every row in sight (its key, its top) written to
 * files/butterbench-<profile>.csv, in the lines analyze.py reads. client-core butterbench.rs's profiles, ported. */
object ButterBench {
    /** The profile asked for (the next chat opened plays it), or null. */
    val pending = mutableStateOf<String?>(null)

    sealed class Profile {
        abstract val seconds: Double
        abstract fun position(t: Double): Double

        class Steady(val v: Double, val secs: Double) : Profile() {
            override val seconds get() = 2 * secs
            override fun position(t: Double) = t.coerceIn(0.0, seconds).let { -v * min(it, secs) + v * max(it - secs, 0.0) }
        }
        class Varying(val v: Double, val period: Double, val secs: Double) : Profile() {
            override val seconds get() = secs
            override fun position(t: Double): Double {
                val w = 2 * PI / period
                return v / w * (cos(w * t.coerceIn(0.0, seconds)) - 1)
            }
        }
        class Fling(val v: Double, val tau: Double, val gap: Double, val count: Int) : Profile() {
            override val seconds get() = 2.0 * count * gap
            override fun position(t: Double): Double {
                val tt = t.coerceIn(0.0, seconds)
                var x = 0.0
                val n = floor(tt / gap).toInt()
                for (k in 0..min(n, 2 * count - 1)) {
                    val since = min(tt - k * gap, gap)
                    if (since < 0) break
                    val dir = if (k < count) -1.0 else 1.0
                    x += dir * v * tau * (1 - exp(-since / tau))
                }
                return x
            }
        }
        class Wheel(val px: Double, val gap: Double, val secs: Double) : Profile() {
            override val seconds get() = 2 * secs
            override fun position(t: Double): Double {
                val tt = t.coerceIn(0.0, seconds)
                fun notches(s: Double) = floor(s / gap) * px
                return -notches(min(tt, secs)) + notches(max(tt - secs, 0.0))
            }
        }

        companion object {
            fun parse(spec: String): Profile? {
                val p = spec.split(":")
                fun num(i: Int, or: Double) = p.getOrNull(i)?.toDoubleOrNull() ?: or
                return when (p[0]) {
                    "steady" -> Steady(num(1, 1500.0), num(2, 4.0))
                    "slow" -> Steady(300.0, 3.0)
                    "fast" -> Steady(4000.0, 2.0)
                    "varying" -> Varying(num(1, 2500.0), num(2, 3.0), num(3, 9.0))
                    "fling" -> Fling(num(1, 5000.0), num(2, 0.325), num(3, 1.4), num(4, 3.0).toInt())
                    "wheel" -> Wheel(num(1, 80.0), num(2, 0.1), num(3, 3.0))
                    else -> null
                }
            }
        }
    }
}

/** The probe, in a chat's list: once its first rows are drawn (a cold start, as a tap opens it), the pending profile
 * played on list, a step a frame from the frame clock, and each layout of the list written down (in the modifier
 * returned, on the list: what's in sight after the step's laid out, not before), so a frame's rows and the input
 * they were laid out for always go together. The profile's taken once it's played. */
@Composable
fun butterBenchProbe(list: LazyListState): androidx.compose.ui.Modifier {
    val spec = ButterBench.pending.value ?: return androidx.compose.ui.Modifier
    val density = LocalDensity.current.density
    val run = androidx.compose.runtime.remember(spec) { BenchRun() }
    LaunchedEffect(spec) {
        val profile = ButterBench.Profile.parse(spec) ?: return@LaunchedEffect
        // (a cold start: from when its first rows are drawn)
        androidx.compose.runtime.snapshotFlow { list.layoutInfo.totalItemsCount > 0 && list.layoutInfo.visibleItemsInfo.isNotEmpty() }
            .first { it }
        kotlinx.coroutines.delay(300) // (its first layout settled: put at its end)
        android.util.Log.i("baude", "butterbench $spec starts")
        var start = -1L
        // (as a finger scrolls it: the list's scroll in progress the while, so the chat's own following its end, its
        // touch reading, take it as the person's)
        list.scroll(androidx.compose.foundation.MutatePriority.UserInput) {
            while (true) {
                val now = withFrameNanos { it }
                if (start < 0) { start = now; run.on = true }
                val t = (now - start) / 1e9
                if (t >= profile.seconds) break
                // (where the profile is at this frame's time, in px: dp at the phone's density; up is negative, toward
                // the start; what it's given set before it's laid out, as scrollBy may lay it out at once)
                val next = profile.position(t) * density
                val step = next - run.applied
                run.applied = next
                scrollBy(step.toFloat())
            }
        }
        withFrameNanos { } // (the last step laid out and written)
        run.on = false
        val name = spec.replace(':', '-')
        File(Mesh.app.filesDir, "butterbench-$name.csv").writeText(run.out.toString())
        android.util.Log.i("baude", "butterbench $name written")
        ButterBench.pending.value = null // (played: taken only now, as the probe goes with it)
    }
    return androidx.compose.ui.Modifier.onPlaced { if (run.on) run.write(list) }
}

/** A run's lines as they're written: each layout of the list while it plays, the input it was laid out for. */
private class BenchRun {
    val out = StringBuilder("kind,t_ms,dt_ms,input_px,value,upper,page,start/total\n")
    var on = false
    var applied = 0.0
    private var start = -1L
    private var last = 0L

    fun write(list: LazyListState) {
        val now = System.nanoTime()
        if (start < 0) { start = now; last = now }
        val info = list.layoutInfo
        val page = (info.viewportEndOffset - info.viewportStartOffset).toDouble()
        // (where it is: the judge asks only whether it's at the top or at the end)
        val upper = 2_000_000.0
        val value = when { !list.canScrollBackward -> 0.0; !list.canScrollForward -> upper - page; else -> 1_000_000.0 }
        val tms = "%.3f".format((now - start) / 1e6)
        out.append("F,$tms,${"%.3f".format((now - last) / 1e6)},${"%.2f".format(applied)},$value,$upper,$page,0/${info.totalItemsCount}\n")
        for (item in info.visibleItemsInfo) out.append("R,$tms,${item.key.hashCode()},${item.offset},${item.size}\n")
        last = now
    }
}
