package fun.askit.rustguitar;

import android.app.Activity;
import android.os.Build;
import android.view.DisplayCutout;
import android.view.View;
import android.view.WindowInsets;

/** Reports visible system bar, display cutout, and IME insets to Rust for edge-to-edge layout. */
public final class RustGuitarWindow {
    static native void nativeInsets(int left, int top, int right, int bottom);

    private static volatile boolean nativesReady;
    private static volatile int[] last;

    private RustGuitarWindow() {}

    static void nativesReady() {
        nativesReady = true;
        int[] i = last;
        if (i != null) nativeInsets(i[0], i[1], i[2], i[3]);
    }

    static void watchInsets(Activity a) {
        View decor = a.getWindow().getDecorView();
        decor.setOnApplyWindowInsetsListener((v, wi) -> {
            report(wi);
            return v.onApplyWindowInsets(wi);
        });
    }

    private static void report(WindowInsets wi) {
        int l, t, r, b;
        if (Build.VERSION.SDK_INT >= 30) {
            android.graphics.Insets i = wi.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
            android.graphics.Insets ime = wi.getInsets(WindowInsets.Type.ime());
            l = i.left;
            t = i.top;
            r = i.right;
            b = Math.max(i.bottom, ime.bottom);
        } else {
            l = wi.getSystemWindowInsetLeft();
            t = wi.getSystemWindowInsetTop();
            r = wi.getSystemWindowInsetRight();
            b = wi.getSystemWindowInsetBottom();
            if (Build.VERSION.SDK_INT >= 28) {
                DisplayCutout c = wi.getDisplayCutout();
                if (c != null) {
                    l = Math.max(l, c.getSafeInsetLeft());
                    t = Math.max(t, c.getSafeInsetTop());
                    r = Math.max(r, c.getSafeInsetRight());
                    b = Math.max(b, c.getSafeInsetBottom());
                }
            }
        }
        int[] now = {l, t, r, b};
        int[] was = last;
        if (was != null && was[0] == l && was[1] == t && was[2] == r && was[3] == b) return;
        last = now;
        if (nativesReady) nativeInsets(l, t, r, b);
    }
}
