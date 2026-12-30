# Muse one-time setup qualification (not a production deployment)

Goal: users do not run PowerShell, SSH, Docker, DNS or certificate commands, and do not install another browser engine. The Minternet operator deploys the small relay once. Users connect Muse through a normal trusted browser-chrome panel.

The intended flow:
1. Click Connect Muse. A separately authenticated owner enrollment grant authorizes only that owner's pairing. Native setup creates distinct random device and connector credentials, registers only their digests and stores the device credential in the OS-protected store. No server configuration by the user.
2. The official Muse site opens. Copy the one-time connection key into Muse's official connector credential form. Never enter it in assistant chat. A credential-only connector confirmation enables the connected indicator automatically; it grants no tab access.
3. Select the ordinary tab to share locally. End sharing at any time. Navigation, tab changes, expiration and private/Tor mode terminate the grant. Pairing does not give remote access to other tabs/accounts. Disconnect revokes the role credentials and leases.
4. On restart, only the owner whose authenticated identity matches the enrolled device can restore connection status. At no point are global account passwords, raw profile data or unrelated browsing exported.

The code here qualifies the user flow, distinct credentials and owner/account isolation using an explicitly supplied verified-owner adapter. It is not mounted on the public relay or released in normal Minternet. The fixture model is not a real identity service, persistent encrypted pairing database or complete native enrollment adapter. Production requires: registered official identity flow for the isolated enrollment service; persistent bounded digest store and revocation semantics; native-only OS credential storage and trusted chrome adapter; rate-limited HTTPS endpoints with automatic TLS renewal and monitoring; actual vendor connector consent/confirmation. No undocumented Muse APIs or proprietary extension internals used.

Run: `node --test qualification/muse-onboarding/*.test.cjs`. Eight tests cover auth, role isolation, replay/expiry, capacity, revocation, automatic reconnect status, vault failure and trusted local UI gestures.
