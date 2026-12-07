package app.minternet.browser;

import android.content.Context;
import android.util.Log;

import java.io.IOException;
import java.io.RandomAccessFile;
import java.nio.channels.FileLock;
import java.nio.channels.OverlappingFileLockException;

/**
 * All live browsing sessions defer package replacement. File locks protect
 * the independent private process too and are automatically released on death.
 */
final class AndroidUpdateGuard implements AutoCloseable {
    private static AndroidUpdateGuard browser;
    private static int activities;
    private final RandomAccessFile file;
    private final FileLock lock;

    private AndroidUpdateGuard(RandomAccessFile file, FileLock lock) {
        this.file = file;
        this.lock = lock;
    }

    private static AndroidUpdateGuard acquire(Context context, long offset, long size) throws IOException {
        RandomAccessFile file = new RandomAccessFile(new java.io.File(context.getFilesDir(), "update.guard"), "rw");
        try {
            FileLock lock = file.getChannel().tryLock(offset, size, false);
            if (lock != null) return new AndroidUpdateGuard(file, lock);
        } catch (OverlappingFileLockException busy) {
            // The updater or a browser Activity in this process holds its lease.
        } catch (IOException | RuntimeException failure) {
            file.close();
            throw failure;
        }
        file.close();
        return null;
    }

    static synchronized boolean enterBrowser(Context context, boolean privateMode) {
        if (activities > 0) { activities++; return true; }
        // The same-process update lock is never held during download or APK
        // staging. Try briefly to cover the independent process's commit window.
        try {
            for (int attempts = 0; attempts < 15; attempts++) {
                browser = acquire(context, privateMode ? 1 : 0, 1);
                if (browser != null) { activities = 1; return true; }
                android.os.SystemClock.sleep(20);
            }
        } catch (IOException e) {
            Log.w("MinternetUpdater", "Browser update safety lock unavailable", e);
        }
        return false;
    }

    static synchronized boolean exitBrowser() {
        if (activities == 0) return false;
        if (--activities == 0) {
            browser.close();
            browser = null;
            return true;
        }
        return false;
    }

    interface Commit { void run() throws IOException; }

    static synchronized boolean commitWhenIdle(Context context, Commit commit) throws IOException {
        if (activities > 0) return false;
        try (AndroidUpdateGuard guard = acquire(context, 0, 2)) {
            if (guard == null) return false;
            commit.run();
            return true;
        }
    }

    @Override public void close() {
        try { lock.release(); } catch (IOException ignored) {}
        try { file.close(); } catch (IOException ignored) {}
    }
}
