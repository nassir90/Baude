package baude.blood;

import android.content.ComponentName;
import android.content.Intent;
import android.content.pm.ResolveInfo;
import android.os.Build;
import android.os.Bundle;
import android.speech.RecognitionListener;
import android.speech.RecognitionService;
import android.speech.SpeechRecognizer;
import java.util.List;

/** The recogniser a digital assistant must name. It's the phone's own, passed on: every request goes to the phone's other recogniser
 * (Google's where there is one), so dictation everywhere goes on as before Baude was chosen. */
public final class Recognizer extends RecognitionService {
    private SpeechRecognizer on;

    /** Whose recogniser comes first, Google's dictation the phone had before. */
    private static final String[] FIRST = {"com.google.android.googlequicksearchbox", "com.google.android.as", "com.google.android.tts"};

    /** The recogniser that isn't ours: Google's dictation first, else any. */
    static ComponentName other(android.content.Context in) {
        List<ResolveInfo> all = in.getPackageManager().queryIntentServices(new Intent(RecognitionService.SERVICE_INTERFACE), 0);
        ComponentName best = null;
        int rank = Integer.MAX_VALUE;
        for (ResolveInfo r : all) {
            if (r.serviceInfo == null || in.getPackageName().equals(r.serviceInfo.packageName)) continue;
            int at = java.util.Arrays.asList(FIRST).indexOf(r.serviceInfo.packageName);
            if (at < 0) at = FIRST.length;
            if (at < rank) { rank = at; best = new ComponentName(r.serviceInfo.packageName, r.serviceInfo.name); }
        }
        return best;
    }

    @Override protected void onStartListening(Intent asked, Callback to) {
        end();
        ComponentName target = other(this);
        if (target == null) { error(to, SpeechRecognizer.ERROR_CLIENT); return; }
        // (Android checks the microphone of every app in the chain: without Baude's the other one would refuse it, and the app would wait)
        if (checkSelfPermission(android.Manifest.permission.RECORD_AUDIO) != android.content.pm.PackageManager.PERMISSION_GRANTED) {
            error(to, SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS); return;
        }
        // (as the app that asked, through us: Android checks the microphone of each in the chain)
        android.content.Context as = Build.VERSION.SDK_INT >= 31
            ? createContext(new android.content.ContextParams.Builder().setNextAttributionSource(to.getCallingAttributionSource()).build()) : this;
        on = SpeechRecognizer.createSpeechRecognizer(as, target);
        on.setRecognitionListener(new RecognitionListener() {
            @Override public void onReadyForSpeech(Bundle b) { try { to.readyForSpeech(b); } catch (Exception e) { } }
            @Override public void onBeginningOfSpeech() { try { to.beginningOfSpeech(); } catch (Exception e) { } }
            @Override public void onRmsChanged(float db) { try { to.rmsChanged(db); } catch (Exception e) { } }
            @Override public void onBufferReceived(byte[] b) { try { to.bufferReceived(b); } catch (Exception e) { } }
            @Override public void onEndOfSpeech() { try { to.endOfSpeech(); } catch (Exception e) { } }
            @Override public void onError(int e) { error(to, e); end(); }
            @Override public void onResults(Bundle b) { try { to.results(b); } catch (Exception e) { } end(); }
            @Override public void onPartialResults(Bundle b) { try { to.partialResults(b); } catch (Exception e) { } }
            @Override public void onEvent(int t, Bundle b) { }
        });
        on.startListening(asked);
    }

    @Override protected void onStopListening(Callback to) { if (on != null) on.stopListening(); }
    @Override protected void onCancel(Callback to) { end(); }
    @Override public void onDestroy() { end(); super.onDestroy(); }

    private void end() { if (on != null) { on.destroy(); on = null; } }
    private static void error(Callback to, int e) { try { to.error(e); } catch (Exception x) { } }
}
