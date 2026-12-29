"""Disposable actual Minternet Extensions manager qualification.
No CDP command injection, personal profile, credentials, or deployment.
"""
import os,pathlib,tempfile,hashlib,json,zipfile,subprocess,time,sys
import ctypes,ctypes.wintypes as wt
from pywinauto import Desktop
from pywinauto.keyboard import send_keys
if os.environ.get("RUNNER_ENVIRONMENT")!="github-hosted" or os.environ.get("MINTERNET_MUSE_BUILD")!="1":raise SystemExit("disposable hosted CI only")
artifact=pathlib.Path(os.environ["RUNNER_TEMP"])/"muse-candidate"
root=pathlib.Path(tempfile.mkdtemp(prefix="minternet-muse-native-",dir=os.environ["RUNNER_TEMP"]))
mext=artifact/"MuseWorkspace-candidate.mext";component=artifact/"MuseWorkspace-engine-156.0.35-candidate.zip"
def sha(file):
    with open(file,"rb") as f:return hashlib.file_digest(f,"sha256").hexdigest()
sums=json.loads((artifact/"candidate-checksums.json").read_text())
assert sha(mext)==sums["mextSha256"] and sha(component)==sums["componentSha256"]
base=pathlib.Path(os.environ["LOCALAPPDATA"])/"Minternet-Muse-Workspace"
if base.exists():raise RuntimeError("Refuse existing workspace")
base.mkdir()
with zipfile.ZipFile(component) as z:z.extractall(base)
runtime=base/"engine-156.0.35"
assert (runtime/"LICENSE.txt").is_file() and (runtime/"MINTERNET-WORKSPACE-NOTICE.txt").is_file()
subprocess.run(["icacls",str(runtime),"/grant","*S-1-15-2-2:(OI)(CI)(RX)"],check=True)
exe=pathlib.Path(sys.argv[1]).resolve()
assert exe.name=="minternet_native.exe" and exe.is_file()
# GitHub-hosted runner is clean; do not access or alter an existing user profile.
env=os.environ.copy()
p=subprocess.Popen([str(exe)],env=env)
desktop=Desktop(backend="uia")
u=ctypes.WinDLL("user32",use_last_error=True);k=ctypes.WinDLL("kernel32",use_last_error=True)
callback=ctypes.WINFUNCTYPE(wt.BOOL,wt.HWND,wt.LPARAM)
u.EnumWindows.argtypes=[callback,wt.LPARAM];u.GetWindowThreadProcessId.argtypes=[wt.HWND,ctypes.POINTER(wt.DWORD)];u.IsWindowVisible.argtypes=[wt.HWND]
k.OpenProcess.argtypes=[wt.DWORD,wt.BOOL,wt.DWORD];k.OpenProcess.restype=wt.HANDLE
k.QueryFullProcessImageNameW.argtypes=[wt.HANDLE,wt.DWORD,wt.LPWSTR,ctypes.POINTER(wt.DWORD)];k.CloseHandle.argtypes=[wt.HANDLE]
def windows(name,pid=None):
    result=[]
    @callback
    def cb(w,_):
        if not u.IsWindowVisible(w):return True
        n=wt.DWORD();u.GetWindowThreadProcessId(w,ctypes.byref(n))
        if pid is not None and n.value!=pid:return True
        h=k.OpenProcess(0x1000,False,n.value)
        if h:
            try:
                path=ctypes.create_unicode_buffer(4096);size=wt.DWORD(len(path))
                if k.QueryFullProcessImageNameW(h,0,path,ctypes.byref(size)) and path.value.lower().endswith("\\"+name.lower()):result.append(w)
            finally:k.CloseHandle(h)
        return True
    u.EnumWindows(cb,0);return result
def minternet_windows():return windows("minternet_native.exe",p.pid)
def workspace_windows():return windows("minternet_muse_workspace.exe")
def until(fn,msg,sec=35):
    end=time.monotonic()+sec
    while time.monotonic()<end:
        try:
            value=fn()
            if value:return value
        except Exception:pass
        time.sleep(.3)
    raise RuntimeError(msg)
def elements(ws):
    result=[]
    for h in ws:
        try:result+=desktop.window(handle=h).descendants()
        except Exception:pass
    return result
def labels(ws):
    result=[]
    for e in elements(ws):
        try:
            if e.is_visible() and e.element_info.name:result.append((e.element_info.name[:180],e.element_info.control_type))
        except Exception:pass
    return result
def pick(ws,match,enabled=True):
    for e in elements(ws):
        try:
            if e.is_visible() and (not enabled or e.is_enabled()) and match(e.element_info.name.strip().lower(),e.element_info.control_type):return e
        except Exception:pass
def button(ws,names):return pick(ws,lambda n,t:n in names and t in ("Button","MenuItem","CheckBox","ListItem"))
def foreground(ws):
    w=desktop.window(handle=ws[0]);w.set_focus();return w
def manager():
    foreground(minternet_windows())
    if not pick(minternet_windows(),lambda n,t:n=="import" and t=="Button",enabled=False):
        until(lambda:button(minternet_windows(),{"extensions"}),"Extensions manager control missing").click_input()
    until(lambda:pick(minternet_windows(),lambda n,t:n=="import" and t=="Button"),"Extensions manager panel missing")
def click_manager(match,msg):
    manager()
    btn=until(lambda:pick(minternet_windows(),match),msg)
    btn.click_input()
def wait_off():return until(lambda:not workspace_windows(),"Workspace process failed to stop",20)
def verify_mext_path():
    # Restrict the inspection to the expected new extension record, never
    # read browser preferences, history, cookie databases or other profiles.
    roots=[pathlib.Path(os.environ["APPDATA"]),pathlib.Path(os.environ["LOCALAPPDATA"])]
    for basepath in roots:
        for app in basepath.iterdir():
            if not app.is_dir() or "minternet" not in app.name.lower():continue
            for manifest in app.glob("extensions/workspace-installed/minternet-*/manifest.json"):
                data=json.loads(manifest.read_text(encoding="utf-8"))
                if data.get("name")=="Muse Workspace Launcher (separate Chromium tabs)":
                    assert data["permissions"]==[] and data["minternet"]["nativeCompanion"]["workspace"] is True
                    assert not (app/"extensions"/"installed"/manifest.parent.name).exists()
                    assert sha(manifest.parent/"native/muse_workspace_launcher.exe")==data["minternet"]["nativeCompanion"]["sha256"]
                    return manifest.parent

# Synthetic site reload counters and Minternet geometry/profile checks.
from http.server import ThreadingHTTPServer,BaseHTTPRequestHandler
import threading
loads={"regular":0,"private":0}
class Fixture(BaseHTTPRequestHandler):
    def log_message(self,*args):pass
    def do_GET(self):
        key=self.path.strip("/")
        if key not in loads:self.send_error(404);return
        loads[key]+=1;title="Muse isolation "+key
        self.send_response(200);self.send_header("Content-Type","text/html");self.end_headers()
        self.wfile.write(("<!doctype html><title>"+title+"</title><h1>"+title+"</h1>").encode())
server=ThreadingHTTPServer(("127.0.0.1",0),Fixture);threading.Thread(target=server.serve_forever,daemon=True).start()
def navigate_fixture(key):
    foreground(minternet_windows())
    send_keys("^l");send_keys(f"http://127.0.0.1:{server.server_port}/{key}"+ "{ENTER}",with_spaces=True)
    until(lambda:loads[key]>=1,"Synthetic "+key+" page did not load")
def profile_snapshot():
    # Enumerate only the disposable runner's app-specific profile directories;
    # do not read any cookies, history, profile files, or unrelated apps.
    roots=[pathlib.Path(os.environ["APPDATA"]),pathlib.Path(os.environ["LOCALAPPDATA"])]
    return {str(d) for rootdir in roots for app in rootdir.iterdir()
        if app.is_dir() and "minternet" in app.name.lower()
        for d in app.iterdir() if d.is_dir() and
        ("extension-sites" in d.name.lower() or "private" in d.name.lower() or "tor" in d.name.lower())}
def tab_snapshot():
    return [(n,t) for n,t in labels(minternet_windows()) if t=="TabItem"]
def assert_preserved(before_counts,before_profiles,before_rect):
    current=tab_snapshot()
    assert len(current)==len(pre_tabs), "Workspace operation altered Minternet tab count"
    # The Tor tab may change its connection-status label; the original tab
    # remains present and its private/Tor routing never moves to workspace.
    assert any("muse isolation regular" in n.lower() for n,t in current) and any("muse isolation private" in n.lower() for n,t in current), "Existing synthetic tab titles lost"
    after=profile_snapshot()
    assert not any("extension-sites" in v.lower() and v not in before_profiles for v in after), "Workspace import created a WebView2 extension-sites profile"
    assert loads==before_counts, "Workspace operation reloaded an existing normal/private tab"
    r=desktop.window(handle=minternet_windows()[0]).rectangle()
    assert (r.width(),r.height())==before_rect, "Workspace operation changed existing browser geometry"

try:
    until(minternet_windows,"Minternet native window missing",60)
    navigate_fixture("regular")
    foreground(minternet_windows());until(lambda:button(minternet_windows(),{"new private tab"}),"Native private tab control missing").click_input()
    navigate_fixture("private")
    foreground(minternet_windows());until(lambda:button(minternet_windows(),{"new tor tab"}),"Native Tor tab control missing").click_input()
    # No remote Tor destination or personal data; simply preserve the already-open isolated tab.
    time.sleep(1)
    pre_tabs=until(lambda:tab_snapshot() if len(tab_snapshot())>=3 else None,"Expected regular/private/Tor tab items not visible")
    print("Original synthetic tabs:",pre_tabs,flush=True)
    pre_counts=loads.copy();pre_profiles=profile_snapshot()
    rect=desktop.window(handle=minternet_windows()[0]).rectangle();pre_rect=(rect.width(),rect.height())
    assert not any("extension-sites" in v.lower() for v in pre_profiles), "Fresh ordinary profile already altered"
    manager()
    # Select Minternet's first import button (source cards are arranged left-to-right).
    imports=[]
    for e in elements(minternet_windows()):
        try:
            if e.element_info.name.strip().lower()=="import" and e.element_info.control_type=="Button" and e.is_visible() and e.is_enabled():imports.append(e)
        except Exception:pass
    if len(imports)<1:raise RuntimeError("No actual Minternet import controls")
    imports.sort(key=lambda e:(e.rectangle().top//40,e.rectangle().left))
    imports[0].click_input()
    # Native picker selected through real UI, not an internal path injection.
    picker=until(lambda:next((w for w in desktop.windows() if "import browser extension" in w.element_info.name.lower()),None),"Native extension picker absent",30)
    picker.set_focus()
    edit=until(lambda:next((e for e in picker.descendants() if e.element_info.control_type=="Edit" and "file name" in e.element_info.name.lower()),None),"File name field absent")
    edit.click_input();send_keys("^a");send_keys(str(mext),with_spaces=True);send_keys("{ENTER}")
    installed=until(verify_mext_path,"Exact .mext not installed through actual native chooser",40)
    assert_preserved(pre_counts,pre_profiles,pre_rect)
    print("PASS: actual Minternet Extensions picker imported .mext into workspace-only directory, exact launcher digest and permissions; existing regular/private pages not reloaded, Tor tab and chrome geometry preserved, no extension-sites migration",flush=True)
    manager()
    notice=until(lambda:pick(minternet_windows(),lambda n,t:"separate chromium workspace" in n and "windows account permissions" in n,enabled=False),"Separate workspace control/consent label not visible")
    print("PASS: actual Minternet manager visible explicit trusted authorization and separate-workspace disclosure",flush=True)
    assert not workspace_windows()
    connect=lambda n,t:("allow and open separate chromium workspace" in n or "open separate workspace" in n) and t=="Button"
    click_manager(connect,"Explicit Connect control unavailable")
    until(workspace_windows,"Actual Minternet Connect did not start qualified engine",45)
    print("PASS: actual Minternet Connect launched exact supervised app-owned workspace",flush=True)
    # Real official extension install and vendor landing entirely in workspace.
    def wsbutton(names):return button(workspace_windows(),names)
    confirmation=None
    for _ in range(3):
        foreground(workspace_windows())
        b=until(lambda:wsbutton({"add to chrome","add to chromium","install"}),"Official store install unavailable",60)
        b.click_input()
        try:confirmation=until(lambda:wsbutton({"add extension","add"}),"Consent dialog unavailable",12);break
        except RuntimeError:pass
    if not confirmation:raise RuntimeError("Official extension consent dialog unavailable")
    confirmation.click_input()
    eid="jnakhhjmpmoohbjgfccbccfoifnmbdjd"
    def installed_vendor():
        for d in (base/"profile").rglob(eid):
            if d.is_dir() and d.parent.name.lower()=="extensions":
                for mf in d.rglob("manifest.json"):
                    m=json.loads(mf.read_text(encoding="utf-8"))
                    if m.get("side_panel",{}).get("default_path")=="panel/index.html":return m["version"]
    version=until(installed_vendor,"Official vendor extension not installed",60)
    foreground(workspace_windows());send_keys("^l");send_keys("about:blank{ENTER}",with_spaces=True);time.sleep(1)
    until(lambda:wsbutton({"extensions","extensions menu"}),"Workspace native extension toolbar unavailable").click_input()
    until(lambda:pick(workspace_windows(),lambda n,t:"muse from meta" in n and t in ("Button","MenuItem","ListItem")),"Actual vendor toolbar action unavailable").click_input()
    landing=until(lambda:pick(workspace_windows(),lambda n,t:n=="sign in to muse to chat here, beside any page." or n=="sign in",enabled=False),"Vendor first-run content unavailable",45)
    print("PASS: genuine official Muse "+version+" install and actual first-run authorization text from Minternet-launched workspace",flush=True)
    # Pause/disconnect/disable/remove via actual trusted chrome.
    click_manager(lambda n,t:n=="disconnect" and t=="Button","Disconnect unavailable")
    wait_off();assert_preserved(pre_counts,pre_profiles,pre_rect);print("PASS: actual Disconnect stops the workspace process",flush=True)
    click_manager(connect,"Reconnect unavailable");until(workspace_windows,"Reconnect failed",45)
    click_manager(lambda n,t:n.startswith("disable muse workspace launcher") and t=="Button","Disable unavailable")
    wait_off();assert_preserved(pre_counts,pre_profiles,pre_rect);print("PASS: actual Disable stops the workspace process",flush=True)
    click_manager(lambda n,t:n.startswith("enable muse workspace launcher") and t=="Button","Enable unavailable")
    click_manager(connect,"Connect after enable unavailable");until(workspace_windows,"Reconnect after enable failed",45)
    click_manager(lambda n,t:n.startswith("remove muse workspace launcher") and t=="Button","Remove unavailable")
    # Existing manager may ask native confirmation; only this test extension.
    time.sleep(.3)
    for win in desktop.windows():
        if win.element_info.process_id!=p.pid:continue
        try:
            for e in win.descendants():
                if e.element_info.name.strip().lower() in {"remove","yes","ok"} and e.element_info.control_type=="Button" and e.is_enabled():
                    e.click_input();break
        except Exception:pass
    wait_off()
    if installed.exists():raise RuntimeError("Native extension record not removed")
    assert_preserved(pre_counts,pre_profiles,pre_rect)
    print("PASS: actual Remove stops process and removes the launcher, separate CEF profile retained for user choice",flush=True)
except Exception:
    print("Filtered Minternet manager labels",[(n,t) for n,t in labels(minternet_windows()) if any(k in n.lower() for k in ("extension","muse","workspace","import","connect","disable","remove"))][:30],flush=True)
    print("Filtered workspace labels",[(n,t) for n,t in labels(workspace_windows()) if any(k in n.lower() for k in ("extension","muse","side panel","sign in","add"))][:20],flush=True)
    raise
finally:
    server.shutdown()
    if p.poll() is None:
        p.terminate()
        try:p.wait(timeout=10)
        except subprocess.TimeoutExpired:p.kill();p.wait()
    # Hosted disposable environment destroyed by runner; no personal data accessed.
