#!/usr/bin/env python3
"""Disposable hosted-runner-only qualification of the official CEF client.
No personal profiles, real extension, secrets, external page or publication.
"""
import base64, hashlib, json, os, pathlib, re, secrets, shutil, struct, subprocess, sys, tarfile, tempfile, threading, time, urllib.request, urllib.parse
from http.server import ThreadingHTTPServer, BaseHTTPRequestHandler

if os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted" or os.environ.get("GITHUB_REF") != "refs/heads/muse-cef-win-native-parent-qualification-20261229-r2":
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
print("Verified pinned CEF SDK "+CEF_VERSION,flush=True)
with tarfile.open(archive,"r:xz") as f: f.extractall(ROOT, filter="data")
header=next(ROOT.rglob("include/cef_app.h"),None)
if header is None: raise SystemExit("Missing CEF SDK header")
sdk=header.parent.parent
source=pathlib.Path(__file__).resolve().parent/"cef-win-native-parent"
build=ROOT/"build"
subprocess.run(["cmake","-S",str(source),"-B",str(build),"-G","Visual Studio 17 2022","-A","x64","-DCEF_ROOT="+sdk.as_posix(),"-DUSE_SANDBOX=ON"],check=True)
subprocess.run(["cmake","--build",str(build),"--config","Release","--parallel","4"],check=True,timeout=600)
client=sdk/"Release"/"cefparentprobe.exe"
compiled=sdk/"Release"/"cefparentprobe.dll"
bootstrap=sdk/"Release"/"bootstrap.exe"
if not compiled.is_file() or not bootstrap.is_file():
    raise SystemExit("Sandboxed CEF DLL/bootstrap not available")
shutil.copy2(bootstrap,client)
# CEF expects pak, locale and ICU files next to its executable.
shutil.copytree(sdk/"Resources",client.parent,dirs_exist_ok=True)
print("Built native parent CEF host",flush=True)
# Required LPAC sandbox ACL in this single disposable SDK directory only.
subprocess.run(["icacls",str(client.parent),"/grant","*S-1-15-2-2:(OI)(CI)(RX)"],check=True)
EXT=ROOT/"extension"; EXT.mkdir()
HOME=ROOT/"home"; HOME.mkdir()
PROFILE=ROOT/"profile"; PROFILE.mkdir()
# Derive legitimate unpacked extension identity from an ephemeral synthetic key.
openssl=shutil.which("openssl") or str(pathlib.Path(r"C:\Program Files\Git\usr\bin\openssl.exe"))
key=subprocess.run([openssl,"genpkey","-algorithm","RSA","-pkeyopt","rsa_keygen_bits:2048"],check=True,capture_output=True).stdout
pub=subprocess.run([openssl,"pkey","-pubout","-outform","DER"],input=key,check=True,capture_output=True).stdout
del key
eid="".join(chr(ord("a")+int(n,16)) for n in hashlib.sha256(pub).hexdigest()[:32])
reports=[]
lock=threading.Lock()
class Server(BaseHTTPRequestHandler):
    def log_message(self,*args): pass
    def do_GET(self):
        if self.path!="/fixture":
            self.send_error(404);return
        print("Fixture requested by browser",flush=True)
        payload=b'<!doctype html><meta charset=utf-8><title>CEF Side Panel Proof</title><style>html,body{margin:0;height:100%}button{display:block;width:100%;height:100%;background:#2255aa;color:white;font-size:26px}</style><button id="probe">Open native side panel (synthetic)</button><script>window.__cefFixture=701;function report(phase,trusted){fetch("/report",{method:"POST",headers:{"Content-Type":"application/json"},body:JSON.stringify({phase,trusted})})}report("page-ready",true);document.querySelector("#probe").addEventListener("click",event=>report("page-click",event.isTrusted))</script>'
        self.send_response(200); self.send_header("Content-Type","text/html"); self.send_header("Content-Length",str(len(payload))); self.end_headers(); self.wfile.write(payload)
    def do_OPTIONS(self):
        self.send_response(204); self.send_header("Access-Control-Allow-Origin","*");self.send_header("Access-Control-Allow-Headers","Content-Type");self.send_header("Access-Control-Allow-Methods","POST");self.end_headers()
    def do_POST(self):
        size=int(self.headers.get("Content-Length","0"))
        if self.path!="/report" or not 0<size<=8192: self.send_error(400);return
        try:
            v=json.loads(self.rfile.read(size))
            if not isinstance(v,dict) or v.get("phase") not in ("click","open","panel","page-ready","page-click","content-ready","background-ready"): raise ValueError("invalid report")
            with lock: reports.append(v)
            self.send_response(204); self.send_header("Access-Control-Allow-Origin","*"); self.end_headers()
        except Exception:self.send_error(400)
server=ThreadingHTTPServer(("127.0.0.1",0),Server)
threading.Thread(target=server.serve_forever,daemon=True).start()
base=f"http://127.0.0.1:{server.server_port}"
fixture=base+"/fixture"
def put(name,body): (EXT/name).write_text(body,encoding="utf-8")
put("manifest.json",json.dumps({"manifest_version":3,"name":"Synthetic CEF side-panel proof","version":"1.0","key":base64.b64encode(pub).decode(),"permissions":["sidePanel","tabs","tabGroups","scripting","debugger","nativeMessaging","storage"],"host_permissions":["http://127.0.0.1/*"],"background":{"service_worker":"background.js"},"content_scripts":[{"matches":["http://127.0.0.1/*"],"js":["click.js"]}],"side_panel":{"default_path":"panel.html"},"action":{"default_title":"Open synthetic side panel"}}))
common=f"const fixture={json.dumps(fixture)}, reportUrl={json.dumps(base+'/report')};\n"+r"""
async function report(obj){try{await fetch(reportUrl,{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(obj)});}catch(e){console.error('Local proof report failed',String(e));}}
async function attempt(fn){try{return {ok:true,value:await Promise.race([Promise.resolve().then(fn),new Promise((_,reject)=>setTimeout(()=>reject(Error('timeout')),8000))])};}catch(e){return {ok:false,error:String(e?.message||e).slice(0,300)}}}
"""
put("background.js",common+r"""
void report({phase:"background-ready",id:chrome.runtime.id});
chrome.runtime.onMessage.addListener((msg,sender)=>{
  if(msg?.probe!==true||sender.tab?.url!==fixture||sender.frameId!==0)return;
  let invocation;
  try {invocation=chrome.sidePanel.open({tabId:sender.tab.id});}
  catch(error){invocation=Promise.reject(error);}
  Promise.resolve(invocation).then(()=>report({phase:'open',ok:true}),error=>report({phase:'open',ok:false,error:String(error?.message||error)}));
});
""")
put("click.js",common+r"""
void report({phase:'content-ready',id:chrome.runtime.id,button:!!document.getElementById('probe')});
document.getElementById('probe')?.addEventListener('click',event=>{
  if(!event.isTrusted||location.href!==fixture)return;
  // Genuine OS pointer event, not executeScript, CDP, or synthetic dispatch.
  chrome.runtime.sendMessage({probe:true}).catch(()=>{});
  void report({phase:'click',trusted:event.isTrusted});
});
""")
put("panel.html",'<!doctype html><meta charset="utf-8"><title>Synthetic panel</title><h1>Native CEF extension panel</h1><script src="panel.js"></script>')
put("panel.js",common+r"""
(async()=>{
  const r={phase:'panel',id:chrome.runtime.id,href:location.href,apis:{
    sidePanel:typeof chrome.sidePanel?.open,tabs:typeof chrome.tabs?.query,
    tabGroups:typeof chrome.tabGroups?.get,scripting:typeof chrome.scripting?.executeScript,
    debugger:typeof chrome.debugger?.attach,nativeMessaging:typeof chrome.runtime?.sendNativeMessage
  }};
  r.context=await attempt(async()=>{
    const contexts=await chrome.runtime.getContexts({contextTypes:['SIDE_PANEL']});
    return contexts.some(c=>c.contextType==='SIDE_PANEL'&&c.documentUrl===location.href);
  });
  r.notTab=await attempt(async()=>!(await chrome.tabs.getCurrent()));
  r.tabs=await attempt(async()=>{
    const target=(await chrome.tabs.query({})).filter(t=>t.url===fixture);
    if(target.length!==1)throw Error('Expected one synthetic target');
    return target[0].id;
  });
  if(r.context.value===true&&r.notTab.value===true&&r.tabs.ok){
    const tabId=r.tabs.value;
    r.scripting=await attempt(async()=>{
      const result=await chrome.scripting.executeScript({target:{tabId},func:()=>document.querySelector('#probe')?.id});
      return result[0].result==='probe';
    });
    r.tabGroups=await attempt(async()=>{
      const groupId=await chrome.tabs.group({tabIds:[tabId]});
      try{return (await chrome.tabGroups.get(groupId)).id===groupId}
      finally{await chrome.tabs.ungroup(tabId)}
    });
    r.debugger=await attempt(async()=>{
      const target={tabId};
      await chrome.debugger.attach(target,'1.3');
      try{
        const response=await chrome.debugger.sendCommand(target,'Runtime.evaluate',{expression:'window.__cefFixture',returnByValue:true});
        return response.result.value===701;
      }finally{await chrome.debugger.detach(target)}
    });
    r.nativeMessaging=await attempt(async()=>{
      const response=await chrome.runtime.sendNativeMessage('com.somniel.cef_probe',{fixture:701});
      return response?.fixture===701;
    });
    r.nativeDenied=await attempt(async()=>{
      try { await chrome.runtime.sendNativeMessage('com.somniel.cef_denied',{fixture:701}); return false; }
      catch(error) { return /forbidden|not allowed|access denied|permission/i.test(String(error?.message||error)); }
    });
  }
  await report(r);
})().catch(error=>report({phase:'panel',fatal:String(error?.message||error)}));
""")
# These synthetic echo hosts are executable only in this disposable Windows runner.
# Chrome's native messaging discovery uses narrowly scoped HKCU registration.
import ctypes
from ctypes import wintypes
import winreg
echo=sdk/"Release"/"cefprobeecho.exe"
if not echo.is_file():raise SystemExit("Synthetic native echo host not built")
registered=[]
manifest_dir=ROOT/"manifests";manifest_dir.mkdir()
for name,allowed in [("com.somniel.cef_probe",eid),("com.somniel.cef_denied","a"*32 if eid!="a"*32 else "b"*32)]:
    manifest=manifest_dir/(name+".json")
    manifest.write_text(json.dumps({"name":name,"description":"Synthetic echo only","path":str(echo),"type":"stdio","allowed_origins":[f"chrome-extension://{allowed}/"]}))
    for vendor in (r"Software\Chromium",r"Software\Google\Chrome"):
        regpath=vendor+"\\NativeMessagingHosts\\"+name
        try:
            with winreg.OpenKey(winreg.HKEY_CURRENT_USER,regpath):raise RuntimeError("Unexpected preexisting host registration; refusing overwrite")
        except FileNotFoundError:pass
        with winreg.CreateKeyEx(winreg.HKEY_CURRENT_USER,regpath,0,winreg.KEY_SET_VALUE|winreg.KEY_WOW64_64KEY) as h:
            winreg.SetValueEx(h,None,0,winreg.REG_SZ,str(manifest))
        registered.append(regpath)

user32=ctypes.WinDLL("user32",use_last_error=True)
user32.CreateWindowExW.argtypes=[wintypes.DWORD,wintypes.LPCWSTR,wintypes.LPCWSTR,wintypes.DWORD,ctypes.c_int,ctypes.c_int,ctypes.c_int,ctypes.c_int,wintypes.HWND,wintypes.HMENU,wintypes.HINSTANCE,ctypes.c_void_p]
user32.CreateWindowExW.restype=wintypes.HWND
user32.IsChild.argtypes=[wintypes.HWND,wintypes.HWND]
user32.IsChild.restype=wintypes.BOOL
user32.GetClientRect.argtypes=[wintypes.HWND,ctypes.POINTER(wintypes.RECT)]
user32.ClientToScreen.argtypes=[wintypes.HWND,ctypes.POINTER(wintypes.POINT)]
user32.SetForegroundWindow.argtypes=[wintypes.HWND]
user32.ShowWindow.argtypes=[wintypes.HWND,ctypes.c_int]
user32.GetWindowThreadProcessId.argtypes=[wintypes.HWND,ctypes.POINTER(wintypes.DWORD)]
user32.GetWindowThreadProcessId.restype=wintypes.DWORD
user32.GetMessageW.argtypes=[ctypes.POINTER(wintypes.MSG),wintypes.HWND,wintypes.UINT,wintypes.UINT]
user32.GetMessageW.restype=ctypes.c_int
user32.TranslateMessage.argtypes=[ctypes.POINTER(wintypes.MSG)]
user32.DispatchMessageW.argtypes=[ctypes.POINTER(wintypes.MSG)]
user32.SetCursorPos.argtypes=[ctypes.c_int,ctypes.c_int]
user32.mouse_event.argtypes=[wintypes.DWORD,wintypes.DWORD,wintypes.DWORD,wintypes.DWORD,ctypes.c_size_t]
window_event=threading.Event()
windows={}
def parent_window():
    # A distinct process (this Python host) owns the actual native content area.
    # CEF is a child of this HWND, not a separately launched browser window.
    host=user32.CreateWindowExW(0,"STATIC","Minternet Win32 Workspace Proof",0x10CF0000|0x02000000,20,20,960,680,None,None,None,None)
    cont=user32.CreateWindowExW(0,"STATIC","Minternet isolated CEF workspace",0x50000000|0x02000000,16,50,900,560,host,None,None,None)
    windows.update(host=host,container=cont)
    window_event.set()
    msg=wintypes.MSG()
    while user32.GetMessageW(ctypes.byref(msg),None,0,0)>0:
        user32.TranslateMessage(ctypes.byref(msg));user32.DispatchMessageW(ctypes.byref(msg))
threading.Thread(target=parent_window,daemon=True).start()
if not window_event.wait(10) or not windows.get("host") or not windows.get("container"):
    raise SystemExit("Independent Win32 fixture parent creation failed")
host=windows["host"];container=windows["container"]
print("Independent Win32 parent",host,"container",container,"PID",os.getpid(),flush=True)
markers=ROOT/"cef-markers.txt"
# Fresh HOME and root cache, no user profile; CEF/OS sandbox stays enabled.
(HOME/"AppData/Roaming").mkdir(parents=True)
(HOME/"AppData/Local").mkdir(parents=True)
env=os.environ.copy()
env.update(HOME=str(HOME),XDG_CONFIG_HOME=str(HOME/".config"),XDG_DATA_HOME=str(HOME/".local/share"),MINTERNET_CEF_PROFILE=str(PROFILE),MINTERNET_CEF_FIXTURE=fixture,MINTERNET_CEF_CONTAINER=str(container),MINTERNET_CEF_MARKERS=str(markers),USERPROFILE=str(HOME),APPDATA=str(HOME/"AppData/Roaming"),LOCALAPPDATA=str(HOME/"AppData/Local"))
args=[str(client),"--root-cache-path="+str(PROFILE),"--cache-path="+str(PROFILE/"default"),"--load-extension="+str(EXT),"--url="+fixture,"--disable-background-networking","--disable-component-update","--no-first-run","--disable-sync","--no-default-browser-check","--proxy-server=http://127.0.0.1:9","--proxy-bypass-list=127.0.0.1"]
log=(ROOT/"cef.log").open("w")
p=subprocess.Popen(args,env=env,cwd=client.parent,stdout=log,stderr=subprocess.STDOUT)
try:
    deadline=time.monotonic()+45
    browser=None
    while time.monotonic()<deadline:
        if p.poll() is not None:raise RuntimeError("Sandboxed CEF host exited before native child creation")
        status=markers.read_text(errors="replace") if markers.exists() else ""
        b=re.search(r"^CEF_BROWSER_HANDLE (\d+)$",status,re.M)
        if b:
            browser=int(b[1]);break
        time.sleep(.5)
    if not browser:raise RuntimeError("CEF native-parent handle not created")
    owner=wintypes.DWORD()
    child_owner=wintypes.DWORD()
    user32.GetWindowThreadProcessId(container,ctypes.byref(owner))
    user32.GetWindowThreadProcessId(browser,ctypes.byref(child_owner))
    if owner.value!=os.getpid() or child_owner.value==owner.value or not user32.IsChild(container,browser):
        raise RuntimeError("CEF browser not actually nested inside independent Win32 content surface")
    print("Verified actual cross-process Win32 child HWND",browser,"child PID",child_owner.value,flush=True)
    deadline=time.monotonic()+15
    while time.monotonic()<deadline:
        with lock:
            if any(v.get("phase")=="content-ready" for v in reports):break
        time.sleep(.25)
    r=wintypes.RECT()
    if not user32.GetClientRect(browser,ctypes.byref(r)):raise RuntimeError("Cannot read child geometry")
    point=wintypes.POINT((r.right-r.left)//2,(r.bottom-r.top)*2//3)
    if not user32.ClientToScreen(browser,ctypes.byref(point)):raise RuntimeError("Cannot map child input")
    for _ in range(4):
        user32.ShowWindow(host,9)
        user32.SetForegroundWindow(host)
        user32.SetCursorPos(point.x,point.y)
        time.sleep(.4)
        user32.mouse_event(0x0002,0,0,0,0)
        user32.mouse_event(0x0004,0,0,0,0)
        time.sleep(1)
        with lock:
            if any(r.get("trusted") is True for r in reports if r["phase"]=="click"):break
    with lock:print("AFTER_CLICK "+json.dumps(reports),flush=True)
    deadline=time.monotonic()+40
    while time.monotonic()<deadline:
        with lock:
            if any(r.get("phase")=="panel" for r in reports):break
        time.sleep(.5)
    with lock: result=reports[:]
    print("SYNTHETIC_CEF_REPORT "+json.dumps(result,sort_keys=True),flush=True)
    panel=next((r for r in result if r["phase"]=="panel"),{})
    if not any(r.get("trusted") is True for r in result if r["phase"]=="click"):raise RuntimeError("No proven trusted fixture click")
    if not any(r.get("ok") is True for r in result if r["phase"]=="open"):raise RuntimeError("Genuine sidePanel.open did not resolve")
    if panel.get("id")!=eid or panel.get("href")!=f"chrome-extension://{eid}/panel.html":raise RuntimeError("No original extension-owned panel")
    if panel.get("context",{}).get("value") is not True or panel.get("notTab",{}).get("value") is not True:raise RuntimeError("No genuine Chrome SIDE_PANEL context (not a tab)")
    mismatches=[k for k in ("scripting","tabGroups","debugger","nativeMessaging","nativeDenied") if panel.get(k,{}).get("value") is not True]
    if mismatches:raise RuntimeError("True panel context passed; capabilities not qualified: "+", ".join(mismatches))
    print("PASS: cross-process Win32 native child surface and true SIDE_PANEL context, identity, tabs, tabGroups, scripting/debugger on synthetic tab, scoped native-message echo and wrong-origin denial",flush=True)
finally:
    if p.poll() is None:
        p.terminate()
        try:p.wait(timeout=5)
        except subprocess.TimeoutExpired:p.kill();p.wait()
    log.close()
    print("CEF last logs (disposable synthetic fixture):",flush=True)
    print((ROOT/"cef.log").read_text(errors="replace")[-5000:],flush=True)
    server.shutdown()
    for key in registered:
        winreg.DeleteKeyEx(winreg.HKEY_CURRENT_USER,key,winreg.KEY_WOW64_64KEY,0)
    if markers.exists(): print(markers.read_text(errors="replace"),flush=True)
