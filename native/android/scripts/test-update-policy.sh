#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
cat > "$tmp/PolicyTest.java" <<'JAVA'
package app.minternet.browser;
import java.net.URL;
import static app.minternet.browser.AndroidUpdatePolicy.*;
class PolicyTest {
    static void check(boolean value) { if (!value) throw new AssertionError(); }
    public static void main(String[] args) throws Exception {
        var digest = "a".repeat(64);
        int next = 100000508;
        check(allowedUrl(new URL(MANIFEST)));
        check(allowedUrl(new URL(apkUrl(next))));
        check(allowedUrl(new URL("https://release-assets.githubusercontent.com/x?token=1")));
        check(!allowedUrl(new URL("https://github.com.example.invalid/marcusdhaynes/Minternet/")));
        check(!allowedUrl(new URL("https://attacker@github.com/marcusdhaynes/Minternet/releases/download/android-100000508/Minternet-Android.apk")));
        check(!allowedUrl(new URL(MANIFEST.replace("https:", "http:"))));
        check(!allowedUrl(new URL(MANIFEST.replace("github.com/", "github.com:8443/"))));
        check(!allowedUrl(new URL(apkUrl(next).replace("Minternet/", "Iris/"))));
        check(!allowedUrl(new URL(BASE + "android-latest/" + APK_NAME)));
        check(valid(PACKAGE, next, "android-" + next, 200, digest));
        check(!valid("app.other", next, "android-" + next, 200, digest));
        check(!valid(PACKAGE, next, "android-latest", 200, digest));
        check(!valid(PACKAGE, next, "android-" + next, MAX, digest));
        check(!valid(PACKAGE, next, "android-" + next, 200, "f"));
        check(!valid(PACKAGE, 1, "android-1", 200, digest));
        check(CERT.matches("[0-9a-f]{64}"));
        System.out.println("PASS: Android release policy, trusted URL boundaries, and manifest constraints");
    }
}
JAVA
javac -d "$tmp" "$root/native/android/app/src/main/java/app/minternet/browser/AndroidUpdatePolicy.java" "$tmp/PolicyTest.java"
java -cp "$tmp" app.minternet.browser.PolicyTest
