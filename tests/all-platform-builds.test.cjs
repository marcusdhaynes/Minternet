'use strict';
const {test}=require('node:test');
const assert=require('node:assert/strict');
const {readFileSync}=require('node:fs');
const {join}=require('node:path');
const read=name=>readFileSync(join(__dirname,'..',name),'utf8');
const pipelines=[
  '.github/workflows/pages.yml',
  '.github/workflows/native-windows.yml',
  '.github/workflows/native-unix.yml',
  '.github/workflows/native-android.yml',
  '.github/workflows/native-ios.yml',
  '.github/workflows/android-emulator.yml'
];
test('every main push triggers Web, Windows, macOS, Linux, Android, and iOS workflows',()=>{
  for(const name of pipelines){
    const src=read(name);
    assert.match(src,/push:\s*\n\s*branches:\s*\[main\]/,name+' missing main push');
    const trigger=src.split('permissions:')[0];
    assert.doesNotMatch(trigger,/^\s+paths:/m,name+' is silently skipping unrelated commits');
  }
});
test('Windows builds independent revisions, coalesces duplicate commits and prevents release regression',()=>{
  const src=read('.github/workflows/native-windows.yml');
  // Different revisions must never inherit an older compilation's lock.
  // Duplicate requests for one commit share a concurrency group.
  assert.match(src,/portable:\s*\n\s*needs: freshness[\s\S]*?concurrency:\s*\n\s*group: minternet-windows-portable-\$\{\{ github\.sha \}\}/);
  assert.match(src,/if: needs\.freshness\.outputs\.build == 'true'/);
  assert.match(src,/cancel-in-progress: false/);
  assert.match(src,/cache-on-failure: true/);
  assert.match(src,/\$latestFlag.*'--latest=false'/);
  assert.match(src,/releases\/tags\/\$tag/);
});
test('every platform has a commit-addressable artifact or deployment',()=>{
  const web=read('.github/workflows/pages.yml');
  assert.match(web,/minternet-web-preview-\$\{\{ github\.sha \}\}/);
  assert.match(web,/site\/build-info\.json/);
  assert.match(web,/cp -a ui\/\. site\//);
  const unix=read('.github/workflows/native-unix.yml');
  assert.match(unix,/minternet-native-\$\{\{ matrix\.label \}\}-\$\{\{ github\.sha \}\}/);
  const android=read('.github/workflows/native-android.yml');
  assert.match(android,/minternet-android-signed-apk-\$\{\{ github\.sha \}\}/);
  const ios=read('.github/workflows/native-ios.yml');
  assert.match(ios,/minternet-ios-simulator-\$\{\{ github\.sha \}\}/);
  assert.match(ios,/minternet-ios-device-unsigned-\$\{\{ github\.sha \}\}/);
});
test('mobile versions are based on the shared Minternet version and CI build',()=>{
  const android=read('native/android/app/build.gradle');
  assert.match(android,/desktop\/src-tauri\/tauri\.conf\.json/);
  assert.match(android,/versionCode buildNumber/);
  assert.match(android,/versionName/);
  const ios=read('.github/workflows/native-ios.yml');
  assert.match(ios,/MINTERNET_BASE_VERSION/);
  assert.match(ios,/CURRENT_PROJECT_VERSION=\$GITHUB_RUN_NUMBER/);
  assert.match(ios,/CODE_SIGNING_ALLOWED=NO build/);
});
test('GitHub Releases archives include all platform artifacts without impersonating installable iPhone IPA',()=>{
  const archive=read('.github/workflows/publish-current-portable.yml');
  assert.match(archive,/Publish Minternet UI preview/);
  assert.match(archive,/Web-Preview:minternet-web-preview-\*/);
  assert.match(archive,/Android:minternet-android-debug-apk-\*/); // historical archives
  assert.match(archive,/Android:minternet-android-signed-apk-\*/);
  assert.match(archive,/iOS-Simulator:minternet-ios-device-unsigned-\*/);
  const ios=read('.github/workflows/native-ios.yml');
  assert.match(ios,/not directly installable/);
});

test('Android distribution fails closed on missing signing identity and verifies package, signer and version',()=>{
  const workflow=read('.github/workflows/native-android.yml');
  const gradle=read('native/android/app/build.gradle');
  assert.match(workflow,/Require persistent distribution signing identity/);
  assert.match(workflow,/refusing to publish a differently signed APK/);
  assert.match(workflow,/secrets\.MINTERNET_ANDROID_KEYSTORE_B64/);
  assert.match(workflow,/vars\.MINTERNET_ANDROID_CERT_SHA256/);
  assert.match(workflow,/:app:assembleRelease/);
  assert.doesNotMatch(workflow,/:app:assembleDebug/);
  assert.match(workflow,/apksigner" verify --verbose --print-certs/);
  assert.match(workflow,/test "\$actual" = "\$expected"/);
  assert.match(workflow,/100000000 \+ GITHUB_RUN_NUMBER/);
  assert.match(workflow,/package: name='app\.minternet\.browser' versionCode='/);
  assert.match(gradle,/MINTERNET_ANDROID_VERSION_CODE/);
  assert.match(gradle,/applicationId 'app\.minternet\.browser'/);
  assert.match(read('.github/workflows/android-emulator.yml'),/:app:assembleDebug/);
});

test('Android publishes only to a verified immutable release and cannot be superseded by an older build',()=>{
  const workflow=read('.github/workflows/native-android.yml');
  const resolver=read('native/android/scripts/android-release-identity.sh');
  const publish=read('native/android/scripts/publish-android-release.sh');
  const candidate=read('native/android/scripts/qualify-signed-candidate.sh');
  const live=read('.github/workflows/native-android-update-qualification.yml');
  assert.match(workflow,/concurrency:[\s\S]*group: native-android-/);
  // Do not cancel an in-flight asset-name promotion. Version monotonicity and
  // the current-main check prevent stale releases, independently of queueing.
  assert.match(workflow,/cancel-in-progress: false/);
  assert.match(workflow,/needs: \[build-android, qualify-signed-android\]/);
  assert.match(workflow,/github.ref == 'refs\/heads\/main' && github.event_name != 'create'/);
  assert.match(workflow,/gh api "repos\/\$GITHUB_REPOSITORY\/git\/ref\/heads\/main"/);
  assert.match(workflow,/\{ api: 34, image: default \}/);
  assert.match(workflow,/\{ api: 36, image: google_apis \}/);
  assert.match(workflow,/qualify-signed-candidate\.sh/);
  assert.match(candidate,/adb install qualified\/current\/immutable\/Minternet-Android\.apk/);
  assert.match(candidate,/adb install -r release\/android\/Minternet-Android\.apk/);
  assert.match(candidate,/install_time\)" = "\$before"/);
  assert.match(candidate,/minternet-retained-data/);
  // A stable release contains only a pointer. Trust the exact immutable
  // predecessor's package, version, size, hash, archive and unchanged signer.
  assert.match(resolver,/gh release download android-latest[^\n]*--pattern "\$android_manifest_name"/);
  assert.doesNotMatch(resolver,/gh release download android-latest[^\n]*--pattern Minternet-Android\.apk/);
  assert.match(resolver,/\.tag == \("android-" \+ \(\.versionCode\|tostring\)\)/);
  assert.match(resolver,/gh release download "\$tag"[^\n]*--pattern Minternet-Android\.apk --pattern SHA256SUMS\.txt/);
  assert.match(resolver,/sha256sum "\$apk"/);
  assert.match(resolver,/aapt" dump badging/);
  assert.match(resolver,/apksigner" verify --verbose --print-certs/);
  assert.match(resolver,/actual" = "\$pinned" && "\$actual" = "\$expected"/);
  assert.match(publish,/prev_code" -gt "\$new_code/);
  assert.match(publish,/prev_code" -eq "\$new_code/);
  assert.match(publish,/cmp "\$apk" "\$tmp\/current\/immutable\/Minternet-Android\.apk"/);
  assert.match(publish,/cmp "\$apk" "\$tmp\/new\/Minternet-Android\.apk"/);
  assert.match(publish,/stage_name="minternet-android-update\.next-/);
  assert.match(publish,/old_name="minternet-android-update\.previous-/);
  assert.match(publish,/rename_asset "\$old_id" "\$old_name"/);
  assert.match(publish,/rename_asset "\$stage_id" "\$manifest"/);
  assert.match(publish,/rename_asset "\$old_id" "\$manifest"/);
  assert.match(publish,/cmp "\$tmp\/current\/\$manifest" "\$tmp\/rollback\/\$manifest"/);
  assert.match(publish,/cmp "release\/android\/\$manifest" "\$tmp\/final\/\$manifest"/);
  assert.doesNotMatch(publish,/gh release upload[^\n]*--clobber/);
  assert.doesNotMatch(publish,/gh release delete|gh release delete-asset/);
  assert.match(workflow,/test-android-release-publisher\.sh/);
  assert.match(live,/android_read_predecessor qualified\/current/);
  assert.match(live,/minternet-android-update\\.previous-\[0-9\]\+-\$target-/);
  assert.match(live,/select\(length==1\)/);
  assert.match(live,/android_validate_manifest "\$prior_manifest"/);
  assert.match(live,/android_read_immutable[^\n]*qualified\/prior-immutable/);
  assert.doesNotMatch(live,/gh release list/);
  // The permanent-release publish step lives only in the Android workflow.
  for(const other of ['native-windows.yml','native-unix.yml','native-ios.yml','desktop-build.yml','pages.yml']){
    assert.doesNotMatch(read('.github/workflows/'+other),/android-latest/);
  }
  const migration=read('native/android/MIGRATION.md');
  assert.match(migration,/unrecoverable/i);
  assert.match(migration,/one-time migration/i);
  assert.match(migration,/app\.minternet\.browser/);
});
