package app.minternet.browser;

import android.content.Context;
import android.content.pm.PackageInstaller;
import android.os.SystemClock;
import android.util.AtomicFile;
import android.util.Log;

import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.RandomAccessFile;
import java.nio.channels.FileLock;
import java.nio.channels.OverlappingFileLockException;

/**
 * All live browsing sessions defer package replacement. File locks protect
 * the independent private process too and are automatically released on death.
 */
final class AndroidUpdateGuard implements AutoCloseable {
    static final long MAX_INSTALL_WINDOW_MS = 120_000;
    // Avoid believing a disappearing pre-commit session before the OS has had
    // a chance to publish its result. Terminal callbacks can clear sooner.
    static final long MISSING_SESSION_GRACE_MS = 10_000;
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
                if (browser != null) {
                    if (!blocksBrowser(context)) { activities = 1; return true; }
                    browser.close();
                    browser = null;
                    return false;
                }
                SystemClock.sleep(20);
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

    static synchronized boolean commitWhenIdle(Context context, int session, Commit commit) throws IOException {
        if (activities > 0) return false;
        try (AndroidUpdateGuard guard = acquire(context, 0, 2)) {
            if (guard == null || blocksBrowser(context)) return false;
            // An Android package install is asynchronous. Reserve before
            // submitting so either process still defers after FileLock closes.
            writeReservation(context, session);
            boolean submitted = false;
            try {
                commit.run();
                submitted = true;
                return true;
            } finally {
                if (!submitted) reservation(context).delete();
            }
        }
    }

    private record Reservation(int session, long elapsed, long wall) {}

    private static AtomicFile reservation(Context c) {
        return new AtomicFile(new File(c.getFilesDir(), "android-update-installing"));
    }

    private static Reservation readReservation(Context c) {
        try (DataInputStream in = new DataInputStream(reservation(c).openRead())) {
            int session = in.readInt();
            long elapsed = in.readLong(), wall = in.readLong();
            if (session < 0 || elapsed < 0 || wall <= 0 || in.read() != -1) return null;
            return new Reservation(session, elapsed, wall);
        } catch (IOException absentOrCorrupt) { return null; }
    }

    private static void writeReservation(Context c, int session) throws IOException {
        AtomicFile file = reservation(c);
        FileOutputStream stream = file.startWrite();
        Reservation intended = new Reservation(session, SystemClock.elapsedRealtime(), System.currentTimeMillis());
        try {
            DataOutputStream out = new DataOutputStream(stream);
            out.writeInt(intended.session());
            out.writeLong(intended.elapsed());
            out.writeLong(intended.wall());
            out.flush();
            stream.getFD().sync();
            // data stream is a wrapper; AtomicFile owns the underlying close.
            file.finishWrite(stream);
        } catch (IOException | RuntimeException failure) {
            file.failWrite(stream);
            throw failure;
        }
        // AtomicFile can log some rename failures instead of throwing. Never
        // submit an install unless other processes can read the new marker.
        if (!intended.equals(readReservation(c))) throw new IOException("Install reservation was not persisted");
    }

    private static boolean blocksBrowser(Context c) {
        Reservation saved = readReservation(c);
        if (saved == null) return false;
        long elapsedAge = SystemClock.elapsedRealtime() - saved.elapsed();
        long wallAge = System.currentTimeMillis() - saved.wall();
        PackageInstaller installer = c.getPackageManager().getPackageInstaller();
        boolean expired = elapsedAge < 0 || elapsedAge >= MAX_INSTALL_WINDOW_MS
                || wallAge >= MAX_INSTALL_WINDOW_MS;
        if (expired) {
            // Best effort: cancel any session that failed to finish promptly
            // before permitting browser use. A stale record cannot brick it.
            try { installer.abandonSession(saved.session()); }
            catch (RuntimeException alreadyGoneOrSealed) {}
            return false;
        }
        if (elapsedAge < MISSING_SESSION_GRACE_MS) return true;
        try { return installer.getSessionInfo(saved.session()) != null; }
        catch (RuntimeException temporarilyUnavailable) { return true; }
    }

    static synchronized void resolved(Context c, int session) {
        if (activities > 0) return;
        // No new submission can write a marker between matching and deleting.
        try (AndroidUpdateGuard guard = acquire(c, 0, 2)) {
            if (guard == null) return;
            Reservation saved = readReservation(c);
            if (saved != null && saved.session() == session) reservation(c).delete();
        } catch (IOException failure) {
            Log.w("MinternetUpdater", "Install reservation cleanup deferred", failure);
        }
    }

    @Override public void close() {
        try { lock.release(); } catch (IOException ignored) {}
        try { file.close(); } catch (IOException ignored) {}
    }
}
