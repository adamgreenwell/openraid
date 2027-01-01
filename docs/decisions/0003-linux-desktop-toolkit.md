# ADR 0003: Linux desktop client toolkit and v1 scope

**Status:** Accepted

**Owners:** Linux client maintainers

## Context

OpenRAID's Linux deliverables are `openraidctl`, the local control API, and, when the UI scope includes it, an unprivileged desktop client. The architecture leaves the Linux toolkit open between a native GTK4/libadwaita application and a shared Tauri-style web shell. The choice affects packaging on Ubuntu, accessibility, privilege separation, runtime dependencies, security surface, and long-term maintenance.

The CLI and local API are the foundation for automation and recovery. A GUI must never become the owner of storage policy or require elevated privileges for monitoring.

## Criteria

| Criterion | GTK4 + libadwaita (gtk-rs) | Shared Tauri-style shell |
| --- | --- | --- |
| Ubuntu packaging | Native GTK4/libadwaita dependencies; ordinary `.deb` dependency management; no bundled browser engine | Requires WebKitGTK/WebView2 runtime variants and a web asset bundle; larger packaging matrix |
| Accessibility | Native GTK accessibility tree, keyboard navigation, Orca integration | Depends on WebView accessibility bridging; harder to verify and more variable across distributions |
| Privilege separation | Unprivileged process talking to the local API, same as CLI | Same model is possible, but a webview adds another parser/rendering attack surface |
| Shared code with other clients | Little UI code shared; storage semantics shared through the local API | Potential web-frontend reuse on Windows, though the planned native clients are SwiftUI and .NET/WPF |
| Security surface | Smaller runtime surface; no JavaScript engine or web content pipeline in the privileged boundary | Adds webview, IPC bridge, and content-security policy surface |
| Runtime footprint | Native toolkit already present on the Ubuntu desktop target | Additional webview/runtime dependencies and updates |
| Maintenance | Rust/GTK binding versions must be tracked against the supported Ubuntu releases | Web frontend, Tauri/wry updates, and webview version differences across distributions |
| Contributor pool | Native desktop and Rust/GTK experience required | Web frontend skills may be easier to find, at the cost of the webview stack |

## Decision

1. **Toolkit:** The Linux desktop client uses **GTK4 with libadwaita** through Rust bindings. It does not embed a browser engine.
2. **Privilege model:** The client is unprivileged and communicates only through the documented local control API. It never opens member devices, writes metadata, or performs storage logic directly.
3. **v1 scope:** The Linux GUI is in scope for v1 **after** the CLI and local API are functional. Initial views cover inventory, arrays and member state, jobs/progress, health events, and plan/apply review when the API supports them. Settings, notifications, and advanced diagnostics can follow.
4. **Release priority:** CLI, API, recovery, and core storage correctness are release-blocking. If schedule or quality gates force a cut, the Linux GUI is descoped before any storage-safety or recovery feature, and the release notes state that Linux is CLI/API-only for that release.
5. **No Tauri in v1:** A shared Tauri-style shell is not selected because it adds a WebView runtime, a browser-engine update stream, and accessibility/security verification work without removing the need for the native macOS and Windows clients.

## Consequences

- The Linux client is a native GTK4/libadwaita application in the repository's Linux client area, with UI code kept thin over the control API.
- Packaging must declare the GTK4/libadwaita dependencies and test on the supported Ubuntu desktop floor.
- Accessibility is a release check for the GUI: keyboard navigation and a screen-reader smoke test are required before calling the Linux GUI complete.
- The GUI cannot be used to bypass plan/apply confirmations; destructive operations still require API plans, short-lived confirmations, and audit entries.
- The decision can be revisited if a shared web UI across all platforms becomes a strategic requirement; that requires a new ADR and security review, not a silent migration.

## Review items

- [ ] Confirm GTK4/libadwaita package availability on the supported Ubuntu desktop releases and record the minimum versions.
- [ ] Run an accessibility smoke test with Orca and keyboard-only navigation when the Linux client is implemented.
- [ ] Track gtk-rs and libadwaita releases against the supported Ubuntu floor.
- [ ] Re-evaluate the shared-shell option only if cross-platform UI reuse becomes a project goal.

## References

- [OpenRAID architecture](../02-openraid-architecture.md)
- [Development pipeline](../03-development-pipeline.md)
- [Linux client work item #76](https://github.com/adamgreenwell/openraid/issues/76)
- [Control API v1](../../specs/control-api.md)
