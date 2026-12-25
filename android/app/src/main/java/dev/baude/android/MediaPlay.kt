package dev.baude.android

import android.graphics.Matrix
import android.graphics.SurfaceTexture
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.media.MediaPlayer
import android.view.Surface
import android.view.TextureView
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import kotlinx.coroutines.delay

/** A host's video or audio played, with its sound (MediaPlayer, over HostSource: its parts fetched as they're played).
 * One plays at a time: another started pauses it. Made and used on the main thread. */
class MediaPlay(private val file: HostFile) {
    enum class State { IDLE, LOADING, READY, FAILED }

    var state by mutableStateOf(State.IDLE)
        private set
    var playing by mutableStateOf(false)
        private set
    var at by mutableIntStateOf(0) // (milliseconds)
    var length by mutableIntStateOf(0)
        private set
    var size by mutableStateOf(0 to 0)
        private set
    var muted by mutableStateOf(false)
        private set
    /** What of it is here, as shares of it (HostFile.here): as its bar's drawn. */
    var here by mutableStateOf(emptyList<Pair<Float, Float>>())
        private set
    /** It's opened, so parts of it come, or its place moves. */
    val open: Boolean get() = state == State.LOADING || state == State.READY
    private var player: MediaPlayer? = null
    private var source: HostSource? = null
    private var surface: Surface? = null
    private var starts = false
    private val sound = Mesh.app.getSystemService(AudioManager::class.java)
    private val focus = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
        .setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA).build())
        .setOnAudioFocusChangeListener { if (it < 0) pause() }.build()

    /** Played, from where it is (from its start once it's ended); opened first if it isn't. */
    fun play() {
        now?.takeIf { it !== this }?.pause()
        now = this
        starts = true
        val p = player
        if (p == null || state == State.FAILED) return open()
        if (state != State.READY) return
        sound.requestAudioFocus(focus)
        p.start()
        playing = true
    }

    fun pause() {
        starts = false
        if (!playing) return
        player?.pause()
        playing = false
        sound.abandonAudioFocusRequest(focus)
    }

    fun toggle() { if (playing || starts && state == State.LOADING) pause() else play() }

    fun seek(ms: Int) {
        at = ms.coerceIn(0, length)
        if (state == State.READY) player?.seekTo(at.toLong(), MediaPlayer.SEEK_CLOSEST)
    }

    fun mute() {
        muted = !muted
        val v = if (muted) 0f else 1f
        player?.setVolume(v, v)
    }

    /** What a video's drawn on (null: gone). */
    fun on(s: Surface?) {
        surface = s
        try { player?.setSurface(s) } catch (_: IllegalStateException) {}
    }

    /** Where it's got to, read (asked as its bar is drawn). */
    fun tick() {
        if (playing) player?.let { at = it.currentPosition }
        here = file.here
    }

    /** Ticked for as long as it's open: often as it plays, now and then while it's stopped (what was asked for comes). */
    suspend fun follow() {
        do {
            tick()
            delay(if (playing) 100 else 300)
        } while (playing || open && !file.whole)
        tick()
    }

    private fun open() {
        close(keep = true)
        state = State.LOADING
        val from = HostSource(file)
        source = from
        val p = MediaPlayer()
        player = p
        p.setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA).build())
        p.setOnVideoSizeChangedListener { _, w, h -> size = w to h }
        p.setOnPreparedListener {
            length = maxOf(0, p.duration)
            state = State.READY
            if (at in 1 until length) p.seekTo(at.toLong(), MediaPlayer.SEEK_CLOSEST) else at = 0
            if (starts) play()
        }
        p.setOnCompletionListener {
            playing = false
            starts = false
            at = 0
            p.seekTo(0)
            sound.abandonAudioFocusRequest(focus)
        }
        p.setOnErrorListener { _, _, _ -> playing = false; state = State.FAILED; true }
        try {
            p.setDataSource(from)
            surface?.let(p::setSurface)
            if (muted) p.setVolume(0f, 0f)
            p.prepareAsync()
        } catch (_: Exception) {
            state = State.FAILED
        }
    }

    /** Let go of: off this thread, as a player waits for the part it's reading. */
    fun close(keep: Boolean = false) {
        source?.close()
        source = null
        if (playing) sound.abandonAudioFocusRequest(focus)
        playing = false
        state = State.IDLE
        if (!keep) { starts = false; if (now === this) now = null }
        val p = player ?: return
        player = null
        p.setOnErrorListener(null); p.setOnPreparedListener(null); p.setOnCompletionListener(null); p.setOnVideoSizeChangedListener(null)
        Thread({ try { p.release() } catch (_: Exception) {} }, "media-release").start()
    }

    companion object { private var now: MediaPlay? = null }
}

/** A player of file's as long as it's drawn. */
@Composable
fun rememberPlay(file: HostFile): MediaPlay {
    val play = remember(file) { MediaPlay(file) }
    DisposableEffect(play) { onDispose { play.close() } }
    LaunchedEffect(play, play.open, play.playing) { if (play.open) play.follow() }
    return play
}

/** Milliseconds as a player says them: 0:07, 12:40, 1:02:03. */
fun clock(ms: Int): String {
    val s = ms / 1000
    return if (s >= 3600) String.format(java.util.Locale.ROOT, "%d:%02d:%02d", s / 3600, s / 60 % 60, s % 60)
    else String.format(java.util.Locale.ROOT, "%d:%02d", s / 60, s % 60)
}

/** A video played in its box, fitted, over its first frame; a tap on it plays or pauses it. Its controls are
 * PlayBar's. */
@Composable
fun VideoFrame(play: MediaPlay, name: String, modifier: Modifier = Modifier, poster: ImageBitmap? = null) {
    Box(modifier.clickable(interactionSource = null, indication = null) { play.toggle() }.semantics { contentDescription = name },
        contentAlignment = Alignment.Center) {
        if (poster != null) Image(poster, null, Modifier.fillMaxSize(), contentScale = ContentScale.Fit)
        AndroidView(factory = { ctx ->
            TextureView(ctx).apply {
                isOpaque = false
                surfaceTextureListener = object : TextureView.SurfaceTextureListener {
                    override fun onSurfaceTextureAvailable(st: SurfaceTexture, w: Int, h: Int) { play.on(Surface(st)) }
                    override fun onSurfaceTextureSizeChanged(st: SurfaceTexture, w: Int, h: Int) {}
                    override fun onSurfaceTextureDestroyed(st: SurfaceTexture): Boolean { play.pause(); play.on(null); return true }
                    override fun onSurfaceTextureUpdated(st: SurfaceTexture) {}
                }
            }
        }, update = { v ->
            v.keepScreenOn = play.playing
            val (w, h) = play.size
            v.post {
                val (sx, sy) = fitVideoScale(v.width, v.height, w, h)
                v.setTransform(Matrix().apply { setScale(sx, sy, v.width / 2f, v.height / 2f) })
            }
        }, modifier = Modifier.fillMaxSize())
        when {
            play.state == MediaPlay.State.LOADING -> CircularProgressIndicator(Modifier.size(44.dp), color = Color.White, strokeWidth = 3.dp)
            play.state == MediaPlay.State.FAILED -> Text(Wording.LinkedMedia.notPlayed(name = name), style = Type.body, color = Color.White,
                textAlign = TextAlign.Center, modifier = Modifier.background(Color.Black.copy(alpha = 0.6f)).padding(12.dp))
            !play.playing -> PlayBadge(56)
        }
    }
}

/** ▶ in a dark disc: what's under it plays. */
@Composable
fun PlayBadge(side: Int) {
    Box(Modifier.size(side.dp).clip(CircleShape).background(Color.Black.copy(alpha = 0.55f)), contentAlignment = Alignment.Center) {
        Icon(Adwaita.MediaPlaybackStart, null, tint = Color.White, modifier = Modifier.size((side * 0.45f).dp))
    }
}

/** A player's controls: play or pause, where it's got to (dragged to go elsewhere; peaks: its sound's shape drawn for
 * it, else a line), how long it is, and (a video's) its sound off or on. */
@Composable
fun PlayBar(play: MediaPlay, name: String, ink: Color, accent: Color, length: Int, peaks: FloatArray? = null, mute: Boolean = false, modifier: Modifier = Modifier) {
    val whole = if (play.length > 0) play.length else length
    Row(modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        val on = play.playing || play.state == MediaPlay.State.LOADING
        Box(Modifier.size(36.dp).clip(CircleShape).background(ink.copy(alpha = 0.12f)).clickable { play.toggle() }
            .semantics { contentDescription = if (on) Wording.LinkedMedia.pause else Wording.LinkedMedia.playFile(name = name) },
            contentAlignment = Alignment.Center) {
            if (play.state == MediaPlay.State.LOADING) CircularProgressIndicator(Modifier.size(20.dp), color = ink, strokeWidth = 2.dp)
            else Icon(if (on) Adwaita.MediaPlaybackPause else Adwaita.MediaPlaybackStart, null, tint = ink, modifier = Modifier.size(16.dp.icon))
        }
        val got = if (whole > 0) (play.at.toFloat() / whole).coerceIn(0f, 1f) else 0f
        Canvas(Modifier.weight(1f).height(28.dp).pointerInput(play, whole) {
            awaitEachGesture {
                val down = awaitFirstDown()
                fun to(x: Float) { if (whole > 0) play.seek((whole * (x / size.width).coerceIn(0f, 1f)).toInt()) }
                to(down.position.x)
                down.consume()
                while (true) {
                    val c = awaitPointerEvent().changes.firstOrNull { it.id == down.id } ?: break
                    if (!c.pressed) break
                    to(c.position.x)
                    c.consume()
                }
            }
        }) {
            if (peaks != null) {
                val step = size.width / peaks.size
                val wide = maxOf(1f, step * 0.6f)
                for ((i, v) in peaks.withIndex()) {
                    val h = maxOf(wide, size.height * v)
                    drawRoundRect(if ((i + 0.5f) / peaks.size <= got) accent else ink.copy(alpha = 0.35f),
                        Offset(i * step, (size.height - h) / 2), Size(wide, h), CornerRadius(wide / 2))
                }
            } else {
                val line = 4.dp.toPx()
                val y = (size.height - line) / 2
                drawRoundRect(ink.copy(alpha = 0.3f), Offset(0f, y), Size(size.width, line), CornerRadius(line / 2))
                for ((from, to) in play.here) drawRoundRect(ink.copy(alpha = 0.45f), Offset(size.width * from, y), Size(size.width * (to - from), line), CornerRadius(line / 2))
                drawRoundRect(accent, Offset(0f, y), Size(size.width * got, line), CornerRadius(line / 2))
                drawCircle(accent, 6.dp.toPx(), Offset(size.width * got, size.height / 2))
            }
        }
        Text(if (whole <= 0) "" else if (play.at > 0) "${clock(play.at)} / ${clock(whole)}" else clock(whole), style = Type.caption, color = ink.copy(alpha = 0.75f), maxLines = 1)
        if (mute) Box(Modifier.size(36.dp).clip(CircleShape).clickable { play.mute() }
            .semantics { contentDescription = if (play.muted) Wording.LinkedMedia.unmute else Wording.LinkedMedia.mute }, contentAlignment = Alignment.Center) {
            Icon(if (play.muted) Adwaita.AudioVolumeMuted else Adwaita.AudioVolumeHigh, null, tint = ink, modifier = Modifier.size(16.dp.icon))
        }
    }
}

/** The sounds played in chats, each going on as its card's scrolled out of sight (its card, back in sight, is of the
 * same one); all stopped as the chat's left. */
object Sounds {
    private val all = HashMap<HostFile, MediaPlay>()

    fun of(file: HostFile): MediaPlay = all.getOrPut(file) { MediaPlay(file) }

    fun unseen(file: HostFile) { all[file]?.takeIf { !it.playing && it.at == 0 }?.let { it.close(); all.remove(file) } }

    fun leave() {
        all.values.forEach { it.close() }
        all.clear()
    }
}

/** file's sound's player, for a card in a chat. */
@Composable
fun soundOf(file: HostFile): MediaPlay {
    val play = remember(file) { Sounds.of(file) }
    DisposableEffect(play) { onDispose { Sounds.unseen(file) } }
    LaunchedEffect(play, play.open, play.playing) { if (play.open) play.follow() }
    return play
}
