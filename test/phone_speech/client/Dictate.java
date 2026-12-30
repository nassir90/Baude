package test.client;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;
import android.speech.RecognitionListener;
import android.speech.RecognizerIntent;
import android.speech.SpeechRecognizer;
import android.util.Log;
import java.util.ArrayList;

/** Emulator only. Another app's dictation through the phone's default recogniser, logged as "Client". */
public final class Dictate extends Activity {
    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        SpeechRecognizer r = SpeechRecognizer.createSpeechRecognizer(this);
        r.setRecognitionListener(new RecognitionListener() {
            public void onReadyForSpeech(Bundle p) { Log.i("Client", "ready"); }
            public void onBeginningOfSpeech() { Log.i("Client", "begin"); }
            public void onRmsChanged(float v) {}
            public void onBufferReceived(byte[] x) {}
            public void onEndOfSpeech() { Log.i("Client", "end"); }
            public void onError(int e) { Log.i("Client", "error " + e); }
            public void onResults(Bundle p) { ArrayList<String> w = p.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION); Log.i("Client", "results " + w); }
            public void onPartialResults(Bundle p) { ArrayList<String> w = p.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION); Log.i("Client", "partial " + w); }
            public void onEvent(int t, Bundle p) {}
        });
        r.startListening(new Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH).putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true));
    }
}
