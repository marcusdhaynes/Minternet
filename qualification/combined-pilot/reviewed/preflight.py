#!/usr/bin/env python3
"""Read-only preflight for existing owner VPS. No route, firewall or app changes."""
import hashlib,json,os,re,subprocess
from pathlib import Path
HOST='minternet-relay.somniel.com'
GATEWAY='shellagram-v2-gateway-1'
PILOT='minternet-relay-synthetic-pilot'
NETWORK='minternet-relay-synthetic-pilot-net'
VOLUME='minternet-relay-certificates'
EXPECTED_IP='185.176.231.16'
def run(args,required=True):
    p=subprocess.run(args,stdout=subprocess.PIPE,stderr=subprocess.PIPE,timeout=15)
    if required and p.returncode: raise RuntimeError('Read-only preflight check failed: '+args[0]+' '+args[1])
    return p.stdout.decode().strip() if not p.returncode else None
def digest(value):
    return hashlib.sha256(json.dumps(value,sort_keys=True,separators=(',',':')).encode()).hexdigest()
def route_mentions_host(obj):
    if isinstance(obj,dict):
        for k,v in obj.items():
            if k=='host' and isinstance(v,list) and any(isinstance(h,str) and (h.lower()==HOST or h.startswith('*.') and HOST.endswith(h[1:].lower())) for h in v):return True
            if route_mentions_host(v):return True
    elif isinstance(obj,list):return any(route_mentions_host(v) for v in obj)
    return False
def get(api_pid,path):
    val=run(['nsenter','-t',str(api_pid),'-n','curl','--noproxy','127.0.0.1','-fsS','--max-time','8','http://127.0.0.1:2019'+path])
    return json.loads(val)
def main():
    if os.geteuid()!=0 or run(['hostname'])!='vmi3880390':raise RuntimeError('Wrong authorized VPS or privilege')
    dns=run(['getent','ahostsv4',HOST],False) or ''
    dns_ips=sorted(set(l.split()[0] for l in dns.splitlines() if l.split()))
    volume=run(['docker','volume','inspect',VOLUME,'--format','{{.Mountpoint}}'],False)
    public_cert=None
    if volume=='/var/lib/docker/volumes/'+VOLUME+'/_data':
        cert=Path(volume)/'live'/HOST/'fullchain.pem'
        if cert.is_file():
            info=run(['openssl','x509','-in',str(cert),'-noout','-checkhost',HOST,'-enddate','-fingerprint','-sha256'],False)
            valid=run(['openssl','x509','-in',str(cert),'-noout','-checkend','3600'],False) is not None
            public_cert={'validAtLeastOneHour':valid,'matchesHostname':bool(info and 'does match certificate' in info),'publicCertificate':info}
    # Fields only, never inspect/log environment variables or shared mounts.
    image=run(['docker','inspect','--format','{{.Image}}',GATEWAY])
    pid=int(run(['docker','inspect','--format','{{.State.Pid}}',GATEWAY]))
    if pid<1 or not re.fullmatch(r'sha256:[a-f0-9]{64}',image):raise RuntimeError('Unexpected gateway identity')
    version=run(['docker','exec',GATEWAY,'caddy','version'])
    servers=get(pid,'/config/apps/http/servers')
    candidates=[(name,server) for name,server in servers.items() if any(re.search(r':443$',a) for a in server.get('listen',[]))]
    if len(candidates)!=1:raise RuntimeError('Expected exactly one existing HTTPS gateway')
    name,server=candidates[0]
    if not re.fullmatch(r'[A-Za-z0-9_-]+',name):raise RuntimeError('Unexpected gateway server name')
    routes=get(pid,'/config/apps/http/servers/'+name+'/routes')
    if not isinstance(routes,list):raise RuntimeError('Unexpected routes')
    matching=[i for i,r in enumerate(routes) if route_mentions_host(r)]
    port=run(['ss','-H','-ltn','sport = :8443'])
    output={'mode':'read-only','dnsMatchesDedicatedIp':dns_ips==[EXPECTED_IP],'dedicatedVolumeExists':volume is not None,'certificate':public_cert,
      'port8443Occupied':bool(port),'pilotContainerExists':run(['docker','container','inspect','--format','{{.Name}}',PILOT],False) is not None,
      'pilotNetworkExists':run(['docker','network','inspect','--format','{{.Name}}',NETWORK],False) is not None,
      'gatewayImage':image,'caddyVersion':version,'httpsServer':name,'routeCount':len(routes),'canonicalRouteSha256':digest(routes),
      'dedicatedHostnameMatches':len(matching),'matchingRouteIds':[routes[i].get('@id','unlabelled') for i in matching],'matchingRouteSha256':[digest(routes[i]) for i in matching],
      'automaticHttpsDisabled':bool(server.get('automatic_https',{}).get('disable') or server.get('automatic_https',{}).get('disable_certificates'))}
    print(json.dumps(output,sort_keys=True))
if __name__=='__main__':main()
