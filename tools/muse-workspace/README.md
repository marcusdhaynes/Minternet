# Optional Chromium extension workspace for Muse

The workspace is a separate, app-owned Chrome-style CEF window. It cannot access existing WebView2 tabs, cookies, credentials, Tor or private tabs. The launcher is a separate `.mext`; the vendor extension is not bundled. Muse is installed through its official Chrome Web Store page, with the vendor's own permission prompt and sign-in. Workspace-only launcher manifests are strictly validated and stored outside WebView2's normal extension scan paths. Existing ordinary extensions keep their previous handling; workspace launchers do not migrate existing website views or dispatch native companion events to site tabs.

## Build and verification

Run `build_and_qualify.py` only on an isolated GitHub-hosted Windows runner with `MINTERNET_MUSE_BUILD=1`. It pins the official CEF SDK version, byte length, SHA-1 and SHA-256, retains its original license files and notice, creates a separately integrity-checked component archive and small .mext launcher, and verifies packaged process lifecycle. The .mext uses the existing explicit user-consented native companion broker. Its component inventory is compiled directly into the launcher; every component file is SHA-256 checked before launch, with rejection of unexpected files, hard links and reparse points. The component is never installed by default or downloaded automatically.

Release the two matching artifacts, their `SHA256SUMS.txt`, and the qualification and provenance metadata only via a separately approved immutable GitHub release. The existing Minternet Windows release channel provides SHA-256 checksums, not an Authenticode signature. Do not label this artifact code-signed unless a supported signer is independently verified. GitHub build provenance, if produced by an authorized release workflow, authenticates build origin but is not Windows code signing. Never add a signing key or incur signing cost for this optional component without approval.

## One-time installation

1. Download the matching component ZIP and .mext from the approved release, compare their SHA-256 hashes with the release sums, and extract the ZIP into `%LOCALAPPDATA%\Minternet-Muse-Workspace`. This creates the `engine-156.0.35` directory. Do not use an existing browser profile, and never overwrite a running engine.
2. In Minternet's Extensions manager, import the .mext package, enable it and click the explicit native companion Connect control. The launcher verifies its matching engine before opening the separate workspace. Disable/remove or pause closes the workspace process tree.
3. In the opened workspace, the official Muse Chrome Web Store page has Add to Chrome. Accept the vendor's real permission dialog to install official Muse. This is a one-time installation into the isolated profile.
4. Use the native Extensions toolbar menu and click Muse from Meta to open its real extension-owned side panel. Vendor sign-in is managed by Muse itself; no existing Minternet profile or credentials are transferred.

The app-specific policy path rejects stale/conflicting settings, blocks native messaging and allows intended Muse extension installation without altering Chrome/Edge policies. Generic native messaging is not exposed; a vendor-supplied native host would require separate, restricted qualification. Debugger and scripting APIs operate only inside the workspace, not existing WebView2 tabs. Genuine Muse side-panel, official installation, and persistence were qualified in clean Windows environments. Personal vendor login and authenticated behavior were not tested.

## Acceptance test

The isolated branch test must use the actual Minternet Extensions manager and native picker to import the .mext, confirm the user-facing separate-workspace disclosure, click Connect, install official Muse, see the vendor first-run panel, and confirm Disconnect/Disable/Remove stop the supervised runtime. No built artifact may be placed on the current auto-update feed or released as latest.
