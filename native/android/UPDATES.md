# Android APK updates

The signed GitHub distribution uses the stable `app.minternet.browser` package
and the permanent Minternet Android certificate. Android 12 or later can
approve Minternet as an install source once: **Settings → Android Updates →
Android Settings**. Android's system policy, verifier and device controls still
apply. If Android requires approval or blocks a build, Minternet does not try to
bypass it or repeatedly show a prompt. Open Android Updates for the official
manual APK route; install over the existing app, not after uninstalling it.
Pre-existing debug-signed APKs cannot update in place to the distribution key;
see [MIGRATION.md](MIGRATION.md).

The updater only commits while no normal or private browser window exists.
Pressing Home may leave a window and its work alive; quit or close the browser
normally to permit a pending update. Android schedules the update, so timing
after quitting is not guaranteed. Browser storage is not cleared by the updater.
Separate cross-process locks protect both browser modes from a commit initiated
while they are running. A durable reservation bridges the asynchronous interval
after Android accepts a session: new normal and private windows defer opening
until it resolves. If a terminal callback is lost, the reservation consults
the installer and expires after two minutes, cancelling unresolved sessions
where Android permits. This prevents stale state from locking out the browser.

The Android workflow first publishes the verified, version-specific APK
(`android-<versionCode>`), then points the Android-only
`android-latest/minternet-android-update.json` manifest at that asset. The
client verifies the APK size, digest, package, version, target SDK and pinned
current signer. The Windows feed and GitHub's generic latest-release pointer
are not used. Never rotate the Android certificate in the release system
without a planned migration.

## Qualification

The `verify/android-silent-updater` branch builds, verifies and uploads a CI
artifact, but does not publish anything. A genuine no-touch test needs two
published, signed builds starting with one that already has the updater.
For API 34 and 36: install the baseline in the emulator, record original
install timestamp and a benign app data marker, grant Minternet's source
permission only as setup, and open then quit normally while offline. Set the
device online, let JobScheduler trigger naturally, and never install the
target via ADB or tap its installer. Verify target version, preserved marker
and install timestamp, and logs showing an OS-successful commit. Also run
with a normal or private browser window alive and verify the install defers.
Check the blocked-source flow on an unapproved emulator separately. No claim
of working silent installs should be made from compilation alone.
