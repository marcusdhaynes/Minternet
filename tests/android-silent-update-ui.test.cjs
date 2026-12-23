const test=require('node:test');const assert=require('node:assert');const fs=require('node:fs');
const ui=fs.readFileSync('ui/updates.js','utf8');
const main=fs.readFileSync('native/android/app/src/main/java/app/minternet/browser/MainActivity.java','utf8');
test('Android ribbon uses signed android-latest manifest like Iris',()=>{
 assert.match(ui,/android-latest\/minternet-android-update\.json/);
 assert.match(ui,/mobile-android-update-now/);
 assert.match(ui,/Update available · v/);
 assert.match(main,/case "app-version"/);
 assert.match(main,/case "mobile-android-update-now"/);
});

test('Android version bridge supports API 26 and 27 without calling API 28 methods',()=>{
 assert.match(main,/Build\.VERSION\.SDK_INT >= Build\.VERSION_CODES\.P \? info\.getLongVersionCode\(\) : \(long\) info\.versionCode/);
});
