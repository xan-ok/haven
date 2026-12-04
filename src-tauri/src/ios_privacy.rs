//! iOS scene-scoped privacy and locking. The UI coordinator runs on UIKit's main thread.
#[cfg(any(target_os = "ios", test))]
mod transaction {
    use std::sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    };

    const QUEUED: u8 = 0;
    const EXECUTING: u8 = 1;
    const FAILED: u8 = 2;
    const LOCKED: u8 = 3;

    #[derive(Clone)]
    pub(super) struct Attempt {
        pub(super) id: u64,
        pub(super) epoch: u64,
        outcome: Arc<AtomicU8>,
    }

    impl Attempt {
        pub(super) fn claim(&self) -> bool {
            self.outcome
                .compare_exchange(QUEUED, EXECUTING, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
        }

        fn executing(&self) -> bool {
            self.outcome.load(Ordering::Acquire) != QUEUED
        }

        pub(super) fn finish(&self, locked: bool) {
            self.outcome
                .store(if locked { LOCKED } else { FAILED }, Ordering::Release);
        }
    }

    enum Phase {
        Idle,
        Pending(Attempt),
        Failed,
        Locked(u64),
    }

    pub(super) struct Coordinator {
        active: bool,
        background: bool,
        covered: bool,
        ticket: u64,
        id: u64,
        epoch: u64,
        phase: Phase,
        page: Option<String>,
        retired_page: Option<String>,
    }

    impl Coordinator {
        pub(super) const fn new() -> Self {
            Self {
                active: false,
                background: false,
                covered: false,
                ticket: 0,
                id: 0,
                epoch: 0,
                phase: Phase::Idle,
                page: None,
                retired_page: None,
            }
        }

        pub(super) fn suspend(&mut self) {
            self.active = false;
            self.covered = true;
            self.invalidate_page();
        }

        pub(super) fn invalidate_page(&mut self) {
            self.ticket += 1;
        }

        pub(super) fn retire_page(&mut self) {
            self.retired_page = self.page.take();
            self.invalidate_page();
        }

        pub(super) fn bind_page(&mut self, page: &str) -> bool {
            if page.is_empty() || page.len() > 64 || self.retired_page.as_deref() == Some(page) {
                return false;
            }
            match &self.page {
                Some(current) => current == page,
                None => {
                    self.page = Some(page.into());
                    true
                }
            }
        }

        pub(super) fn owns_page(&self, page: &str) -> bool {
            self.page.as_deref() == Some(page)
        }

        pub(super) fn background(&mut self, epoch: u64) -> Option<Attempt> {
            self.suspend();
            if self.background {
                return None;
            }
            self.background = true;
            if matches!(&self.phase, Phase::Idle | Phase::Locked(_)) || self.epoch != epoch {
                self.epoch = epoch;
                return Some(self.new_attempt());
            }
            self.pending()
        }

        fn new_attempt(&mut self) -> Attempt {
            self.id += 1;
            let attempt = Attempt {
                id: self.id,
                epoch: self.epoch,
                outcome: Arc::default(),
            };
            self.phase = Phase::Pending(attempt.clone());
            attempt
        }

        pub(super) fn pending(&self) -> Option<Attempt> {
            match &self.phase {
                Phase::Pending(attempt) if !attempt.executing() => Some(attempt.clone()),
                _ => None,
            }
        }

        pub(super) fn activate(&mut self) {
            self.active = true;
            self.background = false;
        }

        pub(super) fn active(&self) -> bool {
            self.active
        }

        pub(super) fn covered(&self) -> bool {
            self.covered
        }

        pub(super) fn reconcile(&mut self) {
            let Phase::Pending(attempt) = &self.phase else {
                return;
            };
            self.phase = match attempt.outcome.load(Ordering::Acquire) {
                LOCKED => Phase::Locked(attempt.epoch),
                FAILED => Phase::Failed,
                _ => return,
            };
        }

        pub(super) fn is_current_attempt(&self, id: u64) -> bool {
            matches!(&self.phase, Phase::Pending(attempt) if attempt.id == id)
        }

        pub(super) fn retry(&mut self, epoch: u64) -> Option<Attempt> {
            if !self.active || !self.can_retry(epoch) {
                return None;
            }
            // Native button is an explicit request to lock the current session.
            // Existing work is never retargeted to an epoch it did not capture.
            self.invalidate_page();
            self.epoch = epoch;
            Some(self.new_attempt())
        }

        pub(super) fn can_retry(&self, epoch: u64) -> bool {
            matches!(self.phase, Phase::Failed)
                || matches!(self.phase, Phase::Locked(expected) if expected != epoch)
        }

        // Ready to render beneath the cover. A separate page confirmation is mandatory.
        pub(super) fn ready(&self, epoch: u64, locked: bool) -> Option<u64> {
            let safe = match self.phase {
                Phase::Idle => true,
                Phase::Locked(expected) => expected == epoch && locked,
                _ => false,
            };
            (self.active && self.covered && safe).then_some(self.ticket)
        }

        pub(super) fn acknowledge(&mut self, ticket: u64, epoch: u64, locked: bool) -> bool {
            if self.ready(epoch, locked) != Some(ticket) {
                return false;
            }
            self.covered = false;
            self.phase = Phase::Idle;
            true
        }
    }
}

#[cfg(target_os = "ios")]
pub use ui::{dismiss_if_current, generation, install, register_webview, session_change_ticket};

#[cfg(target_os = "ios")]
mod ui {
    use super::transaction::{Attempt, Coordinator};
    use crate::session::AppState;
    use std::ffi::{c_char, c_void};
    use std::ptr;
    use std::sync::{
        Mutex, OnceLock,
        atomic::{AtomicPtr, AtomicU64, Ordering},
    };
    use tauri::{Emitter, Manager};

    type Id = *mut c_void;
    type Sel = *mut c_void;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Point {
        x: f64,
        y: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Size {
        width: f64,
        height: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Rect {
        origin: Point,
        size: Size,
    }

    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> Id;
        fn sel_registerName(name: *const c_char) -> Sel;
        fn objc_msgSend(receiver: Id, selector: Sel, ...) -> Id;
        fn class_getInstanceMethod(class: Id, selector: Sel) -> Id;
        fn class_addMethod(
            class: Id,
            selector: Sel,
            implementation: Id,
            types: *const c_char,
        ) -> bool;
        fn method_getImplementation(method: Id) -> Id;
        fn method_setImplementation(method: Id, implementation: Id) -> Id;
    }

    static WEBVIEW: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static HOST_WINDOW: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static COVER: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static BUTTON: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static APP: OnceLock<tauri::AppHandle> = OnceLock::new();
    static READY: AtomicU64 = AtomicU64::new(0);
    // Even values are session-change leases; odd values mean privacy recovery.
    static SESSION_CHANGE_LEASE: AtomicU64 = AtomicU64::new(0);
    static COORD: Mutex<Coordinator> = Mutex::new(Coordinator::new());
    static ORIGINAL_RESIGN: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static ORIGINAL_BACKGROUND: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static ORIGINAL_ACTIVE: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());

    unsafe fn selector(name: &[u8]) -> Sel {
        debug_assert_eq!(name.last(), Some(&0));
        unsafe { sel_registerName(name.as_ptr().cast()) }
    }

    unsafe fn object0(receiver: Id, name: &[u8]) -> Id {
        type Function = unsafe extern "C" fn(Id, Sel) -> Id;
        // Safety: objc_msgSend 由调用方按当前选择子的真实 ABI 转换。
        let function: Function = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { function(receiver, selector(name)) }
    }

    unsafe fn void0(receiver: Id, name: &[u8]) {
        type Function = unsafe extern "C" fn(Id, Sel);
        // Safety: 同上；仅用于无参数、无返回值的选择子。
        let function: Function = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { function(receiver, selector(name)) }
    }

    unsafe fn void_object(receiver: Id, name: &[u8], value: Id) {
        type Function = unsafe extern "C" fn(Id, Sel, Id);
        // Safety: 仅用于接受一个 Objective-C 对象参数的选择子。
        let function: Function = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { function(receiver, selector(name), value) }
    }

    unsafe fn void_bool(receiver: Id, name: &[u8], value: bool) {
        type Function = unsafe extern "C" fn(Id, Sel, bool);
        // Safety: iOS ARM64 的 BOOL 与 Rust bool 均为单字节布尔值。
        let function: Function = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { function(receiver, selector(name), value) }
    }

    unsafe fn void_usize(receiver: Id, name: &[u8], value: usize) {
        type Function = unsafe extern "C" fn(Id, Sel, usize);
        // Safety: NSUInteger 与 usize 在目标平台宽度一致。
        let function: Function = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { function(receiver, selector(name), value) }
    }

    unsafe fn bounds(receiver: Id) -> Rect {
        type Function = unsafe extern "C" fn(Id, Sel) -> Rect;
        // Safety: ARM64 的结构体返回遵循 Objective-C 的同一 msgSend ABI。
        let function: Function = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { function(receiver, selector(b"bounds\0")) }
    }

    unsafe fn set_frame(receiver: Id, frame: Rect) {
        type Function = unsafe extern "C" fn(Id, Sel, Rect);
        // Safety: frame 与 UIKit CGRect 的字段及顺序一致。
        let function: Function = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { function(receiver, selector(b"setFrame:\0"), frame) }
    }

    fn coordinator() -> std::sync::MutexGuard<'static, Coordinator> {
        COORD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn state() -> Option<tauri::State<'static, AppState>> {
        APP.get()?.try_state::<AppState>()
    }

    fn webview() -> Id {
        WEBVIEW.load(Ordering::Acquire)
    }

    fn window() -> Id {
        // A full-screen presentation can temporarily detach the presenting view.
        // Keep the actual last bound window so its background callback still locks.
        let attached = unsafe { object0(webview(), b"window\0") };
        let known = HOST_WINDOW.load(Ordering::Acquire);
        if !attached.is_null() && attached != known {
            let owned = unsafe { object0(attached, b"retain\0") };
            HOST_WINDOW.store(owned, Ordering::Release);
            unsafe { void0(known, b"release\0") };
            owned
        } else {
            known
        }
    }

    fn host_scene() -> Id {
        unsafe { object0(window(), b"windowScene\0") }
    }

    fn is_host(scene: Id) -> bool {
        !scene.is_null() && scene == host_scene()
    }

    fn active_host_is_covered() -> bool {
        let scene = host_scene();
        let cover = COVER.load(Ordering::Acquire);
        if scene.is_null() || cover.is_null() {
            return false;
        }
        unsafe {
            let activation: unsafe extern "C" fn(Id, Sel) -> isize =
                std::mem::transmute(objc_msgSend as *const ());
            activation(scene, selector(b"activationState\0")) == 0
                && object0(cover, b"superview\0") == window()
        }
    }

    fn flush() {
        unsafe { void0(objc_getClass(c"CATransaction".as_ptr()), b"flush\0") };
    }

    fn hidden(hidden: bool) {
        unsafe { void_bool(webview(), b"setHidden:\0", hidden) };
    }

    fn button_title(title: &std::ffi::CStr, enabled: bool) {
        let button = BUTTON.load(Ordering::Acquire);
        if button.is_null() {
            return;
        }
        unsafe {
            let string: unsafe extern "C" fn(Id, Sel, *const c_char) -> Id =
                std::mem::transmute(objc_msgSend as *const ());
            let text = string(
                objc_getClass(c"NSString".as_ptr()),
                selector(b"stringWithUTF8String:\0"),
                title.as_ptr(),
            );
            let set: unsafe extern "C" fn(Id, Sel, Id, usize) =
                std::mem::transmute(objc_msgSend as *const ());
            set(button, selector(b"setTitle:forState:\0"), text, 0);
            void_bool(button, b"setEnabled:\0", enabled);
        }
    }

    unsafe fn add_button(cover: Id, frame: Rect, target: Id) {
        let create: unsafe extern "C" fn(Id, Sel, isize) -> Id =
            unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        let button = unsafe {
            create(
                objc_getClass(c"UIButton".as_ptr()),
                selector(b"buttonWithType:\0"),
                1,
            )
        };
        let button_frame = Rect {
            origin: Point {
                x: 0.0,
                y: (frame.size.height - 56.0) / 2.0,
            },
            size: Size {
                width: frame.size.width,
                height: 56.0,
            },
        };
        let add: unsafe extern "C" fn(Id, Sel, Id, Sel, usize) =
            unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe {
            set_frame(button, button_frame);
            void_usize(
                button,
                b"setAutoresizingMask:\0",
                (1 << 1) | (1 << 3) | (1 << 5),
            );
            add(
                button,
                selector(b"addTarget:action:forControlEvents:\0"),
                target,
                selector(b"havenRecoverPrivacy:\0"),
                1 << 6,
            );
            void_object(cover, b"addSubview:\0", button);
        }
        BUTTON.store(button, Ordering::Release);
    }

    fn show(target: Id) {
        let native = window();
        let mut cover = COVER.load(Ordering::Acquire);
        unsafe {
            if !native.is_null() {
                let frame = bounds(native);
                if cover.is_null() {
                    let init: unsafe extern "C" fn(Id, Sel, Rect) -> Id =
                        std::mem::transmute(objc_msgSend as *const ());
                    let view = object0(objc_getClass(c"UIView".as_ptr()), b"alloc\0");
                    cover = init(view, selector(b"initWithFrame:\0"), frame);
                    if !cover.is_null() {
                        let background = object0(
                            objc_getClass(c"UIColor".as_ptr()),
                            b"systemBackgroundColor\0",
                        );
                        void_object(cover, b"setBackgroundColor:\0", background);
                        void_bool(cover, b"setOpaque:\0", true);
                        void_usize(cover, b"setAutoresizingMask:\0", (1 << 1) | (1 << 4));
                        add_button(cover, frame, target);
                        void_object(native, b"addSubview:\0", cover);
                        COVER.store(cover, Ordering::Release);
                    }
                } else {
                    set_frame(cover, frame);
                    if object0(cover, b"superview\0") != native {
                        void_object(native, b"addSubview:\0", cover);
                    }
                }
                if !cover.is_null() {
                    void_object(native, b"bringSubviewToFront:\0", cover);
                }
            }
        }
        button_title(c"正在保护保险库…", false);
        hidden(true);
        flush();
    }

    fn refresh_ready() {
        let Some(state) = state() else { return };
        let mut coord = coordinator();
        coord.reconcile();
        let ready = state
            .with_ios_privacy_status(|epoch, actual| coord.ready(epoch, actual != "unlocked"))
            .flatten();
        let failed = coord.can_retry(state.unlock_epoch());
        let active = coord.active();
        let covered = coord.covered();
        drop(coord);
        if let Some(ticket) = ready.filter(|_| active_host_is_covered()) {
            // UIKit may have changed the subview order while closing a full-screen picker.
            unsafe {
                void_object(
                    window(),
                    b"bringSubviewToFront:\0",
                    COVER.load(Ordering::Acquire),
                );
            }
            button_title(c"重新载入界面", true);
            hidden(false);
            READY.store(ticket, Ordering::Release);
        } else if active && failed {
            READY.store(0, Ordering::Release);
            button_title(c"锁定未完成，重试锁定", true);
        } else if active && covered {
            READY.store(0, Ordering::Release);
            button_title(c"正在等待安全恢复，点此重试", true);
        } else if active {
            button_title(c"正在保护保险库，检查恢复状态", true);
        }
    }

    fn publish() {
        refresh_ready();
        if let Some(app) = APP.get() {
            let _ = app.emit("haven://mobile-resumed", READY.load(Ordering::Acquire));
        }
    }

    fn enqueue(attempt: Attempt) {
        let (Some(state), Some(app)) = (state(), APP.get()) else {
            return;
        };
        let state = state.inner().clone();
        tauri::async_runtime::spawn(async move {
            let work = attempt.clone();
            let locked = tauri::async_runtime::spawn_blocking(move || {
                if !work.claim() {
                    return None;
                }
                let locked = matches!(state.lock_if_unlock_epoch(work.epoch), Ok(Some(_)));
                if !locked {
                    state.mark_pending_lock_if_epoch(work.epoch);
                }
                work.finish(locked);
                Some(())
            })
            .await;
            if matches!(locked, Ok(None)) {
                return;
            }
            if locked.is_err() {
                attempt.finish(false);
            }
            let _ = app.run_on_main_thread(move || {
                let current = coordinator().is_current_attempt(attempt.id);
                if current {
                    publish();
                }
            });
        });
    }

    pub fn generation(page_id: &str) -> u64 {
        // The startup page may be our first callback after the WKWebView attaches.
        let _ = window();
        if !coordinator().bind_page(page_id) {
            return 0;
        }
        refresh_ready();
        READY.load(Ordering::Acquire)
    }

    pub fn session_change_ticket() -> Option<u64> {
        let ticket = SESSION_CHANGE_LEASE.load(Ordering::Acquire);
        (ticket & 1 == 0).then_some(ticket)
    }

    fn suspend_session_changes() {
        let ticket = SESSION_CHANGE_LEASE.load(Ordering::Acquire);
        SESSION_CHANGE_LEASE.store(ticket | 1, Ordering::Release);
    }

    pub fn dismiss_if_current(expected: u64, rendered_state: &str, page_id: &str) -> bool {
        if expected == 0 || READY.load(Ordering::Acquire) != expected || !active_host_is_covered() {
            return false;
        }
        let Some(state) = state() else { return false };
        let revealed = state.with_ios_privacy_status(|epoch, actual| {
            let mut coord = coordinator();
            if actual != rendered_state
                || !coord.owns_page(page_id)
                || !coord.acknowledge(expected, epoch, actual != "unlocked")
            {
                return false;
            }
            READY.store(0, Ordering::Release);
            let cover = COVER.swap(ptr::null_mut(), Ordering::AcqRel);
            BUTTON.store(ptr::null_mut(), Ordering::Release);
            unsafe {
                void0(cover, b"removeFromSuperview\0");
                void0(cover, b"release\0");
            }
            SESSION_CHANGE_LEASE.fetch_add(1, Ordering::AcqRel);
            true
        }) == Some(true);
        if revealed {
            flush();
        }
        revealed
    }

    type SceneFunction = unsafe extern "C" fn(Id, Sel, Id);

    unsafe fn original(slot: &AtomicPtr<c_void>, this: Id, selector: Sel, scene: Id) {
        let function: SceneFunction = unsafe { std::mem::transmute(slot.load(Ordering::Acquire)) };
        unsafe { function(this, selector, scene) };
    }

    unsafe extern "C" fn resign(this: Id, selector: Sel, scene: Id) {
        if is_host(scene) {
            suspend_session_changes();
            READY.store(0, Ordering::Release);
            coordinator().suspend();
            show(this);
        }
        unsafe { original(&ORIGINAL_RESIGN, this, selector, scene) };
    }

    unsafe extern "C" fn background(this: Id, selector: Sel, scene: Id) {
        if is_host(scene) {
            suspend_session_changes();
            READY.store(0, Ordering::Release);
            let attempt = state().and_then(|state| coordinator().background(state.unlock_epoch()));
            show(this);
            if let Some(attempt) = attempt {
                enqueue(attempt);
            }
        }
        unsafe { original(&ORIGINAL_BACKGROUND, this, selector, scene) };
    }

    unsafe extern "C" fn activate(this: Id, selector: Sel, scene: Id) {
        unsafe { original(&ORIGINAL_ACTIVE, this, selector, scene) };
        if !is_host(scene) {
            return;
        }
        let (attempt, covered) = {
            let mut coord = coordinator();
            coord.activate();
            (coord.pending(), coord.covered())
        };
        if covered && !active_host_is_covered() {
            show(this);
        }
        if let Some(attempt) = attempt {
            enqueue(attempt);
        }
        publish();
    }

    unsafe extern "C" fn recover(_: Id, _: Sel, _: Id) {
        let Some(state) = state() else { return };
        let ready_before = READY.load(Ordering::Acquire);
        refresh_ready();
        let retry = coordinator().retry(state.unlock_epoch());
        if let Some(attempt) = retry {
            button_title(c"正在重试锁定…", false);
            enqueue(attempt);
        } else if ready_before != 0 && READY.load(Ordering::Acquire) == ready_before {
            READY.store(0, Ordering::Release);
            coordinator().retire_page();
            unsafe { object0(webview(), b"reload\0") };
            publish();
        } else {
            publish();
        }
    }

    pub fn register_webview(webview: &tauri::webview::PlatformWebview) {
        // Tauri delivers this callback on the main thread. Keep an owned
        // reference for the lifetime of the iOS process; replace it on rebind.
        unsafe {
            let owned = object0(webview.inner(), b"retain\0");
            let previous = WEBVIEW.swap(owned, Ordering::AcqRel);
            void0(previous, b"release\0");
            if previous != owned {
                let previous_window = HOST_WINDOW.swap(ptr::null_mut(), Ordering::AcqRel);
                void0(previous_window, b"release\0");
            }
        }
        let _ = window();
    }

    pub fn install(app: &tauri::AppHandle) -> bool {
        if APP.get().is_some() {
            return true;
        }
        unsafe {
            // tao 0.37.3 implements all three callbacks directly. Validate every method
            // before installing any replacement and preserve tao's original dispatch.
            let class = objc_getClass(c"TaoSceneDelegate".as_ptr());
            if class.is_null() {
                return false;
            }
            let hooks: [(&[u8], SceneFunction, &AtomicPtr<c_void>); 3] = [
                (b"sceneWillResignActive:\0", resign, &ORIGINAL_RESIGN),
                (
                    b"sceneDidEnterBackground:\0",
                    background,
                    &ORIGINAL_BACKGROUND,
                ),
                (b"sceneDidBecomeActive:\0", activate, &ORIGINAL_ACTIVE),
            ];
            let methods = hooks
                .each_ref()
                .map(|(name, _, _)| class_getInstanceMethod(class, selector(name)));
            if methods
                .iter()
                .any(|method| method.is_null() || method_getImplementation(*method).is_null())
                || !class_addMethod(
                    class,
                    selector(b"havenRecoverPrivacy:\0"),
                    recover as Id,
                    c"v@:@".as_ptr(),
                )
            {
                return false;
            }
            for ((_, replacement, original), method) in hooks.into_iter().zip(methods) {
                original.store(method_getImplementation(method), Ordering::Release);
                method_setImplementation(method, replacement as Id);
            }
        }
        APP.set(app.clone()).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::transaction::Coordinator;

    #[test]
    fn background_registration_survives_foreground_before_worker_claim() {
        let mut state = Coordinator::new();
        let first = state.background(2).unwrap();
        assert!(state.covered());
        assert!(!state.active());
        assert!(state.background(2).is_none());
        state.activate();
        state.activate();
        assert!(state.active());
        let resumed = state.pending().unwrap();
        assert_eq!(first.id, resumed.id);
        assert!(state.is_current_attempt(resumed.id));
        assert!(resumed.claim());
        assert!(!first.claim());
        assert!(state.pending().is_none());
        assert_eq!(state.ready(2, true), None);
    }

    #[test]
    fn failure_stays_covered_until_retried_and_page_acknowledges() {
        let mut state = Coordinator::new();
        let first = state.background(3).unwrap();
        state.activate();
        first.finish(false);
        state.reconcile();
        assert!(!state.acknowledge(1, 3, true));
        let retry = state.retry(3).unwrap();
        first.finish(true);
        state.reconcile();
        assert_eq!(state.ready(3, true), None);
        retry.finish(true);
        state.reconcile();
        assert_eq!(state.ready(4, true), None);
        assert_eq!(state.ready(3, false), None);
        let ticket = state.ready(3, true).unwrap();
        assert!(state.acknowledge(ticket, 3, true));
        assert!(!state.acknowledge(ticket, 3, true));
    }

    #[test]
    fn another_background_invalidates_existing_page_ticket() {
        let mut state = Coordinator::new();
        let first = state.background(5).unwrap();
        state.activate();
        first.finish(true);
        state.reconcile();
        let ticket = state.ready(5, true).unwrap();
        let next = state.background(5).unwrap();
        state.activate();
        assert!(!state.acknowledge(ticket, 5, true));
        first.finish(true);
        state.reconcile();
        assert_eq!(state.ready(5, true), None);
        next.finish(true);
        state.reconcile();
        assert_ne!(state.ready(5, true), Some(ticket));
    }

    #[test]
    fn inactivity_without_background_does_not_create_lock_obligation() {
        let mut state = Coordinator::new();
        state.activate();
        state.suspend();
        state.activate();
        assert!(state.pending().is_none());
        let ticket = state.ready(3, false).unwrap();
        assert!(state.acknowledge(ticket, 3, false));
    }

    #[test]
    fn explicit_retry_for_new_epoch_revokes_previous_page_ticket() {
        let mut state = Coordinator::new();
        let old = state.background(5).unwrap();
        state.activate();
        old.finish(true);
        state.reconcile();
        let old_ticket = state.ready(5, true).unwrap();
        assert_eq!(state.ready(6, true), None);
        let retry = state.retry(6).unwrap();
        retry.finish(true);
        state.reconcile();
        assert!(!state.acknowledge(old_ticket, 6, true));
        assert!(state.ready(6, true).is_some());
    }

    #[test]
    fn reload_rejects_confirmation_from_retired_page() {
        let mut state = Coordinator::new();
        assert!(state.bind_page("old"));
        state.retire_page();
        assert!(!state.bind_page("old"));
        assert!(state.bind_page("new"));
        assert!(!state.owns_page("old"));
        assert!(state.owns_page("new"));
    }
}
