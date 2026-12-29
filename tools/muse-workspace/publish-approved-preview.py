import pathlib,os,hashlib,json,subprocess,time,urllib.request
root=pathlib.Path(os.environ["RUNNER_TEMP"])/"release-preview"
tag="muse-workspace-preview-0.1.0-cef156"
repo="marcusdhaynes/Minternet"
target="85ac7ab0610500f1adfd5df7a81e812380a24f2f"
assert os.environ.get("GITHUB_REF")=="refs/heads/muse-approved-preview-publication-20261229"
def sha(file):
    with open(file,"rb") as f:return hashlib.file_digest(f,"sha256").hexdigest()
expected={
"candidate-checksums.json":"d345f91d602b8497937bd67098bd056e941b10a3cfa0c6098cf52d2f003c2a09",
"CEF-AND-WORKSPACE-NOTICE.txt":"038e841ea72d7fc4fae244f18b25285b1c03f5064e41717ad2e250638de36662",
"CEF-LICENSE.txt":"2e69c36a7eaa4fa153426eab635c607ea0356cbc7a68a70f42a49e8ab8eb8106",
"Install-MuseWorkspace.ps1":"398ea0ece5177bd3f59e04b32326d29dd6d6c5f2a66066e8458330f1067d347c",
"Minternet-Muse-Workspace-Preview-UNSIGNED.exe":"354051b5018d08a78f96656bc7d10641562f357c9290aa38484100cf0ab29406",
"MuseWorkspace-candidate.mext":"8d147a6bb4b060a48aafc948a8934ead2ef9930237049fd049e84cb6fcd29777",
"MuseWorkspace-engine-156.0.35-candidate.zip":"6afde0b45b26bf52cc0f03665eb55887aebfbe44edec1caa3a2bd12841e81496",
"PREVIEW-METADATA.json":"03fa49b876dc9a42aad935d818f68a83c7c0eb0e97caff27c08bf51e52a23736",
"PREVIEW-READ-ME.txt":"63fd6d9e731686b1a13a2ec147afb891a467643fd95bbbc01e963a98b93c8e74"}
assert set(x.name for x in root.iterdir())==set(expected)|{"SHA256SUMS.txt"}
sums={line.split("  ",1)[1]:line.split("  ",1)[0] for line in (root/"SHA256SUMS.txt").read_text().splitlines() if line.strip()}
assert sums==expected
for name,digest in expected.items():assert sha(root/name)==digest
metadata=json.loads((root/"PREVIEW-METADATA.json").read_text())
assert metadata["authenticodeStatus"]=="NotSigned" and metadata["latest"] is False and metadata["automaticUpdateFeed"] is False
def ghapi(path):return json.loads(subprocess.check_output(["gh","api",path],text=True))
assert ghapi("repos/"+repo+"/commits/"+target)["sha"]==target
# Never replace an existing release or tag.
existing=subprocess.run(["gh","release","view",tag,"--repo",repo],capture_output=True,text=True)
if existing.returncode==0:raise RuntimeError("Preview already exists; refuse replacement")
tagcheck=subprocess.run(["gh","api","repos/"+repo+"/git/ref/tags/"+tag],capture_output=True,text=True)
if tagcheck.returncode==0:raise RuntimeError("Preview tag already exists; refuse replacement")
before=ghapi("repos/"+repo+"/releases/latest")["tag_name"]
assert before!=tag and before.startswith("v")
notes=pathlib.Path(os.environ["GITHUB_WORKSPACE"])/"tools/muse-workspace/PREVIEW-RELEASE-NOTES.md"
subprocess.run(["gh","release","create",tag,"--repo",repo,"--target",target,"--prerelease","--latest=false","--title","Minternet Muse Workspace Preview 0.1.0 (Windows x64, unsigned)","--notes-file",str(notes)]+[str(root/name) for name in sorted(expected)]+[str(root/"SHA256SUMS.txt")],check=True)
release=ghapi("repos/"+repo+"/releases/tags/"+tag)
assert release["prerelease"] is True and release["draft"] is False and release["target_commitish"]==target
assets={a["name"]:a for a in release["assets"]}
assert set(assets)==set(expected)|{"SHA256SUMS.txt"}
for name,a in assets.items():
    assert a["size"]==(root/name).stat().st_size
    url=a["browser_download_url"]
    assert url=="https://github.com/"+repo+"/releases/download/"+tag+"/"+name
    # Public download, not a token-authenticated asset endpoint.
    last=None
    for _ in range(3):
        try:
            with urllib.request.urlopen(url,timeout=70) as response:
                digest=hashlib.sha256();size=0
                while True:
                    block=response.read(1024*1024)
                    if not block:break
                    digest.update(block);size+=len(block)
            assert size==a["size"] and digest.hexdigest()==sha(root/name)
            last=None;break
        except Exception as e:last=e;time.sleep(3)
    if last:raise RuntimeError("Public download verification failed for "+name+": "+str(last))
    print("PUBLIC VERIFIED "+name+" "+str(a["size"])+" "+sha(root/name),flush=True)
after=ghapi("repos/"+repo+"/releases/latest")["tag_name"]
assert after!=tag and after.startswith("v")
with urllib.request.urlopen("https://marcusdhaynes.github.io/Minternet/update-feed.json?previewcheck="+str(int(time.time())),timeout=30) as r:
    feed=json.load(r)
assert tag not in json.dumps(feed)
print("PASS: public prerelease "+release["html_url"]+" target "+target+"; normal latest "+after+" (previous "+before+"); updater excludes preview",flush=True)
