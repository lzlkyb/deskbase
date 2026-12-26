//! 桌面壳入口。默认关窗隐藏，用户可选择释放 WebView。
//! 所有显隐路径共享一个状态，避免最小化、托盘与定期复核互相覆盖。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
#[cfg(any(test, target_os = "macos"))]
mod mac_window;
#[cfg(any(windows, target_os = "macos"))]
mod webview_crash;

use png::Decoder;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::Emitter;
use tauri::Manager;
#[cfg(feature = "notifications")]
use tauri_plugin_notification::NotificationExt;

use deskbase::*;

/// 统一 toast 通知辅助：notifications feature 关闭时为 no-op。
/// 集中一处门控，避免每个调用点重复 #[cfg]。
#[cfg(feature = "notifications")]
#[allow(dead_code)] // 壳子暂无调用点；业务要发桌面通知时调它，并删掉这两行 allow
fn notify_toast(handle: &tauri::AppHandle, body: &str) {
    // 失败必须留痕：插件 desktop 侧 permission_state() 硬编码返回 Granted，
    // 查不出真实授权状态——show() 的 Err 是唯一信号，`let _ =` 吞掉会静默。
    if let Err(e) = handle
        .notification()
        .builder()
        .title(branding::APP_DISPLAY_NAME)
        .body(body)
        .show()
    {
        log::warn!("桌面通知发送失败：{e}");
    }
}

#[cfg(not(feature = "notifications"))]
#[allow(dead_code)] // 同上：无调用点的模板件，业务接入后删除
fn notify_toast(_handle: &tauri::AppHandle, _body: &str) {}

static HIDDEN: AtomicBool = AtomicBool::new(false);
static REBUILD: AtomicBool = AtomicBool::new(false);

#[tauri::command]
fn app_hidden() -> bool {
    HIDDEN.load(Ordering::Relaxed)
}

fn set_main_window_hidden(app: &tauri::AppHandle, hidden: bool) {
    if HIDDEN.swap(hidden, Ordering::Relaxed) != hidden {
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.emit("app:visibility", !hidden);
        }
    }
}

#[cfg(windows)]
fn clear_profile_override() -> bool {
    // WebView2 优先读取进程环境。保留系统设置，只让本进程使用自己的应用目录。
    const KEY: &str = "WEBVIEW2_USER_DATA_FOLDER";
    if std::env::var_os(KEY).is_none() {
        return false;
    }
    std::env::remove_var(KEY);
    true
}

fn recover_crashed_main_window(app: &tauri::AppHandle) {
    let Some(w) = app.get_webview_window("main") else {
        show_or_create_main_window(app);
        return;
    };
    // destroy 只投递请求。等 Destroyed 释放同名窗口，不能在主线程阻塞等待。
    if !REBUILD.swap(true, Ordering::SeqCst) {
        if let Err(e) = w.destroy() {
            REBUILD.store(false, Ordering::SeqCst);
            log::error!("窗口重建失败 {e}");
        }
    }
}

fn present(w: &tauri::WebviewWindow) {
    #[cfg(target_os = "macos")]
    mac_window::show(w, set_main_window_hidden);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = w.unminimize();
        if w.show().is_ok() {
            set_main_window_hidden(w.app_handle(), false);
        }
        let _ = w.set_focus();
    }
}

fn initialize_window(w: &tauri::WebviewWindow) {
    apply_window_decorations(w);
    #[cfg(windows)]
    webview_crash::watch(w);
    present(w);
}

fn show_or_create_main_window(app: &tauri::AppHandle) {
    #[cfg(windows)]
    let overridden = clear_profile_override();
    if let Some(w) = app.get_webview_window("main") {
        #[cfg(windows)]
        if overridden {
            recover_crashed_main_window(app);
            return;
        }
        present(&w);
        return;
    }
    // 从配置重建，保证尺寸 / 装饰 / 居中等与首次启动完全一致（不手写一份参数，
    // 否则以后改 tauri.conf.json 会两边不同步）。
    let cfg = app
        .config()
        .app
        .windows
        .iter()
        .find(|w| w.label == "main")
        .cloned();
    let Some(cfg) = cfg else {
        log::error!("tauri.conf.json 里找不到 label=main 的窗口配置，无法重建窗口");
        return;
    };
    match tauri::WebviewWindowBuilder::from_config(app, &cfg) {
        // 配置里 visible=false（防启动闪烁），所以重建后需显式 show。
        Ok(builder) => {
            #[cfg(windows)]
            let builder = match app.path().app_local_data_dir() {
                Ok(dir) => builder.data_directory(dir),
                Err(_) => builder,
            };
            match builder.build() {
                Ok(w) => initialize_window(&w),
                Err(e) => log::error!("重建主窗口失败 {e}"),
            }
        }
        Err(e) => log::error!("从配置构造窗口 builder 失败: {e}"),
    }
}

/// 给窗口打上平台特异的装饰（目前只有 Win11 DWM 圆角）。
///
/// **为何抽成函数**：启动与重建两条路径共用它，否则关窗再开会从圆角变直角。
fn apply_window_decorations(window: &tauri::WebviewWindow) {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::Graphics::Dwm::{
            DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE,
        };
        if let Ok(hwnd) = window.hwnd() {
            let preference: i32 = 2; // DWMWCP_ROUND = 2（标准圆角）
            unsafe {
                if let Err(e) = DwmSetWindowAttribute(
                    HWND(hwnd.0 as isize),
                    DWMWA_WINDOW_CORNER_PREFERENCE,
                    &preference as *const i32 as *const _,
                    std::mem::size_of::<i32>() as u32,
                ) {
                    log::warn!("DWM 圆角设置失败: {:?}", e);
                }
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    let _ = window;
}

/// 生成托盘图标：透明底 + 居中状态色圆点（运行绿、停止灰）。
/// 用代码绘制，避免额外打包二进制图标资源。两份图标缓存在 static 中，
/// 仅泄露一次 4KB 数据，后续所有刷新都 clone 复用。
fn build_tray_icon(running: bool) -> tauri::image::Image<'static> {
    const S: u32 = 64;
    const ICON_PNG: &[u8] = include_bytes!("../icons/icon.png");

    // Decode PNG → RGBA pixels
    let decoder = Decoder::new(ICON_PNG);
    let mut reader = match decoder.read_info() {
        Ok(r) => r,
        Err(_) => return fallback_dot(running),
    };
    let info = reader.info();
    let (w, h) = (info.width, info.height);
    let mut src = vec![0u8; (w * h * 4) as usize];
    if reader.next_frame(&mut src).is_err() {
        return fallback_dot(running);
    }

    // Scale to S×S using nearest-neighbor
    let mut rgba = vec![0u8; (S * S * 4) as usize];
    for y in 0..S {
        let sy = (y as f64 * h as f64 / S as f64) as u32;
        for x in 0..S {
            let sx = (x as f64 * w as f64 / S as f64) as u32;
            let si = ((sy * w + sx) * 4) as usize;
            let di = ((y * S + x) * 4) as usize;
            rgba[di..di + 4].copy_from_slice(&src[si..si + 4]);
        }
    }

    // Draw status dot (bottom-right, 8px radius)
    let dot_r = 8i32;
    let dot_cx = S as i32 - dot_r - 1;
    let dot_cy = S as i32 - dot_r - 1;
    let (dr, dg, db) = if running {
        (34, 197, 134)
    } else {
        (148, 163, 184)
    };
    for y in 0..S as i32 {
        for x in 0..S as i32 {
            let dx = x - dot_cx;
            let dy = y - dot_cy;
            if dx * dx + dy * dy <= dot_r * dot_r {
                let idx = ((y as u32 * S + x as u32) * 4) as usize;
                rgba[idx] = dr;
                rgba[idx + 1] = dg;
                rgba[idx + 2] = db;
                rgba[idx + 3] = 255;
            }
        }
    }

    let leaked: &'static [u8] = Box::leak(rgba.into_boxed_slice());
    tauri::image::Image::new(leaked, S, S)
}

fn fallback_dot(running: bool) -> tauri::image::Image<'static> {
    const S: u32 = 64;
    let mut rgba = vec![0u8; (S * S * 4) as usize];
    let (cr, cg, cb) = if running {
        (34, 197, 134)
    } else {
        (148, 163, 184)
    };
    let cx = S as f32 / 2.0;
    let cy = S as f32 / 2.0;
    let r = 18.0;
    for y in 0..S {
        for x in 0..S {
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            let dist = (dx * dx + dy * dy).sqrt();
            let alpha = if dist <= r - 1.0 {
                255u8
            } else if dist >= r + 1.0 {
                0
            } else {
                let t = (r + 1.0 - dist) / 2.0;
                (t * 255.0) as u8
            };
            let idx = ((y * S + x) * 4) as usize;
            rgba[idx] = cr;
            rgba[idx + 1] = cg;
            rgba[idx + 2] = cb;
            rgba[idx + 3] = alpha;
        }
    }
    let leaked: &'static [u8] = Box::leak(rgba.into_boxed_slice());
    tauri::image::Image::new(leaked, S, S)
}

fn tray_icon(running: bool) -> tauri::image::Image<'static> {
    static ICONS: std::sync::OnceLock<(
        tauri::image::Image<'static>,
        tauri::image::Image<'static>,
    )> = std::sync::OnceLock::new();
    let icons = ICONS.get_or_init(|| (build_tray_icon(true), build_tray_icon(false)));
    (if running { &icons.0 } else { &icons.1 }).clone()
}

/// 托盘状态刷新（带去重）：仅当 running 或 tooltip 文本真正变化时才重设图标/tooltip。
/// 消除网络抖动导致的高频 set_icon 在 Windows 上表现的图标闪烁（同状态重复重设即闪）。
fn refresh_tray(
    tray: &tauri::tray::TrayIcon,
    running: bool,
    tip: &str,
    last: &std::sync::Arc<std::sync::Mutex<(bool, String)>>,
) {
    // 中毒恢复而非 unwrap：持锁线程 panic 过就让托盘状态刷新整个线程跟着 panic，
    // 换来的是图标/tooltip 永久停更——用户看到的是"假死"。PoisonError 只标记
    // "有人中途放手"，数据本身仍一致可用（临界区是一次性的比较+赋值）。
    let mut g = last.lock().unwrap_or_else(|e| e.into_inner());
    if g.0 == running && g.1 == tip {
        return; // 无变化，跳过重设（防高频重绘闪烁）
    }
    let _ = tray.set_icon(Some(tray_icon(running)));
    // 必须在每次 set_icon 后重新声明模板属性：它挂在 NSImage 上（setTemplate:），
    // set_icon 会换一个全新的 NSImage，于是建托盘时 icon_as_template 的设置被抹掉。
    #[cfg(target_os = "macos")]
    let _ = tray.set_icon_as_template(true);
    let _ = tray.set_tooltip(Some(tip));
    *g = (running, tip.to_string());
}

/// 复核主窗口「是否对用户不可见」，仅在状态翻转时通知前端暂停 / 恢复轮询与动画。
///
/// **为何需要它（而不是只靠窗口事件）**：mac 上最小化到 Dock **不产生任何 tao 窗口事件**
/// （查过 tao 0.35.3 的 macOS 实现：Resized 只从 windowDidResize 发出，最小化时尺寸没变；
/// 没有 miniaturize / 遮挡事件）。于是 `on_window_event` 的 Resized 分支在 mac 上永不触发，
/// 前端收不到 `app:visibility = false`，轮询和 CSS 动画在最小化后照常跑。
///
/// **为何查状态而不是补事件**：状态检查天然覆盖「任何没发事件的隐藏路径」，也不必写 objc
/// （那种代码在 Windows 上一行都测不到）。代价是最长 5s 才暂停——省电优化不是正确性问题。
///
/// **两项必须都查**：只查 `is_minimized()` 会**破坏托盘隐藏暂停**——收进托盘时窗口
/// `is_minimized()` 是 false，会误发 `visibility = true`，把已经暂停的轮询重新打开。
fn sync_window_visibility(handle: &tauri::AppHandle) {
    let Some(w) = handle.get_webview_window("main") else {
        return;
    };
    // 任一成立即视为不可见：收进托盘 / 系统级隐藏应用 → is_visible 为 false；
    // 最小化到 Dock 或任务栏 → is_minimized 为 true。
    // 读失败一律按「可见」处理：宁可漏暂停，也不能误暂停，把用户正看着的界面冻住。
    let hidden = !w.is_visible().unwrap_or(true) || w.is_minimized().unwrap_or(false);
    set_main_window_hidden(handle, hidden);
}

/// 后台周期任务加 panic 恢复：任务 panic 后该循环会**永久静默停止**，用户和日志都无感知。
/// 用 JoinHandle 的 panic 检测做自愈：内层任务 panic → 记录错误日志 → 短暂延迟后重新 spawn。
fn spawn_supervised<F>(name: &'static str, make_task: F)
where
    F: Fn() -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> + Send + 'static,
{
    tauri::async_runtime::spawn(async move {
        loop {
            let handle = tauri::async_runtime::spawn(make_task());
            match handle.await {
                Ok(()) => {
                    log::warn!("后台任务「{name}」意外正常退出（预期是永久循环），1s 后重启");
                }
                Err(e) => {
                    log::error!("后台任务「{name}」 panic，1s 后自愈重启：{e}");
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        }
    });
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    env_logger::init();
    #[cfg(windows)]
    clear_profile_override();
    let context = tauri::generate_context!();
    #[cfg(target_os = "macos")]
    let context = {
        let mut ctx = context;
        mac_window::configure(&mut ctx);
        ctx
    };

    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            // 重复启动：把界面唤到前台。窗口可能已被销毁（省内存模式），
            // 所以走 or_create——否则用户双击图标会没任何反应。
            show_or_create_main_window(app);
        }))
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .plugin(tauri_plugin_process::init());

    #[cfg(feature = "notifications")]
    let builder = builder.plugin(tauri_plugin_notification::init());

    #[cfg(target_os = "macos")]
    let builder =
        builder.on_web_content_process_terminate(webview_crash::on_web_content_terminated);
    builder
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let handle = app.handle().clone();
            let config_dir = handle
                .path()
                .app_config_dir()
                .map_err(|e| std::io::Error::other(format!("无法解析应用配置目录：{e}")))?;
            std::fs::create_dir_all(&config_dir)
                .map_err(|e| std::io::Error::other(format!("无法创建应用配置目录：{e}")))?;

            let app_config = config::load_config(&config_dir);
            let app_state = AppState::new(app_config, config_dir);
            app.manage(app_state.clone());

            // 注入 AppHandle 供需要发桌面通知的代码用（feature 关闭时不注入）。
            // 中毒恢复而非 unwrap：同 refresh_tray 的理由——一次 panic 不该让后续
            // 每个 setup 路径都连锁 panic。
            #[cfg(feature = "notifications")]
            {
                *app_state
                    .app_handle
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = Some(app.handle().clone());
            }

            // Updater 插件容错注册：pubkey 与签名私钥配对（见 tauri.conf.json）。
            // 更新源优先级：环境变量 APP_UPDATE_ENDPOINT（逗号分隔多 URL，按顺序故障转移）>
            // tauri.conf.json 的 plugins.updater.endpoints。
            // 用 match 兜底，避免 dev 环境端点不可达或配置误改导致 updater 初始化失败时
            // 拖垮整个应用启动。
            match app
                .handle()
                .plugin(tauri_plugin_updater::Builder::new().build())
            {
                Ok(_) => log::info!(
                    "Updater 插件已启用（更新源默认 tauri.conf.json 的 plugins.updater.endpoints，可用环境变量 APP_UPDATE_ENDPOINT 覆盖）"
                ),
                Err(e) => log::warn!("初始化 Updater 插件失败，已跳过：{e}"),
            }

            // Show main window (config: visible=false, decorations=false)
            if let Some(window) = app.get_webview_window("main") {
                initialize_window(&window);
            }

            // System tray
            let show_item = MenuItem::with_id(app, "show", "打开面板", true, None::<&str>)?;
            let check_update_item =
                MenuItem::with_id(app, "check_update", "检查更新", true, None::<&str>)?;
            let reload = MenuItem::with_id(app, "reload", "重新加载界面", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show_item, &check_update_item, &reload, &quit_item])?;

            TrayIconBuilder::with_id("main-tray")
                .tooltip(branding::APP_DISPLAY_NAME)
                .menu(&menu)
                .icon(tray_icon(true))
                // macOS 菜单栏要求**模板图标**：系统只取 alpha 通道、自己上色，以适配
                // 浅色/深色菜单栏与高亮选中态。我们的图标是代码绘制的**彩色状态圆点**，
                // 不声明为 template 在 mac 上会显得很突兀。
                //
                // 注意：只在这里设一次**不够**——`refresh_tray` 里的 `set_icon` 会换掉
                // NSImage、连带抹掉模板属性，那边已补上 `set_icon_as_template(true)`。
                .icon_as_template(cfg!(target_os = "macos"))
                // **必须显式设它**：Tauri 的 `show_menu_on_left_click` 默认为 `true`，
                // 而我们又在 `on_tray_icon_event` 里自己接了左键——于是左键会**同时**
                // 弹菜单（Tauri 默认行为）+ 切换窗口（我们的 handler）。
                //
                // 两个平台惯例相反，所以这里按平台分开：
                // - Windows：左键 = 开/收面板，右键 = 菜单。所以关掉它。
                // - macOS：菜单栏图标的惯例是**左键就开菜单**（右键在菜单栏几乎无人用），
                //   而菜单里已经有「打开面板」，所以保留 true，并在 handler 里跳过左键 toggle。
                .show_menu_on_left_click(cfg!(target_os = "macos"))
                .on_tray_icon_event(move |tray_app, event| {
                    // mac 上左键已由系统用于展开菜单，不再额外 toggle 窗口；
                    #[cfg(target_os = "macos")]
                    let _ = (tray_app, &event);
                    // 左键抬起：toggle 主窗口显隐（右键由 menu 接管）
                    #[cfg(not(target_os = "macos"))]
                    if let tauri::tray::TrayIconEvent::Click {
                        button: tauri::tray::MouseButton::Left,
                        button_state: tauri::tray::MouseButtonState::Up,
                        ..
                    } = event
                    {
                        match tray_app.app_handle().get_webview_window("main") {
                            Some(w) if w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false) => {
                                // 收起：走正常关闭流程，由 `CloseRequested` 根据
                                // 「关窗时释放界面内存」开关决定销毁还是仅隐藏——
                                // 判断只写在一处，这里不重复。
                                let _ = w.close();
                            }
                            // 窗口存在但不可见（秒开模式隐藏态，或最小化）→ 恢复；
                            // 窗口已被销毁（省内存模式）→ 重建。两种情况同一个入口。
                            _ => show_or_create_main_window(tray_app.app_handle()),
                        }
                    }
                })
                .on_menu_event(move |tray_app, event| match event.id.as_ref() {
                    "show" => show_or_create_main_window(tray_app.app_handle()),
                    "reload" => recover_crashed_main_window(tray_app.app_handle()),
                    "check_update" => {
                        show_or_create_main_window(tray_app.app_handle());
                        commands::check_update(tray_app.app_handle().clone());
                    }
                    "quit" => {
                        tray_app.exit(0);
                    }
                    _ => {}
                })
                .build(app)?;

            let tray_last: std::sync::Arc<std::sync::Mutex<(bool, String)>> =
                std::sync::Arc::new(std::sync::Mutex::new((
                    true,
                    branding::APP_DISPLAY_NAME.to_string(),
                )));
            {
                // 后台任务够着 AppHandle 的范式：setup 里克隆一份 move 进去
                //（不要在 AppState 里存 AppHandle——setup 之前它还不存在）。
                let bg_handle = app.handle().clone();
                let last = tray_last.clone();
                // 窗口可见性 5s 状态复核（mac 最小化不发窗口事件的兜底，见函数注释）。
                // G1 范式：套 spawn_supervised，panic 后自愈重启而非永久静默停止。
                spawn_supervised("窗口可见性复核", move || {
                    let bg = bg_handle.clone();
                    let last = last.clone();
                    Box::pin(async move {
                        let mut ticker = tokio::time::interval(std::time::Duration::from_secs(5));
                        loop {
                            ticker.tick().await;
                            sync_window_visibility(&bg);
                            // 业务应用把「刷新托盘状态」也放这里（承自生产实践的
                            // refresh_and_report_ip_change），本壳子无业务状态，
                            // 只保留去重刷新的调用范式。
                            if let Some(tray) = bg.tray_by_id("main-tray") {
                                refresh_tray(&tray, true, &branding::tray_tip_running(), &last);
                            }
                        }
                    })
                });
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            #[cfg(target_os = "macos")]
            mac_window::mac_center_traffic_lights,
            #[cfg(target_os = "macos")]
            mac_window::mac_titlebar_double_click,
            #[cfg(target_os = "macos")]
            mac_window::mac_main_window_mode,
            app_hidden,
            commands::report_ui_error,
            commands::create_desktop_shortcut,
            commands::get_config,
            commands::save_config,
            commands::get_autostart,
            commands::set_autostart,
            commands::install_dir,
            commands::reveal_install_dir,
            commands::open_external,
            commands::get_app_info,
            commands::start_update,
            commands::check_update,
        ])
        .on_window_event(|window, event| match event {
            _ if window.label() != "main" => (),
            #[cfg(target_os = "macos")]
            tauri::WindowEvent::Destroyed => mac_window::detach(),
            tauri::WindowEvent::CloseRequested { api, .. } => {
                // 配置正在写入时优先保留页面，避免在 UI 线程等待异步写锁。
                let release = window.state::<Arc<AppState>>().config.try_read()
                    .is_ok_and(|c| c.release_webview_on_close);
                #[cfg(target_os = "macos")]
                let release = release && mac_window::is_windowed();
                if !release {
                    api.prevent_close();
                    #[cfg(target_os = "macos")]
                    mac_window::hide();
                    #[cfg(not(target_os = "macos"))]
                    if window.hide().is_ok() {
                        set_main_window_hidden(window.app_handle(), true);
                    }
                }
            }
            tauri::WindowEvent::Resized(_) => {
                #[cfg(target_os = "macos")]
                mac_window::recenter_traffic_lights();
                sync_window_visibility(window.app_handle());
            }
            _ => {}
        })
        .build(context)?
        .run(|app, event| match event {
            tauri::RunEvent::WindowEvent {
                label, event: tauri::WindowEvent::Destroyed, ..
            } if label == "main" && REBUILD.swap(false, Ordering::SeqCst) => {
                show_or_create_main_window(app);
            }
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Reopen { .. } => {
                mac_window::cancel_pending();
                show_or_create_main_window(app);
            }
            // Cmd+Q 在窗口仍存在时也会传 None，只有最后一个窗口销毁时才阻止退出。
            tauri::RunEvent::ExitRequested { code: None, api, .. }
                if app.get_webview_window("main").is_none() => api.prevent_exit(),
            _ => {}
        });
    Ok(())
}
