package app.channelboard.tv;

import android.app.AlarmManager;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.os.Build;
import android.os.PowerManager;

/**
 * Reminders > "Wake up from sleep mode": an alarm for each coming reminder turns the screen on when it's due,
 * and brings the app forward so its reminder popup shows. Android 10 and later may refuse to bring an app
 * forward from the background, and some TVs ignore the wake, hence "May not work on all devices".
 */
public class ReminderWakeReceiver extends BroadcastReceiver {
    /** At most this many alarms are kept, one per coming reminder. */
    static final int MAX = 16;

    @Override
    public void onReceive(Context context, Intent intent) {
        PowerManager power = (PowerManager) context.getSystemService(Context.POWER_SERVICE);
        if (power != null && !power.isInteractive()) {
            @SuppressWarnings("deprecation")
            PowerManager.WakeLock lock = power.newWakeLock(
                    PowerManager.SCREEN_BRIGHT_WAKE_LOCK | PowerManager.ACQUIRE_CAUSES_WAKEUP | PowerManager.ON_AFTER_RELEASE,
                    "channelboard:reminder");
            lock.acquire(10_000);
        }
        try {
            Intent open = new Intent(context, MainActivity.class);
            open.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_REORDER_TO_FRONT);
            context.startActivity(open);
        } catch (RuntimeException e) {
            // Android refused to start it from the background; the screen is on, and the popup shows once the app is opened.
        }
    }

    private static PendingIntent intentFor(Context context, int index, int extraFlags) {
        Intent intent = new Intent(context, ReminderWakeReceiver.class);
        return PendingIntent.getBroadcast(context, index, intent, PendingIntent.FLAG_IMMUTABLE | extraFlags);
    }

    /** Replaces every alarm with one at each of these times, in milliseconds since 1970. */
    static void schedule(Context context, long[] times) {
        AlarmManager alarms = (AlarmManager) context.getSystemService(Context.ALARM_SERVICE);
        if (alarms == null) {
            return;
        }
        for (int i = 0; i < MAX; i++) {
            PendingIntent old = intentFor(context, i, PendingIntent.FLAG_NO_CREATE);
            if (old != null) {
                alarms.cancel(old);
                old.cancel();
            }
        }
        long now = System.currentTimeMillis();
        int index = 0;
        for (long at : times) {
            if (index >= MAX) {
                break;
            }
            if (at <= now) {
                continue;
            }
            PendingIntent pending = intentFor(context, index++, PendingIntent.FLAG_UPDATE_CURRENT);
            boolean exact = Build.VERSION.SDK_INT < Build.VERSION_CODES.S || alarms.canScheduleExactAlarms();
            if (exact) {
                alarms.setExactAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, at, pending);
            } else {
                alarms.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, at, pending);
            }
        }
    }
}
