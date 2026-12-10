use crate::config::{self, AppSettings};
use crate::pet::{self, PetState, PetTick};
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;
use windows::core::{PCWSTR, w};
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
    AppendMenuW, BM_GETCHECK, CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, CBS_DROPDOWNLIST,
    CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow, DispatchMessageW,
    GetCursorPos, GetDlgItem, GetMessageW, GetWindowLongPtrW, GetWindowRect, GetWindowTextW,
    GWL_EXSTYLE,
    GWLP_USERDATA, HMENU, HTCAPTION, HTTRANSPARENT, IDC_ARROW, LoadCursorW, MF_STRING, MSG,
    PostQuitMessage, RegisterClassW, SendMessageW, SetForegroundWindow, SetTimer,
    SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow, SWP_FRAMECHANGED, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_SHOW, TrackPopupMenu, TranslateMessage, ULW_ALPHA,
    UpdateLayeredWindow, WM_APP, WM_CLOSE, WM_COMMAND, WM_CREATE, WM_DESTROY, WM_EXITSIZEMOVE,
    WM_LBUTTONDOWN,     WM_NCHITTEST, WM_RBUTTONUP, WM_TIMER, WNDCLASSW, WS_BORDER, WS_CAPTION, WS_CHILD,
    WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_OVERLAPPED, WS_POPUP,
    WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WINDOW_STYLE, BS_AUTOCHECKBOX, BS_DEFPUSHBUTTON,
    BS_PUSHBUTTON,
};
use windows::Win32::UI::Controls::{WC_BUTTONW, WC_COMBOBOXW, WC_EDITW, WC_STATICW};

const TIMER_HITTEST: usize = 1;
const TIMER_ANIMATE: usize = 2;
const ID_SETTINGS: usize = 101;
const ID_EXIT: usize = 102;
const WM_SETTINGS_APPLIED: u32 = WM_APP + 1;

const ID_NAME: i32 = 201;
const ID_TYPE: i32 = 202;
const ID_TRANSPARENCY: i32 = 203;
const ID_TOPMOST: i32 = 204;
const ID_SAVE: i32 = 205;
const ID_CANCEL: i32 = 206;

struct AppState {
    settings: AppSettings,
    pet: PetState,
    settings_hwnd: Option<HWND>,
    mem_dc: HDC,
    bitmap: HBITMAP,
    bits: *mut u8,
}

struct SettingsState {
    main_hwnd: HWND,
    draft: AppSettings,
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
    pet::render_pet(state.mem_dc, state.bits, &state.settings, &state.pet);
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
    paint(hwnd, state);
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
            for control in [name, combo, transparency, topmost] {
                apply_control_font(hwnd, control);
            }
            make_control(
                hwnd,
                WC_BUTTONW,
                "保存",
                ID_SAVE,
                110,
                176,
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
                176,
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
        250,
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

        let settings = config::load_settings();
        let screen = GetDC(None);
        let (mem_dc, bitmap, bits) = create_canvas(screen, settings.window_size);
        ReleaseDC(None, screen);
        let mut state = Box::new(AppState {
            settings,
            pet: PetState::new(),
            settings_hwnd: None,
            mem_dc,
            bitmap,
            bits,
        });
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

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}
