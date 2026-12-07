package app.minternet.browser;

import java.net.URL;
import java.util.Locale;

/** Pure policy shared by the Android updater and its host-side tests. */
final class AndroidUpdatePolicy {
    static final String PACKAGE = "app.minternet.browser";
    static final String CERT = "042708c6777ab8bb470df42c01e8f261bb3acea64365908cab6e3c7b3efff9f4";
    static final String BASE = "https://github.com/marcusdhaynes/Minternet/releases/download/";
    static final String MANIFEST = BASE + "android-latest/minternet-android-update.json";
    static final String APK_NAME = "Minternet-Android.apk";
    static final long MAX = 50L * 1024 * 1024;

    private AndroidUpdatePolicy() {}

    static boolean allowedUrl(URL u) {
        String host = u.getHost().toLowerCase(Locale.ROOT);
        if (!"https".equals(u.getProtocol()) || u.getUserInfo() != null || u.getRef() != null
                || (u.getPort() != -1 && u.getPort() != 443)) return false;
        if (host.equals("github.com")) {
            return u.getQuery() == null && (u.toString().equals(MANIFEST)
                    || u.getPath().matches("/marcusdhaynes/Minternet/releases/download/android-[0-9]+/Minternet-Android\\.apk"));
        }
        return host.equals("release-assets.githubusercontent.com") || host.equals("objects.githubusercontent.com");
    }

    static boolean valid(String pkg, long code, String tag, long size, String digest) {
        return PACKAGE.equals(pkg) && code >= 100_000_000 && code <= 2_100_000_000
                && ("android-" + code).equals(tag) && size > 0 && size < MAX
                && digest.matches("[0-9a-f]{64}");
    }

    static String apkUrl(long code) { return BASE + "android-" + code + "/" + APK_NAME; }
}
