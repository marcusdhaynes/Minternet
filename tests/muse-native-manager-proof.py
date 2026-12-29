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
source_exe=pathlib.Path(sys.argv[1]).resolve()
assert source_exe.name=="minternet_native.exe" and source_exe.is_file()
# Same known clean native-download qualification pattern: a unique exact
# executable copy, new runner, scoped test-only WebView2 debugging policy.
import shutil,uuid,winreg,socket,urllib.request,urllib.parse,websocket
for parent in (os.environ["APPDATA"],os.environ["LOCALAPPDATA"]):
    if (pathlib.Path(parent)/"app.minternet.browser").exists():raise RuntimeError("Existing Minternet profile")
exe=root/("Minternet-Muse-Fixture-"+uuid.uuid4().hex+".exe")
shutil.copy2(source_exe,exe);assert sha(exe)==sha(source_exe)
print("Verified exact native Minternet executable SHA256 "+sha(exe),flush=True)
with socket.socket() as sock:
    sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
flags="--remote-debugging-port=0 --remote-debugging-address=127.0.0.1 --force-renderer-accessibility"
policy=r"SOFTWARE\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments"
with winreg.CreateKeyEx(winreg.HKEY_LOCAL_MACHINE,policy,0,winreg.KEY_SET_VALUE|winreg.KEY_QUERY_VALUE|winreg.KEY_WOW64_64KEY) as h:
    try:winreg.QueryValueEx(h,exe.name);raise RuntimeError("Existing executable-specific debug policy")
    except FileNotFoundError:pass
    winreg.SetValueEx(h,exe.name,0,winreg.REG_SZ,flags)
env=os.environ.copy();env["WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS"]=flags
assert "WEBVIEW2_USER_DATA_FOLDER" not in env
p=subprocess.Popen([str(exe)],env=env)
desktop=Desktop(backend="uia")
u=ctypes.WinDLL("user32",use_last_error=True);k=ctypes.WinDLL("kernel32",use_last_error=True)
callback=ctypes.WINFUNCTYPE(wt.BOOL,wt.HWND,wt.LPARAM)
u.ClientToScreen.argtypes=[wt.HWND,ctypes.POINTER(wt.POINT)];u.ClientToScreen.restype=wt.BOOL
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
def minternet_windows():return windows(exe.name,p.pid)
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
# Read-only DOM diagnostics on the isolated local trusted chrome only.
conn=None;seq=0
def discover_chrome():
    # Existing project dynamic endpoint convention: read ONLY DevToolsActivePort
    # files in the disposable app-specific profile roots. No cookies/history.
    roots=[pathlib.Path(os.environ["LOCALAPPDATA"])/"app.minternet.browser",pathlib.Path(os.environ["APPDATA"])/"app.minternet.browser",root]
    for profile in roots:
        if not profile.is_dir():continue
        for marker in profile.rglob("DevToolsActivePort"):
            try:
                port=int(marker.read_text().splitlines()[0])
                if not 1<=port<=65535:continue
                with urllib.request.urlopen(f"http://127.0.0.1:{port}/json/list",timeout=1) as r:listings=json.load(r)
                target=next((t for t in listings if t.get("url","").startswith(("http://tauri.localhost/","https://tauri.localhost/","tauri://localhost/"))),None)
                if target:
                    url=target["webSocketDebuggerUrl"]
                    parsed=urllib.parse.urlparse(url)
                    if parsed.hostname not in {"127.0.0.1","localhost"} or parsed.port!=port:continue
                    return websocket.create_connection(url,timeout=6,suppress_origin=True)
            except Exception:pass
    raise RuntimeError("Scoped dynamic chrome target not yet available")
def eval_chrome(expression,await_promise=False):
    global conn,seq
    try:
        if conn is None:conn=discover_chrome()
        conn.settimeout(35 if await_promise else 6)
        seq+=1;cid=seq
        conn.send(json.dumps({"id":cid,"method":"Runtime.evaluate","params":{"expression":expression,"returnByValue":True,"awaitPromise":await_promise}}))
        while True:
            response=json.loads(conn.recv())
            if response.get("id")==cid:
                if "error" in response or response.get("result",{}).get("exceptionDetails"):raise RuntimeError("Read-only chrome DOM diagnostic failed")
                return response["result"]["result"].get("value")
    except Exception:
        if conn:
            try:conn.close()
            except Exception:pass
        conn=None;raise
def rect(selector):
    return eval_chrome("(()=>{const e=document.querySelector("+json.dumps(selector)+");if(!e||e.disabled||e.hidden||!e.getClientRects().length)return null;const r=e.getBoundingClientRect();if(r.width<1||r.height<1)return null;return {x:r.x+r.width/2,y:r.y+r.height/2,dpr:devicePixelRatio}})()")
def click(selector,reason):
    from pywinauto import mouse
    root_hwnd=minternet_windows()[0];foreground(minternet_windows())
    r=until(lambda:rect(selector),reason)
    point=wt.POINT(0,0)
    if not u.ClientToScreen(root_hwnd,ctypes.byref(point)):raise RuntimeError("Native chrome client origin unavailable")
    x=point.x+round(r["x"]*r["dpr"]);y=point.y+round(r["y"]*r["dpr"])
    mouse.click(coords=(x,y));time.sleep(.2)
def manager():
    foreground(minternet_windows())
    if not eval_chrome("!document.getElementById('extensionsPanel').hidden"):
        click("#extensionsButton","Extensions manager button absent")
    until(lambda:rect('[data-extension-import="minternet"]'),"Extensions manager did not open")
def click_manager(selector,msg):
    manager();click(selector,msg)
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
    click("#address","Native address field unavailable")
    send_keys("^a");send_keys(f"http://127.0.0.1:{server.server_port}/{key}"+ "{ENTER}",with_spaces=True)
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
    return eval_chrome("Array.from(document.querySelectorAll(\".tab[role=tab]\")).map(e=>({title:e.querySelector(\".tab-text\")?.textContent||\"\",private:e.classList.contains(\"private-tab\"),tor:e.classList.contains(\"tor-tab\")}))")
def assert_preserved(before_counts,before_profiles,before_rect):
    current=tab_snapshot()
    assert len(current)==len(pre_tabs), "Workspace operation altered Minternet tab count"
    # The Tor tab may change its connection-status label; the original tab
    # remains present and its private/Tor routing never moves to workspace.
    assert any("muse isolation regular" in t["title"].lower() and not t["private"] and not t["tor"] for t in current) and any(t["private"] and not t["tor"] for t in current) and any(t["tor"] for t in current), "Existing synthetic regular/private/Tor tab identity lost"
    after=profile_snapshot()
    assert not any("extension-sites" in v.lower() and v not in before_profiles for v in after), "Workspace import created a WebView2 extension-sites profile"
    assert loads==before_counts, "Workspace operation reloaded an existing normal/private tab"
    r=desktop.window(handle=minternet_windows()[0]).rectangle()
    assert (r.width(),r.height())==before_rect, "Workspace operation changed existing browser geometry"

try:
    until(minternet_windows,"Minternet native window missing",60)
    until(lambda:eval_chrome("!!window.minternet?.command && !!document.querySelector(\"#extensionsButton\")"),"Actual WebView2 chrome did not initialize",60)
    print("Actual trusted chrome WebView2 initialized",flush=True)
    navigate_fixture("regular")
    click("#newPrivate","Native private tab control missing")
    until(lambda:eval_chrome("!!document.querySelector('.tab.selected.private-tab')"),"Private tab did not become active",45)
    click("#tor","Native Tor tab control missing")
    until(lambda:eval_chrome("!!document.querySelector('.tab.selected.tor-tab')"),"Tor tab did not become active",45)
    pre_tabs=until(lambda:tab_snapshot() if len(tab_snapshot())>=3 else None,"Expected existing synthetic/mode tabs")
    print("Actual existing regular page and private/Tor tab flags",pre_tabs,flush=True)
    pre_counts=loads.copy();pre_profiles=profile_snapshot()
    rect=desktop.window(handle=minternet_windows()[0]).rectangle();pre_rect=(rect.width(),rect.height())
    assert not any("extension-sites" in v.lower() for v in pre_profiles), "Fresh ordinary profile already altered"
    def command(name,value=None):
        return eval_chrome("window.minternet.command("+json.dumps(name)+","+json.dumps(value)+")",True)
    # Existing fixture convention (tests/webview2-marmalade-watch.mjs):
    # seed only the exact verified package into the disposable app-specific
    # extension directory. Import path is covered by actual Rust tests,
    # manual picker UI remains explicitly unverified.
    import struct
    assert sha(mext)=="8d147a6bb4b060a48aafc948a8934ead2ef9930237049fd049e84cb6fcd29777"
    assert sha(component)=="6afde0b45b26bf52cc0f03665eb55887aebfbe44edec1caa3a2bd12841e81496"
    with zipfile.ZipFile(mext) as z:
        files={n:z.read(n) for n in z.namelist()}
    assert sorted(files)==["manifest.json","native/muse_workspace_launcher.exe"]
    manifest=json.loads(files["manifest.json"])
    assert manifest["permissions"]==[] and manifest["minternet"]["nativeCompanion"]["workspace"] is True
    assert hashlib.sha256(files["native/muse_workspace_launcher.exe"]).hexdigest()==manifest["minternet"]["nativeCompanion"]["sha256"]
    digest=hashlib.sha256()
    for name,data in sorted(files.items()):
        key=name.encode();digest.update(struct.pack("<Q",len(key)));digest.update(key);digest.update(struct.pack("<Q",len(data)));digest.update(data)
    package_id=digest.hexdigest()[:24]
    app_root=pathlib.Path(os.environ["APPDATA"])/"app.minternet.browser"/"extensions"
    installed=app_root/"workspace-installed"/("minternet-"+package_id)
    assert not installed.exists() and not (app_root/"installed"/installed.name).exists()
    installed.mkdir(parents=True)
    for name,data in files.items():
        dest=installed/pathlib.PurePosixPath(name);dest.parent.mkdir(parents=True,exist_ok=True);dest.write_bytes(data)
    assert verify_mext_path()==installed
    assert_preserved(pre_counts,pre_profiles,pre_rect)
    print("Verified exact package seeded into the dedicated disposable workspace extension store. No actual picker/import action claimed.",flush=True)
    listed=command("extensions-list")
    record=next(e for e in listed["extensions"] if e["name"]=="Muse Workspace Launcher (separate Chromium tabs)")
    assert record["nativeWorkspace"] is True and record["nativeCompanion"] is True and record["permissions"]==[]
    descriptor={"source":record["source"],"id":record["id"]}
    def companion(op,confirmed=None):
        args=dict(descriptor,op=op)
        if confirmed is not None:args["confirmedSha"]=confirmed
        return command("extension-companion-action",args)
    status=companion("status")
    assert status["state"]["approved"] is False and not workspace_windows()
    expected=status["packageSha"]
    assert len(expected)==64
    for bad in (None,"0"*64):
        rejected=False
        try:
            answer=companion("connect",bad)
            rejected=bool(answer.get("message")) or answer.get("ok") is False
        except RuntimeError:rejected=True
        assert rejected and not workspace_windows()
    print("PASS: actual native consent broker rejects missing and mismatched executable SHA approval",flush=True)
    answer=companion("connect",expected)
    assert answer["ok"] is True
    until(workspace_windows,"Actual native broker did not start qualified engine",45)
    print("PASS: actual native consent broker launches the verified workspace in disposable test with explicit correct SHA",flush=True)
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
    # Same exact production native operations through the project's existing
    # disposable trusted-chrome test bridge. No claim of manual UI interaction.
    assert companion("disconnect")["ok"] is True
    wait_off();assert_preserved(pre_counts,pre_profiles,pre_rect)
    print("PASS: actual native Disconnect stops the workspace process",flush=True)
    assert companion("connect",expected)["ok"] is True
    until(workspace_windows,"Reconnect failed",45)
    assert command("extensions-toggle",dict(descriptor,enabled=False))["ok"] is True
    wait_off();assert_preserved(pre_counts,pre_profiles,pre_rect)
    assert command("extensions-toggle",dict(descriptor,enabled=True))["ok"] is True
    assert companion("connect",expected)["ok"] is True
    until(workspace_windows,"Reconnect after enable failed",45)
    assert command("extensions-remove",descriptor)["ok"] is True
    wait_off();assert_preserved(pre_counts,pre_profiles,pre_rect)
    assert not installed.exists()
    print("PASS: actual native Disable and Remove stop workspace and remove launcher; existing regular page, private/Tor tab flags and browser geometry remain unchanged. Manual manager entry and private/Tor network rendering not verified.",flush=True)

except Exception:
    try:print("Trusted chrome tab state and manager status",tab_snapshot(),eval_chrome("document.querySelector(\"#extensionsStatus\")?.textContent"),flush=True)
    except Exception as e:print("Trusted chrome diagnostic unavailable",str(e)[:140],flush=True)
    print("Filtered workspace labels",[(n,t) for n,t in labels(workspace_windows()) if any(k in n.lower() for k in ("extension","muse","side panel","sign in","add"))][:20],flush=True)
    raise
finally:
    server.shutdown()
    if p.poll() is None:
        p.terminate()
        try:p.wait(timeout=10)
        except subprocess.TimeoutExpired:p.kill();p.wait()
    if conn is not None:conn.close()
    with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE,policy,0,winreg.KEY_SET_VALUE|winreg.KEY_WOW64_64KEY) as h:winreg.DeleteValue(h,exe.name)
    # Hosted disposable environment destroyed by runner; no personal data accessed.
