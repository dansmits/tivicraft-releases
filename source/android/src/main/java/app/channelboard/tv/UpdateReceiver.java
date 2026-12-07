package app.channelboard.tv;

import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageInfo;
import android.content.pm.PackageInstaller;
import android.net.Uri;
import android.os.Build;
import android.provider.Settings;
import android.util.Log;

import java.io.File;
import java.io.FileInputStream;
import java.io.InputStream;
import java.io.OutputStream;

/**
 * Installs an update of this app that the management server sent, through Android's own installer. Android asks
 * the person to confirm with an Install button, except on Android 12 and later once this app installed itself
 * before. Android refuses an update that isn't signed with the same key as the app already installed.
 *
 * It also hears the installer's answer. It doesn't open the app again once it has been replaced: Android 10 and
 * later refuse to let an app start itself from the background, so the TV goes back to its home screen.
 */
public class UpdateReceiver extends BroadcastReceiver {
    private static final String TAG = "Tivicraft";
    static final String ACTION_RESULT = "app.channelboard.tv.UPDATE_RESULT";

    /** Whether the app is on screen. Android 10 and later don't let an app open a screen from the background. */
    static volatile boolean foreground;
    /**
     * Android's Install screen for an update installed while the app was in the background (an automatic update
     * when the app was left): shown the next time the app comes back. Not needed on Android 12 and later once the
     * app installed itself, where no screen is shown at all.
     */
    static volatile Intent waitingConfirm;

    /**
     * The last thing that went wrong with an update, for the management server and Settings > About to show. Empty
     * when nothing did. Kept in the app's preferences, so it survives the app being closed before it's reported.
     */
    private static final String PROBLEM = "update_problem";

    private static final String PROBLEM_VERSION = "update_problem_version";

    /** The problem, unless the app has been updated since it was noted. */
    static String problem(Context context) {
        android.content.SharedPreferences prefs = context.getSharedPreferences(BootReceiver.PREFS, Context.MODE_PRIVATE);
        String text = prefs.getString(PROBLEM, "");
        if (!text.isEmpty() && !prefs.getString(PROBLEM_VERSION, "").equals(appVersion(context))) {
            setProblem(context, "");
            return "";
        }
        return text;
    }

    static void setProblem(Context context, String text) {
        context.getSharedPreferences(BootReceiver.PREFS, Context.MODE_PRIVATE).edit()
            .putString(PROBLEM, text)
            .putString(PROBLEM_VERSION, appVersion(context))
            .apply();
    }

    /** "code|name" of the installed app. */
    static String appVersion(Context context) {
        try {
            PackageInfo info = context.getPackageManager().getPackageInfo(context.getPackageName(), 0);
            long code = Build.VERSION.SDK_INT >= 28 ? info.getLongVersionCode() : info.versionCode;
            return code + "|" + (info.versionName == null ? "" : info.versionName);
        } catch (Exception e) {
            return "0|";
        }
    }

    /** Whether Android lets this app install apps ("Install unknown apps" in the TV's settings). */
    static boolean canInstall(Context context) {
        if (Build.VERSION.SDK_INT < 26) {
            return true;
        }
        return context.getPackageManager().canRequestPackageInstalls();
    }

    /**
     * Opens the TV's settings where this app can be allowed to install apps, and notes the problem for the
     * management server. Some TVs open the whole list of apps rather than this app's own switch.
     */
    static void askToAllow(Context context) {
        setProblem(context, "Allow Tivicraft to install apps on this TV (Settings > Apps > Security & restrictions > Unknown sources), then try the update again");
        if (Build.VERSION.SDK_INT < 26) {
            return;
        }
        try {
            Intent open = new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:" + context.getPackageName()));
            open.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            context.startActivity(open);
        } catch (Exception e) {
            Log.w(TAG, "update: couldn't open the install apps setting", e);
        }
    }

    /** Hands the downloaded APK to Android's installer. False when it couldn't even start. */
    static boolean install(Context context, String path) {
        File file = new File(path);
        try {
            PackageInstaller installer = context.getPackageManager().getPackageInstaller();
            PackageInstaller.SessionParams params = new PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL);
            params.setAppPackageName(context.getPackageName());
            params.setSize(file.length());
            if (Build.VERSION.SDK_INT >= 31) {
                params.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED);
            }
            int id = installer.createSession(params);
            try (PackageInstaller.Session session = installer.openSession(id)) {
                try (InputStream in = new FileInputStream(file); OutputStream out = session.openWrite("tivicraft.apk", 0, file.length())) {
                    byte[] buffer = new byte[64 * 1024];
                    int n;
                    while ((n = in.read(buffer)) > 0) {
                        out.write(buffer, 0, n);
                    }
                    session.fsync(out);
                }
                Intent answer = new Intent(context, UpdateReceiver.class).setAction(ACTION_RESULT);
                int flags = PendingIntent.FLAG_UPDATE_CURRENT | (Build.VERSION.SDK_INT >= 31 ? PendingIntent.FLAG_MUTABLE : 0);
                session.commit(PendingIntent.getBroadcast(context, id, answer, flags).getIntentSender());
            }
            setProblem(context, "");
            return true;
        } catch (Exception e) {
            Log.w(TAG, "update: couldn't start the installer", e);
            setProblem(context, "Couldn't start the installer: " + e.getMessage());
            return false;
        }
    }

    @Override
    public void onReceive(Context context, Intent intent) {
        if (!ACTION_RESULT.equals(intent.getAction())) {
            return;
        }
        int status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE);
        if (status == PackageInstaller.STATUS_PENDING_USER_ACTION) {
            // Android wants the person to confirm: show its Install screen.
            Intent confirm = intent.getParcelableExtra(Intent.EXTRA_INTENT);
            if (confirm != null) {
                confirm.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                if (!foreground) {
                    waitingConfirm = confirm;
                    return;
                }
                try {
                    context.startActivity(confirm);
                } catch (Exception e) {
                    Log.w(TAG, "update: couldn't show the install screen", e);
                    setProblem(context, "Couldn't show the install screen");
                }
            }
        } else if (status != PackageInstaller.STATUS_SUCCESS) {
            String message = intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE);
            Log.w(TAG, "update: install failed, status " + status + ": " + message);
            setProblem(context, status == PackageInstaller.STATUS_FAILURE_ABORTED
                ? "The update wasn't installed: Android's Install screen was closed without choosing Install (it starts on Cancel; press Right first)"
                : "The update wasn't installed: " + (message == null ? "error " + status : message));
        }
    }
}
