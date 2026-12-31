#!/usr/bin/env bash
# Deterministic isolated fake release service: test manifest-only predecessor,
# immutable identity, staged rename rollback, and monotonic idempotence. No
# network, real APK/signing keys or public repository mutation.
set -euo pipefail
fixture=$(mktemp -d);trap 'rm -rf "$fixture"' EXIT
mkdir -p "$fixture/native/android/scripts" "$fixture/native/android/app/src/main/java/app/minternet/browser" "$fixture/bin" "$fixture/sdk/build-tools/35.0.0" "$fixture/release/android"
cp native/android/scripts/{android-release-identity,publish-android-release}.sh "$fixture/native/android/scripts/"
cp native/android/app/src/main/java/app/minternet/browser/AndroidUpdatePolicy.java "$fixture/native/android/app/src/main/java/app/minternet/browser/"
cd "$fixture"
export PATH="$fixture/bin:$PATH" ANDROID_HOME="$fixture/sdk"
export MINTERNET_ANDROID_CERT_SHA256
MINTERNET_ANDROID_CERT_SHA256=$(sed -n 's/.*String CERT = "\([a-f0-9]*\)";/\1/p' native/android/app/src/main/java/app/minternet/browser/AndroidUpdatePolicy.java)
export GITHUB_REPOSITORY=fixture/minternet GITHUB_RUN_ID=12345 GITHUB_RUN_ATTEMPT=1 GITHUB_SHA=1111111111111111111111111111111111111111 GITHUB_STEP_SUMMARY="$fixture/summary" MOCK_STATE="$fixture/state.json"
export MINTERNET_ANDROID_VERSION_CODE=100000579
cat > "$ANDROID_HOME/build-tools/35.0.0/aapt" <<'SH'
#!/usr/bin/env bash
printf "package: name='app.minternet.browser' versionCode='%s' versionName='fixture'\n" "$(cat "$3")"
SH
cat > "$ANDROID_HOME/build-tools/35.0.0/apksigner" <<'SH'
#!/usr/bin/env bash
apk="${@: -1}"
cert="${MOCK_CERT:-$MINTERNET_ANDROID_CERT_SHA256}"
if [[ "$(cat "$apk")" == 100000578 && -n "${MOCK_PREV_CERT:-}" ]]; then cert="$MOCK_PREV_CERT"; fi
printf 'Signer #1 certificate SHA-256 digest: %s\n' "$cert"
SH
printf '#!/bin/sh\nexit 0\n' > "$ANDROID_HOME/build-tools/35.0.0/zipalign"
chmod +x "$ANDROID_HOME/build-tools/35.0.0/"*
cat > bin/gh <<'PY'
#!/usr/bin/env python3
import hashlib,json,os,sys
from pathlib import Path
args=sys.argv[1:];state=Path(os.environ['MOCK_STATE']);db=json.loads(state.read_text())
def save():state.write_text(json.dumps(db))
def fail(msg):print(msg,file=sys.stderr);sys.exit(1)
def meta(tag):
    r=db['releases'].get(tag)
    if not r:fail('HTTP 404 (HTTP 404)')
    return {'tag_name':tag,'draft':False,'prerelease':False,'target_commitish':r['source'],'assets':[{'id':a['id'],'name':name,'size':len(bytes.fromhex(a['hex'])),'digest':'sha256:'+hashlib.sha256(bytes.fromhex(a['hex'])).hexdigest()} for name,a in r['assets'].items()]}
def upload(tag,path):
    p=Path(path);r=db['releases'][tag]
    if p.name in r['assets']:fail('asset already exists')
    db['next']+=1;r['assets'][p.name]={'id':db['next'],'hex':p.read_bytes().hex()}
if '--clobber' in args:fail('FORBIDDEN clobber')
if args[:1]==['api']:
    if '--method' in args:
        i=int(args[args.index('--method')+2].split('/')[-1]);name=args[args.index('-f')+1].split('=',1)[1]
        for r in db['releases'].values():
            for old,a in list(r['assets'].items()):
                if a['id']==i:
                    if os.environ.get('MOCK_FAIL_RENAME')=='1' and '.next-' in old and name=='minternet-android-update.json':
                        fail('injected new pointer rename failure')
                    if name in r['assets']:fail('asset name exists')
                    del r['assets'][old];r['assets'][name]=a;save();print('{}');sys.exit(0)
        fail('unknown asset')
    tag=args[1].rsplit('/',1)[-1];print(json.dumps(meta(tag)));sys.exit(0)
if args[:2]==['release','download']:
    tag=args[2];r=db['releases'].get(tag)
    if not r:fail('unknown release')
    dest=Path(args[args.index('--dir')+1]);dest.mkdir(parents=True,exist_ok=True)
    for at,arg in enumerate(args):
        if arg=='--pattern':
            n=args[at+1]
            if n not in r['assets']:fail('no assets match the file pattern')
            (dest/n).write_bytes(bytes.fromhex(r['assets'][n]['hex']))
    sys.exit(0)
if args[:2]==['release','create']:
    tag=args[2]
    if tag in db['releases']:fail('tag exists')
    source=args[args.index('--target')+1] if '--target' in args else 'main'
    db['releases'][tag]={'source':source,'assets':{}}
    for p in args[3:args.index('--repo')]:upload(tag,p)
    save();sys.exit(0)
if args[:2]==['release','upload']:
    for p in args[3:args.index('--repo')]:upload(args[2],p)
    save();sys.exit(0)
if args[:2]==['release','edit']:sys.exit(0)
fail('unexpected release operation')
PY
chmod +x bin/gh
python3 - <<'PY'
import hashlib,json,os
from pathlib import Path
apk=b'100000578';sha=hashlib.sha256(apk).hexdigest()
manifest=(json.dumps(dict(packageName='app.minternet.browser',tag='android-100000578',versionCode=100000578,size=len(apk),sha256=sha),separators=(',',':'))+'\n').encode()
def asset(i,b):return dict(id=i,hex=b.hex())
state={'next':3,'releases':{'android-latest':{'source':'main','assets':{'minternet-android-update.json':asset(1,manifest)}},'android-100000578':{'source':'0'*40,'assets':{'Minternet-Android.apk':asset(2,apk),'SHA256SUMS.txt':asset(3,(sha+'  Minternet-Android.apk\n').encode())}}}}
Path(os.environ['MOCK_STATE']).write_text(json.dumps(state));Path('original.json').write_text(json.dumps(state));Path('original-feed.json').write_bytes(manifest)
PY
printf 100000579 > release/android/Minternet-Android.apk
source native/android/scripts/android-release-identity.sh
android_read_predecessor prior
cmp prior/minternet-android-update.json original-feed.json
test "$(cat prior/immutable/Minternet-Android.apk)" = 100000578
echo 'PASS manifest-only stable release resolves exact immutable verified predecessor'
# Deliberately inject the dangerous second rename failure.
if MOCK_FAIL_RENAME=1 bash native/android/scripts/publish-android-release.sh; then
  echo 'Failed pointer promotion reported success'; exit 1
fi
mkdir rolled
gh release download android-latest --repo "$GITHUB_REPOSITORY" --pattern minternet-android-update.json --dir rolled
cmp rolled/minternet-android-update.json original-feed.json
python3 - <<'PY'
import json,os
d=json.load(open(os.environ['MOCK_STATE']))
assert 'android-100000578' in d['releases'] and 'android-100000579' in d['releases']
assert d['releases']['android-latest']['assets']['minternet-android-update.json']['id']==1
PY
echo 'PASS injected pointer rename failure restores exact prior stable asset and retains both immutable releases'
cp original.json "$MOCK_STATE"
bash native/android/scripts/publish-android-release.sh
mkdir published
gh release download android-latest --repo "$GITHUB_REPOSITORY" --pattern minternet-android-update.json --dir published
test "$(jq -r .tag published/minternet-android-update.json)" = android-100000579
android_read_predecessor updated
cmp updated/immutable/Minternet-Android.apk release/android/Minternet-Android.apk
# Equal retry and older build cannot mutate remote release metadata.
cp "$MOCK_STATE" final-state.json
bash native/android/scripts/publish-android-release.sh
cmp "$MOCK_STATE" final-state.json
MINTERNET_ANDROID_VERSION_CODE=100000578
printf 100000578 > release/android/Minternet-Android.apk
bash native/android/scripts/publish-android-release.sh
cmp "$MOCK_STATE" final-state.json
echo 'PASS valid publication uses immutable target, exact old pointer retained, equal retry and older candidate no mutation'
# Fail closed on existing missing/malformed feed and immutable signer mismatch.
cp original.json "$MOCK_STATE"
python3 - <<'PY'
import json,os
p=os.environ['MOCK_STATE'];d=json.load(open(p));d['releases']['android-latest']['assets'].clear();json.dump(d,open(p,'w'))
PY
cp "$MOCK_STATE" missing-state.json
if bash native/android/scripts/publish-android-release.sh; then exit 1; fi
cmp "$MOCK_STATE" missing-state.json
cp original.json "$MOCK_STATE"
if MOCK_CERT="$(printf '%064d' 0)" bash native/android/scripts/publish-android-release.sh; then exit 1; fi
cmp "$MOCK_STATE" original.json
MINTERNET_ANDROID_VERSION_CODE=100000579
printf 100000579 > release/android/Minternet-Android.apk
if MOCK_PREV_CERT="$(printf '%064d' 0)" bash native/android/scripts/publish-android-release.sh; then exit 1; fi
cmp "$MOCK_STATE" original.json
python3 - <<'PY2'
import json,os
p=os.environ['MOCK_STATE'];d=json.load(open(p));a=d['releases']['android-latest']['assets']['minternet-android-update.json'];f=json.loads(bytes.fromhex(a['hex']));f['sha256']='0'*64;a['hex']=json.dumps(f).encode().hex();json.dump(d,open(p,'w'))
PY2
cp "$MOCK_STATE" bad-hash-state.json
if bash native/android/scripts/publish-android-release.sh; then exit 1; fi
cmp "$MOCK_STATE" bad-hash-state.json
echo 'PASS missing feed, candidate/predecessor signer mismatch, and forged feed hash fail closed with zero release mutation'
