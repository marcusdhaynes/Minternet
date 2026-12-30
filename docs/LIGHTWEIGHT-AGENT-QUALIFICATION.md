# Lightweight agent control qualification (not a production integration)

Do not install or ship a second browser engine. The Windows host can call Chromium DevTools methods directly through the WebView2 COM interface, without a TCP debugging endpoint or external Chromium executable. Independent browser controls should be routed through Minternet's own browser command model rather than browser-vendor APIs that do not exist in WebView2.

## Native proof
The test in `tests/native-agent-qualification/qualify.ps1` uses only two disposable system WebView2 controls, their own temporary profile and synthetic HTML. Microsoft's WebView2 SDK is a **test-only dependency**, not an app bundle. On Windows runtime 159.0.4402.78 it passed 11 checks: render, button and input AX semantics, DOM discovery, actual typed text and trusted mouse event, second-controller isolation, scroll, frame inventory, screenshot fallback, and absence of a debugging port. No live Minternet profile or account was opened.

## Protocol
`src/core/agent-session.cjs` contains a local, transport-independent capability gate. It binds a local owner grant to a single normal HTTPS tab, controller identity and navigation generation, with an expiration. It rejects private/Tor/secret/locked tabs, stale documents, unrecognized operations and unapproved actions. `src/core/agent-cdp-adapter.cjs` contains a narrow internal CDP mapping; the native host **must** enforce the same binding immediately before every COM invocation, filter sensitive content, and revoke on navigation, tab switch or user request. This prototype does not expose a network port, an arbitrary CDP command, shell execution, password vault, or provider credentials. No automatic external connectors or transmission of page data.

## Remaining gates
- Bind the adapter to the actual Tauri WebView controller with a native UI-thread dispatcher and document-generation checks, including a revocation barrier.
- Provide owner-controlled extension UI and a supported authenticated Muse private connector. Do not modify or impersonate vendor extension code.
- Qualify the actual packaged Minternet, independent normal tabs, browser chrome, iframe handling, dynamic target changes, abort/revocation, sensitive operations and no private-mode data access.
- Validate actual Arlo signed-in interoperability under the official connector contract; direct host support does not establish that the existing proprietary Muse Chrome extension supports WebView2.
- No production deployment until real integration and regression qualification pass.

References: Microsoft's [WebView2 CDP guidance](https://learn.microsoft.com/en-us/microsoft-edge/webview2/how-to/chromium-devtools-protocol), [Meta connector guidelines](https://platform.muse.ai/docs), [Meta custom connectors](https://www.meta.com/en-gb/help/superintelligence/1687253048996149/).

## Native Rust lab (round 2)
The actual Tauri host now contains a compile-time-disabled `lightweight-agent-lab` feature with direct WebView2 COM dispatch, no auxiliary runtime. It pins the selected controller and URL, invalidates on navigation/reload/controller creation/tab switching, validates the native Source before each dispatch, performs only fixed CDP methods, rejects unapproved mutations, and checks the approved element's semantic name/role again before acting. Tokens and grants are memory-only; no network listener or external client is enabled. Ordinary release builds do not compile these commands. The host-side Rust gate passed eight isolated compiled tests; the exact COM code type-checked against real Windows WebView2 bindings with a compile-only Tauri API harness. A full Windows cross-target check on Linux stopped at an existing C dependency because MSVC `lib.exe` is unavailable. This does not establish actual packaged Minternet qualification. The new compile-only CI fixture may run on an ephemeral qualification ref, never packages or publishes, and is not intended for canonical main. Actual Meta connector authentication, user-interface authorization, and end-to-end verification remain open.
