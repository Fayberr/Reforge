//! Explicit shutdown for the thread's cached software renderer.

/// Release after the thread's ModernText instances have been dropped, before process detach.
/// The next text draw can create a fresh cache. There is no work on the paint path.
///
/// On the reference Windows build, releasing this WARP-backed D2D cache from process-exit TLS
/// destruction raised STATUS_INVALID_PARAMETER after otherwise successful GUI tests. Explicit
/// release lets its worker threads shut down while the process and OLE apartment are still live.
pub fn release() {
    super::shared_software::release();
}
