package fun.askit.rustguitar;

import android.content.ContentResolver;
import android.content.Context;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.provider.OpenableColumns;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileNotFoundException;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.util.Set;

/** Storage Access Framework helpers: picker intents, cache copy, and commit-to-URI. */
public final class RustGuitarFiles {
    private RustGuitarFiles() {}

    static Intent openIntent(String[] mimes, boolean multiple) {
        Intent i = new Intent(Intent.ACTION_OPEN_DOCUMENT);
        i.addCategory(Intent.CATEGORY_OPENABLE);
        if (mimes == null || mimes.length == 0 || (mimes.length == 1 && "*/*".equals(mimes[0]))) {
            i.setType("*/*");
        } else if (mimes.length == 1) {
            i.setType(mimes[0]);
        } else {
            i.setType("*/*");
            i.putExtra(Intent.EXTRA_MIME_TYPES, mimes);
        }
        i.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, multiple);
        return i;
    }

    static Intent createIntent(String name, String mime) {
        Intent i = new Intent(Intent.ACTION_CREATE_DOCUMENT);
        i.addCategory(Intent.CATEGORY_OPENABLE);
        i.setType(mime == null || mime.isEmpty() ? "application/octet-stream" : mime);
        if (name != null && !name.isEmpty()) {
            i.putExtra(Intent.EXTRA_TITLE, name);
        }
        return i;
    }

    static String displayName(ContentResolver r, Uri uri, String fallback) {
        try (Cursor c = r.query(uri, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (c != null && c.moveToFirst() && !c.isNull(0)) {
                String n = c.getString(0);
                if (n != null && !n.trim().isEmpty()) return n;
            }
        } catch (RuntimeException ignored) {
        }
        if (fallback != null && !fallback.isEmpty()) return fallback;
        String last = uri.getLastPathSegment();
        return last != null && !last.isEmpty() ? last : "document";
    }

    static String safeName(String name) {
        StringBuilder b = new StringBuilder(name.length());
        for (int i = 0; i < name.length(); i++) {
            char c = name.charAt(i);
            b.append(c < 0x20 || c == '/' || c == '\\' || c == ':' || c == '*' || c == '?'
                    || c == '"' || c == '<' || c == '>' || c == '|' ? '_' : c);
        }
        String s = b.toString().trim();
        if (s.isEmpty() || s.equals(".") || s.equals("..")) s = "document";
        if (s.length() > 200) s = s.substring(s.length() - 200);
        return s;
    }

    static String copyToCache(ContentResolver r, Uri uri, File dir, Set<String> used) throws IOException {
        if (!dir.isDirectory() && !dir.mkdirs()) throw new IOException("can't create " + dir);
        String name = safeName(displayName(r, uri, null));
        String unique = name;
        for (int n = 2; !used.add(unique.toLowerCase()); n++) {
            int dot = name.lastIndexOf('.');
            unique = dot > 0
                    ? name.substring(0, dot) + " (" + n + ")" + name.substring(dot)
                    : name + " (" + n + ")";
        }
        File out = new File(dir, unique);
        try (InputStream in = r.openInputStream(uri); OutputStream os = new FileOutputStream(out)) {
            if (in == null) throw new FileNotFoundException("the provider gave no data for " + name);
            copy(in, os);
        }
        return out.getAbsolutePath();
    }

    public static String copyToUri(Context ctx, String path, String uri) {
        Uri u = Uri.parse(uri);
        ContentResolver r = ctx.getContentResolver();
        OutputStream os = null;
        try (InputStream in = new FileInputStream(path)) {
            try {
                os = r.openOutputStream(u, "wt");
            } catch (FileNotFoundException | IllegalArgumentException | UnsupportedOperationException e) {
                os = null;
            }
            if (os == null) os = r.openOutputStream(u, "w");
            if (os == null) return "the document can't be written";
            copy(in, os);
            os.flush();
            OutputStream done = os;
            os = null;
            done.close();
            return null;
        } catch (Exception e) {
            return e.getMessage() != null ? e.getMessage() : e.toString();
        } finally {
            if (os != null) {
                try {
                    os.close();
                } catch (IOException ignored) {
                }
            }
        }
    }

    private static void copy(InputStream in, OutputStream out) throws IOException {
        byte[] buf = new byte[64 * 1024];
        int n;
        while ((n = in.read(buf)) > 0) out.write(buf, 0, n);
    }
}
