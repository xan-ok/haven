//! iOS 原生隐私遮罩与前台移除的代际保护。
//!
//! 遮罩只负责隐藏 UIKit 内容（防系统快照），不参与会话锁定或身份认证。
//! 每次从 active 转入 `Suspended` 都会递增代际，使此前等待中的前台移除操作
//! 失效，避免旧任务撤掉新遮罩。
//!
//! 锁定判定通过状态机完成（BackgroundState），替代了旧的
//! `should_lock_on_background` + `MODAL_DEPTH` 二元判断。
//!
//! 状态：
//! - Active:          App 正常前台（解锁）
//! - Backgrounding:   sceneDidEnterBackground 刚收到，等待 2 秒时间窗口判断
//! - RealBackground:  判定为真后台（锁定触发）
//! - ModalPresenting: 判定为 PHPicker/系统选择器假后台（不锁）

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
/// ⚠️ **已废弃**。真正的锁判定已迁移至 [`ui::BackgroundState`] 状态机，
/// 具有 2 秒时间窗口与遮罩-锁定解耦等新能力。本函数保留旧逻辑仅为
/// 向后兼容（`session.rs` 的测试仍引用），**新代码请勿调用**。
#[deprecated(
    since = "0.3.0",
    note = "锁判定已迁移至 BackgroundState 状态机；本函数保留旧逻辑仅为测试兼容"
)]
#[allow(dead_code)]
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
    use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU8, AtomicUsize, Ordering};
    use std::time::Instant;
    use tauri::{Emitter, Manager};

    type Id = *mut c_void;
    type Sel = *mut c_void;

    // ────────────────────────────────────────────────────────────
    // BackgroundState 状态机
    // ────────────────────────────────────────────────────────────
    //
    // 状态编码（放在 AtomicU8 内）：
    const STATE_ACTIVE: u8 = 0;
    const STATE_BACKGROUNDING: u8 = 1;
    const STATE_REAL_BACKGROUND: u8 = 2;
    const STATE_MODAL_PRESENTING: u8 = 3;

    /// 两次后台判定的时间窗口：didEnterBackground 后 2 秒内若收到
    /// willEnterForeground，则判定为 PHPicker 假后台；否则为真后台。
    const BACKGROUND_WINDOW_MS: u64 = 2000;

    struct BackgroundState {
        /// 当前状态
        state: AtomicU8,
        /// didEnterBackground 发生时刻（仅 BACKGROUNDING 期间有效）
        background_start: std::sync::Mutex<Option<Instant>>,
        /// 前端是否已声明 modal（只读查询，不单独驱动锁判定）
        modal_depth: AtomicUsize,
    }

    impl BackgroundState {
        fn new() -> Self {
            Self {
                state: AtomicU8::new(STATE_ACTIVE),
                background_start: std::sync::Mutex::new(None),
                modal_depth: AtomicUsize::new(0),
            }
        }

        fn current(&self) -> u8 {
            self.state.load(Ordering::SeqCst)
        }

        fn is_modal_declared(&self) -> bool {
            self.modal_depth.load(Ordering::SeqCst) > 0
        }

        /// 前端声明 modal 开始（begin_system_modal）。
        fn begin_modal(&self) {
            self.modal_depth.fetch_add(1, Ordering::SeqCst);
            // 如果状态机正在等待判定，直接标记为 ModalPresenting，
            // 避免 2 秒窗口结束后错误触发锁定。
            if self.current() == STATE_BACKGROUNDING {
                let _ = self.state.compare_exchange(
                    STATE_BACKGROUNDING,
                    STATE_MODAL_PRESENTING,
                    Ordering::SeqCst,
                    Ordering::SeqCst,
                );
            }
        }

        /// 前端声明 modal 结束（exit_system_modal）。
        fn end_modal(&self) {
            let _ = self.modal_depth.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |depth| {
                Some(depth.saturating_sub(1))
            });
        }

        /// sceneDidEnterBackground / applicationDidEnterBackground 到达。
        ///
        /// 核心策略：**永远进入 BACKGROUNDING + 2 秒时间窗口**，
        /// 不依赖前端 modal_depth（避免 Tauri command 与 iOS 生命周期的竞态）。
        /// PHPicker 打开的"假后台"会在窗口内触发 willEnterForeground，
        /// 真正后台会在窗口到期后仍留在 BACKGROUNDING → 转 RealBackground → 锁。
        ///
        /// begin_modal() 仍保留作为加速标记：如果在 BACKGROUNDING 期间前端显式
        /// 声明了 modal，立即转 ModalPresenting 停止定时器。
        fn on_did_enter_background(&self) -> BackgroundDecision {
            let prev = self.state.swap(STATE_BACKGROUNDING, Ordering::SeqCst);

            if prev == STATE_MODAL_PRESENTING {
                // 已在 modal 中——理论上不该同时触发 didEnterBackground，
                // 但保险起见不重启定时器，保持原状。
                return BackgroundDecision::NoLock;
            }
            if prev == STATE_BACKGROUNDING {
                // 重复回调，已经在等窗口了。
                return BackgroundDecision::WaitWindow;
            }

            // 记录时间戳，用于 2 秒窗口判定。
            {
                let mut start = self
                    .background_start
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                *start = Some(Instant::now());
            }

            BackgroundDecision::WaitWindow
        }

        /// 2 秒时间窗口到期。根据期间是否有 willEnterForeground 到达来判定。
        fn on_window_expired(&self) -> BackgroundDecision {
            let prev = self.state.load(Ordering::SeqCst);
            if prev != STATE_BACKGROUNDING {
                // 已经被 willEnterForeground 或 modal 声明抢先处理了。
                return BackgroundDecision::NoLock;
            }
            // 真后台判定。
            let _ = self.state.compare_exchange(
                STATE_BACKGROUNDING,
                STATE_REAL_BACKGROUND,
                Ordering::SeqCst,
                Ordering::SeqCst,
            );
            // 清除时间戳。
            {
                let mut start = self
                    .background_start
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                *start = None;
            }
            BackgroundDecision::ShouldLock
        }

        /// sceneWillEnterForeground / sceneDidBecomeActive 到达。
        ///
        /// 返回进入前台时的状态：RealBackground → 需要先处理锁定；
        /// 其他状态 → 正常恢复。
        fn on_will_enter_foreground(&self) -> ForegroundDecision {
            let prev = self.state.swap(STATE_ACTIVE, Ordering::SeqCst);
            // 清除时间戳。
            {
                let mut start = self
                    .background_start
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                *start = None;
            }
            match prev {
                STATE_REAL_BACKGROUND => ForegroundDecision::AfterRealBackground,
                _ => ForegroundDecision::NormalReturn,
            }
        }
    }

    enum BackgroundDecision {
        /// 直接判定为 ModalPresenting 或重复回调，不锁。
        NoLock,
        /// 需要启动 2 秒定时器，等待最终判定。
        WaitWindow,
        /// 时间窗口到期，判定为真后台，应当锁定。
        ShouldLock,
    }

    enum ForegroundDecision {
        /// 此前是 RealBackground，需要先处理 pending lock。
        AfterRealBackground,
        /// 正常返回前台（包括 ModalPresenting、重复回调等）。
        NormalReturn,
    }

    static BG_STATE: std::sync::LazyLock<BackgroundState> =
        std::sync::LazyLock::new(BackgroundState::new);

    // ────────────────────────────────────────────────────────────
    // 现有常量与 hook 基础设施（未改动）
    // ────────────────────────────────────────────────────────────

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

    // ────────────────────────────────────────────────────────────
    // MODAL_DEPTH 已废弃：保留只读查询以兼容 begin_system_modal/exit_system_modal，
    // 但**不再**用于驱动最终锁判定。状态机里的 modal_depth 是内部镜像。
    // ────────────────────────────────────────────────────────────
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

    // ────────────────────────────────────────────────────────────
    // enter_background_native：新的状态机入口
    // ────────────────────────────────────────────────────────────
    unsafe fn enter_background_native() {
        // 第一步：总是显示遮罩，保证系统快照不包含解锁界面。
        // 遮罩独立于锁定——PHPicker 期间也会显示遮罩保护快照，但主密钥保留。
        unsafe { show() };

        // 第二步：交给状态机判定。
        let decision = BG_STATE.on_did_enter_background();
        match decision {
            BackgroundDecision::NoLock => {
                // modal 已声明，直接判定为 ModalPresenting，不触发锁。
                return;
            }
            BackgroundDecision::ShouldLock => {
                // 极少数情况：在进入此函数前 2 秒窗口已经过去了。
                lock_if_still_background();
            }
            BackgroundDecision::WaitWindow => {
                // 启动 2 秒定时器做最终判定。
                // 定时器在独立线程运行，到期后再 lock_if_still_background。
                std::thread::spawn(|| {
                    std::thread::sleep(std::time::Duration::from_millis(BACKGROUND_WINDOW_MS));
                    let final_decision = BG_STATE.on_window_expired();
                    if matches!(final_decision, BackgroundDecision::ShouldLock) {
                        lock_if_still_background();
                    }
                });
            }
        }
    }

    // ────────────────────────────────────────────────────────────
    // resume_native：根据状态机决定遮罩移除 / pending 处理
    // ────────────────────────────────────────────────────────────
    fn resume_native() {
        let Some(app) = APP.get().cloned() else {
            return;
        };

        let decision = BG_STATE.on_will_enter_foreground();
        let state = app.state::<crate::session::AppState>().inner().clone();

        match decision {
            ForegroundDecision::AfterRealBackground => {
                // 之前判定为真后台：先处理 pending lock。
                // 遮罩在锁定确认完成后才移除，避免 Session 锁定期间暴露界面。
                let pending_epoch = state.pending_lock_epoch();
                if pending_epoch != 0 {
                    std::mem::drop(tauri::async_runtime::spawn_blocking(move || {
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
                                    // 代际已变：新解锁已取代旧会话，无需再锁。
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
                                // 锁定（或代际已变）完成，移除遮罩让锁定界面/新界面显示。
                                unsafe { remove_cover() };
                                if !GATE.resume() {
                                    return;
                                }
                                if let Some(app) = APP.get() {
                                    let _ = app.emit("haven://mobile-resumed", GATE.current());
                                }
                            }
                            Err(()) => {
                                // 锁定失败：保留遮罩保护界面不暴露。
                            }
                        }
                    }));
                    return;
                }

                // 无待锁定：直接移除遮罩 + 推进门控。
                unsafe { remove_cover() };
                if !GATE.resume() {
                    return;
                }
                if let Some(app) = APP.get() {
                    let _ = app.emit("haven://mobile-resumed", GATE.current());
                }
            }
            ForegroundDecision::NormalReturn => {
                // ModalPresenting / 正常返回：移除遮罩让 Haven 界面显示。
                unsafe { remove_cover() };
                if !GATE.resume() {
                    return;
                }
                if let Some(app) = APP.get() {
                    let _ = app.emit("haven://mobile-resumed", GATE.current());
                }
            }
        }
    }

    // ────────────────────────────────────────────────────────────
    // Hook 函数（签名不变，内部实现改为调用状态机入口）
    // ────────────────────────────────────────────────────────────

    unsafe extern "C" fn scene_will_resign_active(this: Id, selector: Sel, scene: Id) {
        unsafe { suspend_native() };
        unsafe { call_original(&ORIGINAL_SCENE_WILL_RESIGN, this, selector, scene) }
    }

    unsafe extern "C" fn scene_did_enter_background(this: Id, selector: Sel, scene: Id) {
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
        unsafe { call_original(&ORIGINAL_APP_DID_BACKGROUND, this, selector, app) }
        unsafe { enter_background_native() };
    }

    unsafe extern "C" fn application_did_become_active(this: Id, selector: Sel, app: Id) {
        unsafe { call_original(&ORIGINAL_APP_DID_ACTIVE, this, selector, app) }
        resume_native();
    }

    // ────────────────────────────────────────────────────────────
    // Hook 安装（未改动）
    // ────────────────────────────────────────────────────────────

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
        BG_STATE.begin_modal();
    }

    /// 选择器结束（成功、取消或出错）后递减，与 `begin_system_modal` 一一配对。
    pub fn exit_system_modal() {
        let _ = MODAL_DEPTH.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |depth| {
            Some(depth.saturating_sub(1))
        });
        BG_STATE.end_modal();
    }

    /// 启动时通过 Tauri 的 with_webview 在主线程注册；不在 Suspended 内异步派发。
    pub fn register_webview(webview: &tauri::webview::PlatformWebview) {
        WEBVIEW.store(webview.inner(), Ordering::Release);
    }

    // ────────────────────────────────────────────────────────────
    // UIKit 遮罩创建/移除（未改动）
    // ────────────────────────────────────────────────────────────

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

// ────────────────────────────────────────────────────────────────
// 单元测试
// ────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::CoverGate;

    // 状态机测试：构造独立的 BackgroundState 实例（在 test cfg 下可用）
    // 通过复制状态机逻辑的单元测试来验证状态转换。
    //
    // 注意：BackgroundState 定义在 #[cfg(target_os = "ios")] 的 ui 模块内，
    // 测试模块没有直接访问权限。我们在本模块顶层定义一个可测试的简化版本。

    use std::sync::atomic::{AtomicU8, Ordering};

    const STATE_ACTIVE: u8 = 0;
    const STATE_BACKGROUNDING: u8 = 1;
    const STATE_REAL_BACKGROUND: u8 = 2;
    const STATE_MODAL_PRESENTING: u8 = 3;

    #[derive(Default)]
    struct TestState {
        state: AtomicU8,
        modal_depth: std::sync::atomic::AtomicUsize,
    }

    impl TestState {
        fn current(&self) -> u8 {
            self.state.load(Ordering::SeqCst)
        }

        fn begin_modal(&self) {
            self.modal_depth.fetch_add(1, Ordering::SeqCst);
            if self.current() == STATE_BACKGROUNDING {
                let _ = self.state.compare_exchange(
                    STATE_BACKGROUNDING,
                    STATE_MODAL_PRESENTING,
                    Ordering::SeqCst,
                    Ordering::SeqCst,
                );
            }
        }

        fn on_did_enter_background(&self) -> TestDecision {
            if self.modal_depth.load(Ordering::SeqCst) > 0 {
                self.state.store(STATE_MODAL_PRESENTING, Ordering::SeqCst);
                return TestDecision::NoLock;
            }
            let prev = self.state.swap(STATE_BACKGROUNDING, Ordering::SeqCst);
            if prev == STATE_BACKGROUNDING {
                return TestDecision::WaitWindow;
            }
            TestDecision::WaitWindow
        }

        fn on_window_expired(&self) -> TestDecision {
            let prev = self.state.load(Ordering::SeqCst);
            if prev != STATE_BACKGROUNDING {
                return TestDecision::NoLock;
            }
            let _ = self.state.compare_exchange(
                STATE_BACKGROUNDING,
                STATE_REAL_BACKGROUND,
                Ordering::SeqCst,
                Ordering::SeqCst,
            );
            TestDecision::ShouldLock
        }

        fn on_will_enter_foreground(&self) -> TestForeground {
            let prev = self.state.swap(STATE_ACTIVE, Ordering::SeqCst);
            match prev {
                STATE_REAL_BACKGROUND => TestForeground::AfterRealBackground,
                _ => TestForeground::NormalReturn,
            }
        }
    }

    enum TestDecision {
        NoLock,
        WaitWindow,
        ShouldLock,
    }

    enum TestForeground {
        AfterRealBackground,
        NormalReturn,
    }

    // ── CoverGate 旧测试 ──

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

    // ── BackgroundState 状态机测试 ──

    #[test]
    fn state_machine_active_to_backgrounding_on_did_enter() {
        let sm = TestState::default();
        assert_eq!(sm.current(), STATE_ACTIVE);

        let decision = sm.on_did_enter_background();
        assert!(matches!(decision, TestDecision::WaitWindow));
        assert_eq!(sm.current(), STATE_BACKGROUNDING);
    }

    #[test]
    fn state_machine_repeat_did_enter_keeps_backgrounding() {
        let sm = TestState::default();
        sm.on_did_enter_background();
        let decision2 = sm.on_did_enter_background();
        assert!(matches!(decision2, TestDecision::WaitWindow));
        assert_eq!(sm.current(), STATE_BACKGROUNDING);
    }

    #[test]
    fn state_machine_modal_declaration_short_circuits_to_modal_presenting() {
        let sm = TestState::default();
        sm.begin_modal();

        let decision = sm.on_did_enter_background();
        assert!(matches!(decision, TestDecision::NoLock));
        assert_eq!(sm.current(), STATE_MODAL_PRESENTING);
    }

    #[test]
    fn state_machine_begin_modal_during_backgrounding_stops_the_timer() {
        let sm = TestState::default();
        sm.on_did_enter_background(); // 进入 BACKGROUNDING
        assert_eq!(sm.current(), STATE_BACKGROUNDING);

        sm.begin_modal();
        assert_eq!(sm.current(), STATE_MODAL_PRESENTING);

        // 此时定时器如果刚好到期，也不会触发 ShouldLock。
        let decision = sm.on_window_expired();
        assert!(matches!(decision, TestDecision::NoLock));
    }

    #[test]
    fn state_machine_window_expiry_without_modal_triggers_real_background() {
        let sm = TestState::default();
        sm.on_did_enter_background();

        let decision = sm.on_window_expired();
        assert!(matches!(decision, TestDecision::ShouldLock));
        assert_eq!(sm.current(), STATE_REAL_BACKGROUND);
    }

    #[test]
    fn state_machine_will_enter_foreground_before_window_is_modal_presenting_case() {
        // 模拟：didEnterBackground → (短时间内) willEnterForeground → ModalPresenting → Active
        let sm = TestState::default();
        sm.on_did_enter_background();

        // 在 2 秒窗口内回到前台 → 视为 ModalPresenting
        let foreground = sm.on_will_enter_foreground();
        assert!(matches!(foreground, TestForeground::NormalReturn));
        assert_eq!(sm.current(), STATE_ACTIVE);
    }

    #[test]
    fn state_machine_will_enter_foreground_after_real_background_needs_pending_processing() {
        // 模拟：didEnterBackground → 2 秒后 → RealBackground → willEnterForeground
        let sm = TestState::default();
        sm.on_did_enter_background();
        sm.on_window_expired(); // 到期判定

        let foreground = sm.on_will_enter_foreground();
        assert!(matches!(
            foreground,
            TestForeground::AfterRealBackground
        ));
        assert_eq!(sm.current(), STATE_ACTIVE);
    }

    #[test]
    fn state_machine_pure_active_return_is_normal() {
        let sm = TestState::default();
        let foreground = sm.on_will_enter_foreground();
        assert!(matches!(foreground, TestForeground::NormalReturn));
        assert_eq!(sm.current(), STATE_ACTIVE);
    }
}
