# Minternet SUR UI-only candidate (not a release)

The existing Android APK is the full browser shell and must remain the installed product. The trusted shared desktop-style chrome is rendered by a separate asset-only WebView at `https://appassets.androidplatform.net/assets/chrome/index.html`; remote browsing tabs never receive its `MinternetAndroid` message listener. PrivateActivity has its own process and WebView data directory. These boundaries, the native Chromium/WebView engine, tab state, permissions, download handling, private resets, and cross-process APK update reservation must not be altered by a SUR skin.

## Implemented here
- `theme-contract.mjs` is a reference validation contract for a bounded ECDSA P-256 signed, canonical JSON **declarative theme**. It accepts only four hex colors and three bounded numeric geometry values. No script, raw CSS or HTML, URL, file path, selector, image resource, or browser action can be provided. Compatible native version, app/channel, monotonic sequence and expiry are checked.
- `theme-contract.test.mjs` uses freshly generated fixture keys only. Run `node --test sur/ui/theme-contract.test.mjs`.
- This is not wired into either browser WebView. There is intentionally no public release, production key, or manifest route yet.

## Native integration gates
1. Compile the strict equivalent parser/verifier and pinned public key into the native APK. Fetch a bounded manifest from one native-pinned HTTPS URL on launch/resume when due; no WebView/network fetch, no cookie forwarding, no browsing-state access. 304 and backoff/charging policy are enforced natively.
2. Preserve a previously verified theme and monotonic sequence in app-private storage, using atomic write and explicit provisional/healthy state. Do not write to private browsing storage; private browser receives immutable verified theme tokens at its own next start.
3. Apply normalized primitives using fixed bundled renderer operations, not eval of remote source, dynamic WebView loading, stylesheet injection, or string concatenation into CSS. For accessibility retain clipping/hit-testing bounds and native fallback; CSS settings need native APK changes when new semantics are required.
4. Apply only at a new chrome startup while no browsing session is interrupted. Test failed render/rollback with actual factory chrome.
5. Test a clean emulator/profile using synthetic fixture pages, never a user's browser state: actual launch, two separate normal/private processes, bridge absence in remote content, no normal/private cross-state, existing native idle updater (no update while a browser window is open), role/permission/download behavior, and valid/corrupt/stale theme transitions. No public APK or manifest until these pass.
6. Browser engine, Java/Rust or OS integration, privileged bridge command changes, authentication/sync, extension capability, media/permissions, private data partitioning and native security patches always require the existing signed native APK delivery lane (or appropriate OS-native package); they are never SUR theme assets.

No browser features or production main are changed by this branch.
