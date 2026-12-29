"""Combine only already-qualified exact candidate bytes into a nonlatest
unsigned preview asset set. Never publish or run the candidate."""
import os,pathlib,hashlib,zipfile,json,shutil,subprocess
if os.environ.get("RUNNER_ENVIRONMENT")!="github-hosted":raise SystemExit("disposable hosted packaging only")
root=pathlib.Path(os.environ["RUNNER_TEMP"])
browser=root/"preview-browser"/"minternet_native.exe"
component=root/"preview-component"
helper=root/"preview-helper"
out=root/"muse-complete-preview";out.mkdir()
def sha(f):
    with open(f,"rb") as h:return hashlib.file_digest(h,"sha256").hexdigest()
expected={"minternet_native.exe":"354051b5018d08a78f96656bc7d10641562f357c9290aa38484100cf0ab29406",
          "MuseWorkspace-engine-156.0.35-candidate.zip":"6afde0b45b26bf52cc0f03665eb55887aebfbe44edec1caa3a2bd12841e81496",
          "MuseWorkspace-candidate.mext":"8d147a6bb4b060a48aafc948a8934ead2ef9930237049fd049e84cb6fcd29777",
          "Install-MuseWorkspace.ps1":"398ea0ece5177bd3f59e04b32326d29dd6d6c5f2a66066e8458330f1067d347c"}
files={"minternet_native.exe":browser,"MuseWorkspace-engine-156.0.35-candidate.zip":component/"MuseWorkspace-engine-156.0.35-candidate.zip",
       "MuseWorkspace-candidate.mext":component/"MuseWorkspace-candidate.mext","Install-MuseWorkspace.ps1":helper/"Install-MuseWorkspace.ps1"}
for name,file in files.items():
    if sha(file)!=expected[name]:raise RuntimeError("Exact preview artifact mismatch: "+name)
sums={line.split("  ",1)[1]:line.split("  ",1)[0] for line in (helper/"SHA256SUMS.txt").read_text().splitlines() if line.strip()}
for name in ("MuseWorkspace-engine-156.0.35-candidate.zip","MuseWorkspace-candidate.mext","Install-MuseWorkspace.ps1"):
    assert sums[name]==expected[name]
assert sums["candidate-checksums.json"]==sha(component/"candidate-checksums.json")
assert expected["MuseWorkspace-engine-156.0.35-candidate.zip"] in files["Install-MuseWorkspace.ps1"].read_text()
with zipfile.ZipFile(files["MuseWorkspace-candidate.mext"]) as z:
    assert set(z.namelist())=={"manifest.json","native/muse_workspace_launcher.exe"}
    m=json.loads(z.read("manifest.json"))
    assert m["permissions"]==[] and m["minternet"]["nativeCompanion"]["workspace"] is True
    assert hashlib.sha256(z.read("native/muse_workspace_launcher.exe")).hexdigest()==m["minternet"]["nativeCompanion"]["sha256"]
signature=subprocess.run(["pwsh","-NoProfile","-NonInteractive","-Command",'(Get-AuthenticodeSignature -LiteralPath "'+str(browser)+'").Status.ToString()'],capture_output=True,text=True,check=True).stdout.strip()
print("Native preview EXE Authenticode status:",signature,flush=True)
shutil.copy2(browser,out/"Minternet-Muse-Workspace-Preview-UNSIGNED.exe")
for name in ("MuseWorkspace-engine-156.0.35-candidate.zip","MuseWorkspace-candidate.mext","Install-MuseWorkspace.ps1"):
    shutil.copy2(files[name],out/name)
shutil.copy2(component/"candidate-checksums.json",out/"candidate-checksums.json")
with zipfile.ZipFile(files["MuseWorkspace-engine-156.0.35-candidate.zip"]) as z:
    for src,dst in (("engine-156.0.35/LICENSE.txt","CEF-LICENSE.txt"),("engine-156.0.35/MINTERNET-WORKSPACE-NOTICE.txt","CEF-AND-WORKSPACE-NOTICE.txt")):
        (out/dst).write_bytes(z.read(src))
readme="""MINTERNET MUSE WORKSPACE — OPTIONAL WINDOWS X64 UNSIGNED PREVIEW

Not a normal Minternet release, not an automatic update, and not an Authenticode-signed installer.
This preview has a separate app-owned Chromium workspace with genuine Muse from Meta.
The official vendor extension is not packaged here. It is separately installed from
its Chrome Web Store listing with its own consent prompt and sign-in.

Before using:
- Download all files from the same approved nonlatest preview and verify the SHA-256
  digests in SHA256SUMS.txt against that trusted release. No package is auto-installed.
- Close all running normal Minternet windows before opening this exact optional EXE.
  It has the normal Minternet app identity and uses the existing Minternet profile;
  never run preview and normal Minternet concurrently. The new workspace-only importer
  does not move regular, private, or Tor tabs into its profile. Existing personal
  browser data is not deleted. If you prefer not to launch an unsigned preview against
  your normal Minternet profile, wait for the normal importer update instead.
- Do not click the normal Install & Restart update ribbon while testing the preview.
  It is not the optional workspace update channel.

One-time install:
1. Keep the engine ZIP, Install-MuseWorkspace.ps1, and .mext together. Explicitly run
   the hash-pinned helper only if your ordinary Windows execution policy permits it.
   It makes no network requests, requires no admin, refuses an existing engine, and
   extracts the verified runtime under Local Application Data with sandbox RX granted
   ONLY on the public engine directory. Do not bypass execution policy.
2. Launch Minternet-Muse-Workspace-Preview-UNSIGNED.exe. Import MuseWorkspace-candidate.mext
   in Extensions if the manager is available. This is the manual UI step not yet
   verified end-to-end in hosted testing. The actual importer shape/hash guards and
   real native consent broker have separately passed tests.
3. Click the launcher Connect control, reviewing its explicit native-code permission.
   The optional workspace opens in a separate app-owned Chromium window, not in a
   normal WebView2 tab. Use its official Muse listing Add to Chrome and real extension
   consent dialog; this was verified in disposable tests. Open Muse from Meta via its
   native Extensions menu, then use the official Sign in button. Personal sign-in and
   authenticated vendor functionality were not tested.
4. Disable/Disconnect/Remove the launcher to stop the optional workspace. This does not
   delete the separately retained workspace profile. Never delete your original
   Minternet data or change private/Tor settings to use the preview.

Scope: genuine extension-owned side-panel and isolated workspace tab APIs were
qualified. Existing Minternet WebView2 tabs, credentials, private and Tor data are NOT
exposed to Muse. Native messaging is deliberately blocked by an app-specific policy
until vendor-specific native host permissions can be independently qualified.

CEF licensing: CEF-LICENSE.txt and CEF-AND-WORKSPACE-NOTICE.txt are included,
as are the original license/README in the component ZIP; Chromium credits in chrome://credits/.
"""
(out/"PREVIEW-READ-ME.txt").write_text(readme,encoding="utf-8")
metadata={"preview":True,"latest":False,"automaticUpdateFeed":False,"authenticodeStatus":signature,"nativeCandidateSha256":expected["minternet_native.exe"],"stableSource":"d11ed2b411559eee880f9f74ed30eb6946f1bf9f","installerSource":"85ac7ab0610500f1adfd5df7a81e812380a24f2f","nativeTestRun":52581085917,"officialVendorPanelRun":52579265715,"nativeLifecycleRun":52586004936,"installerRun":52582207166,"nativeManualManagerImportQualified":False,"vendorAccountSignInQualified":False}
(out/"PREVIEW-METADATA.json").write_text(json.dumps(metadata,indent=2),encoding="utf-8")
(out/"SHA256SUMS.txt").write_text("".join(sha(f)+"  "+f.name+"\n" for f in sorted(out.iterdir()) if f.is_file()),encoding="ascii")
print((out/"SHA256SUMS.txt").read_text(),flush=True)
with open(os.environ["GITHUB_ENV"],"a") as f:f.write("MUSE_COMPLETE_PREVIEW="+str(out)+"\n")
