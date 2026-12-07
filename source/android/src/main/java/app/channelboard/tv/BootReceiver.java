package app.channelboard.tv;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;

/** "Auto start app on boot": opens the app when the TV has started, if that setting is on. */
public class BootReceiver extends BroadcastReceiver {
    static final String PREFS = "host_options";
    static final String ON_BOOT = "auto_boot";
    static final String ON_WAKE = "auto_wake";

    @Override
    public void onReceive(Context context, Intent intent) {
        if (!Intent.ACTION_BOOT_COMPLETED.equals(intent.getAction())) {
            return;
        }
        if (context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(ON_BOOT, false)) {
            Intent open = new Intent(context, MainActivity.class);
            open.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            context.startActivity(open);
        }
    }
}
