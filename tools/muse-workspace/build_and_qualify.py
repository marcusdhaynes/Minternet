#!/usr/bin/env python3
"""Build and qualify the optional Muse workspace candidate; no publishing or credentials."""
import base64, hashlib, json, os, pathlib, re, secrets, shutil, struct, subprocess, sys, tarfile, tempfile, threading, time, urllib.request, urllib.parse
from http.server import ThreadingHTTPServer, BaseHTTPRequestHandler

if os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted" or os.environ.get("MINTERNET_MUSE_BUILD") != "1":
    raise SystemExit("This qualification is restricted to the disposable GitHub-hosted test branch.")
ROOT=pathlib.Path(tempfile.mkdtemp(prefix="cef-sidepanel-",dir=os.environ["RUNNER_TEMP"])).resolve()
os.chmod(ROOT,0o700)
CEF_VERSION="156.0.35+gee5e2fa+chromium-156.0.8078.149"
FILENAME=f"cef_binary_{CEF_VERSION}_windows64_minimal.tar.xz"
PINNED_SHA1='637c2ca5b4d0ba851a19dd906517ad4373f8eae6'
PINNED_SIZE=142917796
BASE="https://cef-builds.spotifycdn.com"
with urllib.request.urlopen(BASE+"/index.json",timeout=25) as r:
    data=json.load(r)
target=next(f for v in data["windows64"]["versions"] if v["cef_version"]==CEF_VERSION for f in v["files"] if f["name"]==FILENAME and f["type"]=="minimal")
if target["size"]!=PINNED_SIZE or target["sha1"]!=PINNED_SHA1:
    raise SystemExit("Unexpected upstream CEF package metadata")
archive=ROOT/FILENAME
with urllib.request.urlopen(BASE+"/"+urllib.parse.quote(FILENAME),timeout=45) as response, archive.open("wb") as out:
    shutil.copyfileobj(response,out,length=1024*1024)
if archive.stat().st_size!=target["size"]:
    raise SystemExit("Official package size mismatch")
with archive.open("rb") as f:
    if hashlib.file_digest(f,"sha1").hexdigest()!=target["sha1"]:
        raise SystemExit("Official CEF archive checksum mismatch")
with archive.open("rb") as f:
    if hashlib.file_digest(f,"sha256").hexdigest()!="4220c0606d745d0b1e2f0e268dedb98843137e22466efde4e190094d9ea89699":
        raise SystemExit("Official pinned CEF SDK SHA-256 mismatch")
print("Verified pinned CEF SDK "+CEF_VERSION,flush=True)
with tarfile.open(archive,"r:xz") as f: f.extractall(ROOT, filter="data")
header=next(ROOT.rglob("include/cef_app.h"),None)
if header is None: raise SystemExit("Missing CEF SDK header")
sdk=header.parent.parent
source=pathlib.Path(__file__).resolve().parent
build=ROOT/"build"
subprocess.run(["cmake","-S",str(source),"-B",str(build),"-G","Visual Studio 17 2022","-A","x64","-DCEF_ROOT="+sdk.as_posix(),"-DUSE_SANDBOX=ON"],check=True)
subprocess.run(["cmake","--build",str(build),"--config","Release","--target","minternet_muse_workspace","--parallel","4"],check=True,timeout=600)
component=ROOT/"engine-156.0.35";component.mkdir()
# No SDK debug files, static import libraries, test helpers, or vendor package.
for f in (sdk/"Release").iterdir():
    if f.is_file() and f.suffix.lower() in {".dll",".bin",".dat",".pak",".json"}:shutil.copy2(f,component/f.name)
shutil.copy2(sdk/"Release"/"bootstrap.exe",component/"minternet_muse_workspace.exe")
shutil.copytree(sdk/"Resources",component,dirs_exist_ok=True)
if not (sdk/"LICENSE.txt").is_file():raise RuntimeError("CEF BSD license missing; distribution blocked")
for license_file in sdk.iterdir():
    if license_file.is_file() and any(license_file.name.upper().startswith(prefix) for prefix in ("LICENSE","NOTICE","THIRD_PARTY","README")):shutil.copy2(license_file,component/license_file.name)
shutil.copy2(source/"NOTICE.txt",component/"MINTERNET-WORKSPACE-NOTICE.txt")
def sha256(f):
    with open(f,"rb") as h:return hashlib.file_digest(h,"sha256").hexdigest()
items=[(f.relative_to(component).as_posix(),sha256(f)) for f in sorted(component.rglob("*")) if f.is_file()]
assert len(items)>10 and any(n=="libcef.dll" for n,_ in items) and any(n=="minternet_muse_workspace.dll" for n,_ in items)
for n,_ in items:
    if not re.fullmatch(r"[a-zA-Z0-9._/-]+",n):raise RuntimeError("Invalid inventory name")
(build/"inventory.h").write_text("#pragma once\nstruct File {const wchar_t* path;const char* sha;};\nstatic constexpr File files[]={\n"+''.join(' {L"'+n+'","'+h+'"},\n' for n,h in items)+"};\n")
subprocess.run(["cmake","--build",str(build),"--config","Release","--target","muse_workspace_launcher","--parallel","4"],check=True,timeout=120)
launcher=build/"Release"/"muse_workspace_launcher.exe"
assert launcher.is_file() and 100000<=launcher.stat().st_size<=32*1024*1024
out=ROOT/"candidate";out.mkdir()
manifest={"manifest_version":3,"name":"Muse Workspace Launcher (separate Chromium tabs)","version":"0.1.0","description":"Optional Minternet launcher; install official Muse inside the separate workspace. Does not access current Minternet tabs.","permissions":[],"minternet":{"nativeCompanion":{"file":"native/muse_workspace_launcher.exe","sha256":sha256(launcher),"workspace":True,"webScope":"https://chromewebstore.google.com/detail/muse-from-meta/","presenceEvent":"minternet-muse-workspace-presence","linkEvent":"minternet-muse-workspace-link"}}}
import zipfile
mext=out/"MuseWorkspace-candidate.mext"
with zipfile.ZipFile(mext,"w",compression=zipfile.ZIP_DEFLATED) as z:
    z.writestr("manifest.json",json.dumps(manifest))
    z.write(launcher,"native/muse_workspace_launcher.exe")
componentzip=out/"MuseWorkspace-engine-156.0.35-candidate.zip"
with zipfile.ZipFile(componentzip,"w",compression=zipfile.ZIP_DEFLATED,compresslevel=3) as z:
    for n,_ in items:z.write(component/n,"engine-156.0.35/"+n)
(out/"candidate-checksums.json").write_text(json.dumps({"upstreamSdkSha256":sha256(archive),"componentSha256":sha256(componentzip),"mextSha256":sha256(mext),"componentFiles":len(items),"componentBytes":sum((component/n).stat().st_size for n,_ in items),"componentZipBytes":componentzip.stat().st_size,"mextBytes":mext.stat().st_size,"productionSigned":False},indent=2))
(out/"Install-MuseWorkspace.ps1").write_text((source/"install-component.ps1.in").read_text(encoding="utf-8").replace("__MINTERNET_COMPONENT_SHA256__",sha256(componentzip)),encoding="utf-8")
(out/"SHA256SUMS.txt").write_text("".join(sha256(out/name)+"  "+name+"\n" for name in (mext.name,componentzip.name,"candidate-checksums.json","Install-MuseWorkspace.ps1")),encoding="ascii")
print((out/"candidate-checksums.json").read_text(),flush=True)
# Exercise exactly the packaged launcher, never the user's installed browser.
extract=ROOT/"mext";extract.mkdir()
with zipfile.ZipFile(mext) as z:z.extractall(extract)
lp=extract/"native/muse_workspace_launcher.exe"
assert sha256(lp)==manifest["minternet"]["nativeCompanion"]["sha256"]
import ctypes, ctypes.wintypes as wt, winreg
user32=ctypes.WinDLL("user32",use_last_error=True)
kernel32=ctypes.WinDLL("kernel32",use_last_error=True)
user32.EnumWindows.argtypes=[ctypes.WINFUNCTYPE(wt.BOOL,wt.HWND,wt.LPARAM),wt.LPARAM]
user32.GetWindowThreadProcessId.argtypes=[wt.HWND,ctypes.POINTER(wt.DWORD)]
user32.IsWindowVisible.argtypes=[wt.HWND]
kernel32.OpenProcess.argtypes=[wt.DWORD,wt.BOOL,wt.DWORD];kernel32.OpenProcess.restype=wt.HANDLE
kernel32.QueryFullProcessImageNameW.argtypes=[wt.HANDLE,wt.DWORD,wt.LPWSTR,ctypes.POINTER(wt.DWORD)]
kernel32.CloseHandle.argtypes=[wt.HANDLE]
def workspace_windows():
    results=[]
    @ctypes.WINFUNCTYPE(wt.BOOL,wt.HWND,wt.LPARAM)
    def cb(w,_):
        if not user32.IsWindowVisible(w):return True
        pid=wt.DWORD();user32.GetWindowThreadProcessId(w,ctypes.byref(pid))
        h=kernel32.OpenProcess(0x1000,False,pid.value)
        if h:
            try:
                s=ctypes.create_unicode_buffer(4096);n=wt.DWORD(len(s))
                if kernel32.QueryFullProcessImageNameW(h,0,s,ctypes.byref(n)) and s.value.lower().endswith("\\minternet_muse_workspace.exe"):results.append((w,pid.value,s.value))
            finally:kernel32.CloseHandle(h)
        return True
    user32.EnumWindows(cb,0);return results
def until(cb,seconds=30):
    stop=time.monotonic()+seconds
    while time.monotonic()<stop:
        r=cb()
        if r:return r
        time.sleep(.3)
    raise RuntimeError("Timed out waiting for workspace lifecycle")
base=pathlib.Path(os.environ["LOCALAPPDATA"])/"Minternet-Muse-Workspace"
if base.exists():raise RuntimeError("Refuse to alter an existing workspace directory")
policy=r"SOFTWARE\Policies\Somniel\MinternetMuseWorkspace"
try:
    with winreg.OpenKey(winreg.HKEY_CURRENT_USER,policy):raise RuntimeError("Refuse to alter existing policy")
except FileNotFoundError:pass
base.mkdir()
p=subprocess.Popen([str(lp),"--extension-host-v1"],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
def call(op):
    p.stdin.write(json.dumps({"op":op},separators=(",",":"))+"\n");p.stdin.flush()
    line=p.stdout.readline()
    if not line:raise RuntimeError("Launcher exited before response")
    return json.loads(line)
try:
    assert call("start")["state"]["enabled"] is False
    assert call("connect")["ok"] is False
    assert not workspace_windows()
    with zipfile.ZipFile(componentzip) as z:z.extractall(base)
    runtime=base/"engine-156.0.35"
    subprocess.run(["icacls",str(runtime),"/grant","*S-1-15-2-2:(OI)(CI)(RX)"],check=True)
    unexpected=runtime/"unexpected.dll";unexpected.write_bytes(b"synthetic extra file")
    assert call("connect")["ok"] is False
    unexpected.unlink()
    target=runtime/"minternet_muse_workspace.dll";backup=target.read_bytes()
    target.write_bytes(backup+b"synthetic mutation")
    assert call("connect")["ok"] is False
    target.write_bytes(backup)
    assert not workspace_windows()
    assert call("status")["state"]["enabled"] is False
    assert call("connect")["state"]["enabled"] is True
    wins=until(workspace_windows,45);print("Verified packaged native workspace root",[(w,pid) for w,pid,_ in wins],flush=True)
    assert all(pathlib.Path(image).parent==runtime for _,_,image in wins)
    assert call("connect")["state"]["enabled"] is True
    assert call("status")["state"]["signedIn"] is False
    with winreg.OpenKey(winreg.HKEY_CURRENT_USER,policy+r"\NativeMessagingBlocklist") as k:assert winreg.QueryValueEx(k,"1")[0]=="*"
    with winreg.OpenKey(winreg.HKEY_CURRENT_USER,policy+r"\ExtensionInstallAllowlist") as k:assert winreg.QueryValueEx(k,"1")[0]=="jnakhhjmpmoohbjgfccbccfoifnmbdjd"
    assert (base/"profile").is_dir()
    assert call("pause")["state"]["enabled"] is False
    until(lambda:not workspace_windows(),10)
    # A stale allowlist entry would override the blocklist. Never launch while
    # unexpected values exist; never touch any different browser policy.
    stale=policy+r"\NativeMessagingAllowlist"
    with winreg.CreateKeyEx(winreg.HKEY_CURRENT_USER,stale,0,winreg.KEY_SET_VALUE) as k:
        winreg.SetValueEx(k,"1",0,winreg.REG_SZ,"com.synthetic.stale")
    assert call("connect")["ok"] is False and not workspace_windows()
    winreg.DeleteKey(winreg.HKEY_CURRENT_USER,stale)
    assert call("connect")["state"]["enabled"] is True
    until(workspace_windows,45)
    assert call("disconnect")["state"]["enabled"] is False
    until(lambda:not workspace_windows(),10)
    assert call("connect")["state"]["enabled"] is True
    until(workspace_windows,45)
    p.stdin.close();p.wait(timeout=15)
    until(lambda:not workspace_windows(),10)
    print("PASS: exact packaged launcher denied missing, extra and tampered engine; explicit connect only; real separate app-owned root; fixed dedicated profile; scoped policy configured and stale allowlist rejected; pause/disconnect/EOF stop process tree.",flush=True)
finally:
    if p.poll() is None:
        p.stdin.close()
        try:p.wait(timeout=10)
        except subprocess.TimeoutExpired:p.kill();p.wait()
# Runner is destroyed; no package release or main deployment.
with open(os.environ["GITHUB_ENV"],"a") as f:f.write("MUSE_CANDIDATE_DIR="+str(out)+"\n")
