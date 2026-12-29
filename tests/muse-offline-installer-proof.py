import os,pathlib,tempfile,hashlib,json,zipfile,subprocess,time
if os.environ.get("RUNNER_ENVIRONMENT")!="github-hosted":raise SystemExit("disposable hosted CI only")
artifact=pathlib.Path(os.environ["RUNNER_TEMP"])/"workspace-helper-artifact"
root=pathlib.Path(tempfile.mkdtemp(prefix="muse-helper-",dir=os.environ["RUNNER_TEMP"]))
component=artifact/"MuseWorkspace-engine-156.0.35-candidate.zip"
mext=artifact/"MuseWorkspace-candidate.mext"
def sha(file):
    with open(file,"rb") as f:return hashlib.file_digest(f,"sha256").hexdigest()
assert sha(component)=="6afde0b45b26bf52cc0f03665eb55887aebfbe44edec1caa3a2bd12841e81496"
assert sha(mext)=="8d147a6bb4b060a48aafc948a8934ead2ef9930237049fd049e84cb6fcd29777"
template=pathlib.Path("tools/muse-workspace/install-component.ps1.in").read_text(encoding="utf-8")
def helper_for(archive):
    path=root/("Install-"+sha(archive)[:10]+".ps1")
    path.write_text(template.replace("__MINTERNET_COMPONENT_SHA256__",sha(archive)),encoding="utf-8")
    return path
def invoke(helper,archive,ok):
    r=subprocess.run(["pwsh","-NoProfile","-NonInteractive","-File",str(helper),"-ComponentZip",str(archive)],capture_output=True,text=True,timeout=90)
    if (r.returncode==0)!=ok:
        print(r.stdout[-3000:],r.stderr[-3000:],flush=True);raise RuntimeError("Installer response mismatch")
    return r.stdout+r.stderr
helper=helper_for(component);base=pathlib.Path(os.environ["LOCALAPPDATA"])/"Minternet-Muse-Workspace"
if base.exists():raise RuntimeError("Refuse existing user workspace")
tampered=root/"altered.zip";tampered.write_bytes(b"not the matching component")
assert "checksum mismatch" in invoke(helper,tampered,False).lower() and not base.exists()
print("PASS: mismatched component digest rejected before any directory creation",flush=True)
malicious=root/"synthetic-unsafe.zip"
with zipfile.ZipFile(malicious,"w") as z:
    z.writestr("engine-156.0.35/../escape.txt","synthetic")
    for i in range(10):z.writestr("engine-156.0.35/benign"+str(i),"synthetic")
assert "unsafe component archive path" in invoke(helper_for(malicious),malicious,False).lower()
assert not (base/"engine-156.0.35").exists() and not (base/"escape.txt").exists()
print("PASS: independently pinned synthetic traversal fixture rejected; no extracted runtime",flush=True)
profile=base/"profile";profile.mkdir()
sentinel=profile/"synthetic-keep.txt";sentinel.write_text("preserve")
acl_before=subprocess.run(["icacls",str(profile)],capture_output=True,text=True,check=True).stdout
runtime=base/"engine-156.0.35";runtime.mkdir();old=runtime/"synthetic-existing";old.write_text("preserve engine")
assert "already exists" in invoke(helper,component,False).lower() and old.read_text()=="preserve engine"
old.unlink();runtime.rmdir()
print(invoke(helper,component,True),flush=True)
assert sentinel.read_text()=="preserve"
assert subprocess.run(["icacls",str(profile)],capture_output=True,text=True,check=True).stdout==acl_before
assert "*S-1-15-2-2" not in acl_before
with zipfile.ZipFile(component) as z:
    for n in z.namelist():
        f=base/pathlib.Path(n)
        with z.open(n) as original:assert hashlib.file_digest(original,"sha256").hexdigest()==sha(f)
print("PASS: pinned helper extracted exact complete component; existing profile data and its ACL unchanged",flush=True)
extract=root/"mext";extract.mkdir()
with zipfile.ZipFile(mext) as z:z.extractall(extract)
launcher=extract/"native"/"muse_workspace_launcher.exe"
p=subprocess.Popen([str(launcher),"--extension-host-v1"],stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True)
def call(op):
    p.stdin.write(json.dumps({"op":op},separators=(",",":"))+"\n");p.stdin.flush()
    return json.loads(p.stdout.readline())
try:
    assert call("connect")["state"]["enabled"] is True
    import ctypes, ctypes.wintypes as wt
    u=ctypes.WinDLL("user32",use_last_error=True);k=ctypes.WinDLL("kernel32",use_last_error=True)
    cbtype=ctypes.WINFUNCTYPE(wt.BOOL,wt.HWND,wt.LPARAM)
    u.EnumWindows.argtypes=[cbtype,wt.LPARAM];u.GetWindowThreadProcessId.argtypes=[wt.HWND,ctypes.POINTER(wt.DWORD)];u.IsWindowVisible.argtypes=[wt.HWND]
    k.OpenProcess.argtypes=[wt.DWORD,wt.BOOL,wt.DWORD];k.OpenProcess.restype=wt.HANDLE
    k.QueryFullProcessImageNameW.argtypes=[wt.HANDLE,wt.DWORD,wt.LPWSTR,ctypes.POINTER(wt.DWORD)];k.CloseHandle.argtypes=[wt.HANDLE]
    def visible():
        result=[]
        @cbtype
        def cb(w,_):
            if not u.IsWindowVisible(w):return True
            pid=wt.DWORD();u.GetWindowThreadProcessId(w,ctypes.byref(pid))
            h=k.OpenProcess(0x1000,False,pid.value)
            if h:
                try:
                    s=ctypes.create_unicode_buffer(4096);n=wt.DWORD(len(s))
                    if k.QueryFullProcessImageNameW(h,0,s,ctypes.byref(n)) and s.value.lower().endswith("\\minternet_muse_workspace.exe"):result.append(w)
                finally:k.CloseHandle(h)
            return True
        u.EnumWindows(cb,0);return result
    deadline=time.monotonic()+45
    while time.monotonic()<deadline and not visible():time.sleep(.25)
    assert visible()
    assert "already exists" in invoke(helper,component,False).lower()
    assert visible() and sentinel.read_text()=="preserve"
    assert call("disconnect")["state"]["enabled"] is False
    print("PASS: actual CEF workspace starts with helper-only scoped ACL; reinstall denied while running",flush=True)
finally:
    p.stdin.close()
    try:p.wait(timeout=10)
    except subprocess.TimeoutExpired:p.kill();p.wait()
print("Explicit offline installer qualification complete. No personal data or publication.",flush=True)

# Export the actual tested generated helper and checksum list, not vendor code.
distribution=root/"distribution";distribution.mkdir()
import shutil
shutil.copy2(helper,distribution/"Install-MuseWorkspace.ps1")
files={"MuseWorkspace-engine-156.0.35-candidate.zip":sha(component),"MuseWorkspace-candidate.mext":sha(mext),
       "Install-MuseWorkspace.ps1":sha(distribution/"Install-MuseWorkspace.ps1"),
       "candidate-checksums.json":sha(artifact/"candidate-checksums.json")}
(distribution/"SHA256SUMS.txt").write_text("".join(h+"  "+n+"\n" for n,h in files.items()),encoding="ascii")
print("Final packaged helper SHA256 "+files["Install-MuseWorkspace.ps1"],flush=True)
with open(os.environ["GITHUB_ENV"],"a") as f:f.write("MUSE_HELPER_ARTIFACT="+str(distribution)+"\n")
