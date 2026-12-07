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

test('Android publishes only to its own permanent latest release and cannot be superseded by an older build',()=>{
  const workflow=read('.github/workflows/native-android.yml');
  assert.match(workflow,/concurrency:[\s\S]*group: native-android-/);
  assert.match(workflow,/cancel-in-progress: true/);
  assert.match(workflow,/Publish verified APK to permanent android-latest release/);
  assert.match(workflow,/gh release download android-latest/);
  assert.match(workflow,/prev_code" -gt "\$new_code/);
  assert.match(workflow,/feed_code" -gt "\$new_code/);
  assert.match(workflow,/prev_code" -eq "\$new_code/);
  assert.match(workflow,/cmp "\$apk" "\$tmp\/current\/Minternet-Android\.apk"/);
  assert.match(workflow,/cmp "\$apk" "\$immutable_dir\/Minternet-Android\.apk"/);
  const retry=workflow.slice(workflow.indexOf('if [[ "$equal" == true ]]; then'), workflow.indexOf('notes_file="$tmp'));
  assert.match(retry,/cmp "\$tmp\/published\.json" "\$tmp\/expected\.json"/);
  assert.match(retry,/gh release upload android-latest "release\/android\/\$manifest" --repo/);
  assert.doesNotMatch(retry,/gh release (edit|create)|gh release upload[^\n]*--clobber/);
  assert.match(workflow,/releases\/download\/android-latest\/Minternet-Android\.apk/);
  assert.match(workflow,/sha256sum Minternet-Android\.apk/);
  // The permanent-release publish step lives only in the Android workflow.
  for(const other of ['native-windows.yml','native-unix.yml','native-ios.yml','desktop-build.yml','pages.yml']){
    assert.doesNotMatch(read('.github/workflows/'+other),/android-latest/);
  }
  const migration=read('native/android/MIGRATION.md');
  assert.match(migration,/unrecoverable/i);
  assert.match(migration,/one-time migration/i);
  assert.match(migration,/app\.minternet\.browser/);
});
