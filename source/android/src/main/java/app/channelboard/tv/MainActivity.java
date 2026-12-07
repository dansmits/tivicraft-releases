package app.channelboard.tv;

import android.app.AlertDialog;
import android.app.PictureInPictureParams;
import android.Manifest;
import android.content.ActivityNotFoundException;
import android.content.pm.PackageManager;
import android.content.BroadcastReceiver;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.IntentFilter;
import android.content.SharedPreferences;
import android.content.res.Configuration;
import android.content.Intent;
import android.graphics.PixelFormat;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.speech.RecognitionListener;
import android.speech.RecognizerIntent;
import android.speech.SpeechRecognizer;
import android.text.InputType;
import android.view.KeyEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowManager;
import android.view.inputmethod.EditorInfo;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.Toast;

import java.io.File;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;

import com.google.androidgamesdk.GameActivity;

import java.util.ArrayList;

/**
 * Hosts the app. The Rust part draws the whole interface on a clear layer, and the video pictures sit
 * beneath that layer. This class owns those pictures, passes the remote's keys along, and shows the
 * on-screen keyboard. The Rust part calls the public methods here from its own thread.
 */
public class MainActivity extends GameActivity {
    static {
        System.loadLibrary("channelboard_tv");
    }

    private static final int SLOTS = 4;
    private static final int KEY_CENTER = KeyEvent.KEYCODE_DPAD_CENTER;
    private static final int KEY_MENU = KeyEvent.KEYCODE_MENU;

    private final Handler ui = new Handler(Looper.getMainLooper());
    private final VideoSlot[] slots = new VideoSlot[SLOTS];
    private final Runnable tick = new Runnable() {
        @Override
        public void run() {
            for (VideoSlot slot : slots) {
                if (slot != null) {
                    slot.tick();
                }
            }
            ui.postDelayed(this, 500);
        }
    };

    private FrameLayout root;
    private TrailerView trailer;
    /** An automatic update that's downloaded and waits: it's installed when the app goes to the background. */
    private volatile String pendingUpdate;

    private final ArrayList<int[]> keys = new ArrayList<>();
    private String[] typed;
    private boolean okDown;
    private boolean okHeld;
    /** When OK went down, so a hold is caught even from a remote that doesn't repeat keys. */
    private long okDownAt;
    private String videoOptions = "";
    private boolean pipOnHome;
    private volatile boolean inPipNow;
    private BroadcastReceiver wakeReceiver;
    private String pickId;

    /** Tells the Rust part there are keys or typed text waiting, and to draw again. */
    static native void nativeWake();

    /** Tells the app it's being stopped, so it can tell scrob that playback paused. */
    static native void nativeStopped();

    /** Tells the Rust part which activity to talk to. */
    static native void nativeAttach(MainActivity activity);

    @Override
    protected void onCreateSurfaceView() {
        super.onCreateSurfaceView();
        root = (FrameLayout) mSurfaceView.getParent();
        trailer = new TrailerView(this, root);
        // The interface goes above the video, and is see-through wherever it draws nothing.
        mSurfaceView.setZOrderMediaOverlay(true);
        mSurfaceView.getHolder().setFormat(PixelFormat.TRANSLUCENT);
        // Android would otherwise tint the whole screen to show that this view has the focus.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            root.setDefaultFocusHighlightEnabled(false);
            mSurfaceView.setDefaultFocusHighlightEnabled(false);
        }
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        nativeAttach(this);
        super.onCreate(savedInstanceState);
        hideSystemBars();
        ui.post(tick);
        SharedPreferences prefs = getSharedPreferences(BootReceiver.PREFS, MODE_PRIVATE);
        applyWakeWatch(prefs.getBoolean(BootReceiver.ON_WAKE, false));
        pipOnHome = prefs.getBoolean("pip_home", false);
    }

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (hasFocus) {
            hideSystemBars();
        }
    }

    @SuppressWarnings("deprecation")
    private void hideSystemBars() {
        getWindow().getDecorView().setSystemUiVisibility(
                View.SYSTEM_UI_FLAG_FULLSCREEN
                        | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                        | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                        | View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                        | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                        | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION);
    }

    @Override
    protected void onStop() {
        UpdateReceiver.foreground = false;
        nativeStopped();
        // Home pressed, another app opened or the TV gone to sleep: nobody is watching, so install a waiting update.
        String update = pendingUpdate;
        if (update != null && UpdateReceiver.canInstall(this)) {
            pendingUpdate = null;
            UpdateReceiver.install(this, update);
        }
        if (trailer != null) {
            trailer.close();
        }
        for (VideoSlot slot : slots) {
            if (slot != null) {
                slot.suspend();
            }
        }
        super.onStop();
    }

    @Override
    protected void onStart() {
        super.onStart();
        UpdateReceiver.foreground = true;
        // An update installed while the app was away needs its Install screen now that it's back.
        Intent confirm = UpdateReceiver.waitingConfirm;
        if (confirm != null) {
            UpdateReceiver.waitingConfirm = null;
            try {
                startActivity(confirm);
            } catch (Exception e) {
                UpdateReceiver.setProblem(this, "Couldn't show the install screen");
            }
        }
        for (VideoSlot slot : slots) {
            if (slot != null) {
                slot.resume();
            }
        }
    }

    @Override
    protected void onDestroy() {
        if (recognizer != null) {
            recognizer.destroy();
            recognizer = null;
        }
        ui.removeCallbacks(tick);
        for (int i = 0; i < SLOTS; i++) {
            if (slots[i] != null) {
                slots[i].release();
                slots[i] = null;
            }
        }
        super.onDestroy();
    }

    // --- The remote -----------------------------------------------------------------------------

    private void queueKey(int code, boolean down, int repeat) {
        synchronized (keys) {
            keys.add(new int[] {code, down ? 1 : 0, repeat});
        }
        nativeWake();
    }

    /** Back acts when it's let go, because holding it asks for full screen (a made-up key, KEY_HOLD_BACK) rather than repeating. */
    private static final int KEY_HOLD_BACK = 999;
    private boolean backDown;
    private boolean backHeld;

    private static boolean isOk(int code) {
        return code == KEY_CENTER
                || code == KeyEvent.KEYCODE_ENTER
                || code == KeyEvent.KEYCODE_NUMPAD_ENTER
                || code == KeyEvent.KEYCODE_BUTTON_A;
    }

    @Override
    public boolean dispatchKeyEvent(KeyEvent event) {
        int code = event.getKeyCode();
        // The TV handles its own volume and power.
        if (code == KeyEvent.KEYCODE_VOLUME_UP
                || code == KeyEvent.KEYCODE_VOLUME_DOWN
                || code == KeyEvent.KEYCODE_VOLUME_MUTE
                || code == KeyEvent.KEYCODE_POWER
                || code == KeyEvent.KEYCODE_HOME) {
            return super.dispatchKeyEvent(event);
        }
        // A trailer playing over the interface takes every other key until it closes.
        if (trailer != null && trailer.showing()) {
            return trailer.onKey(event);
        }
        boolean down = event.getAction() == KeyEvent.ACTION_DOWN;
        if (code == KeyEvent.KEYCODE_BACK) {
            if (down) {
                if (event.isLongPress() || event.getRepeatCount() >= 3) {
                    if (!backHeld) {
                        backHeld = true;
                        queueKey(KEY_HOLD_BACK, true, 0);
                        queueKey(KEY_HOLD_BACK, false, 0);
                    }
                } else if (event.getRepeatCount() == 0) {
                    backDown = true;
                    backHeld = false;
                }
            } else {
                if (backDown && !backHeld) {
                    queueKey(KeyEvent.KEYCODE_BACK, true, 0);
                    queueKey(KeyEvent.KEYCODE_BACK, false, 0);
                }
                backDown = false;
            }
            return true;
        }
        if (isOk(code)) {
            // Pressing OK acts when it's let go, because holding it opens the channel menu instead.
            if (down) {
                if (event.isLongPress() || event.getRepeatCount() >= 3) {
                    if (!okHeld) {
                        okHeld = true;
                        queueKey(KEY_MENU, true, 0);
                        queueKey(KEY_MENU, false, 0);
                    }
                } else if (event.getRepeatCount() == 0) {
                    okDown = true;
                    okHeld = false;
                    okDownAt = android.os.SystemClock.uptimeMillis();
                }
            } else {
                if (okDown && !okHeld && android.os.SystemClock.uptimeMillis() - okDownAt >= 600) {
                    queueKey(KEY_MENU, true, 0);
                    queueKey(KEY_MENU, false, 0);
                } else if (okDown && !okHeld) {
                    queueKey(KEY_CENTER, true, 0);
                    queueKey(KEY_CENTER, false, 0);
                }
                okDown = false;
            }
            return true;
        }
        queueKey(code, down, event.getRepeatCount());
        return true;
    }

    /** Waiting keys, three numbers each: code, down or up, and how often it has repeated. */
    public int[] pollKeys() {
        synchronized (keys) {
            int[] out = new int[keys.size() * 3];
            for (int i = 0; i < keys.size(); i++) {
                int[] key = keys.get(i);
                out[i * 3] = key[0];
                out[i * 3 + 1] = key[1];
                out[i * 3 + 2] = key[2];
            }
            keys.clear();
            return out;
        }
    }

    // --- The on-screen keyboard -----------------------------------------------------------------

    public synchronized String[] pollText() {
        String[] out = typed;
        typed = null;
        return out;
    }

    private synchronized void setTyped(String id, String text) {
        typed = new String[] {id, text};
    }

    public void textDialog(String id, String title, String current, boolean password, boolean multiline) {
        ui.post(() -> {
            if (isFinishing()) {
                return;
            }
            EditText field = new EditText(this);
            field.setText(current);
            field.setSelection(current.length());
            int type = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS;
            if (password) {
                type |= InputType.TYPE_TEXT_VARIATION_PASSWORD;
            }
            if (multiline) {
                type |= InputType.TYPE_TEXT_FLAG_MULTI_LINE;
            }
            field.setInputType(type);
            field.setImeOptions(EditorInfo.IME_ACTION_DONE | EditorInfo.IME_FLAG_NO_EXTRACT_UI);
            field.setSingleLine(!multiline);
            field.setFocusable(true);

            FrameLayout holder = new FrameLayout(this);
            int margin = (int) (24 * getResources().getDisplayMetrics().density);
            holder.setPadding(margin, margin / 2, margin, 0);
            holder.addView(field);

            Runnable accept = () -> {
                setTyped(id, field.getText().toString());
                nativeWake();
            };
            boolean[] accepted = {false};
            Runnable acceptOnce = () -> {
                accepted[0] = true;
                accept.run();
            };
            AlertDialog dialog = new AlertDialog.Builder(this, android.R.style.Theme_DeviceDefault_Dialog_Alert)
                    .setTitle(title.isEmpty() ? "Type here" : title)
                    .setView(holder)
                    .setPositiveButton("OK", (d, which) -> acceptOnce.run())
                    .setNegativeButton("Cancel", null)
                    .create();
            field.setOnEditorActionListener((v, action, event) -> {
                if (action == EditorInfo.IME_ACTION_DONE && !multiline) {
                    acceptOnce.run();
                    dialog.dismiss();
                    return true;
                }
                return false;
            });
            dialog.setOnDismissListener(d -> {
                if (!accepted[0]) {
                    setTyped("cancel", "");
                    nativeWake();
                }
            });
            dialog.getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_VISIBLE);
            dialog.show();
            field.requestFocus();
        });
    }

    // --- Video ----------------------------------------------------------------------------------

    private VideoSlot slot(int index) {
        if (slots[index] == null) {
            slots[index] = new VideoSlot(this, root, () -> nativeWake(), index == 0);
        }
        return slots[index];
    }

    public void videoPlay(int index, String address, String userAgent, int bufferSeconds, boolean live, boolean audio) {
        ui.post(() -> {
            getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
            slot(index).setOptions(videoOptions);
            slot(index).play(address, userAgent, bufferSeconds, live, audio);
        });
    }

    public void videoOptions(String text) {
        videoOptions = text;
    }

    public void videoDisplayMode(String mode) {
        ui.post(() -> {
            if (slots[0] != null) {
                slots[0].setDisplayMode(mode);
            }
        });
    }

    /**
     * One emoji drawn by the system's own text drawing, so it comes out in the system font's colours.
     * Gives width, height, a "has colour" flag, then the ARGB pixels; empty when the font has no glyph.
     */
    public int[] emojiPixels(String cluster, int textPx) {
        try {
            android.graphics.Paint paint = new android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG);
            paint.setColor(0xFFFFFFFF);
            paint.setTextSize(textPx);
            if (!paint.hasGlyph(cluster)) {
                return new int[0];
            }
            android.graphics.Paint.FontMetricsInt fm = paint.getFontMetricsInt();
            int width = Math.max(1, (int) Math.ceil(paint.measureText(cluster)));
            int height = Math.max(1, fm.descent - fm.ascent);
            android.graphics.Bitmap bitmap = android.graphics.Bitmap.createBitmap(width, height, android.graphics.Bitmap.Config.ARGB_8888);
            android.graphics.Canvas canvas = new android.graphics.Canvas(bitmap);
            canvas.drawText(cluster, 0, -fm.ascent, paint);
            int[] pixels = new int[width * height];
            bitmap.getPixels(pixels, 0, width, 0, 0, width, height);
            bitmap.recycle();
            // The paint is white, so a one-colour glyph comes out pure white. Anything else, including an
            // all-grey emoji such as the newspaper, was drawn in the font's own colours.
            int colour = 0;
            for (int p : pixels) {
                if ((p >>> 24) > 128) {
                    int r = (p >> 16) & 0xff, g = (p >> 8) & 0xff, b = p & 0xff;
                    if (r < 230 || g < 230 || b < 230) {
                        colour = 1;
                        break;
                    }
                }
            }
            int[] out = new int[3 + pixels.length];
            out[0] = width;
            out[1] = height;
            out[2] = colour;
            System.arraycopy(pixels, 0, out, 3, pixels.length);
            return out;
        } catch (RuntimeException e) {
            return new int[0];
        }
    }

    public String videoTracks(String kind) {
        VideoSlot slot = slots[0];
        return slot == null ? "" : slot.tracks(kind);
    }

    public void videoSelectTrack(String kind, String id) {
        ui.post(() -> {
            if (slots[0] != null) {
                slots[0].selectTrack(kind, id);
            }
        });
    }

    public void videoExternalSubtitle(String url) {
        ui.post(() -> {
            if (slots[0] != null) {
                slots[0].setExternalSubtitle(url);
            }
        });
    }

    public void videoSubtitleStyle(String style) {
        ui.post(() -> {
            if (slots[0] != null) {
                slots[0].applySubtitleStyle(style);
            }
        });
    }

    public void videoSubtitleDelay(long ms) {
        ui.post(() -> {
            if (slots[0] != null) {
                slots[0].setDelay(ms);
            }
        });
    }

    public void videoStopAll() {
        ui.post(() -> {
            getWindow().getAttributes().preferredDisplayModeId = 0;
            for (int i = 0; i < SLOTS; i++) {
                if (slots[i] != null) {
                    slots[i].release();
                    slots[i] = null;
                }
            }
            getWindow().clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        });
    }

    public void videoLayout(int index, int x, int y, int width, int height) {
        ui.post(() -> {
            if (slots[index] != null) {
                slots[index].place(x, y, width, height);
            }
        });
    }

    public void videoTogglePause() {
        ui.post(() -> {
            if (slots[0] != null) {
                slots[0].togglePause();
            }
        });
    }

    public void videoSeekBy(long ms) {
        ui.post(() -> {
            if (slots[0] != null) {
                slots[0].seekBy(ms);
            }
        });
    }

    public void videoSetAudio(int index) {
        ui.post(() -> {
            for (int i = 0; i < SLOTS; i++) {
                if (slots[i] != null) {
                    slots[i].setAudio(i == index);
                }
            }
        });
    }

    public String videoStatus(int index) {
        VideoSlot slot = slots[index];
        return slot == null ? "idle;0;0;-1;" : slot.status();
    }

    // --- Small things ---------------------------------------------------------------------------

    /** Remembers the switches that matter while the app isn't running. */
    public void setHostOptions(boolean onBoot, boolean onWake, boolean pip) {
        getSharedPreferences(BootReceiver.PREFS, MODE_PRIVATE).edit()
                .putBoolean(BootReceiver.ON_BOOT, onBoot)
                .putBoolean(BootReceiver.ON_WAKE, onWake)
                .putBoolean("pip_home", pip)
                .apply();
        pipOnHome = pip;
        ui.post(() -> applyWakeWatch(onWake));
    }

    /** Brings the app back when the TV wakes, for as long as Android keeps it running. */
    private void applyWakeWatch(boolean on) {
        if (on && wakeReceiver == null) {
            wakeReceiver = new BroadcastReceiver() {
                @Override
                public void onReceive(Context context, Intent intent) {
                    Intent open = new Intent(context, MainActivity.class);
                    open.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_REORDER_TO_FRONT);
                    context.startActivity(open);
                }
            };
            registerReceiver(wakeReceiver, new IntentFilter(Intent.ACTION_SCREEN_ON));
        } else if (!on && wakeReceiver != null) {
            unregisterReceiver(wakeReceiver);
            wakeReceiver = null;
        }
    }

    public boolean inPip() {
        return inPipNow;
    }

    public void startPip() {
        ui.post(this::enterPip);
    }

    private void enterPip() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && slots[0] != null) {
            try {
                enterPictureInPictureMode(new PictureInPictureParams.Builder().build());
            } catch (IllegalStateException e) {
                // This device doesn't offer it.
            }
        }
    }

    @Override
    protected void onUserLeaveHint() {
        super.onUserLeaveHint();
        if (pipOnHome && slots[0] != null) {
            enterPip();
        }
    }

    @Override
    public void onPictureInPictureModeChanged(boolean isInPip, Configuration newConfig) {
        super.onPictureInPictureModeChanged(isInPip, newConfig);
        inPipNow = isInPip;
        if (isInPip && slots[0] != null) {
            slots[0].fill();
        }
        nativeWake();
    }

    public void exitApp() {
        ui.post(this::finishAffinity);
        new Thread(() -> {
            try {
                Thread.sleep(500);
            } catch (InterruptedException ignored) {
            }
            android.os.Process.killProcess(android.os.Process.myPid());
        }).start();
    }

    public String clipboardText() {
        ClipboardManager clipboard = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
        ClipData clip = clipboard == null ? null : clipboard.getPrimaryClip();
        if (clip == null || clip.getItemCount() == 0 || clip.getItemAt(0).getText() == null) {
            return "";
        }
        return clip.getItemAt(0).getText().toString();
    }

    /** Asks Android for a file. It's copied into the app's own folder, and its new path is sent as typed text. */
    public boolean pickFile(String id) {
        pickId = id;
        Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT);
        intent.addCategory(Intent.CATEGORY_OPENABLE);
        intent.setType("*/*");
        if (intent.resolveActivity(getPackageManager()) == null) {
            return false;
        }
        ui.post(() -> startActivityForResult(intent, 71));
        return true;
    }

    private String voiceId = "";
    private SpeechRecognizer recognizer;
    /** "" when idle; "listening", or "listening|" and the words heard so far, while Search's microphone is on. */
    private volatile String voiceState = "";

    /** Whether the TV can turn speech into text, for Search's microphone button. */
    public boolean hasVoiceSearch() {
        return SpeechRecognizer.isRecognitionAvailable(this);
    }

    /**
     * Search's microphone, and Other > Search > Prefer voice search. Listens through the TV's speech service
     * directly, as the keyboard's microphone does: Google's "Speak to search" screen, opened by an
     * app, won't listen on the Shield. What was said is sent as typed text. The service needs this app to
     * hold the microphone permission, so the first press asks for it.
     */
    public boolean voiceSearch(String id) {
        if (!SpeechRecognizer.isRecognitionAvailable(this)) {
            return false;
        }
        voiceId = id;
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
            ui.post(() -> requestPermissions(new String[] {Manifest.permission.RECORD_AUDIO}, 73));
            return true;
        }
        ui.post(this::startListening);
        return true;
    }

    public String voiceState() {
        return voiceState;
    }

    /** Stops listening without searching. */
    public void cancelVoice() {
        ui.post(() -> {
            if (recognizer != null) {
                recognizer.cancel();
            }
            voiceState = "";
            nativeWake();
        });
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions, int[] results) {
        super.onRequestPermissionsResult(requestCode, permissions, results);
        if (requestCode != 73) {
            return;
        }
        if (results.length > 0 && results[0] == PackageManager.PERMISSION_GRANTED) {
            startListening();
        } else {
            Toast.makeText(this, "Voice search needs the microphone. Allow it in the TV's app settings.", Toast.LENGTH_LONG).show();
            setTyped("cancel", "");
            nativeWake();
        }
    }

    private void startListening() {
        if (isFinishing()) {
            return;
        }
        if (recognizer == null) {
            recognizer = SpeechRecognizer.createSpeechRecognizer(this);
            recognizer.setRecognitionListener(new RecognitionListener() {
                @Override public void onReadyForSpeech(Bundle params) {
                    voiceState = "listening";
                    nativeWake();
                }
                @Override public void onPartialResults(Bundle partial) {
                    ArrayList<String> words = partial.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION);
                    if (words != null && !words.isEmpty() && !words.get(0).isEmpty()) {
                        voiceState = "listening|" + words.get(0);
                        nativeWake();
                    }
                }
                @Override public void onResults(Bundle results) {
                    ArrayList<String> words = results.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION);
                    voiceState = "";
                    if (words != null && !words.isEmpty() && !words.get(0).isEmpty()) {
                        setTyped(voiceId, words.get(0));
                    } else {
                        setTyped("cancel", "");
                    }
                    nativeWake();
                }
                @Override public void onError(int error) {
                    voiceState = "";
                    String message = error == SpeechRecognizer.ERROR_NO_MATCH || error == SpeechRecognizer.ERROR_SPEECH_TIMEOUT
                        ? "Didn't catch that. Try again."
                        : error == SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS
                            ? "Voice search needs the microphone. Allow it in the TV's app settings."
                            : "Voice search isn't working right now.";
                    Toast.makeText(MainActivity.this, message, Toast.LENGTH_SHORT).show();
                    setTyped("cancel", "");
                    nativeWake();
                }
                @Override public void onBeginningOfSpeech() {}
                @Override public void onRmsChanged(float rms) {}
                @Override public void onBufferReceived(byte[] buffer) {}
                @Override public void onEndOfSpeech() {}
                @Override public void onEvent(int type, Bundle params) {}
            });
        } else {
            recognizer.cancel();
        }
        Intent intent = new Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH);
        intent.putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM);
        intent.putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true);
        intent.putExtra(RecognizerIntent.EXTRA_CALLING_PACKAGE, getPackageName());
        voiceState = "listening";
        recognizer.startListening(intent);
        nativeWake();
    }

    /** Reminders > Wake up from sleep mode: an alarm at each of these times. */
    public void scheduleWake(long[] times) {
        ReminderWakeReceiver.schedule(this, times);
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode != 71 || resultCode != RESULT_OK || data == null || data.getData() == null) {
            return;
        }
        File target = new File(getFilesDir(), "picked_playlist.m3u");
        try (InputStream in = getContentResolver().openInputStream(data.getData()); OutputStream out = new FileOutputStream(target)) {
            byte[] buffer = new byte[64 * 1024];
            int read;
            while (in != null && (read = in.read(buffer)) > 0) {
                out.write(buffer, 0, read);
            }
            setTyped(pickId, target.getAbsolutePath());
            nativeWake();
        } catch (java.io.IOException e) {
            setTyped("cancel", "");
            nativeWake();
        }
    }

    /** Opens a stream in another app on the TV. */
    public boolean openExternal(String address, String title) {
        try {
            Intent intent = new Intent(Intent.ACTION_VIEW);
            intent.setDataAndType(address.startsWith("/") ? Uri.fromFile(new File(address)) : Uri.parse(address), "video/*");
            intent.putExtra("title", title);
            startActivity(intent);
            return true;
        } catch (ActivityNotFoundException | SecurityException e) {
            return false;
        }
    }

    /** Plays a YouTube trailer full screen over the interface (see TrailerView). */
    public void playTrailer(String id, String title) {
        ui.post(() -> {
            if (trailer != null && !isFinishing()) {
                trailer.show(id, title);
            }
        });
    }

    public boolean openUrl(String address) {
        try {
            startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(address)));
            return true;
        } catch (ActivityNotFoundException e) {
            return false;
        }
    }

    public String deviceName() {
        return Build.MODEL == null ? "Android TV" : Build.MODEL;
    }

    /** "code|name" of this app's installed version. */
    public String appVersion() {
        return UpdateReceiver.appVersion(this);
    }

    /** Asks Android to install the update downloaded to `path` (see UpdateReceiver). */
    public boolean installUpdate(String path) {
        return UpdateReceiver.install(this, path);
    }

    /** What last went wrong with an update, or "". */
    public String updateProblem() {
        return UpdateReceiver.problem(this);
    }

    /** Keeps an automatic update to install when the app goes to the background; empty forgets it. */
    public void setPendingUpdate(String path) {
        pendingUpdate = path == null || path.isEmpty() ? null : path;
    }

    /** Notes why an update can't be taken (see UpdateReceiver.problem). */
    public void noteUpdateProblem(String text) {
        UpdateReceiver.setProblem(this, text);
    }

    /** Forgets the last update problem, when a new update arrives. */
    public void clearUpdateProblem() {
        UpdateReceiver.setProblem(this, "");
    }

    /** Whether Android lets this app install its own updates. */
    public boolean canInstallUpdates() {
        return UpdateReceiver.canInstall(this);
    }

    /** Opens the TV's setting that lets this app install updates. */
    public void askInstallPermission() {
        runOnUiThread(() -> UpdateReceiver.askToAllow(this));
    }
}
