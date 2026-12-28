'use strict';
const {test}=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const source=file=>fs.readFileSync(path.join(__dirname,'..',file),'utf8');
const native=source('native/desktop/src-tauri/src/main.rs');
const transport=source('native/desktop/src-tauri/src/tor_transport.rs');
const cargo=source('native/desktop/src-tauri/Cargo.toml');
const app=source('ui/app.js');
const html=source('ui/index.html');
test('1. Native desktop embeds Arti, not a Tor shell or informational mock',()=>{
 assert.match(cargo,/arti-client\s*=\s*\{/);
 assert.match(native,/mod tor_transport;/);
 assert.match(native,/if name=="tor"\s*\{/);
 assert.match(native,/tor_transport::prepare\(id\)\.await/);
});
test('2. Tor network bootstraps before opening the browser tab',()=>{
 assert.match(transport,/TorClient::builder\(\)\.config\(config\)/);
 assert.match(transport,/bootstrap_behavior\(BootstrapBehavior::Manual\)/);
 assert.match(transport,/create_unbootstrapped_async\(\)\.await/);
 assert.match(transport,/timeout\(Duration::from_secs\(150\),client\.bootstrap\(\)\)/);
 assert.match(transport,/bootstrap timed out \(no direct browsing fallback\)/);
 assert.match(native,/if let Err\(error\)=tor_transport::prepare\(id\)\.await/);
 assert.match(native,/return Err\(error\)/);
});
test('3. Every Tor tab has its own isolated Tor client and SOCKS listener',()=>{
 assert.match(transport,/client\.isolated_client\(\)/);
 assert.match(transport,/TcpListener::bind\(\("127\.0\.0\.1",0\)\)/);
 assert.match(transport,/struct TabProxy/);
 assert.match(transport,/proxy_url\(id:u32\)/);
});
test('4. SOCKS proxy forwards domain requests using Arti, never host DNS',()=>{
 assert.match(transport,/header\[3\]!=3/);
 assert.match(transport,/client\.connect\(\(domain\.as_str\(\),port\)\)/);
 assert.doesNotMatch(transport,/lookup_host\(|getaddrinfo\(|ToSocketAddrs|std::net::TcpStream::connect/);
});
test('5. A missing Tor listener blocks navigation instead of returning direct routing',()=>{
 assert.match(transport,/Tor proxy not ready: navigation blocked/);
 assert.match(native,/\.proxy_url\(tor_transport::proxy_url\(id\)\?\)/);
 assert.match(native,/if let Err\(error\)=tor_transport::prepare\(id\)\.await/);
});
test('6. Tor browsing is private and has its own WebView data directory',()=>{
 assert.match(native,/let id=b\.add\(true\)\?/);
 assert.match(native,/tab\.tor=true/);
 assert.match(native,/\.incognito\(private\)/);
 assert.match(transport,/tor-ephemeral-profiles/);
 assert.match(native,/if !private && !tor && !secret && extensions::any_enabled\(app\)/);
});
test('7. New context-menu and background tabs inherit Tor instead of leaking directly',()=>{
 assert.match(native,/let tor=original\.tor/);
 assert.match(native,/let tor=b\.tabs\.iter\(\)\.find\(\|t\|t\.id==opener\)/);
 assert.match(native,/if tor\{prepare_new_tor_tab\(&app,new_id\)\.await\?;\}/);
 assert.match(native,/if tor\{prepare_new_tor_tab\(&app,id\)\.await\?;\}/);
});
test('8. Tor-linked normal browser windows and auth popups are blocked',()=>{
 assert.match(native,/if source\.is_some_and\(\|tab\|tab\.tor\)/);
 assert.match(native,/if tor\{return NewWindowResponse::Deny;\}/);
 assert.match(native,/if original\.tor\{return Err\("Tor popup blocked/);
});
test('9. Tor does not silently degrade when duplicated or privacy switched',()=>{
 assert.match(native,/browser\.add\(private \|\| tor\)\?/);
 assert.match(native,/if t\.secret_id\.is_some\(\)\|\|t\.tor\{return Err/);
 assert.match(native,/if tab\.secret_id\.is_some\(\)\|\|tab\.tor\{return Err/);
});
test('10. Tor sessions remain excluded from synced and persistent regular sessions',()=>{
 assert.match(native,/filter\(\|t\|!t\.private/);
 assert.match(native,/filter\(\|tab\|!tab\.private/);
 assert.match(native,/if tab\.private\|\|tab\.secret_id\.is_some\(\)/);
});
test('11. Tor mode is clearly labelled and does not fetch favicons directly',()=>{
 assert.match(html,/Open New Tor Tab \(Tor-routed; not Tor Browser\)/);
 assert.match(app,/if\(tab\.tor\)\{/);
 assert.match(app,/slot\.textContent='🧅'/);
 assert.doesNotMatch(app,/mark\.className='tab-tor-mark'/);
 assert.match(app,/Tor-routed tab; not equivalent to Tor Browser/);
});
test('12. Tor microphone and camera access are denied while ordinary sites retain native prompts',()=>{
 assert.match(native,/PermissionKind::Microphone \| PermissionKind::Camera if tor/);
 assert.match(native,/PermissionKind::Microphone \| PermissionKind::Camera =>/);
});

test('13. Native bookmark icon helpers reject onion-site URLs and Tor-active bypass',()=>{
 assert.match(native,/host\.ends_with\("\.onion"\)/);
 assert.match(native,/if tor_active\{return Err\("Direct icon lookups are blocked while Tor is active"/);
 assert.match(native,/if tor_active\{return Err\("Direct site metadata lookups are blocked while Tor is active"/);
});
test('14. Bookmark bar avoids chrome-origin icon requests while Tor is active',()=>{
 const bar=source('ui/bookmark-ui.js');
 assert.match(bar,/if\(torBookmarkMode\)return Promise\.resolve\(\[\]\)/);
 assert.match(bar,/if\(torBookmarkMode\)return;/);
 assert.match(bar,/pendingIconRequests\.clear\(\)/);
 assert.match(bar,/if\(torBookmarkMode&&!thumbs\.has\(value\)\)/);
});

test('15. Tor rejects direct loopback and local top-level requests',()=>{
 assert.match(transport,/pub fn safe_top_level\(url:&tauri::Url\)/);
 assert.match(native,/if tor && matches!\(url\.scheme\(\),"http"\|"https"\)/);
 assert.match(native,/!tor_transport::safe_top_level\(&url\)/);
 assert.match(native,/tor_transport::proxy_url\(id\)\?;/);
});
test('16. The WebView2 Tor proxy explicitly removes Chromium implicit loopback bypass',()=>{
 assert.match(native,/--proxy-server=\{\}/);
 assert.match(native,/--proxy-bypass-list=<-loopback>/);
 assert.match(native,/force-webrtc-ip-handling-policy=disable_non_proxied_udp/);
});
test('17. Tor tabs use process-specific ephemeral WebView profiles',()=>{
 assert.match(transport,/static SESSION_TAG:/);
 assert.match(transport,/OsRng\.fill_bytes\(&mut random\)/);
 assert.match(transport,/ensure_profile\(&root,std::process::id\(\),session_tag\(\),id\)/);
 assert.match(source('native/desktop/src-tauri/src/tor_profile_cleanup.rs'),/session-\{pid\}-\{tag\}/);
 assert.match(transport,/cleanup_profile\(app,id\)/);
});
test('18. Closing Tor tab disconnects streams and best-effort cleans the profile',()=>{
 assert.match(transport,/proxy\.shutdown\.send\(true\)/);
 assert.match(transport,/session_shutdown\.changed\(\)\.await/);
 assert.match(transport,/tor_profile_cleanup::cleanup_tab\(&root,pid,&tag,id\)/);
 assert.match(source('native/desktop/src-tauri/src/tor_profile_cleanup.rs'),/fs::remove_dir_all\(path\)/);
});
test('19. Tor document-start script disables potentially identifying WebRTC and privileged APIs',()=>{
 assert.match(native,/tor-site-hardening\.js/);
 const script=source('ui/tor-site-hardening.js');
 assert.match(script,/RTCPeerConnection/);
 assert.match(script,/getUserMedia/);
 assert.match(script,/getDisplayMedia/);
});

test('20. New Tor identity closes previous Tor views and circuits without touching normal tabs',()=>{
 assert.match(native,/if name=="tor-new-identity"/);
 assert.match(native,/browser\.tabs\.retain\(\|tab\|!tab\.tor\)/);
 assert.match(native,/for id in &ids\{tor_transport::release\(&app,\*id\);\}/);
 assert.match(native,/prepare_new_tor_tab\(&app,new_id\)\.await/);
});
test('21. New identity and fresh-tab actions are available from custom Tor menu',()=>{
 assert.match(app,/torButton\.addEventListener\('contextmenu'/);
 assert.match(app,/New Identity · Close All Tor Tabs/);
 assert.match(app,/Open Site in Fresh Tor Tab/);
 assert.match(app,/torMenu\.setAttribute\('role','menu'\)/);
});

test('22. Tor readiness reports current bootstrap condition, not merely a cached client',()=>{
 assert.match(transport,/client\.bootstrap_status\(\)/);
 assert.match(transport,/status\.ready_for_traffic\(\)/);
 assert.match(transport,/bootstrapProgressPercent/);
 assert.doesNotMatch(transport,/"bootstrapped":CLIENT\.get\(\)\.is_some\(\)/);
});
test('23. Ordinary tab closes do not spawn Tor profile cleanup threads',()=>{
 assert.match(transport,/if removed\{cleanup_profile\(app,id\);\}/);
});

test('24. Onion destinations cannot navigate through ordinary system DNS',()=>{
 assert.match(native,/Onion addresses require an isolated Tor tab/);
 assert.match(native,/if !tor && url\.host_str\(\)\.is_some_and/);
});
test('25. Bare onion URLs default to HTTP only inside Tor and can be duplicated',()=>{
 assert.match(native,/let is_bare_onion=active_is_tor/);
 assert.match(native,/format!\("http:\/\/\{onion\}"\)/);
 assert.match(native,/tor && parsed\.scheme\(\)=="http"/);
});

test('26. The native executable has a real Tor-network test, not only source assertions',()=>{
 const probe=source('native/desktop/src-tauri/src/tor_live_probe.rs');
 assert.match(native,/--minternet-tor-transport-smoke/);
 assert.match(probe,/super::tor_transport::prepare\(SMOKE_ID\)/);
 assert.match(probe,/https:\/\/check\.torproject\.org\/api\/ip/);
 assert.match(probe,/check\.get\("IsTor"\)/);
 assert.match(probe,/Some\(true\)/);
});
test('27. The live transport test requires a genuine v3 onion response through socks5h',()=>{
 const probe=source('native/desktop/src-tauri/src/tor_live_probe.rs');
 assert.match(probe,/duckduckgogg42xjoc72x3sjasowoarfbgcmvfimaftt6twagswzczad\.onion/);
 assert.match(probe,/socks5h:\/\/127\.0\.0\.1:/);
 assert.match(probe,/socks_deny_local\(port\)\.await/);
 assert.match(probe,/if !\(200\.\.500\)\.contains\(&status\)/);
});
test('28. Native WebView2 probe checks an actual website Tor verdict and absent peer connections',()=>{
 assert.match(native,/--minternet-tor-browser-smoke/);
 assert.match(native,/document\.body\?\.innerText/);
 assert.match(native,/data\?\.IsTor===true/);
 assert.match(native,/typeof RTCPeerConnection==='undefined'/);
 assert.match(native,/if proof==3/);
});
test('29. GitHub executes live Tor tests with independent failing jobs',()=>{
 const workflow=source('.github/workflows/tor-live-security.yml');
 assert.match(workflow,/windows-real-tor:/);
 assert.match(workflow,/linux-real-tor:/);
 assert.match(workflow,/--minternet-tor-transport-smoke/);
 assert.match(workflow,/--minternet-tor-browser-smoke/);
 assert.match(workflow,/Get-DnsClientCache/);
 assert.doesNotMatch(workflow,/continue-on-error:\s*true/);
});
test('30. Runtime report distinguishes Tor routing from Tor Browser equivalence',()=>{
 const docs=source('docs/TOR.md');
 assert.match(docs,/not Tor Browser/i);
 assert.match(docs,/packet.capture|network capture/i);
});

test('31. Tor hardening runs inside all frames, not only the top-level document',()=>{
 assert.match(native,/initialization_script_for_all_frames\(include_str!\("\.\.\/\.\.\/\.\.\/\.\.\/ui\/tor-site-hardening\.js"\)\)/);
});

test('32. Tor tabs use the normal tab width and one onion glyph, including blank tabs',()=>{
 const groups=source('ui/tab-group-ui.js');
 const css=source('ui/styles.css');
 const tor=app.slice(app.indexOf('function renderSiteIcon('),app.indexOf('// Split pane icons'));
 assert.match(tor,/if\(tab\.tor\)\{/);
 assert.ok(tor.indexOf('if(tab.tor)')<tor.indexOf('minternet-new-tab-icon'));
 assert.match(groups,/tab\.private,tab\.tor,tab\.pinned/);
 assert.match(css,/\.tab\.tor-tab:not\(\.pinned-tab\)/);
 assert.match(css,/width:var\(--minternet-regular-tab-width\)!important/);
});
test('33. Address bar focus halo cannot flicker with site/chrome focus handoffs',()=>{
 const css=source('ui/styles.css');
 assert.match(css,/\.address-wrap:focus-within\s*\{[^}]*border-color: var\(--line\);/);
 assert.doesNotMatch(css,/\.address-wrap:focus-within\s*\{[^}]*0 0 0 1px/);
});

test('34. Lost SOCKS listeners are recreated on navigation without direct fallback',()=>{
 assert.match(native,/async fn restore_tor_proxy\(/);
 assert.match(native,/let listener_alive=tor_transport::proxy_url\(id\).is_ok\(\)/);
 assert.match(native,/tor_transport::network_ready\(\)/);
 assert.match(native,/tor_transport::prepare\(id\).await.map_err/);
 assert.match(native,/if tab.view==old_view\{tab.view=None;\}/);
 assert.match(native,/restore_tor_proxy\(&app,id,false\).await\?/);
 assert.match(native,/"navigate"\|"activate"\|"reload-tab"\|"back"\|"forward"/);
 assert.match(native,/if name=="tor-reconnect"/);
 assert.match(app,/action:'tor-reconnect',requiresTor:true/);
 assert.match(transport,/static PREPARE_GATE:/);
 assert.match(transport,/client\.bootstrap\(\)/);
 assert.match(transport,/Tor proxy not ready: navigation blocked/);
});
test('35. Real transport smoke injects a stopped Tor listener and checks recovery',()=>{
 const probe=source('native/desktop/src-tauri/src/tor_live_probe.rs');
 assert.match(transport,/fn interrupt_listener_for_smoke\(/);
 assert.match(transport,/--minternet-tor-transport-smoke/);
 assert.match(probe,/interrupt_listener_for_smoke\(SMOKE_ID\)/);
 assert.match(probe,/Tor SOCKS listener restored after injected failure/);
 assert.match(probe,/socks_deny_local\(recovered.port\(\)/);
});


test('36. Bootstrap retries preserve authenticated client state, report real progress and suspend idle network work',()=>{
 assert.match(transport,/CLIENT.get_or_try_init/);
 assert.match(transport,/status.blocked\(\).map\(\|b\|b.kind\(\).to_string\(\)\)/);
 assert.match(transport,/client.set_dormant\(DormantMode::Normal\)/);
 assert.match(transport,/client.set_dormant\(DormantMode::Soft\)/);
 assert.match(transport,/TorClientConfigBuilder::from_directories\(root.join\("state"\),root.join\("cache"\)\)/);
});
test('Explicit Tor browser verdict separates a missing body from a negative exit or exposed WebRTC',()=>{
 const vm=require('node:vm');
 const match=native.match(/r#"\(\(\)=>\{\s*if\(location\.protocol!==.*?\}\)\(\)"#/s);
 assert.ok(match,'exact native diagnostic script');
 const js=match[0].slice(3,-2);
 const probe=(body,rtc=false,host='check.torproject.org')=>vm.runInNewContext(js,{
   location:{protocol:'https:',host,pathname:'/api/ip'},
   document:{body:{innerText:body}},
   ...(rtc?{RTCPeerConnection:function(){}}:{})
 });
 assert.equal(probe('{"IsTor":true}'),3);
 assert.equal(probe('{"IsTor":false}'),2);
 assert.equal(probe('{"IsTor":true}',true),1);
 assert.equal(probe('{"IsTor":false}',true),0);
 assert.equal(probe(''),8);
 assert.equal(probe('error document',true),9);
 assert.equal(probe('{"IsTor":"true"}'),11);
 assert.equal(probe('{"IsTor":true}',false,'example.com'),12);
});

test('Tor blocks privileged navigator prototype getters and legacy methods without modifying other renderer contexts',async()=>{
 const vm=require('node:vm');
 const script=source('ui/tor-site-hardening.js');
 const sandbox=vm.createContext({DOMException,Promise});
 const proof=vm.runInContext(`(()=>{
   class MediaDevices { getUserMedia(){return 'camera'} getDisplayMedia(){return 'screen'} enumerateDevices(){return ['device']} }
   class Navigator { get mediaDevices(){return this.media} get geolocation(){return 'location'} get credentials(){return 'token'} get usb(){return 'device'} getUserMedia(){return 'legacy'} }
   const navigator=new Navigator();navigator.media=new MediaDevices();
   const context={navigator,window:{RTCPeerConnection:function(){},WebTransport:function(){}}};
   return {context,Navigator,MediaDevices};
 })()`,sandbox);
 assert.equal(proof.context.navigator.geolocation,'location');
 sandbox.navigator=proof.context.navigator;sandbox.window=proof.context.window;
 vm.runInContext(script,sandbox);
 assert.equal(sandbox.window.RTCPeerConnection,undefined);
 assert.equal(sandbox.window.WebTransport,undefined);
 for(const key of ['mediaDevices','geolocation','credentials','usb','getUserMedia']){
   assert.equal(sandbox.navigator[key],undefined);
   const descriptor=Object.getOwnPropertyDescriptor(proof.Navigator.prototype,key);
   assert.equal(descriptor.value,undefined);
   assert.equal(descriptor.configurable,false);
 }
 await assert.rejects(proof.MediaDevices.prototype.getUserMedia(),e=>e.name==='NotAllowedError');
});
test('Tor has DNS resolver fail-closed policy, all native permission denial, and independent actual renderer canaries',()=>{
 assert.match(native,/--host-resolver-rules=.*MAP \* ~NOTFOUND, EXCLUDE 127\.0\.0\.1/);
 assert.match(native,/_ if tor=>PermissionResponse::Deny/);
 assert.match(transport,/valid_destination\(url\.host_str\(\)\.unwrap_or_default\(\)\)/);
 assert.match(transport,/\.home\.arpa/);
 assert.match(native,/Tor renderer connected directly to synthetic loopback canary/);
 const workflow=source('.github/workflows/tor-live-security.yml');
 assert.match(source('scripts/tor-webview-qualified.sh'),/real WebKitGTK Tor exit confirmed/);
 assert.match(workflow,/tor-webview-qualified\.sh/);
 assert.match(source('.github/workflows/native-unix.yml'),/Require Tor renderer proof/);
 assert.match(source('.github/workflows/native-windows.yml'),/Require real Tor renderer safety proof/);
 assert.match(workflow,/synthetic loopback canary observed zero connections/);
});

test('Tor cannot obtain a secondary media permission, media telemetry, or external native context action',()=>{
 assert.match(native,/if !tor\{media_devices::attach\(app,id,&created,private\);\}/);
 assert.match(native,/if tab\.tor\{return Err\("Media permissions are blocked in Tor tabs"/);
 assert.match(native,/if !tor\{media_devices::apply/);
 assert.match(native,/if !tor\{marmalade_watch::attach/);
 const menu=source('native/desktop/src-tauri/src/site_context_menu.rs');
 assert.match(menu,/if tor&&!matches!\(name\.to_ascii_lowercase/);
 assert.match(menu,/if !tor && unsafe\{args\.MenuItems/);
 assert.match(menu,/"tor":tor/);
 assert.match(source('ui/chrome-native-menu.js'),/!payload\.tor&&!hasNative\('openLinkInNewWindow'\)/);
});

test('Tor top-level site identity is bound before render and fresh tab required for address-bar cross-host navigation',()=>{
 assert.match(transport,/static SITES:/);
 assert.match(transport,/pub fn bind_site/);
 assert.match(transport,/Some\(_\)=>Err\("Use a fresh Tor tab/);
 assert.match(transport,/pub fn allows_site_navigation/);
 assert.match(transport,/state\.get\(&id\)==Some\(&key\)/);
 assert.match(native,/tor_transport::bind_site\(id,target\)\?/);
 assert.match(native,/!tor_transport::allows_site_navigation\(id,&url\)/);
 assert.match(native,/tor_transport::needs_fresh_site\(opener,target\)\?/);
 assert.match(native,/Different site opened in a fresh isolated Tor tab/);
 assert.match(app,/minternet:tor-site-boundary/);
});

test('blocked Tor redirect requires a deliberate one-use native choice; no automatic new tab',()=>{
 assert.match(transport,/const PENDING_SITE_LEASE:Duration=Duration::from_secs\(60\)/);
 assert.match(transport,/if state\.contains_key\(&id\)\{return None;\}/);
 assert.match(transport,/candidate\.token!=token/);
 assert.match(native,/if name=="tor-open-blocked-site"/);
 assert.match(native,/b\.active_id!=source/);
 assert.match(native,/tor_transport::take_blocked_site\(source,token\)\?/);
 assert.match(app,/if\(!event\.isTrusted\)return/);
 assert.match(html,/id="torBoundaryAction"/);
});

test('native release gates require real cookie/local/session isolation and deliberate fresh-site routes',()=>{
 const probe=source('native/desktop/src-tauri/src/tor_boundary_probe.rs');
 for(const text of ['cookie','localStorage','sessionStorage','distinct_ports','Cross-profile synthetic storage leak','A blocked redirect opened a tab without approval','New Identity retained an old Tor listener'])assert.ok(probe.includes(text));
 assert.match(native,/tor-boundary-smoke-step/);
 assert.match(native,/await step\('address-bar-fresh'\)/);
 assert.match(native,/await call\('tor-open-blocked-site'/);
 assert.match(source('.github/workflows/native-windows.yml'),/scripts\/tor-boundary-qualified\.ps1/);
 assert.match(source('.github/workflows/native-unix.yml'),/scripts\/tor-deb-qualified\.sh/);
 assert.match(source('scripts/tor-deb-qualified.sh'),/tor-webview-qualified\.sh "\$candidate"\nbash \.\.\/\.\.\/scripts\/tor-boundary-qualified\.sh "\$candidate"\n\[\[ "\$\(sha256sum "\$candidate"/);
 assert.match(source('.github/workflows/tor-live-security.yml'),/scripts\/tor-boundary-qualified\.sh/);
 assert.match(probe,/RUNNER_ENVIRONMENT/);
});

test('Tor profile cleanup is app-owned, pid-scoped, conservative and never deletes legacy or normal profiles',()=>{
 const cleanup=source('native/desktop/src-tauri/src/tor_profile_cleanup.rs');
 assert.match(cleanup,/const MARKER:&str="\.minternet-tor-ephemeral-v1"/);
 assert.match(cleanup,/session-\{pid\}-\{tag\}/);
 assert.match(cleanup,/if pid==current\|\|live\(pid\)/);
 assert.match(cleanup,/metadata\.file_type\(\)\.is_file\(\)/);
 assert.match(cleanup,/if !tab_name\(name\)\|\|!directory/);
 assert.match(cleanup,/metadata\.file_attributes\(\)&0x400==0/);
 assert.match(cleanup,/windows_junction_is_not_followed_or_deleted_as_owned_profile/);
 assert.ok(cleanup.indexOf('for tab in tabs{remove(&tab)?;}')<cleanup.indexOf('fs::remove_file(session.join(MARKER))'));
 assert.match(cleanup,/actual_process_exit_and_crash_recovery_leave_ordinary_data_intact/);
 assert.match(cleanup,/actual_windows_file_lock_keeps_owner_marker_until_unlocked/);
 assert.match(cleanup,/top_level_symlink_is_retained_and_nested_symlink_never_deletes_target/);
 assert.match(transport,/try_exists\(\)\.unwrap_or\(true\)/);
 assert.match(native,/tor_transport::cleanup_dead_profiles\(app.handle\(\)\)/);
 const close=native.slice(native.indexOf('tauri::WindowEvent::CloseRequested { .. }'),native.indexOf('tauri::WindowEvent::Focused(true)',native.indexOf('tauri::WindowEvent::CloseRequested { .. }')));
 assert.match(close,/filter\(\|tab\|tab\.tor\)/);
 assert.match(close,/tor_transport::release\(&handle,id\)/);
});

test('actual packaged Tor browser must prove renderer fail-closed on listener loss then reconnect',()=>{
 const loss=source('native/desktop/src-tauri/src/tor_loss_probe.rs');
 assert.match(loss,/RUNNER_ENVIRONMENT/);
 assert.match(loss,/ConnectionRefused/);
 assert.match(loss,/cache:'no-store'/);
 assert.match(loss,/redirect:'manual'/);
 assert.match(loss,/timeout is not proof/);
 assert.match(loss,/verdict!=\(if expect_online\{1\}else\{3\}\)/);
 assert.match(loss,/canary.accept|l.accept/);
 assert.match(loss,/name:'tor-reconnect'/);
 for(const path of ['.github/workflows/native-windows.yml','.github/workflows/tor-live-security.yml','scripts/tor-webview-qualified.sh']){
  assert.match(source(path),/disconnected renderer rejected fresh fetch and zero canary connections; explicit reconnect authenticated Tor exit/);
 }
});

test('Tor recovery never reuses a Windows profile for a new proxy generation',()=>{
 assert.match(transport,/generation:format!/);
 assert.match(transport,/ensure_generation\(&tab,&generation\)/);
 assert.match(source('native/desktop/src-tauri/src/tor_profile_cleanup.rs'),/each_proxy_generation_stays_within_owned_tab/);
 assert.match(native,/Tor recovery old controller still registered/);
 assert.match(native,/stop_proxy_preserve_identity\(id\)/);
 assert.match(source('native/desktop/src-tauri/src/tor_loss_probe.rs'),/Recovery reused previous Tor proxy generation/);
});
