package test.speech;

import android.content.Intent;
import android.os.Bundle;
import android.os.Handler;
import android.os.RemoteException;
import android.speech.RecognitionService;
import android.speech.SpeechRecognizer;
import java.util.ArrayList;
import java.util.Collections;

/** Emulator only. No audio input: canned results through the system recognizer binder. */
public final class Words extends RecognitionService {
    private final Handler timer = new Handler(android.os.Looper.getMainLooper());
    private int count;
    /** What's to be heard next, told by the test: `am broadcast -n test.speech/.Words\$Say --es said "…"`. */
    private static final java.util.ArrayDeque<String> next = new java.util.ArrayDeque<>();

    public static final class Say extends android.content.BroadcastReceiver {
        @Override public void onReceive(android.content.Context c, Intent i) {
            String said = i.getStringExtra("said");
            if (said != null) synchronized (next) { next.add(said); }
        }
    }

    @Override protected void onStartListening(Intent intent, Callback c) {
        createContext(new android.content.ContextParams.Builder().setNextAttributionSource(c.getCallingAttributionSource()).build());
        try { c.readyForSpeech(new Bundle()); } catch (RemoteException e) { return; }
        timer.postDelayed(() -> {
            Bundle result = new Bundle();
            String told;
            synchronized (next) { told = next.poll(); }
            String phrase = told != null ? told : "Lantern " + (++count);
            if (told != null) count++;
            result.putStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION, new ArrayList<>(Collections.singleton(phrase)));
            try { c.results(result); android.util.Log.i("RigWords", phrase); } catch (RemoteException ignored) {}
        }, count == 0 ? 1200 : 5000);
    }
    @Override protected void onCancel(Callback c) { timer.removeCallbacksAndMessages(null); }
    @Override protected void onStopListening(Callback c) {
        onCancel(c);
        try { c.results(new Bundle()); } catch (RemoteException ignored) {}
    }
}
