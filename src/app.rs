use crate::ai::{self, AiReply, ChatPayload, TodoAction};
use crate::assets::AssetLibrary;
use crate::config::{self, AiConfig, AppSettings, MemoryMode, MemorySettings};
use crate::pack;
use crate::pet::{self, PetActor, PetTick};
use crate::storage::{Store, Todo};
use std::ffi::c_void;
use std::mem::size_of;
use std::path::PathBuf;
use std::ptr;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{SystemTime, UNIX_EPOCH};
use windows::core::{PCWSTR, PWSTR, w};
use windows::Win32::Foundation::{
    COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HDC, HGDIOBJ, HBITMAP, ReleaseDC, ScreenToClient,
    SelectObject, AC_SRC_ALPHA, AC_SRC_OVER,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, BM_GETCHECK, CB_ADDSTRING, CB_GETCURSEL, CB_RESETCONTENT, CB_SETCURSEL,
    CBS_DROPDOWNLIST,
    CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow, DispatchMessageW,
    GetCursorPos, GetDlgItem, GetMessageW, GetWindowLongPtrW, GetWindowRect, GetWindowTextW,
    GWL_EXSTYLE,
    GWLP_USERDATA, HMENU, HTCAPTION, HTTRANSPARENT, IDC_ARROW, LB_ADDSTRING, LB_GETCURSEL,
    LB_RESETCONTENT, LBS_STANDARD, LoadCursorW, MB_ICONWARNING, MB_OK,
    MF_STRING, MSG, MessageBoxW,
    PostQuitMessage, RegisterClassW, SendMessageW, SetForegroundWindow, SetTimer,
    SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow, SWP_FRAMECHANGED, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_SHOW, TrackPopupMenu, TranslateMessage, ULW_ALPHA,
    UpdateLayeredWindow, WM_APP, WM_CLOSE, WM_COMMAND, WM_CREATE, WM_DESTROY, WM_EXITSIZEMOVE,
    WM_LBUTTONDOWN,     WM_NCHITTEST, WM_RBUTTONUP, WM_TIMER, WNDCLASSW, WS_BORDER, WS_CAPTION, WS_CHILD,
    WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_OVERLAPPED, WS_POPUP,
    WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WINDOW_STYLE, BS_AUTOCHECKBOX, BS_DEFPUSHBUTTON,
    BS_PUSHBUTTON, ES_PASSWORD, WNDPROC,
};
use windows::Win32::UI::Controls::{
    WC_BUTTONW, WC_COMBOBOXW, WC_EDITW, WC_LISTBOXW, WC_STATICW,
};
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};

const TIMER_HITTEST: usize = 1;
const TIMER_ANIMATE: usize = 2;
const TIMER_REMINDER: usize = 3;
const TIMER_POINTS: usize = 4;
const ID_SETTINGS: usize = 101;
const ID_EXIT: usize = 102;
const ID_WARDROBE: usize = 103;
const ID_TODO: usize = 104;
const ID_AI_SETTINGS: usize = 105;
const ID_CHAT: usize = 106;
const WM_SETTINGS_APPLIED: u32 = WM_APP + 1;

const ID_NAME: i32 = 201;
const ID_TYPE: i32 = 202;
const ID_TRANSPARENCY: i32 = 203;
const ID_TOPMOST: i32 = 204;
const ID_SAVE: i32 = 205;
const ID_CANCEL: i32 = 206;
const ID_PERSONA: i32 = 207;

struct AppState {
    settings: AppSettings,
    pet: PetActor,
    store: Store,
    ai_config: AiConfig,
    memory: MemorySettings,
    assets: AssetLibrary,
    chat_session_id: Option<String>,
    settings_hwnd: Option<HWND>,
    wardrobe_hwnd: Option<HWND>,
    todo_hwnd: Option<HWND>,
    ai_settings_hwnd: Option<HWND>,
    chat_hwnd: Option<HWND>,
    mem_dc: HDC,
    bitmap: HBITMAP,
    bits: *mut u8,
}

struct SettingsState {
    main_hwnd: HWND,
    draft: AppSettings,
}

struct WardrobeState {
    main_hwnd: HWND,
    outfits: Vec<crate::storage::Outfit>,
}

struct TodoState {
    main_hwnd: HWND,
    todos: Vec<Todo>,
}

struct ToastState {
    text: String,
}

struct AiSettingsState {
    main_hwnd: HWND,
    draft: AiConfig,
    memory: MemorySettings,
    test_rx: Option<Receiver<Result<AiReply, String>>>,
}

struct ChatState {
    main_hwnd: HWND,
    session_id: String,
    reply_rx: Option<Receiver<Result<AiReply, String>>>,
    pending: Option<(String, TodoAction)>,
    /// 记忆档位为 `off` 时的内存态消息（不落库）。
    transient: Vec<(String, String)>,
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn create_canvas(screen_dc: HDC, size: u32) -> (HDC, HBITMAP, *mut u8) {
    let mem_dc = CreateCompatibleDC(Some(screen_dc));
    if mem_dc.0.is_null() {
        panic!("CreateCompatibleDC failed");
    }
    let mut info = BITMAPINFO::default();
    info.bmiHeader = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: size as i32,
        biHeight: -(size as i32),
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        ..Default::default()
    };
    let mut bits: *mut c_void = ptr::null_mut();
    let bitmap = CreateDIBSection(
        Some(mem_dc),
        &info,
        DIB_RGB_COLORS,
        &mut bits,
        None,
        0,
    )
    .expect("CreateDIBSection");
    SelectObject(mem_dc, HGDIOBJ(bitmap.0));
    (mem_dc, bitmap, bits as *mut u8)
}

unsafe fn destroy_canvas(state: &mut AppState) {
    if !state.bitmap.0.is_null() {
        DeleteObject(HGDIOBJ(state.bitmap.0));
        state.bitmap = HBITMAP(ptr::null_mut());
    }
    if !state.mem_dc.0.is_null() {
        DeleteDC(state.mem_dc);
        state.mem_dc = HDC(ptr::null_mut());
    }
    state.bits = ptr::null_mut();
}

unsafe fn app_state(hwnd: HWND) -> &'static mut AppState {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppState;
    &mut *ptr
}

unsafe fn settings_state(hwnd: HWND) -> &'static mut SettingsState {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SettingsState;
    &mut *ptr
}

unsafe fn paint(hwnd: HWND, state: &AppState) {
    let screen_dc = GetDC(Some(hwnd));
    pet::render_pet(
        state.mem_dc,
        state.bits,
        &state.settings,
        &state.pet,
        &state.assets,
    );
    let size = state.settings.window_size as i32;
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: state.settings.transparency,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    let source = POINT { x: 0, y: 0 };
    let dimensions = SIZE { cx: size, cy: size };
    let _ = UpdateLayeredWindow(
        hwnd,
        Some(screen_dc),
        None,
        Some(&dimensions),
        Some(state.mem_dc),
        Some(&source),
        COLORREF(0),
        Some(&blend),
        ULW_ALPHA,
    );
    ReleaseDC(Some(hwnd), screen_dc);
}

unsafe fn apply_topmost(hwnd: HWND, enabled: bool) {
    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
    let wanted = if enabled {
        ex | WS_EX_TOPMOST.0 as isize
    } else {
        ex & !(WS_EX_TOPMOST.0 as isize)
    };
    if wanted != ex {
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, wanted);
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

unsafe fn update_click_through(hwnd: HWND, state: &AppState) {
    let mut cursor = POINT::default();
    if GetCursorPos(&mut cursor).is_err() {
        return;
    }
    ScreenToClient(hwnd, &mut cursor);
    let size = state.settings.window_size as i32;
    let inside = cursor.x >= 0
        && cursor.y >= 0
        && cursor.x <= size
        && cursor.y <= size
        && pet::hit_test(cursor.x, cursor.y, state.settings.window_size);
    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
    let wanted = if inside {
        ex & !(WS_EX_TRANSPARENT.0 as isize)
    } else {
        ex | WS_EX_TRANSPARENT.0 as isize
    };
    if wanted != ex {
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, wanted);
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

unsafe fn persist_position(hwnd: HWND, state: &mut AppState) {
    let mut rect = RECT::default();
    if GetWindowRect(hwnd, &mut rect).is_ok() {
        state.settings.position = (rect.left, rect.top);
        let _ = config::save_settings(&state.settings);
    }
}

unsafe fn show_context_menu(hwnd: HWND) {
    let Some(menu) = CreatePopupMenu().ok() else {
        return;
    };
    let _ = AppendMenuW(menu, MF_STRING, ID_SETTINGS, w!("设置(&S)"));
    let _ = AppendMenuW(menu, MF_STRING, ID_WARDROBE, w!("衣橱(&W)"));
    let _ = AppendMenuW(menu, MF_STRING, ID_TODO, w!("待办提醒(&T)"));
    let _ = AppendMenuW(menu, MF_STRING, ID_CHAT, w!("和宠物聊天(&C)"));
    let _ = AppendMenuW(menu, MF_STRING, ID_AI_SETTINGS, w!("AI 设置(&A)"));
    let _ = AppendMenuW(menu, MF_STRING, ID_EXIT, w!("退出(&X)"));
    let mut cursor = POINT::default();
    if GetCursorPos(&mut cursor).is_ok() {
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenu(
            menu,
            windows::Win32::UI::WindowsAndMessaging::TPM_RIGHTBUTTON
                | windows::Win32::UI::WindowsAndMessaging::TPM_LEFTALIGN,
            cursor.x,
            cursor.y,
            None,
            hwnd,
            None,
        );
    }
    DestroyMenu(menu);
}

unsafe fn apply_settings(hwnd: HWND, state: &mut AppState, incoming: &AppSettings) {
    let incoming = config::sanitize(incoming.clone());
    if incoming.window_size != state.settings.window_size {
        destroy_canvas(state);
        let screen = GetDC(None);
        let (dc, bitmap, bits) = create_canvas(screen, incoming.window_size);
        ReleaseDC(None, screen);
        state.mem_dc = dc;
        state.bitmap = bitmap;
        state.bits = bits;
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            incoming.window_size as i32,
            incoming.window_size as i32,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
    state.settings = incoming;
    apply_topmost(hwnd, state.settings.always_on_top);
    let _ = config::save_settings(&state.settings);
    let warnings = reload_assets(state);
    paint(hwnd, state);
    for warning in warnings.iter().take(2) {
        show_toast(hwnd, warning);
    }
}

unsafe extern "system" fn main_wndproc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_CREATE => {
            let create = &*(lparam.0 as *const windows::Win32::UI::WindowsAndMessaging::CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
            SetTimer(Some(hwnd), TIMER_HITTEST, 80, None);
            SetTimer(Some(hwnd), TIMER_ANIMATE, 60, None);
            SetTimer(Some(hwnd), TIMER_REMINDER, 1000, None);
            SetTimer(Some(hwnd), TIMER_POINTS, 600_000, None);
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_HITTEST {
                update_click_through(hwnd, app_state(hwnd));
            } else if wparam.0 == TIMER_ANIMATE {
                let state = app_state(hwnd);
                let tick = state.pet.tick(std::time::Instant::now());
                if let PetTick::Move(dx) = tick {
                    let mut rect = RECT::default();
                    if GetWindowRect(hwnd, &mut rect).is_ok() {
                        let _ = SetWindowPos(
                            hwnd,
                            None,
                            rect.left + dx,
                            rect.top,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                        );
                    }
                }
                paint(hwnd, state);
            } else if wparam.0 == TIMER_REMINDER {
                let state = app_state(hwnd);
                let due = state.store.due_todos();
                if !due.is_empty() {
                    state.pet.notify_reminder();
                    for todo in &due {
                        show_toast(hwnd, &format!("提醒：{}", todo.title));
                        let _ = state.store.complete_todo(&todo.id);
                        let _ = state.store.add_points(1, "完成提醒");
                    }
                    paint(hwnd, state);
                }
            } else if wparam.0 == TIMER_POINTS {
                let state = app_state(hwnd);
                let _ = state.store.add_points(1, "使用时长");
            }
            LRESULT(0)
        }
        WM_NCHITTEST => {
            let x = (lparam.0 & 0xffff) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xffff) as i16 as i32;
            let mut point = POINT { x, y };
            ScreenToClient(hwnd, &mut point);
            if pet::hit_test(point.x, point.y, app_state(hwnd).settings.window_size) {
                LRESULT(HTCAPTION as isize)
            } else {
                LRESULT(HTTRANSPARENT as isize)
            }
        }
        WM_LBUTTONDOWN => {
            let state = app_state(hwnd);
            state.pet.notify_interaction();
            paint(hwnd, state);
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            show_context_menu(hwnd);
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xffff) as usize;
            match id {
                ID_SETTINGS => {
                    open_settings_window(hwnd, app_state(hwnd));
                }
                ID_WARDROBE => {
                    open_wardrobe_window(hwnd, app_state(hwnd));
                }
                ID_TODO => {
                    open_todo_window(hwnd, app_state(hwnd));
                }
                ID_AI_SETTINGS => {
                    open_ai_settings_window(hwnd, app_state(hwnd));
                }
                ID_CHAT => {
                    open_chat_window(hwnd, app_state(hwnd));
                }
                ID_EXIT => {
                    DestroyWindow(hwnd);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_SETTINGS_APPLIED => {
            let incoming = &*(lparam.0 as *const AppSettings);
            apply_settings(hwnd, app_state(hwnd), incoming);
            LRESULT(0)
        }
        WM_EXITSIZEMOVE => {
            persist_position(hwnd, app_state(hwnd));
            LRESULT(0)
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            let state = app_state(hwnd);
            persist_position(hwnd, state);
            let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(Some(hwnd), TIMER_HITTEST);
            let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(Some(hwnd), TIMER_ANIMATE);
            let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(Some(hwnd), TIMER_REMINDER);
            let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(Some(hwnd), TIMER_POINTS);
            destroy_canvas(state);
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

unsafe fn make_control(
    parent: HWND,
    class: windows::core::PCWSTR,
    text: &str,
    id: i32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    style: WINDOW_STYLE,
    hinstance: HINSTANCE,
) -> HWND {
    let label = wide(text);
    CreateWindowExW(
        Default::default(),
        class,
        PCWSTR(label.as_ptr()),
        style,
        x,
        y,
        width,
        height,
        Some(parent),
        Some(HMENU(id as usize as *mut c_void)),
        Some(hinstance),
        None,
    )
    .expect("settings control")
}

unsafe fn apply_control_font(hwnd: HWND, control: HWND) {
    let font = windows::Win32::Graphics::Gdi::GetStockObject(
        windows::Win32::Graphics::Gdi::DEFAULT_GUI_FONT,
    );
    SendMessageW(
        control,
        windows::Win32::UI::WindowsAndMessaging::WM_SETFONT,
        Some(WPARAM(font.0 as usize)),
        Some(LPARAM(1)),
    );
    let _ = hwnd;
}

unsafe fn read_text(hwnd: HWND) -> String {
    let mut buffer = [0u16; 128];
    let len = GetWindowTextW(hwnd, &mut buffer);
    String::from_utf16_lossy(&buffer[..len.max(0) as usize])
}

/// 装扮渲染缓存：由 `owned_items.equipped` 派生（评审 P2，唯一真源在存储层）。
unsafe fn refresh_equipped_cache(app: &mut AppState) {
    let equipped = app.store.equipped();
    app.pet.set_equipped(equipped);
}

/// 启动阶段的恢复/降级提示：必须让用户看见，不能只写日志。
unsafe fn show_notice(hwnd: HWND, text: &str) {
    let body = wide(text);
    MessageBoxW(
        Some(hwnd),
        PCWSTR(body.as_ptr()),
        w!("桌面宠物助手"),
        MB_OK | MB_ICONWARNING,
    );
}

/// 内置资源根目录：安装目录下的 `assets`，开发期再回退到当前目录。
fn asset_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            roots.push(dir.join("assets"));
        }
    }
    if let Ok(current) = std::env::current_dir() {
        roots.push(current.join("assets"));
    }
    roots
}

/// 已导入装扮包的存放目录。
fn packs_root() -> PathBuf {
    config::config_dir().join("packs")
}

/// 按当前窗口尺寸重新加载资源库，返回需要提示的告警。
unsafe fn reload_assets(state: &mut AppState) -> Vec<String> {
    let outfit_files = state.store.outfit_assets();
    let (library, warnings) =
        AssetLibrary::load(state.settings.window_size, &asset_roots(), &outfit_files);
    state.assets = library;
    warnings
}

/// 弹出文件选择框，让用户显式选择一个本地 zip 装扮包。
unsafe fn pick_pack_file(hwnd: HWND) -> Option<PathBuf> {
    let mut buffer = [0u16; 512];
    let filter: Vec<u16> = "装扮包 (*.zip)\0*.zip\0所有文件 (*.*)\0*.*\0\0"
        .encode_utf16()
        .collect();
    let title = wide("选择装扮包");
    let mut options = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(buffer.as_mut_ptr()),
        nMaxFile: buffer.len() as u32,
        lpstrTitle: PCWSTR(title.as_ptr()),
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    if !GetOpenFileNameW(&mut options).as_bool() {
        return None;
    }
    let len = buffer
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(buffer.len());
    let path = String::from_utf16_lossy(&buffer[..len]);
    if path.trim().is_empty() {
        None
    } else {
        Some(PathBuf::from(path))
    }
}

unsafe extern "system" fn settings_wndproc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_CREATE => {
            let create = &*(lparam.0 as *const windows::Win32::UI::WindowsAndMessaging::CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
            let state = settings_state(hwnd);
            let hinstance = HINSTANCE(GetModuleHandleW(None).unwrap().0);

            let labels = [
                ("宠物名字", 18, 22),
                ("宠物类型", 18, 60),
                ("透明度(%)", 18, 98),
                ("说话风格", 18, 166),
            ];
            for (text, x, y) in labels {
                let label = make_control(
                    hwnd,
                    WC_STATICW,
                    text,
                    0,
                    x,
                    y,
                    90,
                    22,
                    WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
                    hinstance,
                );
                apply_control_font(hwnd, label);
            }

            let name = make_control(
                hwnd,
                WC_EDITW,
                "",
                ID_NAME,
                110,
                20,
                210,
                24,
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | WS_BORDER.0),
                hinstance,
            );
            let combo = make_control(
                hwnd,
                WC_COMBOBOXW,
                "",
                ID_TYPE,
                110,
                58,
                210,
                90,
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | CBS_DROPDOWNLIST as u32),
                hinstance,
            );
            let transparency = make_control(
                hwnd,
                WC_EDITW,
                "",
                ID_TRANSPARENCY,
                110,
                96,
                210,
                24,
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | WS_BORDER.0),
                hinstance,
            );
            let topmost = make_control(
                hwnd,
                WC_BUTTONW,
                "窗口置顶",
                ID_TOPMOST,
                110,
                132,
                210,
                24,
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_AUTOCHECKBOX as u32),
                hinstance,
            );
            let persona = make_control(
                hwnd,
                WC_COMBOBOXW,
                "",
                ID_PERSONA,
                110,
                164,
                210,
                90,
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | CBS_DROPDOWNLIST as u32),
                hinstance,
            );
            for control in [name, combo, transparency, topmost, persona] {
                apply_control_font(hwnd, control);
            }
            make_control(
                hwnd,
                WC_BUTTONW,
                "保存",
                ID_SAVE,
                110,
                212,
                96,
                30,
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_DEFPUSHBUTTON as u32),
                hinstance,
            );
            make_control(
                hwnd,
                WC_BUTTONW,
                "取消",
                ID_CANCEL,
                224,
                212,
                96,
                30,
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_PUSHBUTTON as u32),
                hinstance,
            );

            let draft = &state.draft;
            let name_value = wide(&draft.pet_name);
            SetWindowTextW(name, PCWSTR(name_value.as_ptr()));
            let alpha = wide(&draft.transparency.to_string());
            SetWindowTextW(transparency, PCWSTR(alpha.as_ptr()));
            SendMessageW(combo, CB_ADDSTRING, None, Some(LPARAM(w!("猫").0 as isize)));
            SendMessageW(combo, CB_ADDSTRING, None, Some(LPARAM(w!("狗").0 as isize)));
            SendMessageW(
                combo,
                CB_SETCURSEL,
                Some(WPARAM(if draft.pet_type == "dog" { 1 } else { 0 })),
                None,
            );
            for text in ai::PERSONA_LABELS {
                let value = wide(text);
                SendMessageW(
                    persona,
                    CB_ADDSTRING,
                    None,
                    Some(LPARAM(value.as_ptr() as isize)),
                );
            }
            let persona_index = ai::PERSONA_IDS
                .iter()
                .position(|id| *id == draft.persona_id)
                .unwrap_or(0);
            SendMessageW(
                persona,
                CB_SETCURSEL,
                Some(WPARAM(persona_index)),
                None,
            );
            if draft.always_on_top {
                SendMessageW(
                    topmost,
                    windows::Win32::UI::WindowsAndMessaging::BM_SETCHECK,
                    Some(WPARAM(1)),
                    None,
                );
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xffff) as i32;
            match id {
                ID_SAVE => {
                    let state = settings_state(hwnd);
                    let mut draft = state.draft.clone();
                    draft.pet_name = read_text(GetDlgItem(Some(hwnd), ID_NAME).unwrap());
                    let alpha_text = read_text(GetDlgItem(Some(hwnd), ID_TRANSPARENCY).unwrap());
                    draft.transparency = alpha_text.trim().parse::<u8>().unwrap_or(100);
                    let combo_index = SendMessageW(
                        GetDlgItem(Some(hwnd), ID_TYPE).unwrap(),
                        CB_GETCURSEL,
                        None,
                        None,
                    )
                    .0;
                    draft.pet_type = if combo_index == 1 {
                        "dog".to_string()
                    } else {
                        "cat".to_string()
                    };
                    let checked = SendMessageW(
                        GetDlgItem(Some(hwnd), ID_TOPMOST).unwrap(),
                        BM_GETCHECK,
                        None,
                        None,
                    )
                    .0;
                    draft.always_on_top = checked != 0;
                    let persona_index = SendMessageW(
                        GetDlgItem(Some(hwnd), ID_PERSONA).unwrap(),
                        CB_GETCURSEL,
                        None,
                        None,
                    )
                    .0;
                    draft.persona_id = usize::try_from(persona_index)
                        .ok()
                        .and_then(|index| ai::PERSONA_IDS.get(index).copied())
                        .unwrap_or("auto")
                        .to_string();
                    let main = state.main_hwnd;
                    SendMessageW(
                        main,
                        WM_SETTINGS_APPLIED,
                        None,
                        Some(LPARAM(&draft as *const AppSettings as isize)),
                    );
                    DestroyWindow(hwnd);
                }
                ID_CANCEL => {
                    DestroyWindow(hwnd);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SettingsState;
            if !ptr.is_null() {
                let state = settings_state(hwnd);
                app_state(state.main_hwnd).settings_hwnd = None;
                drop(Box::from_raw(ptr));
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

unsafe fn open_settings_window(main_hwnd: HWND, state: &mut AppState) {
    if let Some(hwnd) = state.settings_hwnd {
        let _ = SetForegroundWindow(hwnd);
        return;
    }
    let boxed = Box::new(SettingsState {
        main_hwnd,
        draft: state.settings.clone(),
    });
    let ptr = Box::into_raw(boxed);
    let hinstance = HINSTANCE(GetModuleHandleW(None).unwrap().0);
    let hwnd = CreateWindowExW(
        Default::default(),
        w!("DesktopPetSettings"),
        w!("设置 - 桌面宠物助手"),
        WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU,
        260,
        180,
        350,
        300,
        None,
        None,
        Some(hinstance),
        Some(ptr as *const c_void),
    );
    match hwnd {
        Ok(hwnd) => {
            let _ = apply_control_font(hwnd, hwnd);
            ShowWindow(hwnd, SW_SHOW);
            state.settings_hwnd = Some(hwnd);
        }
        Err(_) => {
            drop(Box::from_raw(ptr));
        }
    }
}

const ID_W_COMBO: i32 = 301;
const ID_W_STATUS: i32 = 302;
const ID_W_BUY: i32 = 303;
const ID_W_EQUIP: i32 = 304;
const ID_W_UNEQUIP: i32 = 305;
const ID_W_CLOSE: i32 = 306;
const ID_W_IMPORT: i32 = 307;
const ID_W_MESSAGE: i32 = 308;

const ID_T_TITLE: i32 = 401;
const ID_T_MINUTES: i32 = 402;
const ID_T_ADD: i32 = 403;
const ID_T_LIST: i32 = 404;
const ID_T_DELETE: i32 = 405;
const ID_T_CLOSE: i32 = 406;

fn epoch_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

unsafe fn wardrobe_state(hwnd: HWND) -> &'static mut WardrobeState {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WardrobeState;
    &mut *ptr
}

unsafe fn todo_state(hwnd: HWND) -> &'static mut TodoState {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut TodoState;
    &mut *ptr
}

unsafe fn toast_state(hwnd: HWND) -> &'static mut ToastState {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ToastState;
    &mut *ptr
}

unsafe fn refresh_wardrobe(hwnd: HWND) {
    let main_hwnd = wardrobe_state(hwnd).main_hwnd;
    let app = app_state(main_hwnd);
    let outfits = app.store.list_outfits(&app.settings.pet_type);
    let state = wardrobe_state(hwnd);
    state.outfits = outfits;
    let combo = GetDlgItem(Some(hwnd), ID_W_COMBO).unwrap();
    SendMessageW(combo, CB_RESETCONTENT, None, None);
    for outfit in &state.outfits {
        let status = if !outfit.owned {
            "未拥有"
        } else if outfit.equipped {
            "已穿戴"
        } else {
            "已拥有"
        };
        let label = format!(
            "{} · {} · {} 分 · {}",
            outfit.name,
            outfit.category.label(),
            outfit.price,
            status
        );
        let wide_label = wide(&label);
        SendMessageW(
            combo,
            CB_ADDSTRING,
            None,
            Some(LPARAM(wide_label.as_ptr() as isize)),
        );
    }
    SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(0)), None);
    let text = format!("当前积分：{}", app.store.balance());
    let wide_text = wide(&text);
    SetWindowTextW(
        GetDlgItem(Some(hwnd), ID_W_STATUS).unwrap(),
        PCWSTR(wide_text.as_ptr()),
    );
}

unsafe extern "system" fn wardrobe_wndproc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_CREATE => {
            let create = &*(lparam.0 as *const windows::Win32::UI::WindowsAndMessaging::CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
            let hinstance = HINSTANCE(GetModuleHandleW(None).unwrap().0);
            let combo = make_control(
                hwnd,
                WC_COMBOBOXW,
                "",
                ID_W_COMBO,
                20,
                18,
                320,
                130,
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | CBS_DROPDOWNLIST as u32),
                hinstance,
            );
            let status = make_control(
                hwnd,
                WC_STATICW,
                "",
                ID_W_STATUS,
                20,
                154,
                320,
                22,
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
                hinstance,
            );
            for (id, text, x) in [
                (ID_W_BUY, "购买", 20),
                (ID_W_EQUIP, "穿戴", 120),
                (ID_W_UNEQUIP, "卸下", 220),
            ] {
                let button = make_control(
                    hwnd,
                    WC_BUTTONW,
                    text,
                    id,
                    x,
                    190,
                    90,
                    28,
                    WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_PUSHBUTTON as u32),
                    hinstance,
                );
                apply_control_font(hwnd, button);
            }
            let close = make_control(
                hwnd,
                WC_BUTTONW,
                "关闭",
                ID_W_CLOSE,
                20,
                230,
                90,
                28,
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_PUSHBUTTON as u32),
                hinstance,
            );
            let import = make_control(
                hwnd,
                WC_BUTTONW,
                "导入装扮包…",
                ID_W_IMPORT,
                120,
                230,
                220,
                28,
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_PUSHBUTTON as u32),
                hinstance,
            );
            let message = make_control(
                hwnd,
                WC_STATICW,
                "可导入本地 zip 装扮包，导入时校验扩展名、路径与 SHA-256",
                ID_W_MESSAGE,
                20,
                266,
                320,
                22,
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
                hinstance,
            );
            for control in [combo, status, close, import, message] {
                apply_control_font(hwnd, control);
            }
            refresh_wardrobe(hwnd);
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xffff) as i32;
            match id {
                ID_W_BUY | ID_W_EQUIP | ID_W_UNEQUIP => {
                    let index = SendMessageW(
                        GetDlgItem(Some(hwnd), ID_W_COMBO).unwrap(),
                        CB_GETCURSEL,
                        None,
                        None,
                    )
                    .0;
                    let main_hwnd = wardrobe_state(hwnd).main_hwnd;
                    let outfit_id = {
                        let state = wardrobe_state(hwnd);
                        match usize::try_from(index).ok().and_then(|i| state.outfits.get(i)) {
                            Some(outfit) => outfit.id.clone(),
                            None => String::new(),
                        }
                    };
                    if !outfit_id.is_empty() {
                        let app = app_state(main_hwnd);
                        if id == ID_W_BUY {
                            let _ = app.store.buy_outfit(&outfit_id);
                        } else {
                            let equip = id == ID_W_EQUIP;
                            let _ = app.store.set_equipped(&outfit_id, equip);
                            refresh_equipped_cache(app);
                            paint(main_hwnd, app);
                        }
                    }
                    refresh_wardrobe(hwnd);
                }
                ID_W_IMPORT => {
                    let main_hwnd = wardrobe_state(hwnd).main_hwnd;
                    if let Some(path) = pick_pack_file(hwnd) {
                        let app = app_state(main_hwnd);
                        let result = pack::import_pack(&path, &packs_root()).and_then(|report| {
                            let count = app
                                .store
                                .register_outfits(&report.items)
                                .map_err(|error| format!("登记装扮失败：{error}"))?;
                            let warnings = reload_assets(app);
                            Ok((report, count, warnings))
                        });
                        match result {
                            Ok((report, count, warnings)) => {
                                let mut text = format!(
                                    "已导入「{}」{} 件装扮，可用积分购买后穿戴",
                                    report.name, count
                                );
                                if let Some(first) = warnings.first() {
                                    text = format!("{text}；{first}");
                                }
                                set_status(hwnd, ID_W_MESSAGE, &text);
                            }
                            Err(error) => {
                                set_status(hwnd, ID_W_MESSAGE, &format!("导入失败：{error}"))
                            }
                        }
                    }
                    refresh_wardrobe(hwnd);
                }
                ID_W_CLOSE => {
                    DestroyWindow(hwnd);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WardrobeState;
            if !ptr.is_null() {
                let state = wardrobe_state(hwnd);
                app_state(state.main_hwnd).wardrobe_hwnd = None;
                drop(Box::from_raw(ptr));
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

unsafe fn open_wardrobe_window(main_hwnd: HWND, state: &mut AppState) {
    if let Some(hwnd) = state.wardrobe_hwnd {
        let _ = SetForegroundWindow(hwnd);
        return;
    }
    let outfits = state.store.list_outfits(&state.settings.pet_type);
    let ptr = Box::into_raw(Box::new(WardrobeState {
        main_hwnd,
        outfits,
    }));
    let hinstance = HINSTANCE(GetModuleHandleW(None).unwrap().0);
    match CreateWindowExW(
        Default::default(),
        w!("DesktopPetWardrobe"),
        w!("衣橱 - 桌面宠物助手"),
        WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU,
        300,
        200,
        380,
        345,
        None,
        None,
        Some(hinstance),
        Some(ptr as *const c_void),
    ) {
        Ok(hwnd) => {
            ShowWindow(hwnd, SW_SHOW);
            state.wardrobe_hwnd = Some(hwnd);
        }
        Err(_) => {
            drop(Box::from_raw(ptr));
        }
    }
}

unsafe fn refresh_todos(hwnd: HWND) {
    let main_hwnd = todo_state(hwnd).main_hwnd;
    let app = app_state(main_hwnd);
    let todos: Vec<Todo> = app
        .store
        .list_todos()
        .into_iter()
        .filter(|todo| !todo.done)
        .collect();
    let state = todo_state(hwnd);
    state.todos = todos;
    let list = GetDlgItem(Some(hwnd), ID_T_LIST).unwrap();
    SendMessageW(list, LB_RESETCONTENT, None, None);
    let now = epoch_secs();
    for todo in &state.todos {
        let minutes = (todo.due_at - now) / 60;
        let label = if minutes <= 0 {
            format!("{} · 即将提醒", todo.title)
        } else {
            format!("{} · {} 分钟后", todo.title, minutes)
        };
        let wide_label = wide(&label);
        SendMessageW(
            list,
            LB_ADDSTRING,
            None,
            Some(LPARAM(wide_label.as_ptr() as isize)),
        );
    }
}

unsafe extern "system" fn todo_wndproc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_CREATE => {
            let create = &*(lparam.0 as *const windows::Win32::UI::WindowsAndMessaging::CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
            let hinstance = HINSTANCE(GetModuleHandleW(None).unwrap().0);
            for (text, x, y) in [("待办内容", 18, 20), ("分钟后提醒", 18, 58)] {
                let label = make_control(
                    hwnd,
                    WC_STATICW,
                    text,
                    0,
                    x,
                    y,
                    90,
                    22,
                    WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
                    hinstance,
                );
                apply_control_font(hwnd, label);
            }
            let controls = [
                make_control(hwnd, WC_EDITW, "", ID_T_TITLE, 110, 18, 210, 24, WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | WS_BORDER.0), hinstance),
                make_control(hwnd, WC_EDITW, "10", ID_T_MINUTES, 110, 56, 210, 24, WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | WS_BORDER.0), hinstance),
                make_control(hwnd, WC_BUTTONW, "添加", ID_T_ADD, 18, 96, 90, 28, WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_DEFPUSHBUTTON as u32), hinstance),
                make_control(hwnd, WC_BUTTONW, "删除", ID_T_DELETE, 120, 96, 90, 28, WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_PUSHBUTTON as u32), hinstance),
                make_control(hwnd, WC_BUTTONW, "关闭", ID_T_CLOSE, 222, 96, 90, 28, WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_PUSHBUTTON as u32), hinstance),
                make_control(hwnd, WC_LISTBOXW, "", ID_T_LIST, 18, 136, 294, 130, WINDOW_STYLE(LBS_STANDARD as u32 | WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0), hinstance),
            ];
            for control in controls {
                apply_control_font(hwnd, control);
            }
            refresh_todos(hwnd);
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xffff) as i32;
            match id {
                ID_T_ADD => {
                    let title = read_text(GetDlgItem(Some(hwnd), ID_T_TITLE).unwrap());
                    let minutes = read_text(GetDlgItem(Some(hwnd), ID_T_MINUTES).unwrap())
                        .trim()
                        .parse::<i64>()
                        .unwrap_or(10)
                        .clamp(1, 60 * 24 * 30);
                    if !title.trim().is_empty() {
                        let main_hwnd = todo_state(hwnd).main_hwnd;
                        let app = app_state(main_hwnd);
                        let _ = app.store.add_todo(
                            &title,
                            epoch_secs() + minutes * 60,
                            "manual",
                            true,
                        );
                        refresh_todos(hwnd);
                    }
                }
                ID_T_DELETE => {
                    let index = SendMessageW(
                        GetDlgItem(Some(hwnd), ID_T_LIST).unwrap(),
                        LB_GETCURSEL,
                        None,
                        None,
                    )
                    .0;
                    let main_hwnd = todo_state(hwnd).main_hwnd;
                    let selected = usize::try_from(index)
                        .ok()
                        .and_then(|i| todo_state(hwnd).todos.get(i))
                        .map(|todo| todo.id.clone());
                    if let Some(id) = selected {
                        let _ = app_state(main_hwnd).store.delete_todo(&id);
                        refresh_todos(hwnd);
                    }
                }
                ID_T_CLOSE => {
                    DestroyWindow(hwnd);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut TodoState;
            if !ptr.is_null() {
                let state = todo_state(hwnd);
                app_state(state.main_hwnd).todo_hwnd = None;
                drop(Box::from_raw(ptr));
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

unsafe fn open_todo_window(main_hwnd: HWND, state: &mut AppState) {
    if let Some(hwnd) = state.todo_hwnd {
        let _ = SetForegroundWindow(hwnd);
        return;
    }
    let ptr = Box::into_raw(Box::new(TodoState {
        main_hwnd,
        todos: Vec::new(),
    }));
    let hinstance = HINSTANCE(GetModuleHandleW(None).unwrap().0);
    match CreateWindowExW(
        Default::default(),
        w!("DesktopPetTodo"),
        w!("待办提醒 - 桌面宠物助手"),
        WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU,
        320,
        210,
        360,
        330,
        None,
        None,
        Some(hinstance),
        Some(ptr as *const c_void),
    ) {
        Ok(hwnd) => {
            ShowWindow(hwnd, SW_SHOW);
            state.todo_hwnd = Some(hwnd);
        }
        Err(_) => {
            drop(Box::from_raw(ptr));
        }
    }
}

unsafe fn show_toast(main_hwnd: HWND, text: &str) {
    let ptr = Box::into_raw(Box::new(ToastState {
        text: text.to_string(),
    }));
    let hinstance = HINSTANCE(GetModuleHandleW(None).unwrap().0);
    let mut rect = RECT::default();
    let (x, y) = if GetWindowRect(main_hwnd, &mut rect).is_ok() {
        (rect.left + 16, rect.top + 16)
    } else {
        (200, 200)
    };
    match CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
        w!("DesktopPetToast"),
        w!("桌面宠物提醒"),
        WS_POPUP | WS_BORDER,
        x,
        y,
        280,
        64,
        None,
        None,
        Some(hinstance),
        Some(ptr as *const c_void),
    ) {
        Ok(hwnd) => {
            SetTimer(Some(hwnd), 1, 8000, None);
            ShowWindow(hwnd, SW_SHOW);
        }
        Err(_) => {
            drop(Box::from_raw(ptr));
        }
    }
}

unsafe extern "system" fn toast_wndproc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_CREATE => {
            let create = &*(lparam.0 as *const windows::Win32::UI::WindowsAndMessaging::CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
            let hinstance = HINSTANCE(GetModuleHandleW(None).unwrap().0);
            let text = wide(&toast_state(hwnd).text);
            let label = CreateWindowExW(
                Default::default(),
                WC_STATICW,
                PCWSTR(text.as_ptr()),
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
                8,
                8,
                264,
                44,
                Some(hwnd),
                None,
                Some(hinstance),
                None,
            );
            apply_control_font(hwnd, label.unwrap_or_default());
            LRESULT(0)
        }
        WM_TIMER => {
            DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ToastState;
            if !ptr.is_null() {
                let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(Some(hwnd), 1);
                drop(Box::from_raw(ptr));
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

const ID_AI_URL: i32 = 501;
const ID_AI_MODEL: i32 = 502;
const ID_AI_TEMP: i32 = 503;
const ID_AI_TOKENS: i32 = 504;
const ID_AI_TIMEOUT: i32 = 505;
const ID_AI_ENABLED: i32 = 506;
const ID_AI_KEY: i32 = 507;
const ID_AI_TEST: i32 = 508;
const ID_AI_SAVE: i32 = 509;
const ID_AI_CLEAR: i32 = 510;
const ID_AI_CLOSE: i32 = 511;
const ID_AI_STATUS: i32 = 512;
const ID_AI_MEMORY: i32 = 513;
const ID_AI_ROUNDS: i32 = 514;
const ID_AI_CTX_TOKENS: i32 = 515;

const ID_CHAT_LIST: i32 = 601;
const ID_CHAT_INPUT: i32 = 602;
const ID_CHAT_SEND: i32 = 603;
const ID_CHAT_CLEAR: i32 = 604;
const ID_CHAT_CONFIRM: i32 = 605;
const ID_CHAT_CANCEL: i32 = 606;
const ID_CHAT_CLOSE: i32 = 607;
const ID_CHAT_STATUS: i32 = 608;

unsafe fn ai_settings_state(hwnd: HWND) -> &'static mut AiSettingsState {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AiSettingsState;
    &mut *ptr
}

unsafe fn chat_state(hwnd: HWND) -> &'static mut ChatState {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ChatState;
    &mut *ptr
}

unsafe fn set_status(hwnd: HWND, id: i32, text: &str) {
    let value = wide(text);
    if let Ok(control) = GetDlgItem(Some(hwnd), id) {
        SetWindowTextW(control, PCWSTR(value.as_ptr()));
    }
}

unsafe fn read_ai_settings_from_controls(hwnd: HWND) -> AiConfig {
    let number = |id: i32, default: f64| -> f64 {
        read_text(GetDlgItem(Some(hwnd), id).unwrap_or_default())
            .trim()
            .parse::<f64>()
            .unwrap_or(default)
    };
    let enabled = SendMessageW(
        GetDlgItem(Some(hwnd), ID_AI_ENABLED).unwrap_or_default(),
        BM_GETCHECK,
        None,
        None,
    )
    .0
        != 0;
    config::sanitize_ai_config(AiConfig {
        api_url: read_text(GetDlgItem(Some(hwnd), ID_AI_URL).unwrap_or_default()),
        model: read_text(GetDlgItem(Some(hwnd), ID_AI_MODEL).unwrap_or_default()),
        temperature: number(ID_AI_TEMP, 0.7) as f32,
        max_tokens: number(ID_AI_TOKENS, 512.0) as u32,
        timeout_ms: number(ID_AI_TIMEOUT, 20000.0) as u64,
        enabled,
    })
}

unsafe fn read_memory_settings_from_controls(hwnd: HWND, current: &MemorySettings) -> MemorySettings {
    let number = |id: i32, default: f64| -> f64 {
        read_text(GetDlgItem(Some(hwnd), id).unwrap_or_default())
            .trim()
            .parse::<f64>()
            .unwrap_or(default)
    };
    let index = SendMessageW(
        GetDlgItem(Some(hwnd), ID_AI_MEMORY).unwrap_or_default(),
        CB_GETCURSEL,
        None,
        None,
    )
    .0;
    let memory_mode = match index {
        0 => MemoryMode::Off,
        2 => MemoryMode::CrossSession,
        _ => MemoryMode::Session,
    };
    config::sanitize_memory_settings(MemorySettings {
        memory_mode,
        max_context_rounds: number(ID_AI_ROUNDS, current.max_context_rounds as f64) as u32,
        max_context_tokens: number(ID_AI_CTX_TOKENS, current.max_context_tokens as f64) as u32,
        summary_enabled: current.summary_enabled,
    })
}

unsafe extern "system" fn ai_settings_wndproc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_CREATE => {
            let create = &*(lparam.0 as *const windows::Win32::UI::WindowsAndMessaging::CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
            let hinstance = HINSTANCE(GetModuleHandleW(None).unwrap().0);
            let draft = ai_settings_state(hwnd).draft.clone();
            let fields = [
                ("API 地址", ID_AI_URL, 20, draft.api_url.clone(), false),
                ("模型名称", ID_AI_MODEL, 58, draft.model.clone(), false),
                ("温度", ID_AI_TEMP, 96, draft.temperature.to_string(), false),
                ("最大 tokens", ID_AI_TOKENS, 134, draft.max_tokens.to_string(), false),
                ("超时(ms)", ID_AI_TIMEOUT, 172, draft.timeout_ms.to_string(), false),
                ("API Key", ID_AI_KEY, 210, String::new(), true),
            ];
            for (label, id, y, value, password) in fields {
                let caption = make_control(hwnd, WC_STATICW, label, 0, 18, y, 92, 22, WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0), hinstance);
                let style = WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | WS_BORDER.0
                    | if password { ES_PASSWORD as u32 } else { 0 };
                let edit = make_control(hwnd, WC_EDITW, "", id, 118, y, 270, 22, WINDOW_STYLE(style), hinstance);
                apply_control_font(hwnd, caption);
                apply_control_font(hwnd, edit);
                if !value.is_empty() {
                    let wide_value = wide(&value);
                    SetWindowTextW(edit, PCWSTR(wide_value.as_ptr()));
                }
            }
            let memory = ai_settings_state(hwnd).memory.clone();
            let memory_caption = make_control(hwnd, WC_STATICW, "记忆档位", 0, 18, 248, 92, 22, WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0), hinstance);
            let memory_combo = make_control(hwnd, WC_COMBOBOXW, "", ID_AI_MEMORY, 118, 248, 270, 90, WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | CBS_DROPDOWNLIST as u32), hinstance);
            for control in [memory_caption, memory_combo] {
                apply_control_font(hwnd, control);
            }
            for mode in [MemoryMode::Off, MemoryMode::Session, MemoryMode::CrossSession] {
                let value = wide(mode.label());
                SendMessageW(memory_combo, CB_ADDSTRING, None, Some(LPARAM(value.as_ptr() as isize)));
            }
            let mode_index = match memory.memory_mode {
                MemoryMode::Off => 0,
                MemoryMode::Session => 1,
                MemoryMode::CrossSession => 2,
            };
            SendMessageW(memory_combo, CB_SETCURSEL, Some(WPARAM(mode_index)), None);
            for (label, id, y, value) in [
                ("上下文轮数", ID_AI_ROUNDS, 286, memory.max_context_rounds.to_string()),
                ("上下文 token", ID_AI_CTX_TOKENS, 324, memory.max_context_tokens.to_string()),
            ] {
                let caption = make_control(hwnd, WC_STATICW, label, 0, 18, y, 92, 22, WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0), hinstance);
                let edit = make_control(hwnd, WC_EDITW, "", id, 118, y, 270, 22, WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | WS_BORDER.0), hinstance);
                apply_control_font(hwnd, caption);
                apply_control_font(hwnd, edit);
                let wide_value = wide(&value);
                SetWindowTextW(edit, PCWSTR(wide_value.as_ptr()));
            }
            let enabled = make_control(hwnd, WC_BUTTONW, "启用自定义 AI", ID_AI_ENABLED, 118, 362, 270, 24, WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_AUTOCHECKBOX as u32), hinstance);
            apply_control_font(hwnd, enabled);
            if draft.enabled {
                SendMessageW(enabled, windows::Win32::UI::WindowsAndMessaging::BM_SETCHECK, Some(WPARAM(1)), None);
            }
            for (id, text, x) in [
                (ID_AI_TEST, "测试连接", 18),
                (ID_AI_SAVE, "保存", 120),
                (ID_AI_CLEAR, "清除密钥", 222),
                (ID_AI_CLOSE, "关闭", 324),
            ] {
                let button = make_control(hwnd, WC_BUTTONW, text, id, x, 398, 92, 28, WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_PUSHBUTTON as u32), hinstance);
                apply_control_font(hwnd, button);
            }
            let status = make_control(hwnd, WC_STATICW, "密钥仅保存在本机 Windows 凭据管理器", ID_AI_STATUS, 18, 438, 398, 22, WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0), hinstance);
            apply_control_font(hwnd, status);
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xffff) as i32;
            match id {
                ID_AI_TEST => {
                    let draft = read_ai_settings_from_controls(hwnd);
                    let key = read_text(GetDlgItem(Some(hwnd), ID_AI_KEY).unwrap_or_default());
                    let key = if key.trim().is_empty() {
                        ai::get_api_key().unwrap_or_default()
                    } else {
                        key
                    };
                    let (tx, rx) = mpsc::channel();
                    std::thread::spawn(move || {
                        let _ = tx.send(ai::test_ai_connection(&draft, &key));
                    });
                    ai_settings_state(hwnd).test_rx = Some(rx);
                    SetTimer(Some(hwnd), 1, 200, None);
                    set_status(hwnd, ID_AI_STATUS, "正在测试连接…");
                }
                ID_AI_SAVE => {
                    let draft = read_ai_settings_from_controls(hwnd);
                    let memory = read_memory_settings_from_controls(
                        hwnd,
                        &ai_settings_state(hwnd).memory,
                    );
                    let key = read_text(GetDlgItem(Some(hwnd), ID_AI_KEY).unwrap_or_default());
                    let key_result = if key.trim().is_empty() {
                        Ok(())
                    } else {
                        ai::set_api_key(&key)
                    };
                    let saved = key_result
                        .and_then(|_| config::save_ai_config(&draft).map_err(|e| e.to_string()))
                        .and_then(|_| {
                            config::save_memory_settings(&memory).map_err(|e| e.to_string())
                        });
                    match saved {
                        Ok(()) => {
                            let main = ai_settings_state(hwnd).main_hwnd;
                            let app = app_state(main);
                            app.ai_config = draft;
                            app.memory = memory.clone();
                            ai_settings_state(hwnd).memory = memory.clone();
                            let hint = if memory.memory_mode == MemoryMode::CrossSession {
                                "；跨会话记忆尚未实现，暂按会话内记忆工作"
                            } else {
                                ""
                            };
                            set_status(
                                hwnd,
                                ID_AI_STATUS,
                                &format!("已保存配置，密钥存于本机凭据管理器{hint}"),
                            );
                        }
                        Err(error) => set_status(hwnd, ID_AI_STATUS, &format!("保存失败：{error}")),
                    }
                }
                ID_AI_CLEAR => {
                    match ai::clear_api_key() {
                        Ok(()) => set_status(hwnd, ID_AI_STATUS, "已清除本机凭据"),
                        Err(error) => set_status(hwnd, ID_AI_STATUS, &format!("清除失败：{error}")),
                    }
                    if let Ok(control) = GetDlgItem(Some(hwnd), ID_AI_KEY) {
                        SetWindowTextW(control, w!(""));
                    }
                }
                ID_AI_CLOSE => {
                    DestroyWindow(hwnd);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_TIMER => {
            let rx = ai_settings_state(hwnd).test_rx.take();
            if let Some(rx) = rx {
                match rx.try_recv() {
                    Ok(result) => {
                        let text = match result {
                            Ok(reply) if !reply.content.trim().is_empty() => "连接正常".to_string(),
                            Ok(_) => "服务返回空内容".to_string(),
                            Err(error) => format!("连接失败：{error}"),
                        };
                        set_status(hwnd, ID_AI_STATUS, &text);
                        let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(Some(hwnd), 1);
                    }
                    Err(TryRecvError::Empty) => {
                        ai_settings_state(hwnd).test_rx = Some(rx);
                    }
                    Err(TryRecvError::Disconnected) => {
                        set_status(hwnd, ID_AI_STATUS, "测试中断：后台任务异常结束");
                        let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(Some(hwnd), 1);
                    }
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AiSettingsState;
            if !ptr.is_null() {
                let state = ai_settings_state(hwnd);
                app_state(state.main_hwnd).ai_settings_hwnd = None;
                let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(Some(hwnd), 1);
                drop(Box::from_raw(ptr));
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

unsafe fn open_ai_settings_window(main_hwnd: HWND, state: &mut AppState) {
    if let Some(hwnd) = state.ai_settings_hwnd {
        let _ = SetForegroundWindow(hwnd);
        return;
    }
    let ptr = Box::into_raw(Box::new(AiSettingsState {
        main_hwnd,
        draft: state.ai_config.clone(),
        memory: state.memory.clone(),
        test_rx: None,
    }));
    let hinstance = HINSTANCE(GetModuleHandleW(None).unwrap().0);
    match CreateWindowExW(
        Default::default(),
        w!("DesktopPetAiSettings"),
        w!("AI 设置 - 桌面宠物助手"),
        WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU,
        240,
        120,
        460,
        510,
        None,
        None,
        Some(hinstance),
        Some(ptr as *const c_void),
    ) {
        Ok(hwnd) => {
            ShowWindow(hwnd, SW_SHOW);
            state.ai_settings_hwnd = Some(hwnd);
        }
        Err(_) => {
            drop(Box::from_raw(ptr));
        }
    }
}

unsafe fn refresh_chat(hwnd: HWND) {
    let state = chat_state(hwnd);
    let main_hwnd = state.main_hwnd;
    let session_id = state.session_id.clone();
    let app = app_state(main_hwnd);
    let rows: Vec<(String, String)> = if app.memory.memory_mode.effective() == MemoryMode::Off {
        state.transient.clone()
    } else {
        app.store
            .recent_messages(&session_id, 30)
            .into_iter()
            .map(|message| (message.role, message.content))
            .collect()
    };
    let list = GetDlgItem(Some(hwnd), ID_CHAT_LIST).unwrap_or_default();
    SendMessageW(list, LB_RESETCONTENT, None, None);
    for (role, content) in rows {
        let short: String = content.chars().take(120).collect();
        let label = format!("{role}: {short}");
        let value = wide(&label);
        SendMessageW(
            list,
            LB_ADDSTRING,
            None,
            Some(LPARAM(value.as_ptr() as isize)),
        );
    }
    let hint = match app.memory.memory_mode {
        MemoryMode::Off => "记忆：关闭（对话不保存、不带历史）",
        MemoryMode::Session => "记忆：会话内",
        MemoryMode::CrossSession => "记忆：跨会话尚未实现，暂按会话内工作",
    };
    set_status(hwnd, ID_CHAT_STATUS, hint);
}

/// 取当前会话 ID；记忆档位为 `off` 时不创建会话（不落库），首次需要落库时才建。
unsafe fn resolve_session(hwnd: HWND) -> String {
    let state = chat_state(hwnd);
    if !state.session_id.is_empty() {
        return state.session_id.clone();
    }
    let app = app_state(state.main_hwnd);
    let id = match &app.chat_session_id {
        Some(existing) => existing.clone(),
        None => {
            let created = app
                .store
                .create_session("当前会话", &app.settings.persona_id)
                .unwrap_or_else(|_| "default".to_string());
            app.chat_session_id = Some(created.clone());
            created
        }
    };
    state.session_id = id.clone();
    id
}

unsafe fn append_chat_message(hwnd: HWND, role: &str, content: &str) {
    let mode = app_state(chat_state(hwnd).main_hwnd)
        .memory
        .memory_mode
        .effective();
    if mode == MemoryMode::Off {
        chat_state(hwnd)
            .transient
            .push((role.to_string(), content.to_string()));
    } else {
        let session_id = resolve_session(hwnd);
        let _ = app_state(chat_state(hwnd).main_hwnd)
            .store
            .append_message(&session_id, role, content);
    }
    refresh_chat(hwnd);
}

unsafe extern "system" fn chat_wndproc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_CREATE => {
            let create = &*(lparam.0 as *const windows::Win32::UI::WindowsAndMessaging::CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
            let hinstance = HINSTANCE(GetModuleHandleW(None).unwrap().0);
            let list = make_control(hwnd, WC_LISTBOXW, "", ID_CHAT_LIST, 18, 18, 430, 260, WINDOW_STYLE(LBS_STANDARD as u32 | WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0), hinstance);
            let input = make_control(hwnd, WC_EDITW, "", ID_CHAT_INPUT, 18, 292, 330, 26, WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | WS_BORDER.0), hinstance);
            for (id, text, x, y) in [
                (ID_CHAT_SEND, "发送", 360, 292),
                (ID_CHAT_CLEAR, "清空上下文", 18, 330),
                (ID_CHAT_CONFIRM, "确认提醒", 130, 330),
                (ID_CHAT_CANCEL, "取消", 235, 330),
                (ID_CHAT_CLOSE, "关闭", 340, 330),
            ] {
                let button = make_control(hwnd, WC_BUTTONW, text, id, x, y, 100, 28, WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_PUSHBUTTON as u32), hinstance);
                apply_control_font(hwnd, button);
            }
            for control in [list, input] {
                apply_control_font(hwnd, control);
            }
            let status = make_control(hwnd, WC_STATICW, "", ID_CHAT_STATUS, 18, 366, 430, 22, WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0), hinstance);
            apply_control_font(hwnd, status);
            refresh_chat(hwnd);
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xffff) as i32;
            match id {
                ID_CHAT_SEND => {
                    let text = read_text(GetDlgItem(Some(hwnd), ID_CHAT_INPUT).unwrap_or_default());
                    if text.trim().is_empty() {
                        return LRESULT(0);
                    }
                    let (config, memory, settings) = {
                        let app = app_state(chat_state(hwnd).main_hwnd);
                        (
                            app.ai_config.clone(),
                            app.memory.clone(),
                            app.settings.clone(),
                        )
                    };
                    if !config.enabled {
                        append_chat_message(hwnd, "system", "AI 未启用，请先在 AI 设置中填写配置并启用。");
                        return LRESULT(0);
                    }
                    let api_key = ai::get_api_key().unwrap_or_default();
                    if api_key.trim().is_empty() {
                        append_chat_message(hwnd, "system", "尚未保存 API Key，请先在 AI 设置中填写。");
                        return LRESULT(0);
                    }
                    let prompt = match ai::build_system_prompt(&settings) {
                        Ok(prompt) => prompt,
                        Err(error) => {
                            append_chat_message(hwnd, "system", &error);
                            return LRESULT(0);
                        }
                    };
                    let user_text = text.trim().to_string();
                    let mut messages = vec![ChatPayload {
                        role: "system".to_string(),
                        content: prompt,
                    }];
                    if memory.memory_mode.effective() == MemoryMode::Off {
                        // 关闭档：不落库、不带历史，只发当前这一轮。
                        chat_state(hwnd)
                            .transient
                            .push(("user".to_string(), user_text.clone()));
                        messages.push(ChatPayload {
                            role: "user".to_string(),
                            content: user_text,
                        });
                    } else {
                        let session_id = resolve_session(hwnd);
                        let app = app_state(chat_state(hwnd).main_hwnd);
                        let _ = app.store.append_message(&session_id, "user", &user_text);
                        for item in app.store.context_messages(
                            &session_id,
                            memory.max_context_rounds as usize,
                            memory.max_context_tokens as i64,
                        ) {
                            messages.push(ChatPayload {
                                role: item.role,
                                content: item.content,
                            });
                        }
                    }
                    refresh_chat(hwnd);
                    SetWindowTextW(GetDlgItem(Some(hwnd), ID_CHAT_INPUT).unwrap_or_default(), w!(""));
                    let (tx, rx) = mpsc::channel();
                    std::thread::spawn(move || {
                        let _ = tx.send(ai::call(&config, &api_key, messages, true));
                    });
                    chat_state(hwnd).reply_rx = Some(rx);
                    SetTimer(Some(hwnd), 2, 200, None);
                }
                ID_CHAT_CLEAR => {
                    let state = chat_state(hwnd);
                    state.transient.clear();
                    let session_id = state.session_id.clone();
                    let app = app_state(state.main_hwnd);
                    if !session_id.is_empty() {
                        let _ = app.store.clear_context(&session_id);
                    }
                    refresh_chat(hwnd);
                }
                ID_CHAT_CONFIRM => {
                    let pending = chat_state(hwnd).pending.take();
                    if let Some((title, action)) = pending {
                        let state = chat_state(hwnd);
                        let app = app_state(state.main_hwnd);
                        let _ = app.store.add_todo(
                            &title,
                            epoch_secs() + action.due_in_minutes * 60,
                            "agent",
                            true,
                        );
                        append_chat_message(
                            hwnd,
                            "system",
                            &format!("已创建待办：{title}（{} 分钟后），可在待办窗口撤销。", action.due_in_minutes),
                        );
                    }
                }
                ID_CHAT_CANCEL => {
                    if chat_state(hwnd).pending.take().is_some() {
                        append_chat_message(hwnd, "system", "已取消这条待办建议。");
                    }
                }
                ID_CHAT_CLOSE => {
                    DestroyWindow(hwnd);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_TIMER => {
            let rx = chat_state(hwnd).reply_rx.take();
            if let Some(rx) = rx {
                match rx.try_recv() {
                    Ok(result) => {
                        match result {
                            Err(error) => append_chat_message(
                                hwnd,
                                "system",
                                &format!("AI 服务不可用：{error}"),
                            ),
                            Ok(reply) => {
                                if !reply.content.trim().is_empty() {
                                    append_chat_message(hwnd, "assistant", reply.content.trim());
                                }
                                for call in reply.tool_calls {
                                    if call.function.name == "create_todo" {
                                        match ai::parse_todo_arguments(&call.function.arguments) {
                                            Ok(action) => {
                                                let title = action.title.clone();
                                                let minutes = action.due_in_minutes;
                                                chat_state(hwnd).pending = Some((title.clone(), action));
                                                append_chat_message(
                                                    hwnd,
                                                    "system",
                                                    &format!("宠物建议创建待办：{title}（{minutes} 分钟后）。请点击“确认提醒”或“取消”。"),
                                                );
                                            }
                                            Err(error) => append_chat_message(
                                                hwnd,
                                                "system",
                                                &format!("待办指令参数无效：{error}"),
                                            ),
                                        }
                                    }
                                }
                            }
                        }
                        let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(Some(hwnd), 2);
                    }
                    Err(TryRecvError::Empty) => {
                        chat_state(hwnd).reply_rx = Some(rx);
                    }
                    Err(TryRecvError::Disconnected) => {
                        append_chat_message(hwnd, "system", "AI 请求中断：后台任务异常结束");
                        let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(Some(hwnd), 2);
                    }
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ChatState;
            if !ptr.is_null() {
                let state = chat_state(hwnd);
                app_state(state.main_hwnd).chat_hwnd = None;
                let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(Some(hwnd), 2);
                drop(Box::from_raw(ptr));
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

unsafe fn open_chat_window(main_hwnd: HWND, state: &mut AppState) {
    if let Some(hwnd) = state.chat_hwnd {
        let _ = SetForegroundWindow(hwnd);
        return;
    }
    // 会话按需创建：记忆档位为 `off` 时不落库，窗口打开本身不应产生会话记录。
    let session_id = state.chat_session_id.clone().unwrap_or_default();
    let ptr = Box::into_raw(Box::new(ChatState {
        main_hwnd,
        session_id,
        reply_rx: None,
        pending: None,
        transient: Vec::new(),
    }));
    let hinstance = HINSTANCE(GetModuleHandleW(None).unwrap().0);
    match CreateWindowExW(
        Default::default(),
        w!("DesktopPetChat"),
        w!("和宠物聊天 - 桌面宠物助手"),
        WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU,
        280,
        150,
        480,
        450,
        None,
        None,
        Some(hinstance),
        Some(ptr as *const c_void),
    ) {
        Ok(hwnd) => {
            ShowWindow(hwnd, SW_SHOW);
            state.chat_hwnd = Some(hwnd);
        }
        Err(_) => {
            drop(Box::from_raw(ptr));
        }
    }
}

pub fn run() {
    unsafe {
        let hmodule = GetModuleHandleW(None).expect("module handle");
        let hinstance = HINSTANCE(hmodule.0);
        let main_class = WNDCLASSW {
            style: Default::default(),
            lpfnWndProc: Some(main_wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: Default::default(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: Default::default(),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: w!("DesktopPetWindow"),
        };
        RegisterClassW(&main_class);
        let settings_class = WNDCLASSW {
            lpfnWndProc: Some(settings_wndproc),
            lpszClassName: w!("DesktopPetSettings"),
            hCursor: main_class.hCursor,
            hInstance: hinstance,
            ..Default::default()
        };
        RegisterClassW(&settings_class);
        let extra_classes: [(windows::core::PCWSTR, WNDPROC); 4] = [
            (w!("DesktopPetWardrobe"), Some(wardrobe_wndproc)),
            (w!("DesktopPetTodo"), Some(todo_wndproc)),
            (w!("DesktopPetAiSettings"), Some(ai_settings_wndproc)),
            (w!("DesktopPetChat"), Some(chat_wndproc)),
        ];
        for (name, procedure) in extra_classes {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: procedure,
                lpszClassName: name,
                hCursor: main_class.hCursor,
                hInstance: hinstance,
                ..Default::default()
            });
        }

        let toast_class = WNDCLASSW {
            lpfnWndProc: Some(toast_wndproc),
            lpszClassName: w!("DesktopPetToast"),
            hCursor: main_class.hCursor,
            hInstance: hinstance,
            ..Default::default()
        };
        RegisterClassW(&toast_class);

        let settings = config::load_settings();
        let (store, startup_notice) = Store::open_with_recovery();
        let _ = store.grant_daily_start();
        let pet = PetActor::new();
        let ai_config = config::load_ai_config();
        let memory = config::load_memory_settings();
        let window_size = settings.window_size;
        let screen = GetDC(None);
        let (mem_dc, bitmap, bits) = create_canvas(screen, window_size);
        ReleaseDC(None, screen);
        let mut state = Box::new(AppState {
            settings,
            pet,
            store,
            ai_config,
            memory,
            assets: AssetLibrary::empty(),
            chat_session_id: None,
            settings_hwnd: None,
            wardrobe_hwnd: None,
            todo_hwnd: None,
            ai_settings_hwnd: None,
            chat_hwnd: None,
            mem_dc,
            bitmap,
            bits,
        });
        refresh_equipped_cache(&mut state);
        let asset_warnings = reload_assets(&mut state);
        let ex_style = WS_EX_LAYERED
            | WS_EX_TRANSPARENT
            | WS_EX_TOOLWINDOW
            | if state.settings.always_on_top {
                WS_EX_TOPMOST
            } else {
                Default::default()
            };
        let hwnd = CreateWindowExW(
            ex_style,
            w!("DesktopPetWindow"),
            w!("桌面宠物助手"),
            WS_POPUP,
            state.settings.position.0,
            state.settings.position.1,
            state.settings.window_size as i32,
            state.settings.window_size as i32,
            None,
            None,
            Some(hinstance),
            Some(state.as_mut() as *mut AppState as *const c_void),
        )
        .expect("create main window");
        ShowWindow(hwnd, SW_SHOW);
        paint(hwnd, &state);
        update_click_through(hwnd, &state);
        if let Some(text) = startup_notice {
            show_notice(hwnd, &text);
        }
        for warning in asset_warnings.iter().take(2) {
            show_toast(hwnd, warning);
        }

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}
