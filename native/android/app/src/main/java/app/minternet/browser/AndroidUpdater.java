package app.minternet.browser;

import static app.minternet.browser.AndroidUpdatePolicy.*;

import android.app.PendingIntent;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageInfo;
import android.content.pm.PackageInstaller;
import android.content.pm.PackageManager;
import android.content.pm.Signature;
import android.os.Build;
import android.util.Log;

import androidx.annotation.RequiresApi;

import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.concurrent.Executors;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.function.BooleanSupplier;

final class AndroidUpdater {
    private static final String LOG = "MinternetUpdater";
    private static final String ACTION = PACKAGE + ".ANDROID_UPDATE_RESULT";
    private static final ExecutorService worker = Executors.newSingleThreadExecutor();
    private static final AtomicBoolean checking = new AtomicBoolean();

    private AndroidUpdater() {}

    private static SharedPreferences prefs(Context c) {
        return c.getSharedPreferences("minternet.android.updates", Context.MODE_PRIVATE);
    }

    static void check(Context c, BooleanSupplier alive, Runnable done) {
        if (Build.VERSION.SDK_INT < 31 || !checking.compareAndSet(false, true)) {
            done.run();
            return;
        }
        worker.execute(() -> {
            try { if (Build.VERSION.SDK_INT >= 31 && alive.getAsBoolean()) perform(c, alive); }
            catch (Exception e) { Log.w(LOG, "Update check deferred (" + e.getClass().getSimpleName() + ")"); }
            finally { checking.set(false); done.run(); }
        });
    }

    @RequiresApi(31)
    private static void perform(Context c, BooleanSupplier alive) throws Exception {
        PackageManager pm = c.getPackageManager();
        if (!pm.canRequestPackageInstalls()) return;
        PackageInfo installed = pm.getPackageInfo(PACKAGE, PackageManager.GET_SIGNING_CERTIFICATES);
        if (!hasPinnedSigner(installed)) return; // Debug or other distribution channels never self-update.
        SharedPreferences saved = prefs(c);
        PackageInstaller installer = pm.getPackageInstaller();
        int previous = saved.getInt("session", -1);
        if (previous >= 0) {
            if (installer.getSessionInfo(previous) != null) {
                if (System.currentTimeMillis() - saved.getLong("time", 0L) < 30 * 60_000L) return;
                abandon(installer, previous);
            }
            clearSession(saved);
        }
        JSONObject manifest = new JSONObject(new String(fetchManifest(), StandardCharsets.UTF_8));
        String pkg = manifest.getString("packageName");
        Object codeValue = manifest.get("versionCode");
        Object sizeValue = manifest.get("size");
        if (!(codeValue instanceof Integer || codeValue instanceof Long)
                || !(sizeValue instanceof Integer || sizeValue instanceof Long)) throw new IOException("Non-integral manifest");
        long code = ((Number) codeValue).longValue();
        long size = ((Number) sizeValue).longValue();
        String digest = manifest.getString("sha256");
        if (!valid(pkg, code, manifest.getString("tag"), size, digest)) throw new IOException("Invalid manifest");
        if (code <= installed.getLongVersionCode() || code == saved.getLong("blocked", 0)) return;
        File apk = File.createTempFile("minternet-android-", ".apk", c.getCacheDir());
        try {
            HttpURLConnection connection = connect(apkUrl(code));
            MessageDigest sha256 = MessageDigest.getInstance("SHA-256");
            try (InputStream in = connection.getInputStream(); FileOutputStream out = new FileOutputStream(apk)) {
                byte[] buffer = new byte[64 * 1024];
                long total = 0;
                for (int n; (n = in.read(buffer)) != -1; ) {
                    total += n;
                    if (!alive.getAsBoolean()) return;
                    if (total > size) throw new IOException("Oversized APK");
                    sha256.update(buffer, 0, n);
                    out.write(buffer, 0, n);
                }
                if (total != size || !hex(sha256.digest()).equals(digest)) throw new IOException("APK digest mismatch");
                out.getFD().sync();
            } finally { connection.disconnect(); }
            PackageInfo target = pm.getPackageArchiveInfo(apk.getAbsolutePath(), PackageManager.GET_SIGNING_CERTIFICATES);
            if (target == null || !PACKAGE.equals(target.packageName) || target.getLongVersionCode() != code
                    || target.applicationInfo == null || target.applicationInfo.targetSdkVersion < 35
                    || !hasPinnedSigner(target)) throw new IOException("Untrusted APK identity");
            if (alive.getAsBoolean()) stageAndCommit(c, installer, saved, apk, code, alive);
        } finally { if (!apk.delete()) apk.deleteOnExit(); }
    }

    @RequiresApi(28)
    private static boolean hasPinnedSigner(PackageInfo info) throws Exception {
        if (info.signingInfo == null || info.signingInfo.hasMultipleSigners()) return false;
        Signature[] signers = info.signingInfo.getApkContentsSigners();
        return signers != null && signers.length == 1
                && CERT.equals(hex(MessageDigest.getInstance("SHA-256").digest(signers[0].toByteArray())));
    }

    private static byte[] fetchManifest() throws IOException {
        HttpURLConnection connection = connect(MANIFEST);
        try (InputStream in = connection.getInputStream(); ByteArrayOutputStream out = new ByteArrayOutputStream()) {
            byte[] buffer = new byte[2048];
            for (int n; (n = in.read(buffer)) != -1; ) {
                if (out.size() + n > 16_384) throw new IOException("Oversized manifest");
                out.write(buffer, 0, n);
            }
            return out.toByteArray();
        } finally { connection.disconnect(); }
    }

    private static HttpURLConnection connect(String target) throws IOException {
        URL url = new URL(target);
        for (int hop = 0; hop < 6; hop++) {
            if (!allowedUrl(url)) throw new IOException("Untrusted release URL");
            HttpURLConnection conn = (HttpURLConnection) url.openConnection();
            conn.setInstanceFollowRedirects(false);
            conn.setUseCaches(false);
            conn.setConnectTimeout(10_000);
            conn.setReadTimeout(15_000);
            conn.setRequestProperty("Accept", "application/octet-stream");
            conn.setRequestProperty("Cache-Control", "no-cache");
            try {
                int status = conn.getResponseCode();
                if (status == HttpURLConnection.HTTP_OK) return conn;
                String redirect = conn.getHeaderField("Location");
                if (status < 300 || status > 399 || redirect == null) throw new IOException("Release HTTP " + status);
                url = new URL(url, redirect);
            } catch (IOException e) { conn.disconnect(); throw e; }
            conn.disconnect();
        }
        throw new IOException("Excess release redirects");
    }

    @RequiresApi(31)
    private static void stageAndCommit(Context c, PackageInstaller installer, SharedPreferences saved, File apk, long code, BooleanSupplier alive) throws IOException {
        PackageInstaller.SessionParams params = new PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL);
        params.setAppPackageName(PACKAGE);
        params.setSize(apk.length());
        params.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED);
        if (Build.VERSION.SDK_INT >= 33) params.setPackageSource(PackageInstaller.PACKAGE_SOURCE_DOWNLOADED_FILE);
        int id = installer.createSession(params);
        boolean[] submitted = {false};
        try (PackageInstaller.Session session = installer.openSession(id)) {
            // Close the file bridge exactly once, BEFORE commit. Double close
            // after commit otherwise risks abandoning a sealed session.
            try (InputStream in = new FileInputStream(apk); OutputStream out = session.openWrite("base.apk", 0, apk.length())) {
                byte[] buffer = new byte[64 * 1024];
                for (int n; (n = in.read(buffer)) != -1; ) out.write(buffer, 0, n);
                session.fsync(out);
            }
            boolean idle = AndroidUpdateGuard.commitWhenIdle(c, id, () -> {
                if (!alive.getAsBoolean()) throw new IOException("Update job no longer active");
                Intent result = new Intent(c, AndroidUpdateResult.class).setAction(ACTION);
                PendingIntent callback = PendingIntent.getBroadcast(c, id, result,
                        PendingIntent.FLAG_CANCEL_CURRENT | PendingIntent.FLAG_MUTABLE);
                if (!saved.edit().putInt("session", id).putLong("version", code)
                        .putLong("time", System.currentTimeMillis()).commit()) throw new IOException("Could not persist install state");
                Log.i(LOG, "Submitting background upgrade to " + code);
                session.commit(callback.getIntentSender());
                submitted[0] = true;
            });
            if (!idle) Log.i(LOG, "Update deferred until browser sessions close");
        } finally {
            if (!submitted[0]) {
                abandon(installer, id);
                if (saved.getInt("session", -1) == id) clearSession(saved);
            }
        }
    }

    @RequiresApi(31)
    static void result(Context c, Intent intent) {
        if (!ACTION.equals(intent.getAction())) return;
        int id = intent.getIntExtra(PackageInstaller.EXTRA_SESSION_ID, -1);
        int status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, Integer.MIN_VALUE);
        SharedPreferences saved = prefs(c);
        if (id < 0 || saved.getInt("session", -1) != id || status == Integer.MIN_VALUE) return;
        long version = saved.getLong("version", 0);
        Log.i(LOG, "Android installer result for " + version + ": " + status);
        if (status == PackageInstaller.STATUS_PENDING_USER_ACTION
                || status == PackageInstaller.STATUS_FAILURE_BLOCKED) {
            // No background permission UI and no repeat for the same build.
            // Normal Android protections always take precedence.
            saved.edit().putLong("blocked", version).commit();
            abandon(c.getPackageManager().getPackageInstaller(), id);
        }
        clearSession(saved);
        AndroidUpdateGuard.resolved(c, id);
    }

    static boolean requiresManualInstall(Context c) {
        if (Build.VERSION.SDK_INT < 31) return true;
        try { return prefs(c).getLong("blocked", 0) > c.getPackageManager().getPackageInfo(PACKAGE, 0).getLongVersionCode(); }
        catch (PackageManager.NameNotFoundException e) { return false; }
    }

    private static void clearSession(SharedPreferences prefs) {
        prefs.edit().remove("session").remove("version").remove("time").apply();
    }

    private static void abandon(PackageInstaller installer, int id) {
        try { installer.abandonSession(id); } catch (RuntimeException ignored) {}
    }

    private static String hex(byte[] bytes) {
        StringBuilder text = new StringBuilder(bytes.length * 2);
        for (byte value : bytes) text.append(Character.forDigit((value & 255) >>> 4, 16)).append(Character.forDigit(value & 15, 16));
        return text.toString();
    }
}
