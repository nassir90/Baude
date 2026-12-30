package baude.blood;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageInstaller;
import android.widget.Toast;

/** What Android says of putting a newer version of this app in place: its own question is shown, and why it couldn't be is said. */
public final class Installed extends BroadcastReceiver {
    static final String SAID = "baude.blood.INSTALLED";

    @Override public void onReceive(Context in, Intent what) {
        if (Intent.ACTION_MY_PACKAGE_REPLACED.equals(what.getAction())) { replaced(in); return; }
        if (!SAID.equals(what.getAction())) return;
        int how = what.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE);
        if (how == PackageInstaller.STATUS_PENDING_USER_ACTION) {
            Intent ask = what.getParcelableExtra(Intent.EXTRA_INTENT);
            if (ask != null) in.startActivity(ask.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
        } else if (how != PackageInstaller.STATUS_SUCCESS) {
            in.getSharedPreferences(Updates.KEPT, Context.MODE_PRIVATE).edit().clear().commit();
            String why = what.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE);
            if (how != PackageInstaller.STATUS_FAILURE_ABORTED) Toast.makeText(in, "Couldn't update: " + (why == null ? "status " + how : why), Toast.LENGTH_LONG).show();
        }
    }

    /** This is the new one. Where it was Update that put it there, that's said: what it was for is taken by the app as it starts (Updates.mine). */
    private static void replaced(Context in) {
        Hourly.takeBack(in);
        HeyMetaGone.forget(in);
        SharedPreferences kept = in.getSharedPreferences(Updates.KEPT, Context.MODE_PRIVATE);
        if (System.currentTimeMillis() - kept.getLong("at", 0) > 600_000) return;
        Updates.empty(in);
        Hourly.updated(in, kept.getLong("code", 0) - kept.getLong("from", 0));
    }
}
