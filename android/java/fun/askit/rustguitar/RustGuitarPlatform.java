package fun.askit.rustguitar;

import android.app.Activity;
import android.content.Context;
import android.content.Intent;
import android.net.Uri;

import java.io.File;

/** Small Android platform helpers invoked via JNI from Rust. */
public final class RustGuitarPlatform {
    private RustGuitarPlatform() {}

    public static String cacheDir(Context ctx) {
        File dir = ctx.getCacheDir();
        return dir != null ? dir.getAbsolutePath() : null;
    }

    public static String openUrl(Context ctx, String url) {
        try {
            Intent i = new Intent(Intent.ACTION_VIEW, Uri.parse(url));
            if (!(ctx instanceof Activity)) {
                i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            }
            ctx.startActivity(i);
            return null;
        } catch (Exception e) {
            return e.getMessage() != null ? e.getMessage() : e.toString();
        }
    }
}
