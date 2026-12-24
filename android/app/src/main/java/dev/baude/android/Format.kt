package dev.baude.android

import java.util.Locale
import kotlin.math.abs

/** Bytes' SHA-1, in hex. */
fun hexSha1(bytes: ByteArray): String =
    java.security.MessageDigest.getInstance("SHA-1").digest(bytes).joinToString("") { "%02x".format(it) }

enum class ByteStyle { FILE, IEC, MEMORY, IMAGE }

/** A byte count formatted for display (baudelib.wording.format_bytes). */
fun formatBytes(n: Number?, style: ByteStyle = ByteStyle.FILE, signed: Boolean = false): String {
    if (n == null) return when (style) { ByteStyle.FILE -> "?"; ByteStyle.IEC -> "N/A"; else -> "–" }
    val raw = n.toDouble()
    if (style == ByteStyle.FILE && raw < 0) return "?"
    val sign = if (!signed) "" else if (raw > 0) "+" else if (raw < 0) "−" else ""
    var v = if (signed) abs(raw) else maxOf(0.0, raw)
    fun f(x: Double, dec: Int = 1) = String.format(Locale.ROOT, if (dec == 0) "%.0f" else "%.1f", x)
    if (style == ByteStyle.MEMORY) return sign + when {
        signed && v < 1L shl 20 -> Wording.Images.sizeKb(kb = f(v / 1024, if (v < 10240) 1 else 0))
        v >= 1L shl 30 -> Wording.Telemetry.sizeGb(gb = f(v / (1L shl 30)))
        else -> Wording.Images.sizeMb(mb = f(v / (1L shl 20), 0))
    }
    if (style == ByteStyle.IMAGE) return sign + if (v >= 1L shl 20) Wording.Images.sizeMb(mb = f(v / (1L shl 20)))
        else Wording.Images.sizeKb(kb = f(v / 1024, 0))
    val iec = style == ByteStyle.IEC
    val units = if (iec) listOf("B", "KiB", "MiB", "GiB", "TiB") else listOf("B", "KB", "MB", "GB", "TB")
    var i = 0
    while (v >= 1024 && i < units.lastIndex) { v /= 1024; i++ }
    return "$sign${f(v, if (i == 0) 0 else 1)}${if (iec) "" else " "}${units[i]}"
}
