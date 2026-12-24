package dev.baude.android

import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

private val pictures = PictureCache("markdown.pictures", 32 * 1024 * 1024, fetched = true)

private const val MAX_PICTURE_BYTES = 20_000_000

/** Up to n bytes of a stream (InputStream.readNBytes is for Android 13 and later). */
fun java.io.InputStream.readUpTo(n: Int): ByteArray {
    val out = java.io.ByteArrayOutputStream()
    val buf = ByteArray(8192)
    while (out.size() < n) {
        val got = read(buf, 0, minOf(buf.size, n - out.size()))
        if (got < 0) break
        out.write(buf, 0, got)
    }
    return out.toByteArray()
}

/** A picture's bytes: a web one fetched, a file of the chat's host read from it; null if it can't be had. */
internal suspend fun bytesOf(place: ChatPlace?, src: String): ByteArray? {
    if (src.startsWith("http://") || src.startsWith("https://")) return withContext(Dispatchers.IO) {
        try {
            val conn = java.net.URL(src).openConnection() as java.net.HttpURLConnection
            conn.connectTimeout = 15_000
            conn.readTimeout = 15_000
            conn.inputStream.use { it.readUpTo(MAX_PICTURE_BYTES) }
        } catch (_: Exception) {
            null
        }
    }
    place ?: return null
    val path = PathCheck.absolute(place, src.removePrefix("file://")) ?: return null
    return hostFile(place.hostId, path, MAX_PICTURE_BYTES, sid = place.sid)
}

/** A `![alt](src)` line of a reply (widgets.MarkdownImage): its source as a link, the picture 4 under it (a host's
 * file read, a web one fetched); while a web one comes, or if it can't be had, only "Image: <link>". */
@Composable
fun MarkdownImage(alt: String, src: String) {
    val c = LocalBaude.current
    val place = LocalChatPlace.current
    val uri = LocalUriHandler.current
    val density = LocalDensity.current
    val shown = src.removePrefix("file://")
    val web = shown.startsWith("http://") || shown.startsWith("https://")
    val cacheKey = if (web) shown else (place?.hostId.orEmpty() + ":" + (place?.let { PathCheck.absolute(it, shown) } ?: shown))
    val pic = drawnPicture(pictures, cacheKey, (Tokens.Markdown.imageEdge.value * density.density).toInt(), ::maxOf) { bytesOf(place, shown) }?.picture
    fun open() {
        if (web) try { uri.openUri(shown) } catch (_: Exception) {}
        else place?.let { FileLinks.open(Wanted(it.hostId, PathCheck.absolute(it, shown) ?: shown, null, false)) }
    }
    val link = SpanStyle(color = c.accent, textDecoration = TextDecoration.Underline)
    if (pic == null) {
        val label = alt.ifBlank { src }
        val mark = "\u0001"
        val whole = Wording.Images.link(link = mark)
        Text(buildAnnotatedString {
            append(whole.substringBefore(mark))
            pushLink(LinkAnnotation.Clickable(shown, TextLinkStyles(link)) { open() })
            append(label)
            pop()
            append(whole.substringAfter(mark))
        }, style = Type.body, color = c.fg)
        return
    }
    Column {
        Text(buildAnnotatedString {
            pushLink(LinkAnnotation.Clickable(shown, TextLinkStyles(link)) { open() })
            append(shown)
            pop()
        }, style = Type.body, color = c.fg, maxLines = 1, overflow = TextOverflow.MiddleEllipsis, modifier = Modifier.fillMaxWidth())
        BoxWithConstraints(Modifier.padding(top = Tokens.Markdown.imageGap)) {
            val longest = maxOf(pic.width, pic.height).toFloat()
            val scale = minOf(1f, Tokens.Markdown.imageEdge.value / longest)
            val w = minOf((pic.width * scale).dp, maxWidth)
            val h = w * pic.height / pic.width
            ImageTouch("md:$src") {
                Image(pic, Wording.Images.clickTip(name = shown.ifBlank { alt }), contentScale = ContentScale.FillBounds,
                    modifier = Modifier.width(w).height(h).clip(RoundedCornerShape(Tokens.Markdown.imageRadius)))
            }
        }
    }
}
