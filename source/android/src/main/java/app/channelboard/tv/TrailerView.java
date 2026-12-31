package app.channelboard.tv;

import android.annotation.SuppressLint;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.graphics.Color;
import android.net.Uri;
import android.os.Handler;
import android.os.Looper;
import android.util.Log;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.ViewGroup;
import android.webkit.JavascriptInterface;
import android.webkit.RenderProcessGoneDetail;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;
import android.widget.TextView;
import android.widget.Toast;

/**
 * A title's trailer, played full screen over the interface with YouTube's own embedded player (the IFrame
 * player API) in a web view. The remote drives it: OK or Play/Pause pauses, Left and Right wind 10 seconds,
 * Back closes. A trailer whose owner doesn't allow embedding opens in the YouTube app instead.
 */
final class TrailerView {
    /** The address the player page says it comes from, so YouTube knows which app embeds it. */
    private static final String ORIGIN = "https://app.channelboard.tv";
    /** How long the player has to start before the trailer is given up on. */
    private static final long START_LIMIT_MS = 20000;
    private static final long HINT_MS = 5000;

    private final MainActivity activity;
    private final FrameLayout root;
    private final Handler ui = new Handler(Looper.getMainLooper());
    private FrameLayout frame;
    private WebView web;
    private TextView hint;
    private String videoId;
    private boolean ready;

    TrailerView(MainActivity activity, FrameLayout root) {
        this.activity = activity;
        this.root = root;
    }

    /** A YouTube video id: 11 letters, digits, '-' or '_'. Nothing else is ever put in the page. */
    static boolean validId(String id) {
        return id != null && id.matches("[A-Za-z0-9_-]{11}");
    }

    boolean showing() {
        return frame != null;
    }

    @SuppressLint("SetJavaScriptEnabled")
    void show(String id, String title) {
        close();
        if (!validId(id)) {
            return;
        }
        videoId = id;
        ready = false;
        try {
            web = new WebView(activity);
        } catch (Throwable e) {
            // A TV without a working web view: the YouTube app is the next best place.
            web = null;
            openApp(id);
            return;
        }
        WebSettings settings = web.getSettings();
        settings.setJavaScriptEnabled(true);
        settings.setDomStorageEnabled(true);
        settings.setMediaPlaybackRequiresUserGesture(false);
        web.setBackgroundColor(Color.BLACK);
        web.setFocusable(false);
        web.setWebViewClient(new Client());
        web.addJavascriptInterface(new Bridge(web), "Tivicraft");

        frame = new FrameLayout(activity);
        frame.setBackgroundColor(Color.BLACK);
        frame.addView(web, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        hint = new TextView(activity);
        hint.setText((title == null || title.isEmpty() ? "" : title + " · trailer      ") + "OK pause    ◀ ▶ 10 seconds    Back close");
        hint.setTextColor(Color.WHITE);
        hint.setTextSize(15);
        hint.setShadowLayer(6, 0, 0, Color.BLACK);
        hint.setPadding(40, 32, 40, 0);
        frame.addView(hint, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.TOP | Gravity.START));
        // Last in the window, so it draws over the interface's layer.
        root.addView(frame, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        web.loadDataWithBaseURL(ORIGIN + "/", page(id), "text/html", "utf-8", null);
        ui.postDelayed(hideHint, HINT_MS);
        ui.postDelayed(startCheck, START_LIMIT_MS);
    }

    void close() {
        ui.removeCallbacks(hideHint);
        ui.removeCallbacks(startCheck);
        if (frame != null) {
            root.removeView(frame);
            frame = null;
        }
        if (web != null) {
            web.stopLoading();
            web.removeJavascriptInterface("Tivicraft");
            web.destroy();
            web = null;
        }
        hint = null;
        MainActivity.nativeWake();
    }

    /** Every key while the trailer shows comes here, apart from the TV's own volume, power and Home. */
    boolean onKey(KeyEvent event) {
        int code = event.getKeyCode();
        boolean down = event.getAction() == KeyEvent.ACTION_DOWN;
        switch (code) {
            case KeyEvent.KEYCODE_BACK:
                if (!down) {
                    close();
                }
                return true;
            case KeyEvent.KEYCODE_DPAD_CENTER:
            case KeyEvent.KEYCODE_ENTER:
            case KeyEvent.KEYCODE_NUMPAD_ENTER:
            case KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE:
            case KeyEvent.KEYCODE_MEDIA_PLAY:
            case KeyEvent.KEYCODE_MEDIA_PAUSE:
                if (!down) {
                    run("toggle()");
                    flashHint();
                }
                return true;
            case KeyEvent.KEYCODE_DPAD_LEFT:
            case KeyEvent.KEYCODE_MEDIA_REWIND:
                if (down) {
                    run("seek(-10)");
                }
                return true;
            case KeyEvent.KEYCODE_DPAD_RIGHT:
            case KeyEvent.KEYCODE_MEDIA_FAST_FORWARD:
                if (down) {
                    run("seek(10)");
                }
                return true;
            default:
                if (!down) {
                    flashHint();
                }
                return true;
        }
    }

    private void run(String script) {
        if (web != null) {
            web.evaluateJavascript(script, null);
        }
    }

    private final Runnable hideHint = () -> {
        if (hint != null) {
            hint.animate().alpha(0f).setDuration(400);
        }
    };

    private void flashHint() {
        if (hint == null) {
            return;
        }
        hint.animate().cancel();
        hint.setAlpha(1f);
        ui.removeCallbacks(hideHint);
        ui.postDelayed(hideHint, HINT_MS);
    }

    private final Runnable startCheck = this::checkStarted;

    private void checkStarted() {
        if (frame != null && !ready) {
            close();
            Toast.makeText(activity, "The trailer didn't start. Check the TV's internet connection.", Toast.LENGTH_LONG).show();
        }
    }

    /** Opens the trailer in the YouTube app, or YouTube's page if there's no app. */
    private void openApp(String id) {
        try {
            activity.startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse("vnd.youtube:" + id)));
        } catch (ActivityNotFoundException | SecurityException e) {
            try {
                activity.startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse("https://www.youtube.com/watch?v=" + id)));
            } catch (ActivityNotFoundException | SecurityException e2) {
                Toast.makeText(activity, "This TV has nothing that can play YouTube trailers.", Toast.LENGTH_LONG).show();
            }
        }
    }

    /**
     * The page runs in a process of its own, which can crash or be ended by Android when memory is short. Unless
     * that's handled here, Android ends the whole app with it.
     */
    private final class Client extends WebViewClient {
        @Override
        public boolean onRenderProcessGone(WebView view, RenderProcessGoneDetail detail) {
            Log.w("Tivicraft", "The trailer's web page " + (detail.didCrash() ? "crashed" : "was ended to free memory"));
            // A web view whose process is gone can only be taken off the screen and destroyed.
            boolean current = view == web;
            if (current) {
                web = null;
            }
            if (view.getParent() instanceof ViewGroup) {
                ((ViewGroup) view.getParent()).removeView(view);
            }
            view.destroy();
            if (current) {
                String id = videoId;
                close();
                openApp(id);
            }
            return true;
        }
    }

    /** Called by the player page, on the web view's own thread. */
    private final class Bridge {
        /** The web view this page is in: a late call from one that's already closed is ignored. */
        private final WebView from;

        Bridge(WebView from) {
            this.from = from;
        }

        private void onUi(Runnable action) {
            ui.post(() -> {
                if (from == web) {
                    action.run();
                }
            });
        }

        @JavascriptInterface
        public void ready() {
            onUi(() -> ready = true);
        }

        @JavascriptInterface
        public void ended() {
            onUi(TrailerView.this::close);
        }

        /** YouTube's error codes: 101, 150 and 153 mean this video can't be played embedded. */
        @JavascriptInterface
        public void error(int code) {
            onUi(() -> {
                String id = videoId;
                close();
                if (code == 101 || code == 150 || code == 153) {
                    openApp(id);
                } else {
                    Toast.makeText(activity, "This trailer can't be played.", Toast.LENGTH_LONG).show();
                }
            });
        }
    }

    private static String page(String id) {
        return "<!doctype html><html><head><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">"
                + "<meta name=\"referrer\" content=\"strict-origin-when-cross-origin\">"
                + "<style>html,body{margin:0;height:100%;background:#000;overflow:hidden}#p{position:absolute;top:0;left:0;width:100%;height:100%}</style>"
                + "</head><body><div id=\"p\"></div>"
                + "<script src=\"https://www.youtube.com/iframe_api\"></script><script>"
                + "var player;"
                + "function onYouTubeIframeAPIReady(){player=new YT.Player('p',{width:'100%',height:'100%',videoId:'" + id + "',"
                + "playerVars:{autoplay:1,controls:1,rel:0,playsinline:1,iv_load_policy:3,origin:'" + ORIGIN + "'},"
                + "events:{onReady:function(e){Tivicraft.ready();e.target.playVideo()},"
                + "onError:function(e){Tivicraft.error(e.data)},"
                + "onStateChange:function(e){if(e.data===0)Tivicraft.ended()}}})}"
                + "function toggle(){if(!player||!player.getPlayerState)return;if(player.getPlayerState()===1)player.pauseVideo();else player.playVideo()}"
                + "function seek(d){if(!player||!player.getCurrentTime)return;player.seekTo(Math.max(0,player.getCurrentTime()+d),true)}"
                + "</script></body></html>";
    }
}
