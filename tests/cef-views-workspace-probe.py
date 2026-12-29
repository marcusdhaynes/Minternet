#!/usr/bin/env python3
"""Disposable hosted-runner-only qualification of the official CEF client.
No personal profiles, real extension, secrets, external page or publication.
"""
import base64, hashlib, json, os, pathlib, re, secrets, shutil, struct, subprocess, sys, tarfile, tempfile, threading, time, urllib.request, urllib.parse
from http.server import ThreadingHTTPServer, BaseHTTPRequestHandler

if os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted" or os.environ.get("GITHUB_REF") != "refs/heads/muse-cef-views-workspace-qualification-20261229-r3":
    raise SystemExit("This qualification is restricted to the disposable GitHub-hosted test branch.")
ROOT=pathlib.Path(tempfile.mkdtemp(prefix="cef-sidepanel-",dir=os.environ["RUNNER_TEMP"])).resolve()
os.chmod(ROOT,0o700)
CEF_VERSION="156.0.35+gee5e2fa+chromium-156.0.8078.149"
FILENAME=f"cef_binary_{CEF_VERSION}_linux64_minimal.tar.xz"
PINNED_SHA1='0a67d621190535e2c959dce5a8d8668cdbbf0fbd'
PINNED_SIZE=262448892
BASE="https://cef-builds.spotifycdn.com"
with urllib.request.urlopen(BASE+"/index.json",timeout=25) as r:
    data=json.load(r)
target=next(f for v in data["linux64"]["versions"] if v["cef_version"]==CEF_VERSION for f in v["files"] if f["name"]==FILENAME and f["type"]=="minimal")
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
source=pathlib.Path(__file__).resolve().parent/"cef-views-workspace"
build=ROOT/"build"
subprocess.run(["cmake","-S",str(source),"-B",str(build),"-G","Ninja","-DCEF_ROOT="+str(sdk),"-DCMAKE_BUILD_TYPE=Release"],check=True)
subprocess.run(["cmake","--build",str(build),"--parallel","4"],check=True,timeout=600)
client=sdk/"Release"/"cefparentprobe"
if not client.is_file(): raise SystemExit("Native parent probe not built")
# CEF expects pak, locale and ICU files next to its executable.
shutil.copytree(sdk/"Resources",client.parent,dirs_exist_ok=True)
print("Built app-owned CEF Views workspace",flush=True)
# Only disposable hosted runner, installed CEF package verified above.
sandbox=client.parent/"chrome-sandbox"
if sandbox.exists():
    subprocess.run(["sudo","chown","root:root",str(sandbox)],check=True)
    subprocess.run(["sudo","chmod","4755",str(sandbox)],check=True)
EXT=ROOT/"extension"; EXT.mkdir()
HOME=ROOT/"home"; HOME.mkdir()
PROFILE=ROOT/"profile"; PROFILE.mkdir()
# Derive legitimate unpacked extension identity from an ephemeral synthetic key.
key=subprocess.run(["openssl","genpkey","-algorithm","RSA","-pkeyopt","rsa_keygen_bits:2048"],check=True,capture_output=True).stdout
pub=subprocess.run(["openssl","pkey","-pubout","-outform","DER"],input=key,check=True,capture_output=True).stdout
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
echo=ROOT/"echo.py"
echo.write_text("""#!/usr/bin/env python3
import json,struct,sys
length=struct.unpack('<I',sys.stdin.buffer.read(4))[0]
assert length<256
value=json.loads(sys.stdin.buffer.read(length))
assert value=={'fixture':701}
b=json.dumps(value).encode()
sys.stdout.buffer.write(struct.pack('<I',len(b))+b);sys.stdout.flush()
""")
echo.chmod(0o700)
# Chrome resolves user-level NativeMessagingHosts relative to its actual user
# data directory. CEF's documented Linux default is ~/.config/cef_user_data.
# Use only fresh, disposable directories, never the host system directory.
for data_dir in [HOME/".config"/browser for browser in ("cef_user_data","chromium","google-chrome","cefclient","cef")]+[PROFILE,PROFILE/"default"]:
    hostdir=data_dir/"NativeMessagingHosts";hostdir.mkdir(parents=True,exist_ok=True)
    for name,allowed in [("com.somniel.cef_probe",eid),("com.somniel.cef_denied","a"*32 if eid!="a"*32 else "b"*32)]:
        (hostdir/(name+".json")).write_text(json.dumps({"name":name,"description":"Synthetic echo only","path":str(echo),"type":"stdio","allowed_origins":[f"chrome-extension://{allowed}/"]}))
# Fresh HOME and root cache, no user profile; CEF/OS sandbox stays enabled.
env=os.environ.copy()
env.update(HOME=str(HOME),XDG_CONFIG_HOME=str(HOME/".config"),XDG_DATA_HOME=str(HOME/".local/share"),MINTERNET_CEF_PROFILE=str(PROFILE),MINTERNET_CEF_FIXTURE=fixture,LD_LIBRARY_PATH=str(client.parent))
args=[str(client),"--root-cache-path="+str(PROFILE),"--cache-path="+str(PROFILE/"default"),"--load-extension="+str(EXT),"--url="+fixture,"--disable-background-networking","--disable-component-update","--no-first-run","--disable-sync","--no-default-browser-check","--proxy-server=http://127.0.0.1:9","--proxy-bypass-list=127.0.0.1"]
log=(ROOT/"cef.log").open("w")
p=subprocess.Popen(args,env=env,cwd=client.parent,stdout=log,stderr=subprocess.STDOUT)
try:
    deadline=time.monotonic()+40
    wid=None
    while time.monotonic()<deadline:
        if p.poll() is not None:raise RuntimeError("CEF Views workspace exited before showing")
        status=(ROOT/"cef.log").read_text(errors="replace")
        if "VIEWS_WORKSPACE_READY toolbar=true" in status:
            q=subprocess.run(["xdotool","search","--onlyvisible","--pid",str(p.pid)],capture_output=True,text=True)
            if q.returncode==0 and q.stdout.strip():
                candidates=q.stdout.splitlines()
                # Pick visible content-sized workspace, not auxiliary windows.
                for candidate in candidates:
                    geometry=subprocess.run(["xdotool","getwindowgeometry","--shell",candidate],capture_output=True,text=True).stdout
                    m=re.search(r"^WIDTH=(\d+)$",geometry,re.M)
                    if m and int(m[1])>=700:wid=candidate;break
                if wid:break
        time.sleep(.5)
    if not wid:raise RuntimeError("App-owned Views workspace with Chrome toolbar not created")
    deadline=time.monotonic()+15
    while time.monotonic()<deadline:
        with lock:
            if any(v.get("phase")=="content-ready" for v in reports):break
        time.sleep(.25)
    geometry=subprocess.run(["xdotool","getwindowgeometry","--shell",wid],capture_output=True,text=True,check=True).stdout
    print("Native Views workspace geometry",geometry,flush=True)
    # Use actual visible synthetic page pixels rather than guessing a Views child layout.
    from PIL import Image
    frame=ROOT/"synthetic-desktop.png"
    subprocess.run(["import","-window","root",str(frame)],check=True,timeout=10)
    pixels=Image.open(frame).convert("RGB")
    matches=[]
    for y in range(0,pixels.height,4):
        for x in range(0,pixels.width,4):
            r,g,b=pixels.getpixel((x,y))
            if abs(r-34)<8 and abs(g-85)<8 and abs(b-170)<8:matches.append((x,y))
    if len(matches)<2000:raise RuntimeError("Synthetic fixture is not actually visible in CEF Views workspace")
    avg=(sum(x for x,y in matches)/len(matches),sum(y for x,y in matches)/len(matches))
    px,py=min(matches,key=lambda point:(point[0]-avg[0])**2+(point[1]-avg[1])**2)
    print("Visible fixture pixels sampled",len(matches),"real click",px,py,flush=True)
    for _ in range(4):
        subprocess.run(["xdotool","windowfocus",wid],check=False)
        subprocess.run(["xdotool","mousemove",str(px),str(py)],check=True)
        time.sleep(.4)
        subprocess.run(["xdotool","click","1"],check=True)
        time.sleep(1)
        with lock:
            if any(r.get("trusted") is True for r in reports if r["phase"]=="click"):break
    with lock: print("AFTER_CLICK "+json.dumps(reports),flush=True)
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
    print("PASS: app-owned CEF Views workspace and true SIDE_PANEL context, identity, tabs, tabGroups, scripting/debugger on synthetic tab, scoped native-message echo and wrong-origin denial",flush=True)
finally:
    if p.poll() is None:
        p.terminate()
        try:p.wait(timeout=5)
        except subprocess.TimeoutExpired:p.kill();p.wait()
    log.close()
    print("CEF last logs (disposable synthetic fixture):",flush=True)
    print((ROOT/"cef.log").read_text(errors="replace")[-5000:],flush=True)
    server.shutdown()
