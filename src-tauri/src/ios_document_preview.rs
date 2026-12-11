use std::ffi::{c_char, c_void};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU64, Ordering};

unsafe extern "C" {
    fn haven_document_preview_cleanup() -> bool;
    fn haven_document_preview_close();
    fn haven_document_preview_stage(
        bytes: *const u8,
        length: usize,
        extension: *const c_char,
    ) -> *mut c_void;
    fn haven_document_preview_release(staged: *mut c_void, discard: bool);
    fn haven_document_preview_open(webview: *mut c_void, staged: *mut c_void) -> bool;
}

static REQUEST: AtomicU64 = AtomicU64::new(0);

pub fn reserve() -> u64 {
    REQUEST.fetch_add(1, Ordering::SeqCst).wrapping_add(1)
}

pub fn is_current(request: u64) -> bool {
    REQUEST.load(Ordering::SeqCst) == request
}

pub fn close() {
    // Called through run_on_main_thread. Only native preview resources are affected.
    unsafe { haven_document_preview_close() };
}

pub fn cleanup_stale() -> bool {
    // Works in the application's dedicated temporary directory only.
    unsafe { haven_document_preview_cleanup() }
}

pub struct StagedPreview {
    url: NonNull<c_void>,
    discard: bool,
}

// The pointer retains an immutable Foundation NSURL. It is never dereferenced in Rust.
// Foundation file operations for staging and removal use a separate directory per owner.
unsafe impl Send for StagedPreview {}

impl StagedPreview {
    pub fn new(bytes: &[u8], extension: &str) -> Option<Self> {
        let suffix = match extension {
            "docx" => c"docx",
            "xlsx" => c"xlsx",
            "pptx" => c"pptx",
            _ => return None,
        };
        // The native writer uses the buffer synchronously and does not retain it.
        let url =
            unsafe { haven_document_preview_stage(bytes.as_ptr(), bytes.len(), suffix.as_ptr()) };
        Some(Self {
            url: NonNull::new(url)?,
            discard: true,
        })
    }

    pub fn present(mut self, webview: tauri::webview::PlatformWebview) -> bool {
        // with_webview supplies the host view on the UIKit main thread.
        let presented = unsafe { haven_document_preview_open(webview.inner(), self.url.as_ptr()) };
        self.discard = !presented;
        presented
    }
}

impl Drop for StagedPreview {
    fn drop(&mut self) {
        // Successful presentation transferred deletion to the native controller.
        unsafe { haven_document_preview_release(self.url.as_ptr(), self.discard) };
    }
}
