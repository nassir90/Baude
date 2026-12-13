package dev.baude.android

import com.jcraft.jsch.ChannelDirectTCPIP
import java.io.Closeable
import java.io.DataInputStream
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Semaphore
import kotlin.concurrent.thread

/** WebView's SOCKS endpoint. Only present during an explicit route, owned by
 * the uid-checked browser link. Each TCP stream uses the selected SSH session. */
internal class BrowserRoute(private val channel: () -> ChannelDirectTCPIP?) : Closeable {
    private val listener = ServerSocket(0, 32, InetAddress.getByName("127.0.0.1"))
    val port = listener.localPort
    private val active = ConcurrentHashMap.newKeySet<Socket>()
    private val slots = Semaphore(48)

    init {
        thread(isDaemon = true, name = "emission-route") {
            while (!listener.isClosed) {
                val socket = try { listener.accept() } catch (_: Exception) { break }
                if (!slots.tryAcquire()) { socket.close(); continue }
                active.add(socket)
                thread(isDaemon = true, name = "emission-stream") {
                    try {
                        socket.use { if (!listener.isClosed) serve(it) }
                    } catch (_: Exception) {
                        // Closing the socket fails the WebView request. Never fall back to direct.
                    } finally {
                        active.remove(socket)
                        slots.release()
                    }
                }
            }
        }
    }

    private fun serve(socket: Socket) {
        socket.soTimeout = 10000
        socket.tcpNoDelay = true
        val input = DataInputStream(socket.getInputStream())
        val output = socket.getOutputStream()
        require(input.readUnsignedByte() == 5)
        val methods = ByteArray(input.readUnsignedByte()).also { input.readFully(it) }
        require(0.toByte() in methods)
        output.write(byteArrayOf(5, 0))
        require(input.readUnsignedByte() == 5 && input.readUnsignedByte() == 1 && input.readUnsignedByte() == 0)
        val host = when (val type = input.readUnsignedByte()) {
            1, 4 -> InetAddress.getByAddress(ByteArray(if (type == 1) 4 else 16).also { input.readFully(it) }).hostAddress!!
            3 -> ByteArray(input.readUnsignedByte()).also { input.readFully(it) }.toString(Charsets.US_ASCII)
            else -> return
        }
        val port = input.readUnsignedShort()
        require(port != 0 && host.isNotEmpty() && host.all { it.code in 33..126 })
        val ch = channel() ?: return
        try {
            ch.setHost(host)
            ch.setPort(port)
            ch.setOrgIPAddress("127.0.0.1")
            ch.setOrgPort(socket.port)
            val remote = ch.inputStream
            val upstream = ch.outputStream
            ch.connect(10000)
            output.write(byteArrayOf(5, 0, 0, 1, 0, 0, 0, 0, 0, 0))
            socket.soTimeout = 0
            thread(isDaemon = true, name = "emission-read") {
                try { remote.copyTo(output, 32768) } catch (_: Exception) {} finally { socket.close() }
            }
            val buffer = ByteArray(32768)
            while (true) {
                val n = input.read(buffer)
                if (n < 0) break
                upstream.write(buffer, 0, n)
                upstream.flush()
            }
        } finally { ch.disconnect() }
    }

    override fun close() {
        listener.close()
        active.forEach { runCatching { it.close() } }
    }
}
