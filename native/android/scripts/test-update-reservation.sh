#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
tmp="$(mktemp -d)"
trap 'jobs -p | xargs -r kill 2>/dev/null || true; rm -rf "$tmp"' EXIT
mkdir -p "$tmp/src"/{android/content/pm,android/util,android/os,app/minternet/browser} "$tmp/state"
cp "$root/native/android/app/src/main/java/app/minternet/browser/AndroidUpdateGuard.java" "$tmp/src/app/minternet/browser/"
cat > "$tmp/src/android/content/Context.java" <<'JAVA'
package android.content;
public class Context {
    private final java.io.File dir;
    public Context(String path) { dir = new java.io.File(path); }
    public java.io.File getFilesDir() { return dir; }
    public android.content.pm.PackageManager getPackageManager() { return new android.content.pm.PackageManager(dir); }
}
JAVA
cat > "$tmp/src/android/content/pm/PackageManager.java" <<'JAVA'
package android.content.pm;
public class PackageManager {
    private final java.io.File dir;
    public PackageManager(java.io.File dir) { this.dir = dir; }
    public PackageInstaller getPackageInstaller() { return new PackageInstaller(dir); }
}
JAVA
cat > "$tmp/src/android/content/pm/PackageInstaller.java" <<'JAVA'
package android.content.pm;
public class PackageInstaller {
    private final java.io.File dir;
    public PackageInstaller(java.io.File dir) { this.dir = dir; }
    private java.io.File alive(int id) { return new java.io.File(dir, "live-" + id); }
    public Object getSessionInfo(int id) { return alive(id).exists() ? Boolean.TRUE : null; }
    public void abandonSession(int id) { alive(id).delete(); }
}
JAVA
cat > "$tmp/src/android/os/SystemClock.java" <<'JAVA'
package android.os;
public class SystemClock {
    public static long elapsedRealtime() { return System.currentTimeMillis() + Long.getLong("clock.offset", 0L); }
    public static void sleep(long ms) { try { Thread.sleep(ms); } catch (InterruptedException e) { Thread.currentThread().interrupt(); } }
}
JAVA
cat > "$tmp/src/android/util/Log.java" <<'JAVA'
package android.util;
public class Log { public static int w(String tag, String msg, Throwable error) { return 0; } }
JAVA
cat > "$tmp/src/android/util/AtomicFile.java" <<'JAVA'
package android.util;
import java.io.*;
import java.nio.file.*;
public class AtomicFile {
    private final File file, write;
    public AtomicFile(File file) { this.file = file; this.write = new File(file.getPath()+".new"); }
    public FileInputStream openRead() throws IOException { return new FileInputStream(file); }
    public FileOutputStream startWrite() throws IOException { return new FileOutputStream(write); }
    public void finishWrite(FileOutputStream out) {
        try {
            out.close();
            Files.move(write.toPath(), file.toPath(), StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING);
        } catch (IOException e) { throw new UncheckedIOException(e); }
    }
    public void failWrite(FileOutputStream out) {
        try { out.close(); } catch (IOException ignored) {}
        write.delete();
    }
    public void delete() { file.delete(); write.delete(); }
}
JAVA
cat > "$tmp/src/app/minternet/browser/ReservationTest.java" <<'JAVA'
package app.minternet.browser;
import java.io.IOException;
import java.nio.file.*;
class ReservationTest {
    static void require(boolean value) { if (!value) throw new AssertionError(); }
    public static void main(String[] args) throws Exception {
        var c = new android.content.Context(args[0]);
        switch (args[1]) {
            case "hold" -> {
                var role = args[2];
                require(AndroidUpdateGuard.enterBrowser(c, role.equals("private")));
                require(AndroidUpdateGuard.enterBrowser(c, role.equals("private")));
                require(!AndroidUpdateGuard.exitBrowser());
                Files.writeString(Path.of(args[0], "loaded-" + role), "");
                while (!Files.exists(Path.of(args[0], "release-" + role))) Thread.sleep(10);
                require(AndroidUpdateGuard.exitBrowser());
            }
            case "enter" -> {
                boolean expected = Boolean.parseBoolean(args[3]);
                boolean got = AndroidUpdateGuard.enterBrowser(c, args[2].equals("private"));
                require(expected == got);
                if (got) require(AndroidUpdateGuard.exitBrowser());
            }
            case "commit" -> {
                boolean expected = Boolean.parseBoolean(args[3]);
                boolean[] submitted = { false };
                int session = Integer.parseInt(args[2]);
                require(AndroidUpdateGuard.commitWhenIdle(c, session, () -> submitted[0] = true) == expected);
                require(submitted[0] == expected);
            }
            case "error" -> {
                try { AndroidUpdateGuard.commitWhenIdle(c, 8, () -> { throw new IOException(); }); }
                catch (IOException expected) { return; }
                throw new AssertionError();
            }
            case "resolve" -> AndroidUpdateGuard.resolved(c, Integer.parseInt(args[2]));
            default -> throw new AssertionError(args[1]);
        }
    }
}
JAVA
# Host process verification compiles the actual guard; Android package state
# and clock are supplied by deterministic test doubles, not an emulator.
javac -d "$tmp/classes" $(find "$tmp/src" -name '*.java')
run() { java "-Dclock.offset=${OFFSET:-0}" -cp "$tmp/classes" app.minternet.browser.ReservationTest "$tmp/state" "$@"; }
run hold regular & regular=$!
run hold private & private=$!
for i in $(seq 1 80); do
  [ -f "$tmp/state/loaded-private" ] && [ -f "$tmp/state/loaded-regular" ] && break
  sleep .1
done
test -f "$tmp/state/loaded-regular" && test -f "$tmp/state/loaded-private"
run commit 1 false
touch "$tmp/state/release-regular"
wait "$regular"
run commit 1 false
touch "$tmp/state/release-private"
wait "$private"
touch "$tmp/state/live-1"
run commit 1 true
run enter regular false
run enter private false
OFFSET=12000 run enter private false
run resolve 2 # A stale callback must not clear another session's marker.
run enter private false
run resolve 1
run enter regular true
run enter private true
run error
run enter private true
# Abandoned session without a callback: initially defer, recover after grace.
run commit 3 true
run enter regular false
OFFSET=12000 run enter regular true
# Late OS session cannot lock users out forever; cancel before allowing use.
touch "$tmp/state/live-4"
OFFSET=12000 run commit 4 true
OFFSET=140000 run enter private true
test ! -e "$tmp/state/live-4"
echo 'PASS: cross-process browser leases and durable pending installer reservation'
