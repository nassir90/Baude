package dev.baude.android

/** An MP4's boxes as far as its size (tests/test_inbox.py's mp4_clip): ftyp, an mdat, then moov's trak's tkhd (width ×
 * height; turned, its matrix a quarter turn, as a phone's portrait clip has it). Not playable. */
internal fun fakeMp4(width: Int, height: Int, turned: Boolean = false, version: Int = 0): ByteArray {
    fun box(kind: String, body: ByteArray): ByteArray =
        java.nio.ByteBuffer.allocate(8 + body.size).putInt(8 + body.size).put(kind.toByteArray(Charsets.ISO_8859_1)).put(body).array()
    val one = 0x10000
    val matrix = if (turned) intArrayOf(0, one, 0, -one, 0, 0, 0, 0, 0x40000000) else intArrayOf(one, 0, 0, 0, one, 0, 0, 0, 0x40000000)
    val tkhd = java.nio.ByteBuffer.allocate(4 + (if (version == 1) 32 else 20) + 16 + 36 + 8)
    tkhd.put(byteArrayOf(version.toByte(), 0, 0, 3)).put(ByteArray(if (version == 1) 32 else 20)).put(ByteArray(16))
    matrix.forEach { tkhd.putInt(it) }
    tkhd.putInt(width shl 16).putInt(height shl 16)
    return box("ftyp", "isom\u0000\u0000\u0000\u0000isom".toByteArray(Charsets.ISO_8859_1)) + box("mdat", ByteArray(40)) +
        box("moov", box("mvhd", ByteArray(100)) + box("trak", box("tkhd", tkhd.array()) + box("mdia", ByteArray(8))))
}
