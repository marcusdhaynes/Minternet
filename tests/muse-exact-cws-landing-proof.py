import os,pathlib,tempfile,hashlib,json,zipfile,subprocess,time
if os.environ.get("RUNNER_ENVIRONMENT")!="github-hosted" or os.environ.get("GITHUB_REF")!="refs/heads/muse-exact-cws-landing-proof-20261229":raise SystemExit("disposable test only")
ROOT=pathlib.Path(tempfile.mkdtemp(prefix="muse-cws-exact-",dir=os.environ["RUNNER_TEMP"]))
art=pathlib.Path(os.environ["RUNNER_TEMP"])/"muse-candidate-artifact"
mext=art/"MuseWorkspace-candidate.mext";componentzip=art/"MuseWorkspace-engine-156.0.35-candidate.zip"
def sha256(file):
    with open(file,"rb") as f:return hashlib.file_digest(f,"sha256").hexdigest()
assert sha256(mext)=="f5de6e4b9bc2915c8cea554dc5864fc852eef44a896d5f86cbb15dc1deba4f31"
assert sha256(componentzip)=="9d6818d0365ae8a18f4abae7da6d11a31209dbbd4aeeea5720da7c47186eed00"
print("Verified exact candidate artifact digest from successful lifecycle qualification",flush=True)
# Exercise exactly the packaged launcher, never the user's installed browser.
extract=ROOT/"mext";extract.mkdir()
with zipfile.ZipFile(mext) as z:z.extractall(extract)
lp=extract/"native/muse_workspace_launcher.exe"
manifest=json.loads((extract/"manifest.json").read_text());assert sha256(lp)==manifest["minternet"]["nativeCompanion"]["sha256"]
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
from pywinauto import Desktop
try:
    with zipfile.ZipFile(componentzip) as z:z.extractall(base)
    runtime=base/"engine-156.0.35"
    subprocess.run(["icacls",str(runtime),"/grant","*S-1-15-2-2:(OI)(CI)(RX)"],check=True)
    assert call("start")["state"]["enabled"] is False
    assert call("connect")["state"]["enabled"] is True
    wins=until(workspace_windows,45)
    desktop=Desktop(backend="uia")
    def elems():
        elements=[]
        for hwnd,_,_ in workspace_windows():
            try:
                root=desktop.window(handle=hwnd)
                elements+=root.descendants()
            except Exception:pass
        return elements
    def button(names):
        for e in elems():
            try:
                if e.element_info.name.strip().lower() in names and e.is_visible() and e.is_enabled():return e
            except Exception:pass
        return None
    try:
        b=until(lambda:button({"add to chrome","add to chromium","install"}),60)
    except RuntimeError:
        names=[]
        for e in elems():
            try:
                n=e.element_info.name
                if n and any(x in n.lower() for x in ("chrome","muse","install","extension","supported","not available","add to","error")):names.append(n[:180])
            except Exception:pass
        print("Filtered public CWS page labels:",list(dict.fromkeys(names))[:35],flush=True)
        raise RuntimeError("No enabled official Web Store install control in exact candidate")
    print("Official web store install control found:",b.element_info.name,flush=True)
    # Installation dialog has occasionally appeared only after foreground activation.
    confirm=None
    for attempt in range(3):
        root=desktop.window(handle=workspace_windows()[0][0]);root.set_focus()
        b=button({"add to chrome","add to chromium","install"})
        if b:
            b.click_input()
        try:
            confirm=until(lambda:button({"add extension","add"}),12);break
        except RuntimeError:
            # Modal may be a different native top-level window owned by same process.
            for win in desktop.windows():
                try:
                    if win.element_info.process_id not in [pid for _,pid,_ in workspace_windows()]:continue
                    for e in win.descendants():
                        if e.element_info.name.strip().lower() in {"add extension","add"} and e.is_visible() and e.is_enabled():
                            confirm=e;break
                except Exception:pass
                if confirm:break
            if confirm:break
    if not confirm:
        print("Filtered consent labels",[(e.element_info.name[:120],e.element_info.control_type) for e in elems() if any(v in e.element_info.name.lower() for v in ("add","extension","install","muse"))][:20],flush=True)
        raise RuntimeError("Official native extension consent dialog unavailable after retries")
    confirm.click_input()
    eid="jnakhhjmpmoohbjgfccbccfoifnmbdjd"
    def installed():
        for d in (base/"profile").rglob(eid):
            if d.is_dir() and d.parent.name.lower()=="extensions":
                for mf in d.rglob("manifest.json"):
                    try:
                        m=json.loads(mf.read_text(encoding="utf-8"))
                        if m.get("side_panel",{}).get("default_path")=="panel/index.html":return (d,m["version"])
                    except Exception:pass
    location,version=until(installed,60)
    print("PASS: genuine official Chrome Web Store installed ID "+eid+" version "+version+" in exact separate workspace, with official consent UI, no account sign-in",flush=True)
    # Verify extension is retained across launcher close/restart in same isolated profile.
    assert call("pause")["state"]["enabled"] is False
    until(lambda:not workspace_windows(),10)
    assert call("connect")["state"]["enabled"] is True
    until(workspace_windows,45)
    assert installed()
    print("PASS: installed official extension retained across exact workspace relaunch",flush=True)
    # Use the exact candidate's native accessibility controls, not a remote-debug
    # port, code injection or personal browser. Navigate to a blank page to avoid
    # confusing the public store listing with Muse's own rendered UI.
    from pywinauto.keyboard import send_keys
    root=desktop.window(handle=workspace_windows()[0][0]);root.set_focus()
    send_keys("^l");send_keys("about:blank{ENTER}",with_spaces=True);time.sleep(1)
    # Actual toolbar menu button; if icon is exposed/pinned click it directly.
    def visible_name(needle):
        for e in elems():
            try:
                if needle(e.element_info.name.lower().strip(),e.element_info.control_type) and e.is_enabled() and e.is_visible():return e
            except Exception:pass
    menu=visible_name(lambda n,t:n in ("extensions","extensions menu") and t in ("Button","MenuItem"))
    if menu:
        print("Native Extensions toolbar menu visible",flush=True);menu.click_input();time.sleep(.6)
    action=visible_name(lambda n,t:("muse from meta" in n or n=="muse") and t in ("Button","MenuItem","ListItem"))
    if action:
        print("Actual Muse action:",action.element_info.name,flush=True);action.click_input()
    else:
        print("No exposed Muse action in native menu, trying documented assigned shortcut",flush=True)
        send_keys("%+c")
    def panel():
        found=[]
        for e in elems():
            try:
                n=e.element_info.name.lower().strip();t=e.element_info.control_type
                if n and ("side panel" in n or "sidepanel" in n or "muse" in n or "log in" in n or "sign in" in n):found.append((n[:140],t))
            except Exception:pass
        # Require side-panel native chrome plus vendor content or vendor header.
        if any(("close side panel" in n or "side panel"==n or "side panel" in n and t in ("Pane","Group")) for n,t in found) and any("muse" in n and t not in ("Button","MenuItem") for n,t in found):
            return found
        return None
    try:
        found=until(panel,30)
        print("PASS: original official Muse rendered inside native CEF side-panel chrome",found[:15],flush=True)
        # Wait for the vendor's first-run content, not only browser-native title.
        def landing():
            matches=[]
            for e in elems():
                try:
                    n=e.element_info.name.strip();t=e.element_info.control_type
                    if not n or not e.is_visible():continue
                    if any(k in n.lower() for k in ("sign in","log in","login","get started","continue","welcome","connect","ask muse","start using","try again","something went wrong")):
                        matches.append((n[:160],t))
                except Exception:pass
            return matches or None
        try:
            labels=until(landing,45)
            print("Visible official Muse first-run/authorization controls",labels[:20],flush=True)
        except RuntimeError:
            # Preserve only short accessibility labels from this clean blank page.
            labels=[]
            for e in elems():
                try:
                    n=e.element_info.name.strip();t=e.element_info.control_type
                    if n and e.is_visible():labels.append((n[:140],t))
                except Exception:pass
            print("Visible clean first-run panel labels",list(dict.fromkeys(labels))[-40:],flush=True)
            raise RuntimeError("Native Muse title and panel exist, but vendor landing controls did not become observable")

    except RuntimeError:
        labels=[(e.element_info.name[:140],e.element_info.control_type) for e in elems() if any(v in e.element_info.name.lower() for v in ("muse","side panel","extension","sign in","log in"))]
        print("Filtered isolated blank-page workspace accessibility",labels[:30],flush=True)
        raise RuntimeError("Official Muse installed and persisted but actual side-panel chrome not verified")

finally:
    if p.poll() is None:
        try:call("disconnect")
        except Exception:pass
        p.stdin.close()
        try:p.wait(timeout=10)
        except subprocess.TimeoutExpired:p.kill();p.wait()
