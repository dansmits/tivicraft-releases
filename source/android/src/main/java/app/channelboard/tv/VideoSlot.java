package app.channelboard.tv;

import android.app.Activity;
import android.content.Context;
import android.view.Display;
import android.net.Uri;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.view.Gravity;
import android.widget.FrameLayout;

import androidx.annotation.OptIn;
import androidx.media3.common.AudioAttributes;
import androidx.media3.common.C;
import androidx.media3.common.MediaItem;
import androidx.media3.common.MimeTypes;
import androidx.media3.common.Format;
import androidx.media3.common.PlaybackException;
import androidx.media3.common.Player;
import androidx.media3.common.TrackGroup;
import androidx.media3.common.TrackSelectionOverride;
import androidx.media3.common.Tracks;
import androidx.media3.common.util.UnstableApi;
import androidx.media3.datasource.DefaultDataSource;
import androidx.media3.datasource.DefaultHttpDataSource;
import androidx.media3.exoplayer.DefaultLoadControl;
import androidx.media3.exoplayer.DefaultRenderersFactory;
import androidx.media3.exoplayer.ExoPlayer;
import androidx.media3.exoplayer.audio.AudioCapabilities;
import androidx.media3.exoplayer.audio.AudioSink;
import androidx.media3.exoplayer.audio.DefaultAudioSink;
import androidx.media3.exoplayer.mediacodec.MediaCodecInfo;
import androidx.media3.exoplayer.mediacodec.MediaCodecSelector;
import androidx.media3.exoplayer.mediacodec.MediaCodecUtil;
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory;
import androidx.media3.exoplayer.source.UnrecognizedInputFormatException;
import androidx.media3.extractor.DefaultExtractorsFactory;
import androidx.media3.extractor.ts.DefaultTsPayloadReaderFactory;
import androidx.media3.ui.AspectRatioFrameLayout;
import androidx.media3.common.text.Cue;
import androidx.media3.common.text.CueGroup;
import androidx.media3.extractor.text.CuesWithTiming;
import androidx.media3.extractor.text.DefaultSubtitleParserFactory;
import androidx.media3.extractor.text.SubtitleParser;
import androidx.media3.ui.CaptionStyleCompat;
import androidx.media3.ui.SubtitleView;
import androidx.media3.ui.PlayerView;
import android.graphics.Color;
import android.graphics.Typeface;
import android.util.Log;
import android.view.View;
import android.widget.Toast;
import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.CharacterCodingException;
import java.nio.charset.CodingErrorAction;
import java.nio.charset.StandardCharsets;
import java.nio.ByteBuffer;
import java.util.Collections;
import java.util.zip.GZIPInputStream;

import java.io.File;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;

/** One video picture and its player. Everything here runs on the main thread, except status(). */
@OptIn(markerClass = UnstableApi.class)
final class VideoSlot {
    /** A live channel that drops is tried again in rounds: this many tries a few seconds apart... */
    private static final int MAX_RETRIES = 5;
    private static final long RETRY_DELAY_MS = 3000;
    /** ...then a rest before the next round, so a failover upstream (Dispatcharr) has time to work. */
    private static final long REST_MS = 60000;
    /** A live channel that has buffered this long reconnects, instead of waiting for the read timeout. */
    private static final long STALL_MS = 15000;

    private final Context context;
    private final FrameLayout parent;
    private final Runnable changed;
    private final Handler handler = new Handler(Looper.getMainLooper());
    private final PlayerView view;
    /** Subtitle text, drawn above the interface's surface (which would clear it if it sat inside the PlayerView). */
    private SubtitleView subtitles;
    private final List<CuesWithTiming> external = new ArrayList<>();
    private List<Cue> shownExternal = Collections.emptyList();
    private boolean externalOn;
    private volatile long delayMs;

    private ExoPlayer player;
    private String address;
    private String builtFor = "";
    private boolean live;
    private boolean triedHls;
    private int retries;
    /** While a retry is waiting: when it fires (uptime), why it's needed, and whether it's a rest between rounds. */
    private volatile long retryAt;
    private volatile String retryReason = "";
    private volatile boolean resting;
    private volatile int retryShown;
    private final Runnable retryNow = this::reconnect;
    private boolean stallArmed;
    private final Runnable stalled = this::checkStall;
    private boolean suspended;

    private volatile String state = "idle";
    private volatile boolean paused;
    private volatile long position;
    private volatile long duration = -1;
    private volatile String error = "";
    private volatile int videoWidth;
    private volatile int videoHeight;
    private volatile int videoFps;
    private final Map<String, String> options = new HashMap<>();
    private boolean surroundPicked;
    private boolean afrDone;

    VideoSlot(Context context, FrameLayout parent, Runnable changed, boolean withSubtitles) {
        this.context = context;
        this.parent = parent;
        this.changed = changed;
        view = new PlayerView(context);
        view.setUseController(false);
        view.setFocusable(false);
        view.setClickable(false);
        view.setResizeMode(AspectRatioFrameLayout.RESIZE_MODE_FIT);
        // Beneath the interface.
        parent.addView(view, 0, new FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT));
        view.getSubtitleView().setVisibility(View.GONE);
        if (withSubtitles) {
            subtitles = new SubtitleView(context);
            subtitles.setFocusable(false);
            subtitles.setClickable(false);
            applySubtitleStyle("");
            // Added last, so it is above the interface.
            parent.addView(subtitles, new FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT));
        }
    }

    /** Style as "size=100;bold=0;color=#FFFFFF;opacity=100;outline=1;outline_color=#000000;bottom=0.08;show=1". */
    void applySubtitleStyle(String text) {
        if (subtitles == null) {
            return;
        }
        Map<String, String> o = new HashMap<>();
        for (String part : text.split(";")) {
            String[] pair = part.split("=", 2);
            if (pair.length == 2) {
                o.put(pair[0], pair[1]);
            }
        }
        try {
            int size = Integer.parseInt(o.getOrDefault("size", "100"));
            int opacity = Integer.parseInt(o.getOrDefault("opacity", "100"));
            int color = Color.parseColor(o.getOrDefault("color", "#FFFFFF"));
            int edge = Color.parseColor(o.getOrDefault("outline_color", "#000000"));
            color = (color & 0xFFFFFF) | (Math.round(255 * opacity / 100f) << 24);
            boolean outline = !"0".equals(o.get("outline"));
            boolean bold = "1".equals(o.get("bold"));
            subtitles.setStyle(new CaptionStyleCompat(color, Color.TRANSPARENT, Color.TRANSPARENT,
                    outline ? CaptionStyleCompat.EDGE_TYPE_OUTLINE : CaptionStyleCompat.EDGE_TYPE_NONE, edge,
                    bold ? Typeface.DEFAULT_BOLD : Typeface.DEFAULT));
            subtitles.setFractionalTextSize(SubtitleView.DEFAULT_TEXT_SIZE_FRACTION * size / 100f);
            subtitles.setApplyEmbeddedStyles(size == 100 && !bold && outline && opacity == 100
                    && (color & 0xFFFFFF) == 0xFFFFFF && (edge & 0xFFFFFF) == 0);
            subtitles.setBottomPaddingFraction(Float.parseFloat(o.getOrDefault("bottom", "0.08")));
            subtitles.setVisibility("0".equals(o.get("show")) ? View.INVISIBLE : View.VISIBLE);
        } catch (RuntimeException e) {
            Log.w("channelboard", "bad subtitle style: " + e);
        }
    }

    /** The Playback settings, as "name=value;name=value". */
    void setOptions(String text) {
        options.clear();
        for (String part : text.split(";")) {
            String[] pair = part.split("=", 2);
            if (pair.length == 2) {
                options.put(pair[0], pair[1]);
            }
        }
    }

    private boolean on(String name) {
        return "1".equals(options.get(name));
    }

    /** Puts the software or hardware decoders first, as the Playback page says. */
    private MediaCodecSelector codecSelector() {
        boolean audioSoft = "Software".equals(options.get("audio"));
        boolean videoSoft = "Software".equals(options.get("video"));
        return (mime, secure, tunneling) -> {
            List<MediaCodecInfo> all = MediaCodecUtil.getDecoderInfos(mime, secure, tunneling);
            boolean soft = MimeTypes.isAudio(mime) ? audioSoft : videoSoft;
            if (!soft) {
                return all;
            }
            List<MediaCodecInfo> sorted = new ArrayList<>();
            for (MediaCodecInfo info : all) {
                if (!info.hardwareAccelerated) {
                    sorted.add(info);
                }
            }
            for (MediaCodecInfo info : all) {
                if (info.hardwareAccelerated) {
                    sorted.add(info);
                }
            }
            return sorted;
        };
    }

    private void build(String userAgent, int bufferSeconds) {
        String wanted = userAgent + "|" + bufferSeconds + "|" + options.get("audio") + "|" + options.get("video") + "|" + options.get("passthrough");
        if (player != null && wanted.equals(builtFor)) {
            return;
        }
        if (player != null) {
            player.release();
        }
        builtFor = wanted;

        DefaultHttpDataSource.Factory http = new DefaultHttpDataSource.Factory()
                .setUserAgent(userAgent)
                .setAllowCrossProtocolRedirects(true)
                .setConnectTimeoutMs(15000)
                .setReadTimeoutMs(20000);
        DefaultExtractorsFactory extractors = new DefaultExtractorsFactory()
                .setConstantBitrateSeekingEnabled(true)
                .setTsExtractorFlags(DefaultTsPayloadReaderFactory.FLAG_ALLOW_NON_IDR_KEYFRAMES
                        | DefaultTsPayloadReaderFactory.FLAG_DETECT_ACCESS_UNITS);
        // A channel starts as soon as a quarter of the chosen buffer has arrived, and the rest fills while it plays.
        int bufferMs = Math.max(bufferSeconds * 1000, 1000);
        DefaultLoadControl load = new DefaultLoadControl.Builder()
                .setBufferDurationsMs(bufferMs, Math.max(bufferMs * 3, 30000), bufferSeconds == 0 ? 100 : bufferMs / 4, bufferMs / 2)
                .build();
        boolean passthrough = on("passthrough");
        DefaultRenderersFactory renderers = new DefaultRenderersFactory(context) {
            @Override
            protected void buildTextRenderers(Context c, androidx.media3.exoplayer.text.TextOutput output, Looper looper,
                                              int extensionRendererMode, ArrayList<androidx.media3.exoplayer.Renderer> out) {
                int before = out.size();
                super.buildTextRenderers(c, output, looper, extensionRendererMode, out);
                for (int i = before; i < out.size(); i++) {
                    final androidx.media3.exoplayer.Renderer inner = out.get(i);
                    out.set(i, new androidx.media3.exoplayer.ForwardingRenderer(inner) {
                        @Override
                        public void render(long positionUs, long elapsedRealtimeUs) throws androidx.media3.exoplayer.ExoPlaybackException {
                            super.render(Math.max(0, positionUs - delayMs * 1000L), elapsedRealtimeUs);
                        }
                    });
                }
            }

            @Override
            protected AudioSink buildAudioSink(Context c, boolean floatOutput, boolean playbackParams) {
                DefaultAudioSink.Builder sink = new DefaultAudioSink.Builder(c)
                        .setEnableFloatOutput(floatOutput)
                        .setEnableAudioTrackPlaybackParams(playbackParams);
                // Without passthrough, all sound is decoded here rather than sent on to an amplifier.
                if (!passthrough) {
                    sink.setAudioCapabilities(AudioCapabilities.DEFAULT_AUDIO_CAPABILITIES);
                }
                return sink.build();
            }
        };
        renderers.setEnableDecoderFallback(true).setMediaCodecSelector(codecSelector());
        player = new ExoPlayer.Builder(context, renderers)
                .setMediaSourceFactory(new DefaultMediaSourceFactory(new DefaultDataSource.Factory(context, http), extractors))
                .setLoadControl(load)
                .build();
        player.addListener(new Player.Listener() {
            @Override
            public void onPlaybackStateChanged(int playbackState) {
                update();
            }

            @Override
            public void onPlayWhenReadyChanged(boolean playWhenReady, int reason) {
                update();
            }

            @Override
            public void onCues(CueGroup cueGroup) {
                Log.i("channelboard", "cues: " + cueGroup.cues.size());
                if (subtitles != null && !externalOn) {
                    subtitles.setCues(cueGroup.cues);
                }
            }

            @Override
            public void onTracksChanged(Tracks tracks) {
                pickSurround(tracks);
                readVideoFormat();
            }

            @Override
            public void onPlayerError(PlaybackException problem) {
                handleError(problem);
            }
        });
        view.setPlayer(player);
    }

    void play(String newAddress, String userAgent, int bufferSeconds, boolean isLive, boolean audio) {
        build(userAgent, bufferSeconds);
        address = newAddress;
        live = isLive;
        triedHls = false;
        clearRetry();
        suspended = false;
        surroundPicked = false;
        afrDone = false;
        videoWidth = 0;
        videoHeight = 0;
        videoFps = 0;
        error = "";
        setAudio(audio);
        start();
    }

    private void start() {
        handler.removeCallbacksAndMessages(null);
        stallArmed = false;
        Uri uri = address.startsWith("/") ? Uri.fromFile(new File(address)) : Uri.parse(address);
        MediaItem.Builder item = new MediaItem.Builder().setUri(uri);
        String path = uri.getPath() == null ? "" : uri.getPath().toLowerCase(Locale.ROOT);
        if (triedHls || path.endsWith(".m3u8") || path.endsWith(".m3u")) {
            item.setMimeType(MimeTypes.APPLICATION_M3U8);
        }
        player.setMediaItem(item.build());
        player.prepare();
        player.setPlayWhenReady(true);
        state = "loading";
        changed.run();
    }

    /** A live channel still buffering STALL_MS after it started to is reconnected. */
    private void checkStall() {
        stallArmed = false;
        if (player != null && live && !suspended && player.getPlayWhenReady()
                && player.getPlaybackState() == Player.STATE_BUFFERING) {
            scheduleRetry("the stream stopped arriving");
        }
    }

    private void clearRetry() {
        retries = 0;
        retryAt = 0;
        retryReason = "";
        resting = false;
        handler.removeCallbacks(retryNow);
        handler.removeCallbacks(stalled);
        stallArmed = false;
    }

    /**
     * A live channel lost its stream: tries again a few seconds later, up to MAX_RETRIES times, then rests a
     * minute and starts a new round. It keeps going while the channel is on screen; choosing another channel,
     * leaving the picture or the app cancels it.
     */
    private void scheduleRetry(String reason) {
        handler.removeCallbacks(retryNow);
        handler.removeCallbacks(stalled);
        stallArmed = false;
        long delay;
        if (retries < MAX_RETRIES) {
            retries++;
            resting = false;
            delay = RETRY_DELAY_MS;
        } else {
            retries = 0;
            resting = true;
            delay = REST_MS;
        }
        retryShown = retries;
        retryReason = reason;
        retryAt = SystemClock.uptimeMillis() + delay;
        Log.i("channelboard", "live stream lost (" + reason + "): " + (resting ? "resting" : "try " + retries) + " in " + delay + " ms");
        state = "loading";
        handler.postDelayed(retryNow, delay);
        changed.run();
    }

    /** A fresh connection, so a proxy such as Dispatcharr sees a new client and serves whichever source now works. */
    private void reconnect() {
        if (player == null || suspended) {
            return;
        }
        retryAt = 0;
        if (resting) {
            resting = false;
            retries = 1;
            retryShown = 1;
        }
        player.stop();
        start();
    }

    private void handleError(PlaybackException problem) {
        if (problem.errorCode == PlaybackException.ERROR_CODE_BEHIND_LIVE_WINDOW) {
            player.seekToDefaultPosition();
            player.prepare();
            return;
        }
        // Some servers send a stream list from an address that doesn't say so.
        if (!triedHls && problem.getCause() instanceof UnrecognizedInputFormatException) {
            triedHls = true;
            start();
            return;
        }
        // On a live channel, anything but the TV's own decoders or copy protection is worth another try: a
        // failover upstream can drop the connection, refuse it for a moment or splice in damaged data.
        boolean hopeless = problem.errorCode >= PlaybackException.ERROR_CODE_DECODER_INIT_FAILED;
        if (live && !hopeless) {
            Log.w("channelboard", "live playback error " + problem.getErrorCodeName());
            scheduleRetry(describe(problem.errorCode));
            return;
        }
        // Only the kind of failure: the player's own message could quote an address with a password in it.
        error = describe(problem.errorCode);
        state = "failed";
        changed.run();
    }

    /** "Select surround audio track by default": takes the first track with more than two channels. */
    private void pickSurround(Tracks tracks) {
        if (surroundPicked || !on("surround") || player == null) {
            return;
        }
        for (Tracks.Group group : tracks.getGroups()) {
            if (group.getType() != C.TRACK_TYPE_AUDIO) {
                continue;
            }
            for (int i = 0; i < group.length; i++) {
                if (group.isTrackSupported(i) && group.getTrackFormat(i).channelCount > 2) {
                    surroundPicked = true;
                    player.setTrackSelectionParameters(player.getTrackSelectionParameters().buildUpon()
                            .setOverrideForType(new TrackSelectionOverride(group.getMediaTrackGroup(), i))
                            .build());
                    return;
                }
            }
        }
    }

    private void readVideoFormat() {
        if (player == null) {
            return;
        }
        Format format = player.getVideoFormat();
        if (format == null) {
            return;
        }
        videoWidth = format.width;
        videoHeight = format.height;
        videoFps = format.frameRate > 0 ? Math.round(format.frameRate) : 0;
        if (!afrDone && on("afr") && format.frameRate > 0) {
            afrDone = true;
            int delay = 0;
            try {
                delay = Integer.parseInt(options.getOrDefault("delay", "0"));
            } catch (NumberFormatException e) {
                delay = 0;
            }
            float fps = format.frameRate;
            int width = format.width;
            int height = format.height;
            handler.postDelayed(() -> switchDisplay(fps, width, height), delay * 1000L);
        }
    }

    /** Auto frame rate: asks the TV for the screen mode closest to the video. */
    private void switchDisplay(float fps, int width, int height) {
        if (!(context instanceof Activity)) {
            return;
        }
        if (on("only5060") && Math.round(fps) % 25 != 0 && Math.round(fps) % 30 != 0) {
            return;
        }
        Activity activity = (Activity) context;
        Display display = activity.getWindowManager().getDefaultDisplay();
        Display.Mode now = display.getMode();
        Display.Mode best = null;
        float bestScore = Float.MAX_VALUE;
        for (Display.Mode mode : display.getSupportedModes()) {
            boolean sameSize = mode.getPhysicalWidth() == now.getPhysicalWidth() && mode.getPhysicalHeight() == now.getPhysicalHeight();
            if (!on("res") && !sameSize) {
                continue;
            }
            float rate = on("rate") ? mode.getRefreshRate() : now.getRefreshRate();
            float multiple = Math.max(1, Math.round(rate / fps));
            float score = Math.abs(rate - fps * multiple);
            if (on("res")) {
                score += Math.abs(mode.getPhysicalHeight() - height) / 1000f + Math.abs(mode.getPhysicalWidth() - width) / 1000f;
            }
            if (!on("rate") && mode.getRefreshRate() != now.getRefreshRate()) {
                continue;
            }
            if (score < bestScore) {
                bestScore = score;
                best = mode;
            }
        }
        if (best != null) {
            android.view.WindowManager.LayoutParams attributes = activity.getWindow().getAttributes();
            attributes.preferredDisplayModeId = best.getModeId();
            activity.getWindow().setAttributes(attributes);
        }
    }

    void setDisplayMode(String mode) {
        switch (mode) {
            case "Fill":
                view.setResizeMode(AspectRatioFrameLayout.RESIZE_MODE_FILL);
                break;
            case "Zoom":
                view.setResizeMode(AspectRatioFrameLayout.RESIZE_MODE_ZOOM);
                break;
            default:
                view.setResizeMode(AspectRatioFrameLayout.RESIZE_MODE_FIT);
                break;
        }
    }

    private static int trackType(String kind) {
        switch (kind) {
            case "video":
                return C.TRACK_TYPE_VIDEO;
            case "audio":
                return C.TRACK_TYPE_AUDIO;
            default:
                return C.TRACK_TYPE_TEXT;
        }
    }

    private volatile String[] trackLists = {"", "", ""};

    private void rememberTracks() {
        if (player == null) {
            return;
        }
        String[] kinds = {"video", "audio", "captions"};
        String[] out = new String[3];
        Tracks tracks = player.getCurrentTracks();
        for (int k = 0; k < 3; k++) {
            StringBuilder list = new StringBuilder();
            if (k == 2) {
                list.append("off|Off\n");
            }
            int g = 0;
            for (Tracks.Group group : tracks.getGroups()) {
                if (group.getType() == trackType(kinds[k])) {
                    for (int i = 0; i < group.length; i++) {
                        if (group.isTrackSupported(i)) {
                            Format f = group.getTrackFormat(i);
                            String label = k == 0 ? f.width + "x" + f.height : trackName(f, i, k == 2)
                                    + (k == 1 && f.channelCount > 0 ? " (" + f.channelCount + " ch)" : "");
                            list.append(g).append(':').append(i).append('|').append(label.replace('\n', ' ')).append('\n');
                        }
                    }
                }
                g++;
            }
            out[k] = list.toString();
        }
        trackLists = out;
    }

    /** "English · SDH": the language's name, then the label when there is one. */
    private static String trackName(Format f, int i, boolean captions) {
        String lang = null;
        if (f.language != null && !f.language.equals("und")) {
            lang = Locale.forLanguageTag(f.language).getDisplayLanguage(Locale.ENGLISH);
            if (lang.isEmpty()) {
                lang = f.language;
            }
        }
        if (lang != null && f.label != null && !f.label.equalsIgnoreCase(lang)) {
            return lang + " · " + f.label;
        }
        if (lang != null) {
            return lang;
        }
        String rest = f.label != null ? f.label : "Track " + (i + 1);
        return captions ? "Unknown · " + rest : rest;
    }

    String tracks(String kind) {
        switch (kind) {
            case "video":
                return trackLists[0];
            case "audio":
                return trackLists[1];
            default:
                return trackLists[2];
        }
    }

    void selectTrack(String kind, String id) {
        if (player == null) {
            return;
        }
        int type = trackType(kind);
        if (type == C.TRACK_TYPE_TEXT) {
            stopExternal();
        }
        if ("off".equals(id)) {
            player.setTrackSelectionParameters(player.getTrackSelectionParameters().buildUpon().setTrackTypeDisabled(type, true).build());
            return;
        }
        String[] parts = id.split(":");
        if (parts.length != 2) {
            return;
        }
        int g = Integer.parseInt(parts[0]);
        int i = Integer.parseInt(parts[1]);
        List<Tracks.Group> groups = player.getCurrentTracks().getGroups();
        if (g < groups.size()) {
            TrackGroup group = groups.get(g).getMediaTrackGroup();
            player.setTrackSelectionParameters(player.getTrackSelectionParameters().buildUpon()
                    .setTrackTypeDisabled(type, false)
                    .setOverrideForType(new TrackSelectionOverride(group, i))
                    .build());
        }
    }

    void setDelay(long ms) {
        delayMs = ms;
    }

    private void stopExternal() {
        externalOn = false;
        external.clear();
        shownExternal = Collections.emptyList();
        handler.removeCallbacks(externalTick);
        if (subtitles != null) {
            subtitles.setCues(Collections.emptyList());
        }
    }

    private final Runnable externalTick = new Runnable() {
        @Override
        public void run() {
            if (!externalOn || player == null) {
                return;
            }
            long now = player.getCurrentPosition() - delayMs;
            List<Cue> active = new ArrayList<>();
            for (CuesWithTiming c : external) {
                if (c.startTimeUs > now * 1000) {
                    break;
                }
                if (c.endTimeUs == C.TIME_UNSET ? c.startTimeUs + 4_000_000 > now * 1000 : c.endTimeUs > now * 1000) {
                    active.addAll(c.cues);
                }
            }
            if (!active.equals(shownExternal)) {
                shownExternal = active;
                subtitles.setCues(active);
            }
            handler.postDelayed(this, 100);
        }
    };

    /**
     * Shows a subtitle file from the web without reloading the video: it is downloaded, parsed once, and its
     * cues are pushed to the subtitle view by playback position. Adapted in method from NuvioTV's
     * PlayerSidecarSubtitles.kt (GPL-3.0).
     */
    void setExternalSubtitle(String url) {
        if (player == null || subtitles == null) {
            return;
        }
        new Thread(() -> {
            String problem = null;
            List<CuesWithTiming> parsed = null;
            try {
                String text = download(url);
                parsed = parse(text);
                if (parsed == null) {
                    problem = "Couldn't read that subtitle file";
                }
            } catch (Exception e) {
                problem = "Couldn't download that subtitle file";
            }
            final List<CuesWithTiming> result = parsed;
            final String message = problem;
            handler.post(() -> {
                if (result == null) {
                    Toast.makeText(context, message, Toast.LENGTH_SHORT).show();
                    return;
                }
                external.clear();
                external.addAll(result);
                externalOn = true;
                if (player != null) {
                    player.setTrackSelectionParameters(player.getTrackSelectionParameters().buildUpon()
                            .setTrackTypeDisabled(C.TRACK_TYPE_TEXT, true).build());
                }
                subtitles.setCues(Collections.emptyList());
                shownExternal = Collections.emptyList();
                handler.removeCallbacks(externalTick);
                handler.post(externalTick);
            });
        }, "subtitle-download").start();
    }

    private static String download(String address) throws Exception {
        HttpURLConnection c = (HttpURLConnection) new URL(address).openConnection();
        c.setConnectTimeout(10000);
        c.setReadTimeout(15000);
        c.setInstanceFollowRedirects(true);
        InputStream in = c.getInputStream();
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        byte[] buf = new byte[8192];
        int n;
        while ((n = in.read(buf)) > 0) {
            out.write(buf, 0, n);
            if (out.size() > 2_000_000) {
                throw new java.io.IOException("too large");
            }
        }
        in.close();
        byte[] bytes = out.toByteArray();
        if (bytes.length > 2 && (bytes[0] & 0xff) == 0x1f && (bytes[1] & 0xff) == 0x8b) {
            GZIPInputStream gz = new GZIPInputStream(new java.io.ByteArrayInputStream(bytes));
            ByteArrayOutputStream un = new ByteArrayOutputStream();
            while ((n = gz.read(buf)) > 0) {
                un.write(buf, 0, n);
                if (un.size() > 8_000_000) {
                    throw new java.io.IOException("too large");
                }
            }
            bytes = un.toByteArray();
        }
        try {
            String t = StandardCharsets.UTF_8.newDecoder().onMalformedInput(CodingErrorAction.REPORT)
                    .decode(ByteBuffer.wrap(bytes)).toString();
            return t.startsWith("\uFEFF") ? t.substring(1) : t;
        } catch (CharacterCodingException e) {
            return new String(bytes, java.nio.charset.Charset.forName("windows-1252"));
        }
    }

    /** Detects the type from the content, then tries the others in turn. */
    private static List<CuesWithTiming> parse(String text) {
        String head = text.substring(0, Math.min(text.length(), 400)).trim();
        String first;
        if (head.startsWith("WEBVTT")) {
            first = MimeTypes.TEXT_VTT;
        } else if (text.contains("[Script Info]")) {
            first = MimeTypes.TEXT_SSA;
        } else if (head.startsWith("<?xml") || head.contains("<tt ")) {
            first = MimeTypes.APPLICATION_TTML;
        } else {
            first = MimeTypes.APPLICATION_SUBRIP;
        }
        List<String> types = new ArrayList<>();
        types.add(first);
        for (String t : new String[]{MimeTypes.APPLICATION_SUBRIP, MimeTypes.TEXT_VTT, MimeTypes.TEXT_SSA, MimeTypes.APPLICATION_TTML}) {
            if (!types.contains(t)) {
                types.add(t);
            }
        }
        byte[] bytes = text.getBytes(StandardCharsets.UTF_8);
        DefaultSubtitleParserFactory factory = new DefaultSubtitleParserFactory();
        for (String type : types) {
            try {
                Format format = new Format.Builder().setSampleMimeType(type).build();
                if (!factory.supportsFormat(format)) {
                    continue;
                }
                SubtitleParser parser = factory.create(format);
                List<CuesWithTiming> list = new ArrayList<>();
                parser.parse(bytes, SubtitleParser.OutputOptions.allCues(), list::add);
                if (!list.isEmpty()) {
                    Collections.sort(list, (a, b) -> Long.compare(a.startTimeUs, b.startTimeUs));
                    return list;
                }
            } catch (RuntimeException e) {
                Log.w("channelboard", "subtitle parse as " + type + " failed: " + e);
            }
        }
        return null;
    }

    /** Fills the window, for picture-in-picture. */
    void fill() {
        view.setLayoutParams(new FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT));
        if (subtitles != null) {
            subtitles.setLayoutParams(new FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT));
        }
    }

    private static String describe(int code) {
        if (code == PlaybackException.ERROR_CODE_IO_BAD_HTTP_STATUS) {
            return "the server refused the stream";
        }
        if (code == PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_FAILED
                || code == PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_TIMEOUT) {
            return "the server didn't respond";
        }
        if (code >= PlaybackException.ERROR_CODE_IO_UNSPECIFIED && code < PlaybackException.ERROR_CODE_PARSING_CONTAINER_MALFORMED) {
            return "the stream stopped arriving";
        }
        if (code >= PlaybackException.ERROR_CODE_PARSING_CONTAINER_MALFORMED && code < PlaybackException.ERROR_CODE_DECODER_INIT_FAILED) {
            return "the stream's format wasn't recognised";
        }
        if (code >= PlaybackException.ERROR_CODE_DECODER_INIT_FAILED && code < PlaybackException.ERROR_CODE_AUDIO_TRACK_INIT_FAILED) {
            return "this TV can't decode this video";
        }
        if (code >= PlaybackException.ERROR_CODE_DRM_UNSPECIFIED) {
            return "the stream is copy protected";
        }
        return "something went wrong while playing";
    }

    private void update() {
        if (player == null || state.equals("failed")) {
            return;
        }
        paused = !player.getPlayWhenReady();
        switch (player.getPlaybackState()) {
            case Player.STATE_READY:
                clearRetry();
                state = "playing";
                break;
            case Player.STATE_ENDED:
                if (live) {
                    // The server closed a live stream: connect again rather than wait for nothing.
                    if (retryAt == 0) {
                        scheduleRetry("the stream stopped arriving");
                    }
                    return;
                }
                state = "ended";
                break;
            case Player.STATE_BUFFERING:
                state = "loading";
                if (live && player.getPlayWhenReady() && retryAt == 0 && !stallArmed) {
                    stallArmed = true;
                    handler.postDelayed(stalled, STALL_MS);
                }
                break;
            default:
                break;
        }
        changed.run();
    }

    void tick() {
        if (player != null) {
            position = player.getCurrentPosition();
            long total = player.getDuration();
            duration = (live || total == C.TIME_UNSET) ? -1 : total;
            readVideoFormat();
            rememberTracks();
        }
    }

    String status() {
        String note = error;
        if (state.equals("loading") && !retryReason.isEmpty()) {
            note = retryNote();
        }
        return state + ";" + (paused ? "1" : "0") + ";" + position + ";" + duration + ";"
                + videoWidth + ";" + videoHeight + ";" + videoFps + ";" + note;
    }

    /** What the screen says while a lost live stream is being tried again; shown in place of "Loading…". */
    private String retryNote() {
        long at = retryAt;
        if (resting && at > 0) {
            long left = Math.max(0, (at - SystemClock.uptimeMillis() + 999) / 1000);
            return "Lost the stream: " + retryReason + ". Trying again in "
                    + (left / 60) + ":" + String.format(Locale.ROOT, "%02d", left % 60);
        }
        return "Reconnecting… (try " + Math.max(1, retryShown) + " of " + MAX_RETRIES + ")";
    }

    void place(int x, int y, int width, int height) {
        FrameLayout.LayoutParams params = new FrameLayout.LayoutParams(width, height);
        params.gravity = Gravity.TOP | Gravity.START;
        params.leftMargin = x;
        params.topMargin = y;
        view.setLayoutParams(params);
        if (subtitles != null) {
            subtitles.setLayoutParams(new FrameLayout.LayoutParams(params));
        }
    }

    void togglePause() {
        if (player != null) {
            player.setPlayWhenReady(!player.getPlayWhenReady());
        }
    }

    void seekBy(long ms) {
        if (player != null) {
            player.seekTo(Math.max(0, player.getCurrentPosition() + ms));
        }
    }

    void setAudio(boolean audible) {
        if (player == null) {
            return;
        }
        player.setVolume(audible ? 1f : 0f);
        // Only the picture being listened to asks the TV for the sound.
        player.setAudioAttributes(new AudioAttributes.Builder()
                .setUsage(C.USAGE_MEDIA)
                .setContentType(C.AUDIO_CONTENT_TYPE_MOVIE)
                .build(), audible);
    }

    /** The app went to the background: let go of the TV's decoders. */
    void suspend() {
        if (player != null && !suspended) {
            suspended = true;
            handler.removeCallbacksAndMessages(null);
            player.stop();
        }
    }

    void resume() {
        if (player != null && suspended) {
            suspended = false;
            error = "";
            clearRetry();
            state = "loading";
            player.prepare();
        }
    }

    void release() {
        handler.removeCallbacksAndMessages(null);
        if (player != null) {
            view.setPlayer(null);
            player.release();
            player = null;
        }
        stopExternal();
        parent.removeView(view);
        if (subtitles != null) {
            parent.removeView(subtitles);
        }
        state = "idle";
    }
}
