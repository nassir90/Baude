package android.print;

import android.os.CancellationSignal;
import android.os.ParcelFileDescriptor;
import java.io.File;
import java.io.IOException;
import java.util.function.Consumer;

/** A page's print adapter written to a PDF in pages, with no print dialog. In this package, where the adapter's callbacks can be made. */
public final class PdfWriter {
    private PdfWriter() { }

    /** `done` is given why it couldn't be, null once it's written. */
    public static void write(PrintDocumentAdapter adapter, File file, Consumer<String> done) {
        PrintAttributes how = new PrintAttributes.Builder().setMediaSize(PrintAttributes.MediaSize.ISO_A4)
            .setResolution(new PrintAttributes.Resolution("pdf", "pdf", 300, 300)).setMinMargins(PrintAttributes.Margins.NO_MARGINS).build();
        boolean[] over = {false};
        Consumer<String> end = why -> { if (over[0]) return; over[0] = true; adapter.onFinish(); done.accept(why); };
        adapter.onStart();
        adapter.onLayout(null, how, new CancellationSignal(), new PrintDocumentAdapter.LayoutResultCallback() {
            @Override public void onLayoutFinished(PrintDocumentInfo info, boolean changed) {
                ParcelFileDescriptor to;
                try { to = ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_CREATE | ParcelFileDescriptor.MODE_TRUNCATE | ParcelFileDescriptor.MODE_READ_WRITE); }
                catch (IOException e) { end.accept(String.valueOf(e.getMessage())); return; }
                adapter.onWrite(new PageRange[] { PageRange.ALL_PAGES }, to, new CancellationSignal(), new PrintDocumentAdapter.WriteResultCallback() {
                    private void shut(String why) { try { to.close(); } catch (IOException e) { } end.accept(why); }
                    @Override public void onWriteFinished(PageRange[] pages) { shut(null); }
                    @Override public void onWriteFailed(CharSequence why) { shut(why == null ? "the page couldn't be printed" : why.toString()); }
                    @Override public void onWriteCancelled() { shut("cancelled"); }
                });
            }
            @Override public void onLayoutFailed(CharSequence why) { end.accept(why == null ? "the page couldn't be laid out" : why.toString()); }
            @Override public void onLayoutCancelled() { end.accept("cancelled"); }
        }, null);
    }
}
