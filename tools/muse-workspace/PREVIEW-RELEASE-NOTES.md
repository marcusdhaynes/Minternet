Optional Windows x64 preview. **Unsigned**; not a normal Minternet release, not latest, and not offered by the normal updater.

- Actual official Muse from Meta installs in a separate app-owned Chromium (CEF) workspace. Genuine side panel and vendor Sign in screen verified. No private account login or authenticated Muse behavior tested.
- Exact native Minternet executable compiled and verified in disposable runner; real native consent broker start/Disconnect/Disable/Remove verified, existing regular page and private/Tor tab flags and geometry preserved. Manual Extensions picker/import UI not fully qualified.
- Workspace-only .mext uses separate package storage and does not migrate or expose existing Minternet WebView2 tabs/profiles. Native messaging is blocked pending vendor-specific qualification.
- Optional component is approximately 198 MB compressed. Use the hash-pinned offline Install-MuseWorkspace.ps1 helper only under ordinary Windows execution policy; it needs no administrator access and modifies only the public engine ACL. Never run preview concurrently with normal Minternet. Normal lightweight importer update is preferable when available.
- See PREVIEW-READ-ME.txt and SHA256SUMS.txt before using any asset. CEF license and notices included. Official vendor extension itself is not bundled.
