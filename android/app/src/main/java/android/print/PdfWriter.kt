package android.print

import android.os.CancellationSignal
import android.os.ParcelFileDescriptor
import java.io.File

/** A page's print adapter (WebView.createPrintDocumentAdapter) written to a PDF file in pages, with no print dialog:
 * the phone's save_pdf (dev.baude.android.Control). In this package, where the adapter's callbacks can be made. */
object PdfWriter {
    fun write(adapter: PrintDocumentAdapter, file: File, done: (String?) -> Unit) {
        val attributes = PrintAttributes.Builder().setMediaSize(PrintAttributes.MediaSize.ISO_A4)
            .setResolution(PrintAttributes.Resolution("pdf", "pdf", 300, 300))
            .setMinMargins(PrintAttributes.Margins.NO_MARGINS).build()
        var finished = false
        val end = { why: String? -> if (!finished) { finished = true; adapter.onFinish(); done(why) } }
        adapter.onStart()
        adapter.onLayout(null, attributes, CancellationSignal(), object : PrintDocumentAdapter.LayoutResultCallback() {
            override fun onLayoutFinished(info: PrintDocumentInfo, changed: Boolean) {
                val fd = try {
                    ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_CREATE or
                        ParcelFileDescriptor.MODE_TRUNCATE or ParcelFileDescriptor.MODE_READ_WRITE)
                } catch (e: Exception) {
                    return end(e.message ?: "$e")
                }
                adapter.onWrite(arrayOf(PageRange.ALL_PAGES), fd, CancellationSignal(),
                    object : PrintDocumentAdapter.WriteResultCallback() {
                        override fun onWriteFinished(pages: Array<PageRange>) { fd.close(); end(null) }
                        override fun onWriteFailed(error: CharSequence?) {
                            fd.close()
                            end(error?.toString() ?: "the page couldn't be printed")
                        }
                        override fun onWriteCancelled() { fd.close(); end("cancelled") }
                    })
            }

            override fun onLayoutFailed(error: CharSequence?) = end(error?.toString() ?: "the page couldn't be laid out")
            override fun onLayoutCancelled() = end("cancelled")
        }, null)
    }
}
