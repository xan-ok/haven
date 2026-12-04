//! iOS 原生隐私遮罩与前台移除的代际保护。
//!
//! 遮罩只负责隐藏 UIKit 内容，不参与会话锁定或身份认证。每次从 active 转入
//! `Suspended` 都会递增代际，使此前等待中的前台移除操作失效，避免旧任务撤掉新遮罩。

#[cfg(any(target_os = "ios", test))]
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

#[cfg(any(target_os = "ios", test))]
#[derive(Default)]
struct CoverGate {
    generation: AtomicU64,
    active: AtomicBool,
}

#[cfg(any(target_os = "ios", test))]
impl CoverGate {
    fn suspend(&self) {
        let was_active = self.active.swap(false, Ordering::SeqCst);
        // 初次后台也必须使代际 0 失效；同一非活动阶段的重复回调不递增。
        if was_active || self.current() == 0 {
            self.generation.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn resume(&self) -> bool {
        !self.active.swap(true, Ordering::SeqCst)
    }

    fn current(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    fn can_dismiss(&self, generation: u64) -> bool {
        self.active.load(Ordering::SeqCst) && self.current() == generation
    }
}

#[cfg(target_os = "ios")]
static GATE: CoverGate = CoverGate {
    generation: AtomicU64::new(0),
    active: AtomicBool::new(false),
};

/// Web 可见性回退路径读取当前原生代际；读取本身不代表允许移除。
#[cfg(target_os = "ios")]
pub fn generation() -> u64 {
    GATE.current()
}

/// 进入后台时是否必须立即锁定主密钥。
///
/// `in_modal` 表示前端已声明正在呈现系统选择器（相册 / 文件）；
/// `app_state` 对应 `UIApplicationState`（0 active / 1 inactive / 2 background）。
///
/// 系统选择器呈现时 App 仍在前台（inactive），不应锁定；但真正进入后台
/// （按 Home、切换 App、锁屏）以及选择器期间主动切走，都必须立即锁定。
#[cfg(any(target_os = "ios", test))]
pub(crate) fn should_lock_on_background(in_modal: bool, app_state: isize) -> bool {
    !in_modal || app_state == 2
}

/// 只有 scene 处于 active 且等待期间没有新的 `Suspended` 时才允许移除。
/// iOS 上本函数必须在主线程调用，与原生生命周期回调串行执行。
#[cfg(target_os = "ios")]
pub fn dismiss_if_current(generation: u64) -> bool {
    if !GATE.can_dismiss(generation) {
        return false;
    }
    unsafe {
        ui::remove_cover();
    }
    true
}

#[cfg(target_os = "ios")]
mod ui {
    use super::GATE;
    use std::ffi::{c_char, c_void};
    use std::ptr;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering};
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

    // Tauri 在主窗口生命周期内持有 WKWebView；后台事件只借用该稳定句柄。
    static WEBVIEW: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    // UIWindow 会持有遮罩；这里保存 alloc/init 得来的一个引用，移除时成对 release。
    static COVER: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static APP: OnceLock<tauri::AppHandle> = OnceLock::new();
    static INSTALLED: AtomicBool = AtomicBool::new(false);
    // 前端在打开系统选择器（相册 / 文件）前后递增/递减此计数。
    // 计数大于 0 表示当前处于系统 modal 呈现期间：此时 scene 可能进入
    // inactive/background，但 App 并未真正离开，不应据此锁定主密钥。
    // 若 modal 期间 App 进入真正的 background（applicationState == 2），
    // 仍然按真实后台处理并立即锁定。
    static MODAL_DEPTH: AtomicUsize = AtomicUsize::new(0);
    static ORIGINAL_SCENE_WILL_RESIGN: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static ORIGINAL_SCENE_DID_ACTIVE: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static ORIGINAL_SCENE_DID_BACKGROUND: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static ORIGINAL_SCENE_WILL_FOREGROUND: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static ORIGINAL_APP_WILL_RESIGN: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static ORIGINAL_APP_DID_ACTIVE: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static ORIGINAL_APP_DID_BACKGROUND: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());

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

    type SceneFunction = unsafe extern "C" fn(Id, Sel, Id);

    unsafe fn call_original(original: &AtomicPtr<c_void>, this: Id, selector: Sel, scene: Id) {
        let implementation = original.load(Ordering::Acquire);
        if !implementation.is_null() {
            // Safety: 保存的是 tao 原 scene delegate 方法的 IMP，签名一致。
            let function: SceneFunction = unsafe { std::mem::transmute(implementation) };
            unsafe { function(this, selector, scene) }
        }
    }

    unsafe fn suspend_native() {
        // 只显示遮罩（防系统快照），不在 resignActive 时锁定主密钥。
        unsafe { show() };
    }

    /// 读取 UIApplication.applicationState：0=active，1=inactive，2=background。
    /// 必须在主线程调用；返回 2 表示 App 已真正进入后台。
    unsafe fn application_state() -> isize {
        let class = unsafe { objc_getClass(c"UIApplication".as_ptr()) };
        let application = unsafe { object0(class, b"sharedApplication\0") };
        if application.is_null() {
            // 取不到时按后台处理，宁可多锁一次也不放松保护。
            return 2;
        }
        type Function = unsafe extern "C" fn(Id, Sel) -> isize;
        let function: Function = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { function(application, selector(b"applicationState\0")) }
    }

    /// 执行一次已经确认的真实后台锁定。
    ///
    /// 在事件发生的主线程上同步捕获会话解锁代际，再交给阻塞线程执行：
    /// - 代际不匹配 → 新的解锁操作已取代旧会话，跳过。
    /// - LOCK_BUSY → 有限重试（最多 5 次 × 200ms）。
    /// - 超过重试上限 → 保留待锁定会话代际，恢复前台时清理。
    ///
    /// 无论哪种结果，都不会把用户新解锁的会话锁掉。
    fn lock_if_still_background() {
        let Some(app) = APP.get().cloned() else {
            return;
        };
        let state = app.state::<crate::session::AppState>().inner().clone();
        let epoch = state.unlock_epoch();
        std::mem::drop(tauri::async_runtime::spawn_blocking(move || {
            const MAX_ATTEMPTS: u32 = 5;
            let mut attempt = 0;
            loop {
                match state.lock_if_unlock_epoch(epoch) {
                    Ok(Some(_)) => return, // 锁定成功
                    Ok(None) => return,    // 代际已变，放弃
                    Err(ref e) if e.code == "LOCK_BUSY" => {
                        attempt += 1;
                        if attempt >= MAX_ATTEMPTS {
                            state.mark_pending_lock_if_epoch(epoch);
                            return;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(200));
                    }
                    Err(_) => {
                        // 硬错误（如 VAULT_UNAVAILABLE、状态文件损坏、退出期间等）：
                        // 也必须保留 pending，恢复前台时继续尝试。
                        state.mark_pending_lock_if_epoch(epoch);
                        return;
                    }
                }
            }
        }));
    }

    unsafe fn enter_background_native() {
        // 先显示遮罩，保证系统快照不包含解锁界面。
        unsafe { show() };
        // 系统选择器呈现期间 App 仍在前台（inactive），此时不应锁定；
        // 真后台、锁屏、以及 modal 期间主动切走（applicationState == 2）都立即锁定。
        let in_modal = MODAL_DEPTH.load(Ordering::SeqCst) > 0;
        let app_state = unsafe { application_state() };
        // TEMP-DIAG: iOS 生命周期事件追踪
        eprintln!(
            "HAVEN_DIAG enter_background_native modal_depth={} in_modal={} app_state={} lock_decision={} ts={:?}",
            MODAL_DEPTH.load(Ordering::SeqCst),
            in_modal,
            app_state,
            super::should_lock_on_background(in_modal, app_state),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0),
        );
        if !super::should_lock_on_background(in_modal, app_state) {
            return;
        }
        lock_if_still_background();
    }

    fn resume_native() {
        let Some(app) = APP.get().cloned() else {
            return;
        };
        let state = app.state::<crate::session::AppState>().inner().clone();

        let pending_epoch = state.pending_lock_epoch();
        if pending_epoch != 0 {
            // 有待锁定：在后台线程完成锁定（含代际检查），**成功后**才推进遮罩门控。
            // 失败（LOCK_BUSY 或其他错误）时 pending 仍保留，GATE 不 resume，
            // UIKit 遮罩保持覆盖，保险库不会暴露。
            std::mem::drop(tauri::async_runtime::spawn_blocking(move || {
                // 沿用与 lock_if_still_background 相同的有限重试策略。
                const MAX_ATTEMPTS: u32 = 5;
                let mut attempt = 0;
                let outcome;
                loop {
                    match state.lock_if_unlock_epoch(pending_epoch) {
                        Ok(Some(_)) => {
                            outcome = Ok(());
                            break;
                        }
                        Ok(None) => {
                            // 代际已变：新解锁已取代旧会话。pending 已在 note_unlocked 清零，
                            // 本 epoch 对应的会话已不存在，无需再锁。
                            outcome = Ok(());
                            break;
                        }
                        Err(ref e) if e.code == "LOCK_BUSY" => {
                            attempt += 1;
                            if attempt >= MAX_ATTEMPTS {
                                outcome = Err(());
                                break;
                            }
                            std::thread::sleep(std::time::Duration::from_millis(200));
                        }
                        Err(_) => {
                            outcome = Err(());
                            break;
                        }
                    }
                }
                match outcome {
                    Ok(()) => {
                        // 成功或代际已变（会话已被解锁取代）：允许前端恢复显示。
                        if !GATE.resume() {
                            return;
                        }
                        if let Some(app) = APP.get() {
                            let _ = app.emit("haven://mobile-resumed", GATE.current());
                        }
                    }
                    Err(()) => {
                        // 锁定失败：pending 保持原样，GATE 不推进，UIKit 遮罩继续。
                        // 用户再次进入前台或手动重试时继续清理。
                    }
                }
            }));
            return;
        }

        // 无待锁定：正常推进遮罩门控并通知前端。
        if !GATE.resume() {
            return;
        }
        if let Some(app) = APP.get() {
            let _ = app.emit("haven://mobile-resumed", GATE.current());
        }
    }

    unsafe extern "C" fn scene_will_resign_active(this: Id, selector: Sel, scene: Id) {
        unsafe { suspend_native() };
        unsafe { call_original(&ORIGINAL_SCENE_WILL_RESIGN, this, selector, scene) }
    }

    unsafe extern "C" fn scene_did_enter_background(this: Id, selector: Sel, scene: Id) {
        // TEMP-DIAG: iOS 生命周期事件追踪
        eprintln!(
            "HAVEN_DIAG scene_did_enter_background modal_depth={} app_state={} ts={:?}",
            MODAL_DEPTH.load(Ordering::SeqCst),
            unsafe { application_state() },
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0),
        );
        unsafe { call_original(&ORIGINAL_SCENE_DID_BACKGROUND, this, selector, scene) }
        unsafe { enter_background_native() };
    }

    unsafe extern "C" fn scene_did_become_active(this: Id, selector: Sel, scene: Id) {
        unsafe { call_original(&ORIGINAL_SCENE_DID_ACTIVE, this, selector, scene) }
        resume_native();
    }

    // PHPicker (.fullScreen) dismiss 后，iOS scene 架构可能触发的是 sceneWillEnterForeground
    // 而不是 sceneDidBecomeActive。这里也 hook 一下确保不漏。
    unsafe extern "C" fn scene_will_enter_foreground(this: Id, selector: Sel, scene: Id) {
        unsafe { call_original(&ORIGINAL_SCENE_WILL_FOREGROUND, this, selector, scene) }
        resume_native();
    }

    unsafe extern "C" fn application_will_resign_active(this: Id, selector: Sel, app: Id) {
        unsafe { suspend_native() };
        unsafe { call_original(&ORIGINAL_APP_WILL_RESIGN, this, selector, app) }
    }

    unsafe extern "C" fn application_did_enter_background(this: Id, selector: Sel, app: Id) {
        // TEMP-DIAG: iOS 生命周期事件追踪
        eprintln!(
            "HAVEN_DIAG application_did_enter_background modal_depth={} app_state={} ts={:?}",
            MODAL_DEPTH.load(Ordering::SeqCst),
            unsafe { application_state() },
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0),
        );
        unsafe { call_original(&ORIGINAL_APP_DID_BACKGROUND, this, selector, app) }
        unsafe { enter_background_native() };
    }

    unsafe extern "C" fn application_did_become_active(this: Id, selector: Sel, app: Id) {
        unsafe { call_original(&ORIGINAL_APP_DID_ACTIVE, this, selector, app) }
        resume_native();
    }

    pub fn install(app: &tauri::AppHandle) -> bool {
        let _ = APP.set(app.clone());
        if INSTALLED.load(Ordering::Acquire) {
            return true;
        }
        // Safety: tao 的 scene 与 legacy AppDelegate 共用本模块；所有检查通过后才一起替换。
        unsafe {
            let scene_class = objc_getClass(c"TaoSceneDelegate".as_ptr());
            let app_class = objc_getClass(c"AppDelegate".as_ptr());
            if scene_class.is_null() || app_class.is_null() {
                return false;
            }
            let scene_resign =
                class_getInstanceMethod(scene_class, selector(b"sceneWillResignActive:\0"));
            let scene_active =
                class_getInstanceMethod(scene_class, selector(b"sceneDidBecomeActive:\0"));
            let app_resign =
                class_getInstanceMethod(app_class, selector(b"applicationWillResignActive:\0"));
            if scene_resign.is_null() || scene_active.is_null() || app_resign.is_null() {
                return false;
            }
            let original_scene_resign = method_getImplementation(scene_resign);
            let original_scene_active = method_getImplementation(scene_active);
            let original_app_resign = method_getImplementation(app_resign);
            if original_scene_resign.is_null()
                || original_scene_active.is_null()
                || original_app_resign.is_null()
            {
                return false;
            }

            // tao 没有 sceneDidEnterBackground / applicationDidEnterBackground /
            // applicationDidBecomeActive；用 class_addMethod 添加我们的实现。
            // class_addMethod 失败说明方法已存在，用 class_getInstanceMethod 取原 IMP。
            fn add_or_get_original(
                class: Id,
                sel: Sel,
                impl_: Id,
                types: *const c_char,
            ) -> (bool, *mut c_void) {
                let added = unsafe { class_addMethod(class, sel, impl_, types) };
                if added {
                    return (true, ptr::null_mut());
                }
                let method = unsafe { class_getInstanceMethod(class, sel) };
                if method.is_null() {
                    return (false, ptr::null_mut());
                }
                (false, unsafe { method_getImplementation(method) })
            }

            let scene_bg_sel = selector(b"sceneDidEnterBackground:\0");
            let (scene_bg_added, original_scene_bg) = add_or_get_original(
                scene_class,
                scene_bg_sel,
                scene_did_enter_background as Id,
                c"v@:@".as_ptr(),
            );

            let app_active_sel = selector(b"applicationDidBecomeActive:\0");
            let (app_active_added, original_app_active) = add_or_get_original(
                app_class,
                app_active_sel,
                application_did_become_active as Id,
                c"v@:@".as_ptr(),
            );

            let app_bg_sel = selector(b"applicationDidEnterBackground:\0");
            let (app_bg_added, original_app_bg) = add_or_get_original(
                app_class,
                app_bg_sel,
                application_did_enter_background as Id,
                c"v@:@".as_ptr(),
            );

            // applicationDidBecomeActive 和 sceneDidEnterBackground 失败都不阻止安装；
            // 这些都是 tao 可能没实现的可选方法。applicationDidEnterBackground 同理。
            if !app_active_added && (original_app_active.is_null()) {
                return false;
            }

            ORIGINAL_SCENE_WILL_RESIGN.store(original_scene_resign, Ordering::Release);
            ORIGINAL_SCENE_DID_ACTIVE.store(original_scene_active, Ordering::Release);
            ORIGINAL_SCENE_DID_BACKGROUND.store(original_scene_bg, Ordering::Release);
            ORIGINAL_APP_WILL_RESIGN.store(original_app_resign, Ordering::Release);
            ORIGINAL_APP_DID_ACTIVE.store(original_app_active, Ordering::Release);
            ORIGINAL_APP_DID_BACKGROUND.store(original_app_bg, Ordering::Release);

            // PHPicker (.fullScreen) dismiss 后可能走 sceneWillEnterForeground 而不是 sceneDidBecomeActive。
            let scene_fg_sel = selector(b"sceneWillEnterForeground:\0");
            let (scene_fg_added, original_scene_fg) = add_or_get_original(
                scene_class,
                scene_fg_sel,
                scene_will_enter_foreground as Id,
                c"v@:@".as_ptr(),
            );
            ORIGINAL_SCENE_WILL_FOREGROUND.store(original_scene_fg, Ordering::Release);
            if !scene_fg_added {
                let scene_fg_method = class_getInstanceMethod(scene_class, scene_fg_sel);
                if !scene_fg_method.is_null() {
                    method_setImplementation(scene_fg_method, scene_will_enter_foreground as Id);
                }
            }

            method_setImplementation(scene_resign, scene_will_resign_active as Id);
            method_setImplementation(scene_active, scene_did_become_active as Id);
            method_setImplementation(app_resign, application_will_resign_active as Id);
            if !scene_bg_added {
                let scene_bg_method = class_getInstanceMethod(scene_class, scene_bg_sel);
                method_setImplementation(scene_bg_method, scene_did_enter_background as Id);
            }
            if !app_active_added {
                let app_active_method = class_getInstanceMethod(app_class, app_active_sel);
                method_setImplementation(app_active_method, application_did_become_active as Id);
            }
            if !app_bg_added {
                let app_bg_method = class_getInstanceMethod(app_class, app_bg_sel);
                method_setImplementation(app_bg_method, application_did_enter_background as Id);
            }
            INSTALLED.store(true, Ordering::Release);
            true
        }
    }

    /// 前端打开系统选择器前递增；期间的后台回调按 modal 处理，不误锁。
    pub fn begin_system_modal() {
        MODAL_DEPTH.fetch_add(1, Ordering::SeqCst);
    }

    /// 选择器结束（成功、取消或出错）后递减，与 `begin_system_modal` 一一配对。
    pub fn exit_system_modal() {
        let _ = MODAL_DEPTH.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |depth| {
            Some(depth.saturating_sub(1))
        });
    }

    /// 启动时通过 Tauri 的 with_webview 在主线程注册；不在 Suspended 内异步派发。
    pub fn register_webview(webview: &tauri::webview::PlatformWebview) {
        WEBVIEW.store(webview.inner(), Ordering::Release);
    }

    unsafe fn application_window() -> Id {
        let class = unsafe { objc_getClass(c"UIApplication".as_ptr()) };
        let application = unsafe { object0(class, b"sharedApplication\0") };
        if application.is_null() {
            return ptr::null_mut();
        }
        let key_window = unsafe { object0(application, b"keyWindow\0") };
        if !key_window.is_null() {
            return key_window;
        }
        // scene 生命周期下 keyWindow 可能为空；单窗口应用回退到本应用窗口列表。
        let windows = unsafe { object0(application, b"windows\0") };
        if windows.is_null() {
            ptr::null_mut()
        } else {
            unsafe { object0(windows, b"firstObject\0") }
        }
    }

    fn flush() {
        // 在生命周期回调返回前提交 Core Animation 事务，避免快照拿到旧图层树。
        unsafe {
            let transaction = objc_getClass(c"CATransaction".as_ptr());
            void0(transaction, b"flush\0");
        }
    }

    fn set_webview_hidden(hidden: bool) {
        let webview = WEBVIEW.load(Ordering::Acquire);
        if !webview.is_null() {
            unsafe { void_bool(webview, b"setHidden:\0", hidden) };
        }
    }

    /// tao 的 Suspended 回调已经在主线程；返回前遮罩即成为窗口顶层子视图。
    /// 即使窗口或 UIView 创建失败，隐藏的 WKWebView 也不会进入系统快照。
    pub unsafe fn show() {
        GATE.suspend();
        set_webview_hidden(true);
        let webview = WEBVIEW.load(Ordering::Acquire);
        // Safety: Tauri 保证注册句柄在主窗口生命周期内有效；window 返回所属 UIWindow。
        let mut native_window = if webview.is_null() {
            ptr::null_mut()
        } else {
            unsafe { object0(webview, b"window\0") }
        };
        if native_window.is_null() {
            native_window = unsafe { application_window() };
        }
        if native_window.is_null() {
            flush();
            return;
        }
        let frame = unsafe { bounds(native_window) };
        let mut cover = COVER.load(Ordering::Acquire);
        if cover.is_null() {
            // Safety: alloc/initWithFrame 均为主线程上的标准 UIKit 调用。
            let view_class = unsafe { objc_getClass(c"UIView".as_ptr()) };
            let allocated = unsafe { object0(view_class, b"alloc\0") };
            cover = unsafe {
                type Function = unsafe extern "C" fn(Id, Sel, Rect) -> Id;
                let function: Function = std::mem::transmute(objc_msgSend as *const ());
                function(allocated, selector(b"initWithFrame:\0"), frame)
            };
            if cover.is_null() {
                flush();
                return;
            }
            let color_class = unsafe { objc_getClass(c"UIColor".as_ptr()) };
            let background = unsafe { object0(color_class, b"systemBackgroundColor\0") };
            unsafe {
                void_object(cover, b"setBackgroundColor:\0", background);
                void_bool(cover, b"setOpaque:\0", true);
                // flexibleWidth | flexibleHeight，旋转及尺寸变化后继续覆盖整个窗口。
                void_usize(cover, b"setAutoresizingMask:\0", (1 << 1) | (1 << 4));
                void_object(native_window, b"addSubview:\0", cover);
            }
            COVER.store(cover, Ordering::Release);
        } else {
            unsafe { set_frame(cover, frame) };
        }
        unsafe {
            void_object(native_window, b"bringSubviewToFront:\0", cover);
            void0(native_window, b"layoutIfNeeded\0");
        }
        flush();
    }

    /// 移除并释放遮罩；调用前已经由外层完成锁定、active 与代际检查。
    pub unsafe fn remove_cover() {
        let cover = COVER.swap(ptr::null_mut(), Ordering::AcqRel);
        if !cover.is_null() {
            // Safety: cover 来自成功的 alloc/init；remove 与 release 各平衡一次持有。
            unsafe {
                void0(cover, b"removeFromSuperview\0");
                void0(cover, b"release\0");
            }
        }
        set_webview_hidden(false);
        flush();
    }
}

/// 启动时注册 WKWebView 原生句柄。
#[cfg(target_os = "ios")]
pub fn register_webview(webview: &tauri::webview::PlatformWebview) {
    ui::register_webview(webview);
}

/// 安装 UIKit scene 方法适配；原 tao 实现仍会被调用。
#[cfg(target_os = "ios")]
pub fn install(app: &tauri::AppHandle) -> bool {
    ui::install(app)
}

/// 标记系统选择器（相册 / 文件）开始呈现；桌面端为空实现。
pub fn begin_system_modal() {
    #[cfg(target_os = "ios")]
    ui::begin_system_modal();
}

/// 标记系统选择器结束；与 `begin_system_modal` 成对调用。
pub fn exit_system_modal() {
    #[cfg(target_os = "ios")]
    ui::exit_system_modal();
}

#[cfg(test)]
mod tests {
    use super::{CoverGate, should_lock_on_background};

    #[test]
    fn system_modal_while_app_stays_in_foreground_does_not_lock() {
        // 相册 / 文件选择器呈现：App 只是 inactive，不应锁定。
        assert!(!should_lock_on_background(true, 1));
    }

    #[test]
    fn real_background_always_locks_regardless_of_modal() {
        // 按 Home、切换 App、锁屏：applicationState == 2，必须锁定。
        assert!(should_lock_on_background(false, 2));
        // 选择器打开期间主动切走，同样必须锁定。
        assert!(should_lock_on_background(true, 2));
    }

    #[test]
    fn background_without_modal_locks_even_if_state_reads_inactive() {
        // 没有选择器声明时保持保守：宁可锁定也不放松保护。
        assert!(should_lock_on_background(false, 1));
        assert!(should_lock_on_background(false, 0));
    }

    #[test]
    fn stale_resume_cannot_remove_a_newer_cover() {
        let gate = CoverGate::default();
        gate.resume();
        let first_resume = gate.current();
        gate.suspend();
        gate.resume();
        assert!(!gate.can_dismiss(first_resume));
        let latest_resume = gate.current();
        assert!(gate.can_dismiss(latest_resume));
        gate.suspend();
        gate.suspend();
        gate.resume();
        assert!(!gate.can_dismiss(latest_resume));
    }

    #[test]
    fn duplicate_native_callbacks_do_not_advance_or_emit_a_new_generation() {
        let gate = CoverGate::default();
        assert!(gate.resume());
        assert!(!gate.resume());
        gate.suspend();
        let suspended = gate.current();
        gate.suspend();
        assert_eq!(gate.current(), suspended);
        assert!(gate.resume());
        assert!(!gate.resume());
        assert_eq!(gate.current(), suspended);
    }

    #[test]
    fn current_generation_cannot_dismiss_while_scene_is_inactive() {
        let gate = CoverGate::default();
        gate.resume();
        gate.suspend();
        assert!(!gate.can_dismiss(gate.current()));
        gate.resume();
        assert!(gate.can_dismiss(gate.current()));
    }
}
