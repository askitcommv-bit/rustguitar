package fun.askit.rustguitar;

import android.Manifest;
import android.app.Activity;
import android.app.NativeActivity;
import android.content.ActivityNotFoundException;
import android.content.ClipData;
import android.content.ContentResolver;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.SystemClock;
import android.util.Log;
import android.view.KeyEvent;
import android.view.View;
import android.view.ViewGroup;
import android.widget.FrameLayout;
import android.window.OnBackInvokedDispatcher;

import java.io.File;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Set;

/**
 * NativeActivity host for RustGuitar on Android.
 *
 * Bridges the few Android APIs that NativeActivity alone cannot perform:
 * - Storage Access Framework (SAF) Open/Save dialogs with background stream copying
 * - Incoming VIEW/SEND intents (tapping a .gp/.tg/.tef/.ptb/.mid file in Files/Downloads)
 * - Back navigation (handled by Rust overlays or moveTaskToBack instead of killing the activity)
 * - Edge-to-edge WindowInsets reporting (system bars, cutouts, soft keyboard)
 * - Runtime RECORD_AUDIO permission for the built-in instrument tuner
 */
public class RustGuitarActivity extends NativeActivity {
    private static final String TAG = "RustGuitar";
    static final int REQUEST_FILES = 0x5247;
    static final int REQUEST_MIC = 0x5248;
    static final int MODE_OPEN = 0;
    static final int MODE_SAVE = 1;
    static final int RESULT_PICKED = 0, RESULT_CANCELLED = 1, RESULT_FAILED = 2;

    static native void nativeBack();
    static native void nativeFileResult(long id, int code, String[] items, String error);
    static native void nativeOpened(String path);

    private static volatile boolean nativesReady;
    private static final List<String> pendingOpened = new ArrayList<>();

    private static long pendingId = -1;
    private static int pendingMode;
    private static String pendingDir;
    private static String pendingName;
    private static long lastBackMs;

    static void nativesReady() {
        nativesReady = true;
        List<String> drained;
        synchronized (pendingOpened) {
            drained = new ArrayList<>(pendingOpened);
            pendingOpened.clear();
        }
        for (String path : drained) {
            nativeOpened(path);
        }
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        wrapContentView();
        if (Build.VERSION.SDK_INT >= 33) {
            BackApi33.register(this);
        }
        RustGuitarWindow.watchInsets(this);
        handleOpenIntent(getIntent());
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        handleOpenIntent(intent);
    }

    private void wrapContentView() {
        ViewGroup content = findViewById(android.R.id.content);
        if (content == null || content.getChildCount() != 1) {
            Log.w(TAG, "Unexpected content view; Back falls back to onBackPressed");
            return;
        }
        View nativeView = content.getChildAt(0);
        content.removeView(nativeView);
        RootLayout root = new RootLayout(this);
        root.addView(nativeView, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        content.addView(root, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        nativeView.requestFocus();
    }

    static final class RootLayout extends FrameLayout {
        RootLayout(Context c) {
            super(c);
        }

        @Override
        public boolean dispatchKeyEventPreIme(KeyEvent event) {
            if (event.getKeyCode() == KeyEvent.KEYCODE_BACK) {
                if (event.getAction() == KeyEvent.ACTION_UP && !event.isCanceled()) {
                    onBack((Activity) getContext());
                }
                return true;
            }
            return super.dispatchKeyEventPreIme(event);
        }
    }

    static final class BackApi33 {
        static void register(final RustGuitarActivity a) {
            a.getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                    OnBackInvokedDispatcher.PRIORITY_DEFAULT, () -> onBack(a));
        }
    }

    @Override
    @SuppressWarnings("deprecation")
    public void onBackPressed() {
        onBack(this);
    }

    static void onBack(Activity a) {
        long now = SystemClock.uptimeMillis();
        if (now - lastBackMs < 150) {
            return;
        }
        lastBackMs = now;
        if (nativesReady) {
            nativeBack();
        } else {
            a.moveTaskToBack(true);
        }
    }

    static void toBackground(final Activity a) {
        a.runOnUiThread(() -> a.moveTaskToBack(true));
    }

    static void requestMicPermission(final Activity a) {
        a.runOnUiThread(() -> {
            if (a.checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
                a.requestPermissions(new String[] {Manifest.permission.RECORD_AUDIO}, REQUEST_MIC);
            }
        });
    }

    private void handleOpenIntent(Intent intent) {
        if (intent == null) return;
        String action = intent.getAction();
        Uri uri = null;
        if (Intent.ACTION_VIEW.equals(action)) {
            uri = intent.getData();
        } else if (Intent.ACTION_SEND.equals(action)) {
            uri = intent.getParcelableExtra(Intent.EXTRA_STREAM);
        }
        if (uri == null) return;
        final Uri targetUri = uri;
        final ContentResolver resolver = getContentResolver();
        final File folder = new File(getCacheDir(), "opened");
        new Thread(() -> {
            try {
                String path = RustGuitarFiles.copyToCache(resolver, targetUri, folder, new HashSet<>());
                if (nativesReady) {
                    nativeOpened(path);
                } else {
                    synchronized (pendingOpened) {
                        pendingOpened.add(path);
                    }
                }
            } catch (Exception e) {
                Log.w(TAG, "Failed to open incoming intent URI: " + targetUri, e);
            }
        }, "rg-open-intent").start();
    }

    static boolean pick(Activity a, final long id, final int mode, final boolean multiple, final String[] mimes,
                        final String name, final String saveMime, final String dir) {
        if (!(a instanceof RustGuitarActivity)) {
            return false;
        }
        final RustGuitarActivity act = (RustGuitarActivity) a;
        act.runOnUiThread(() -> act.startPick(id, mode, multiple, mimes, name, saveMime, dir));
        return true;
    }

    private void startPick(long id, int mode, boolean multiple, String[] mimes, String name, String saveMime, String dir) {
        Intent intent = mode == MODE_SAVE
                ? RustGuitarFiles.createIntent(name, saveMime)
                : RustGuitarFiles.openIntent(mimes, multiple);
        synchronized (RustGuitarActivity.class) {
            pendingId = id;
            pendingMode = mode;
            pendingDir = dir;
            pendingName = name;
        }
        try {
            startActivityForResult(intent, REQUEST_FILES);
        } catch (ActivityNotFoundException | SecurityException e) {
            synchronized (RustGuitarActivity.class) {
                pendingId = -1;
            }
            deliver(id, RESULT_FAILED, null, "No file picker on this device (" + e.getMessage() + ")");
        }
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, final Intent data) {
        if (requestCode != REQUEST_FILES) {
            super.onActivityResult(requestCode, resultCode, data);
            return;
        }
        final long id;
        final int mode;
        final String dir, name;
        synchronized (RustGuitarActivity.class) {
            id = pendingId;
            mode = pendingMode;
            dir = pendingDir;
            name = pendingName;
            pendingId = -1;
        }
        if (id < 0) return;
        if (resultCode != Activity.RESULT_OK || data == null) {
            deliver(id, RESULT_CANCELLED, null, null);
            return;
        }
        final ContentResolver resolver = getContentResolver();
        new Thread(() -> {
            try {
                File folder = new File(dir);
                if (mode == MODE_SAVE) {
                    Uri uri = data.getData();
                    if (uri == null) {
                        deliver(id, RESULT_FAILED, null, "The save dialog returned no document.");
                        return;
                    }
                    if (!folder.isDirectory() && !folder.mkdirs()) {
                        throw new java.io.IOException("can't create " + folder);
                    }
                    String display = RustGuitarFiles.safeName(RustGuitarFiles.displayName(resolver, uri, name));
                    File target = new File(folder, display);
                    deliver(id, RESULT_PICKED, new String[] {target.getAbsolutePath(), uri.toString()}, null);
                } else {
                    List<Uri> uris = new ArrayList<>();
                    ClipData clip = data.getClipData();
                    if (clip != null) {
                        for (int i = 0; i < clip.getItemCount(); i++) {
                            Uri u = clip.getItemAt(i).getUri();
                            if (u != null) uris.add(u);
                        }
                    } else if (data.getData() != null) {
                        uris.add(data.getData());
                    }
                    Set<String> used = new HashSet<>();
                    String[] paths = new String[uris.size()];
                    for (int i = 0; i < uris.size(); i++) {
                        paths[i] = RustGuitarFiles.copyToCache(resolver, uris.get(i), folder, used);
                    }
                    deliver(id, paths.length == 0 ? RESULT_CANCELLED : RESULT_PICKED, paths, null);
                }
            } catch (Exception e) {
                Log.w(TAG, "file dialog result", e);
                deliver(id, RESULT_FAILED, null, "Couldn't read the file: " + e.getMessage());
            }
        }, "rg-file-result").start();
    }

    private static void deliver(long id, int code, String[] items, String error) {
        if (nativesReady) {
            nativeFileResult(id, code, items, error);
        }
    }
}
