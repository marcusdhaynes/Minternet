#!/usr/bin/env python3
"""Disposable hosted-runner-only qualification of the official CEF client.
No personal profiles, real extension, secrets, external page or publication.
"""
import base64, hashlib, json, os, pathlib, re, secrets, shutil, struct, subprocess, sys, tarfile, tempfile, threading, time, urllib.request, urllib.parse
from http.server import ThreadingHTTPServer, BaseHTTPRequestHandler

if os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted" or os.environ.get("GITHUB_REF") != "refs/heads/muse-official-vendor-probe-r2-20261229":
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
source=pathlib.Path(__file__).resolve().parent/"cef-vendor-probe"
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
# Download the official current public CRX directly, not a user file or republished bundle.
vendor_url="https://clients2.google.com/service/update2/crx?response=redirect&prodversion=156.0.0.0&acceptformat=crx3&x=id%3Djnakhhjmpmoohbjgfccbccfoifnmbdjd%26uc"
with urllib.request.urlopen(vendor_url,timeout=40) as response:
    crx=response.read(8*1024*1024+1)
assert len(crx)==2698039 and hashlib.sha256(crx).hexdigest()=="cf73761e9d5511849061251e88e334a3f93c1af3fa75ef492f95e9555ff168f1", "Official package changed after preflight; do not execute"
assert crx[:4]==b"Cr24" and struct.unpack_from("<I",crx,4)[0]==3
n=struct.unpack_from("<I",crx,8)[0]
assert 0<n<4*1024*1024 and 12+n<len(crx)
# Limited protobuf parser for CRX3 bytes fields.
def fields(data):
    def varint(i):
        v=0
        for shift in range(0,64,7):
            b=data[i];i+=1;v|=(b&127)<<shift
            if not b&128:return v,i
        raise ValueError("oversize protobuf varint")
    i=0;out={}
    while i<len(data):
        tag,i=varint(i)
        assert tag&7==2
        length,i=varint(i);assert 0<=length<=len(data)-i
        out.setdefault(tag>>3,[]).append(data[i:i+length]);i+=length
    return out
header=fields(crx[12:12+n]);signed=header[10000][0];idbytes=fields(signed)[1][0]
eid="".join(chr(97+int(c,16)) for c in idbytes.hex())
assert eid=="jnakhhjmpmoohbjgfccbccfoifnmbdjd"
archive=crx[12+n:];assert archive.startswith(b"PK\x03\x04")
message=b"CRX3 SignedData\0"+struct.pack("<I",len(signed))+signed+archive
openssl=shutil.which("openssl") or str(pathlib.Path(r"C:\Program Files\Git\usr\bin\openssl.exe"))
key=None
for i,proof in enumerate(header.get(2,[])+header.get(3,[])):
    f=fields(proof);pub=f[1][0];sig=f[2][0]
    assert len(pub)<=2048 and len(sig)<=1024
    der=ROOT/"proof.der";pem=ROOT/"proof.pem";signature=ROOT/"proof.sig";payload=ROOT/"proof.payload"
    der.write_bytes(pub);signature.write_bytes(sig);payload.write_bytes(message)
    subprocess.run([openssl,"pkey","-pubin","-inform","DER","-in",str(der),"-out",str(pem)],check=True,capture_output=True)
    subprocess.run([openssl,"dgst","-sha256","-verify",str(pem),"-signature",str(signature),str(payload)],check=True,capture_output=True)
    if hashlib.sha256(pub).digest()[:16]==idbytes:
        assert key is None
        key=base64.b64encode(pub).decode()
assert key is not None
print("Verified genuine official CRX3 signatures and expected developer ID; version 2.1.125 (not user's 2.1.113)",flush=True)
import io,zipfile
EXT=ROOT/"vendor";EXT.mkdir()
with zipfile.ZipFile(io.BytesIO(archive)) as z:
    assert sum(v.file_size for v in z.infolist())<64*1024*1024
    for v in z.infolist():
        p=pathlib.PurePosixPath(v.filename)
        assert not p.is_absolute() and ".." not in p.parts and "\\" not in v.filename and ":" not in v.filename
    z.extractall(EXT)
m=json.loads((EXT/"manifest.json").read_text(encoding="utf-8"))
assert m["version"]=="2.1.125" and m["side_panel"]["default_path"]=="panel/index.html"
if m.get("key"):assert m["key"]==key
else:
    # Restores the already verified CRX developer identity when loading the
    # unpacked copy. No vendor executable script or permission is modified.
    m["key"]=key;(EXT/"manifest.json").write_text(json.dumps(m),encoding="utf-8")
HOME=ROOT/"home";HOME.mkdir();PROFILE=ROOT/"profile";PROFILE.mkdir()
(HOME/"AppData/Roaming").mkdir(parents=True);(HOME/"AppData/Local").mkdir(parents=True)
# Disable native messaging for this app only. No credentials or other host.
import winreg
policy=r"SOFTWARE\Policies\Somniel\MinternetMuseVendorProbe"
with winreg.CreateKeyEx(winreg.HKEY_CURRENT_USER,policy+r"\NativeMessagingBlocklist",0,winreg.KEY_SET_VALUE) as h:winreg.SetValueEx(h,"1",0,winreg.REG_SZ,"*")
# No public web content; vendor traffic is routed to unavailable loopback proxy.
class Server(BaseHTTPRequestHandler):
    def log_message(self,*args):pass
    def do_GET(self):
        data=b'<!doctype html><title>Blank isolated extension test</title><h1>Local synthetic workspace page</h1>'
        self.send_response(200);self.send_header("Content-Type","text/html");self.end_headers();self.wfile.write(data)
server=ThreadingHTTPServer(("127.0.0.1",0),Server);threading.Thread(target=server.serve_forever,daemon=True).start()
fixture=f"http://127.0.0.1:{server.server_port}/"
import socket
with socket.socket() as s:s.bind(("127.0.0.1",0));port=s.getsockname()[1]
markers=ROOT/"markers"
env=os.environ.copy();env.update(HOME=str(HOME),XDG_CONFIG_HOME=str(HOME/".config"),XDG_DATA_HOME=str(HOME/".local/share"),MINTERNET_CEF_PROFILE=str(PROFILE),MINTERNET_CEF_FIXTURE=fixture,MINTERNET_CEF_MARKERS=str(markers),USERPROFILE=str(HOME),APPDATA=str(HOME/"AppData/Roaming"),LOCALAPPDATA=str(HOME/"AppData/Local"))
args=[str(client),"--root-cache-path="+str(PROFILE),"--cache-path="+str(PROFILE/"default"),"--load-extension="+str(EXT),"--url="+fixture,"--disable-background-networking","--disable-component-update","--no-first-run","--disable-sync","--no-default-browser-check","--proxy-server=http://127.0.0.1:9","--proxy-bypass-list=127.0.0.1","--remote-debugging-port="+str(port),"--remote-debugging-address=127.0.0.1","--remote-allow-origins=http://127.0.0.1"]
log=(ROOT/"cef.log").open("w");p=subprocess.Popen(args,env=env,cwd=client.parent,stdout=log,stderr=subprocess.STDOUT)
import ctypes,ctypes.wintypes as wt
u=ctypes.WinDLL("user32",use_last_error=True)
u.GetAncestor.argtypes=[wt.HWND,wt.UINT];u.GetAncestor.restype=wt.HWND
u.SetForegroundWindow.argtypes=[wt.HWND];u.ShowWindow.argtypes=[wt.HWND,ctypes.c_int]
u.keybd_event.argtypes=[ctypes.c_ubyte,ctypes.c_ubyte,wt.DWORD,ctypes.c_size_t]
def press(v,up=False):u.keybd_event(v,0,2 if up else 0,0)
def shortcut(host):
    u.ShowWindow(host,9);u.SetForegroundWindow(host);time.sleep(.5)
    press(0x12);press(0x10);press(0x43);time.sleep(.1);press(0x43,True);press(0x10,True);press(0x12,True)
import websocket
try:
    deadline=time.monotonic()+45
    browser=None;ws=None
    while time.monotonic()<deadline:
        if p.poll() is not None:raise RuntimeError("CEF exited")
        status=markers.read_text(errors="replace") if markers.exists() else ""
        b=re.search(r"^CEF_BROWSER_HANDLE (\d+)$",status,re.M)
        if b:browser=int(b[1])
        try:
            with urllib.request.urlopen(f"http://127.0.0.1:{port}/json/version",timeout=1) as r:
                info=json.load(r);ws=info["webSocketDebuggerUrl"]
        except Exception:pass
        if browser and ws:break
        time.sleep(.25)
    if not browser or not ws:raise RuntimeError("No native root or loopback-only diagnostics endpoint")
    conn=websocket.create_connection(ws,timeout=8,suppress_origin=True)
    seq=0
    def cdp(method,params=None,session=None):
        global seq
        seq+=1;nonce=seq
        req={"id":nonce,"method":method,"params":params or {}}
        if session:req["sessionId"]=session
        conn.send(json.dumps(req))
        while True:
            r=json.loads(conn.recv())
            if r.get("id")==nonce:
                if "error" in r:raise RuntimeError(r["error"]["message"])
                return r["result"]
    def targets():return cdp("Target.getTargets")["targetInfos"]
    vendor_base="chrome-extension://"+eid+"/"
    def contexts(t):
        sid=cdp("Target.attachToTarget",{"targetId":t["targetId"],"flatten":True})["sessionId"]
        try:
            # Non-reproducing diagnostic only: extension context type and URL.
            r=cdp("Runtime.evaluate",{"expression":"chrome.runtime.getContexts({contextTypes:['SIDE_PANEL']}).then(cs=>cs.map(c=>({type:c.contextType,url:c.documentUrl})))","awaitPromise":True,"returnByValue":True},sid)
            return r.get("result",{}).get("value",[])
        finally:cdp("Target.detachFromTarget",{"sessionId":sid})
    root=u.GetAncestor(browser,2)
    deadline=time.monotonic()+35
    worker=None
    while time.monotonic()<deadline:
        worker=next((t for t in targets() if t.get("url","").startswith(vendor_base) and t["type"]=="service_worker"),None)
        if worker:break
        time.sleep(.5)
    if not worker:raise RuntimeError("Genuine Muse service worker did not become available")
    print("Genuine vendor extension background service worker active",flush=True)
    # Query read-only extension settings from its own background diagnostic context.
    sid=cdp("Target.attachToTarget",{"targetId":worker["targetId"],"flatten":True})["sessionId"]
    try:
        r=cdp("Runtime.evaluate",{"expression":"Promise.all([chrome.commands.getAll(),chrome.sidePanel.getPanelBehavior(),chrome.sidePanel.getOptions({})]).then(([commands,behavior,options])=>({commands,behavior,options}))","awaitPromise":True,"returnByValue":True},sid)
        print("Vendor official command/panel configuration",json.dumps(r.get("result",{}).get("value",{})),flush=True)
    finally:cdp("Target.detachFromTarget",{"sessionId":sid})
    shortcut(root)
    # Actual native toolbar menu click, not direct injection or calling open.
    from pywinauto import Desktop
    desktop=Desktop(backend="uia")
    def descendants():
        try:return desktop.window(handle=root).descendants()
        except Exception:return []
    def pick(names):
        for e in descendants():
            try:
                n=e.element_info.name.strip().lower()
                if any(n==x for x in names) and e.is_visible() and e.is_enabled():return e
            except Exception:pass
    time.sleep(2)
    menu=pick({"extensions","extensions menu"})
    if menu:
        print("Native toolbar Extensions menu found",flush=True);menu.click_input();time.sleep(1)
        item=pick({"muse from meta","muse","muse from meta extension"})
        if item:
            print("Native vendor action menu item found",flush=True);item.click_input();time.sleep(1)
        else:
            names=[e.element_info.name for e in descendants() if "muse" in e.element_info.name.lower()]
            print("Vendor action menu candidates:",names[:10],flush=True)
    else:
        names=[e.element_info.name for e in descendants() if "extension" in e.element_info.name.lower() or "muse" in e.element_info.name.lower()]
        print("Native toolbar accessibility labels:",names[:15],flush=True)
    deadline=time.monotonic()+30;visible=False
    while time.monotonic()<deadline:
        for t in targets():
            if not t.get("url","").startswith(vendor_base):continue
            try:
                cs=contexts(t)
                if any(c.get("type")=="SIDE_PANEL" and c.get("url")==vendor_base+"panel/index.html" for c in cs):
                    visible=True;break
            except Exception as err:
                print("Vendor context diagnostic error",str(err)[:150],flush=True)
        if visible:break
        time.sleep(.4)
    if not visible:
        print("Vendor-owned target types and URLs",[(t["type"], t.get("url")) for t in targets() if t.get("url","").startswith(vendor_base)],flush=True)
        raise RuntimeError("Signed vendor background active but neither shortcut nor native toolbar action yielded a verified SIDE_PANEL")
    print("PASS: original official vendor 2.1.125 genuine SIDE_PANEL context, expected developer ID, no personal profile or account login, external vendor traffic unavailable",flush=True)
finally:
    if p.poll() is None:
        p.terminate()
        try:p.wait(timeout=5)
        except subprocess.TimeoutExpired:p.kill();p.wait()
    log.close();server.shutdown()
    print("Vendor smoke ended without credentials or publication",flush=True)
