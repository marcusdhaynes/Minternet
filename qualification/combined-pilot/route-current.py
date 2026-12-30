#!/usr/bin/env python3
"""Ephemeral, single-host Caddy route for the existing synthetic Minternet pilot."""
import json, os, re, shutil, subprocess, sys, tempfile, time, urllib.parse
from pathlib import Path

HOST='minternet-relay.somniel.com'
GATEWAY='shellagram-v2-gateway-1'
PILOT='minternet-relay-synthetic-pilot'
UPSTREAM='185.176.231.16:8443'

def run(args, *, data=None, timeout=20):
    p=subprocess.run(args,input=data,stdout=subprocess.PIPE,stderr=subprocess.PIPE,timeout=timeout)
    if p.returncode: raise RuntimeError('Command failed: '+args[0]+' '+args[1]+' (exit '+str(p.returncode)+')')
    return p.stdout

def gateway_pid():
    x=json.loads(run(['docker','inspect',GATEWAY]))[0]
    if x['Name']!='/'+GATEWAY or not x['Image'].startswith('sha256:ba5419d52b77') or not x['State']['Running']:
        raise RuntimeError('Unexpected gateway; no changes made')
    if not run(['docker','exec',GATEWAY,'caddy','version']).decode().strip().startswith('v2.11.9 '): raise RuntimeError('Unexpected Caddy version; no changes made')
    pid=x['State']['Pid']
    if not isinstance(pid,int) or pid<1: raise RuntimeError('Invalid gateway PID')
    return pid

def api(pid, method, path, body=None, etag=None):
    hdr=tempfile.NamedTemporaryFile(prefix='minternet-caddy-header-',dir='/run',delete=False); hdr.close()
    try:
        cmd=['nsenter','-t',str(pid),'-n','curl','--noproxy','127.0.0.1','-fsS','--max-time','15','-D',hdr.name,'-X',method,'http://127.0.0.1:2019'+path]
        if body is not None: cmd+=['-H','Content-Type: application/json','--data-binary','@-']
        if etag: cmd+=['-H','If-Match: '+etag]
        raw=run(cmd,data=None if body is None else json.dumps(body,separators=(',',':')).encode())
        h=Path(hdr.name).read_text(); match=re.search(r'^etag:\s*(.+)$',h,re.I|re.M)
        return (json.loads(raw) if raw else None,match.group(1).strip() if match else None)
    finally: os.unlink(hdr.name)

def select_server(pid):
    servers,_=api(pid,'GET','/config/apps/http/servers')
    candidates=[n for n,s in servers.items() if any(re.search(r':443$',a) for a in s.get('listen',[]))]
    if len(candidates)!=1: raise RuntimeError('Expected exactly one existing HTTPS server; no changes made')
    n=candidates[0]; s=servers[n]
    if s.get('automatic_https',{}).get('disable') or s.get('automatic_https',{}).get('disable_certificates'):
        raise RuntimeError('Automatic HTTPS unavailable; no changes made')
    if not re.fullmatch(r'[A-Za-z0-9_-]+',n): raise RuntimeError('Unexpected server name')
    return '/config/apps/http/servers/'+urllib.parse.quote(n,safe='')+'/routes'

def matches(routes):
    def blocks(obj):
        if isinstance(obj,dict):
            for k,v in obj.items():
                if k=='host' and isinstance(v,list):
                    for h in v:
                        if isinstance(h,str) and (h.lower()==HOST or h.startswith('*.') and HOST.endswith(h[1:].lower())): return True
                if blocks(v): return True
        if isinstance(obj,list): return any(blocks(x) for x in obj)
        return False
    return any(blocks(r) for r in routes)

def schema():
    return {'openapi':'3.1.0','info':{'title':'Minternet Packaged Tab Pilot','version':'0.1.0-synthetic-pilot'},'servers':[{'url':'https://'+HOST}],
      'components':{'securitySchemes':{'connectorBearer':{'type':'http','scheme':'bearer'}}},
      'paths':{'/v1/inspect':{'post':{'operationId':'inspect_shared_page','description':'Read fixed synthetic labels from a disposable Minternet tab. No personal data or other tabs.','security':[{'connectorBearer':[]}],
      'requestBody':{'required':True,'content':{'application/json':{'schema':{'type':'object','additionalProperties':False,'properties':{},'required':[]}}}},'responses':{'200':{'description':'Read the disposable synthetic tab','content':{'application/json':{'schema':{'type':'object'}}}},'401':{'description':'Unauthorized'},'409':{'description':'Unavailable'}}}}}}

def new_route(rid):
    proxy={'handler':'reverse_proxy','headers':{'request':{'set':{'Host':[HOST+':8443']}}},'transport':{'protocol':'http','tls':{'server_name':HOST}},'upstreams':[{'dial':UPSTREAM}]}
    headers={'Content-Type':['application/json'],'Cache-Control':['no-store'],'X-Content-Type-Options':['nosniff']}
    static={'handler':'static_response','status_code':200,'headers':headers,'body':json.dumps(schema(),separators=(',',':'))}
    fixture={'handler':'static_response','status_code':200,'headers':{'Content-Type':['text/html; charset=utf-8'],'Cache-Control':['no-store'],'Content-Security-Policy':["default-src 'none'; frame-ancestors 'none'; form-action 'none'"],'X-Content-Type-Options':['nosniff']},'body':'<!doctype html><html lang="en"><title>Minternet combined qualification</title><h1>Disposable synthetic page</h1><button type="button">Synthetic test</button><input aria-label="Ordinary fixture input"><button type="button">Apply fixture</button><input type="password" aria-label="Excluded synthetic password" value="not-a-real-password"></html>'}
    return {'@id':rid,'match':[{'host':[HOST]}],'terminal':True,'handle':[{'handler':'subroute','routes':[
        {'match':[{'method':['GET'],'path':['/openapi.json']}],'handle':[static],'terminal':True},
        {'match':[{'method':['GET'],'path':['/health']}],'handle':[proxy],'terminal':True},
        {'match':[{'method':['GET'],'path':['/fixture']}],'handle':[fixture],'terminal':True},
        {'match':[{'method':['POST'],'path':['/v1/inspect','/v1/device/arm','/v1/device/poll','/v1/device/result','/v1/device/revoke','/v1/device/proof']}],'handle':[proxy],'terminal':True},
        {'handle':[{'handler':'static_response','status_code':404,'headers':headers,'body':'Not found'}],'terminal':True}]}]}

def remove(pid,rid):
    path=select_server(pid)
    routes,etag=api(pid,'GET',path)
    found=[i for i,r in enumerate(routes) if r.get('@id')==rid]
    if not found: return
    if len(found)!=1 or routes[found[0]]!=new_route(rid) or not etag:
        raise RuntimeError('Scoped route changed; refusing automatic removal')
    api(pid,'DELETE',path+'/'+str(found[0]),etag=etag)
    after,_=api(pid,'GET',path)
    if any(r.get('@id')==rid for r in after): raise RuntimeError('Scoped route removal not verified')
    print('MINTERNET_ROUTE_REMOVED',flush=True)

def direct_health():
    return json.loads(run(['curl','-fsS','--max-time','5','--resolve',HOST+':8443:127.0.0.1','https://'+HOST+':8443/health']))

def public(path,method='GET',data=None):
    cmd=['curl','-fsS','--max-time','6','--resolve',HOST+':443:127.0.0.1','-X',method,'https://'+HOST+path]
    if data is not None: cmd+=['-H','Content-Type: application/json','--data-binary',data]
    return run(cmd)
def setup():
    if direct_health()!={'status':'ok','scope':'synthetic-pilot'}: raise RuntimeError('Old relay not ready')
    p=json.loads(run(['docker','inspect',PILOT]))[0]
    if p['Name']!='/'+PILOT or not p['State']['Running']: raise RuntimeError('Pilot absent')
    deadline=int(next(e.split('=',1)[1] for e in p['Config']['Env'] if e.startswith('PILOT_EXPIRES_MS=')))
    now=int(time.time()*1000)
    if not now+120000<deadline<now+3600000: raise RuntimeError('Pilot has insufficient remaining lifetime; no changes made')
    rid='minternet-synthetic-pilot-'+str(deadline)
    pid=gateway_pid(); path=select_server(pid); before,etag=api(pid,'GET',path)
    if not isinstance(before,list) or not before or not etag or matches(before): raise RuntimeError('Existing hostname conflict or unavailable config; no changes made')
    # Test the upstream from the existing gateway namespace, without modifying its network.
    h=json.loads(run(['nsenter','-t',str(pid),'-n','curl','-fsS','--max-time','6','--resolve',HOST+':8443:185.176.231.16','https://'+HOST+':8443/health']))
    if h!={'status':'ok','scope':'synthetic-pilot'}: raise RuntimeError('Gateway cannot reach the isolated upstream; no configuration changed')
    stage=Path(tempfile.mkdtemp(prefix='minternet-caddy-route-',dir='/run'))
    os.chmod(stage,0o700); script=stage/'route.py';shutil.copyfile(__file__,script);os.chmod(script,0o700)
    backup=stage/'prior-routes.json';backup.write_text(json.dumps(before));os.chmod(backup,0o600)
    # Install the single-route cleanup before enabling it. Never restart the gateway.
    seconds=max(5,(deadline-now)//1000+10)
    run(['systemd-run','--quiet','--unit',rid,'--on-active='+str(seconds)+'s','--timer-property=AccuracySec=1s','--collect','/usr/bin/python3',str(script),'cleanup',rid,str(stage)])
    inserted=False
    try:
        api(pid,'PUT',path+'/0',new_route(rid),etag=etag);inserted=True
        after,_=api(pid,'GET',path)
        if after!=[new_route(rid),*before]: raise RuntimeError('Route comparison did not match; rolling back only the pilot')
        print('MINTERNET_ROUTE_ADDED: all existing routes identical',flush=True)
        for attempt in range(14):
            try:
                h=json.loads(public('/health'));s=json.loads(public('/openapi.json'))
                if h=={'status':'ok','scope':'synthetic-pilot'} and s==schema() and b'Minternet combined qualification' in public('/fixture'):
                    print('MINTERNET_443_READY expires_epoch_ms='+str(deadline),flush=True);return
            except Exception: pass
            time.sleep(5)
        raise RuntimeError('Unable to verify trusted 443 health/schema; removing only new route')
    except Exception:
        # Re-check scoped ID so even a timed-out mutation cannot leave a route behind unnoticed.
        try: remove(gateway_pid(),rid)
        except Exception: print('MINTERNET_ROUTE_CLEANUP_PENDING: scheduled cleanup retained',flush=True)
        raise

if __name__=='__main__':
    try:
        if os.geteuid()!=0 or run(['hostname']).decode().strip()!='vmi3880390': raise RuntimeError('Unexpected server')
        if len(sys.argv)==1: setup()
        elif len(sys.argv)==4 and sys.argv[1]=='cleanup' and re.fullmatch(r'minternet-synthetic-pilot-\d{13}',sys.argv[2]):
            remove(gateway_pid(),sys.argv[2])
            p=Path(sys.argv[3]); assert p.parent==Path('/run') and p.name.startswith('minternet-caddy-route-')
            for f in ('route.py','prior-routes.json'):
                if (p/f).exists(): (p/f).unlink()
            p.rmdir()
        else: raise RuntimeError('Invalid arguments')
    except Exception as e:
        print('MINTERNET_ROUTE_BLOCKED: '+str(e),file=sys.stderr);sys.exit(1)
