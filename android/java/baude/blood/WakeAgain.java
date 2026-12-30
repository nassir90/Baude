package baude.blood;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;

/** The phone's been restarted: "Hey Meta" is listened for again, where it was on, as far as Android lets it (Wake.restart). */
public final class WakeAgain extends BroadcastReceiver {
    @Override public void onReceive(Context in, Intent what) {
        if (Intent.ACTION_BOOT_COMPLETED.equals(what.getAction())) Wake.restart(in);
    }
}
