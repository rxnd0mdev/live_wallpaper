#![windows_subsystem = "windows"]

use std::{
    ffi::OsStr,
    os::windows::ffi::OsStrExt,
    path::PathBuf,
    ptr,
    sync::{Arc, Mutex},
};

use windows::{
    core::{implement, w, PCWSTR, PROPVARIANT, PWSTR, Result},
    Win32::{
        Foundation::{BOOL, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Dwm::{
            DwmRegisterThumbnail, DwmUnregisterThumbnail, DwmUpdateThumbnailProperties,
            DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION,
            DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE,
        },
        Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO},
        Media::MediaFoundation::{
            MFShutdown, MFStartup, MF_VERSION, MFPCreateMediaPlayer, MFP_CREATION_OPTIONS,
            MFP_EVENT_HEADER, MFP_EVENT_TYPE_ERROR, MFP_EVENT_TYPE_PLAYBACK_ENDED,
            MFP_POSITIONTYPE_100NS, IMFPMediaPlayer, IMFPMediaPlayerCallback,
            IMFPMediaPlayerCallback_Impl, MFSTARTUP_FULL,
        },
        System::{
            Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
            LibraryLoader::GetModuleHandleW,
        },
        UI::Controls::Dialogs::{
            CommDlgExtendedError, GetOpenFileNameW, OPENFILENAMEW, OFN_EXPLORER,
            OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST,
        },
        UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2},
        UI::Shell::UrlCreateFromPathW,
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DispatchMessageW, EnumWindows, FindWindowExW,
            FindWindowW, GetMessageW, GetSystemMetrics, HWND_BOTTOM, LoadCursorW,
            PostQuitMessage, RegisterClassW, SendMessageTimeoutW, SetWindowPos, TranslateMessage,
            CS_HREDRAW, CS_VREDRAW, HMENU, IDC_ARROW, MB_ICONERROR, MB_OK, MSG, MessageBoxW,
            MONITORINFOF_PRIMARY, SM_CXVIRTUALSCREEN,
            SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SMTO_NORMAL, SWP_NOACTIVATE,
            SWP_NOOWNERZORDER, SWP_NOZORDER, WM_DESTROY, WNDCLASSW, WS_EX_NOACTIVATE,
            WS_EX_TOOLWINDOW, WS_POPUP, WS_VISIBLE,
        },
    },
};

#[implement(IMFPMediaPlayerCallback)]
struct PlayerCallback {
    player: Arc<Mutex<Option<IMFPMediaPlayer>>>,
}

impl IMFPMediaPlayerCallback_Impl for PlayerCallback_Impl {
    fn OnMediaPlayerEvent(&self, event_header: *const MFP_EVENT_HEADER) {
        if event_header.is_null() {
            return;
        }

        unsafe {
            match (*event_header).eEventType {
                MFP_EVENT_TYPE_PLAYBACK_ENDED => {
                    if let Ok(guard) = self.this.player.lock() {
                        if let Some(player) = guard.as_ref() {
                            let position: PROPVARIANT = 0i64.into();
                            let _ = player.SetPosition(&MFP_POSITIONTYPE_100NS, &position);
                            let _ = player.Play();
                        }
                    }
                }
                MFP_EVENT_TYPE_ERROR => {
                    show_error(
                        "Live Wallpaper",
                        &format!(
                            "Playback error: 0x{:08X}",
                            (*event_header).hrEvent.0 as u32
                        ),
                    );
                }
                _ => {}
            }
        }
    }
}

fn to_wide_null(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

fn to_wide_null_str(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn show_error(title: &str, message: &str) {
    let title_w = to_wide_null_str(title);
    let message_w = to_wide_null_str(message);
    unsafe {
        let _ = MessageBoxW(
            HWND(ptr::null_mut()),
            PCWSTR(message_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            MB_OK | MB_ICONERROR,
        );
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_DESTROY => {
            unsafe {
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn enum_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    unsafe {
        let def_view =
            FindWindowExW(hwnd, HWND(ptr::null_mut()), w!("SHELLDLL_DefView"), PCWSTR::null())
                .unwrap_or(HWND(ptr::null_mut()));
        if !def_view.0.is_null() {
            let worker =
                FindWindowExW(HWND(ptr::null_mut()), hwnd, w!("WorkerW"), PCWSTR::null())
                    .unwrap_or(HWND(ptr::null_mut()));
            if !worker.0.is_null() {
                let out = lparam.0 as *mut HWND;
                *out = worker;
                return BOOL(0);
            }
        }
        BOOL(1)
    }
}

fn find_workerw() -> HWND {
    unsafe {
        let progman =
            FindWindowW(w!("Progman"), PCWSTR::null()).unwrap_or(HWND(ptr::null_mut()));
        if !progman.0.is_null() {
            let mut result = 0usize;
            let _ = SendMessageTimeoutW(
                progman,
                0x052C,
                WPARAM(0),
                LPARAM(0),
                SMTO_NORMAL,
                1000,
                Some(&mut result),
            );
        }

        let mut workerw = HWND(ptr::null_mut());
        let _ = EnumWindows(Some(enum_windows_proc), LPARAM(&mut workerw as *mut _ as isize));
        workerw
    }
}

#[derive(Clone, Copy)]
struct MonitorInfo {
    rect: RECT,
    primary: bool,
}

unsafe extern "system" fn enum_monitor_proc(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    unsafe {
        let monitors = &mut *(lparam.0 as *mut Vec<MonitorInfo>);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmonitor, &mut info as *mut _).as_bool() {
            monitors.push(MonitorInfo {
                rect: info.rcMonitor,
                primary: (info.dwFlags & MONITORINFOF_PRIMARY) != 0,
            });
        }
        BOOL(1)
    }
}

fn get_monitors() -> Vec<MonitorInfo> {
    let mut monitors = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            HDC(ptr::null_mut()),
            None,
            Some(enum_monitor_proc),
            LPARAM(&mut monitors as *mut _ as isize),
        );
    }
    monitors
}

fn create_source_window(rect: RECT) -> Result<HWND> {
    unsafe {
        let hinstance = GetModuleHandleW(PCWSTR::null())?.into();
        let class_name = w!("LiveWallpaperHost");
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(window_proc),
            hInstance: hinstance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: class_name,
            ..Default::default()
        };

        let _ = RegisterClassW(&wc);

        let x = rect.left;
        let y = rect.top;
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;

        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class_name,
            w!("Live Wallpaper Source"),
            WS_POPUP | WS_VISIBLE,
            x,
            y,
            width,
            height,
            HWND(ptr::null_mut()),
            HMENU(ptr::null_mut()),
            hinstance,
            None,
        )?;

        if !hwnd.0.is_null() {
            let _ = SetWindowPos(
                hwnd,
                HWND(ptr::null_mut()),
                x - width - 100,
                y - height - 100,
                width,
                height,
                SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOZORDER,
            );
        }

        Ok(hwnd)
    }
}

fn create_wallpaper_window(rect: RECT) -> Result<HWND> {
    unsafe {
        let hinstance = GetModuleHandleW(PCWSTR::null())?.into();
        let class_name = w!("LiveWallpaperHost");
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(window_proc),
            hInstance: hinstance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: class_name,
            ..Default::default()
        };

        let _ = RegisterClassW(&wc);

        let x = rect.left;
        let y = rect.top;
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;

        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class_name,
            w!("Live Wallpaper"),
            WS_POPUP | WS_VISIBLE,
            x,
            y,
            width,
            height,
            HWND(ptr::null_mut()),
            HMENU(ptr::null_mut()),
            hinstance,
            None,
        )?;

        Ok(hwnd)
    }
}

fn path_to_url(path: &PathBuf) -> Result<Vec<u16>> {
    let wide_path = to_wide_null(path.as_os_str());
    let mut url = vec![0u16; 32768];
    let mut len = url.len() as u32;
    unsafe {
        UrlCreateFromPathW(
            PCWSTR(wide_path.as_ptr()),
            PWSTR(url.as_mut_ptr()),
            &mut len,
            0,
        )?;
    }
    let len = len.min(url.len() as u32);
    url.truncate(len as usize);
    url.push(0);
    Ok(url)
}

fn normalize_windows_path(path: PathBuf) -> PathBuf {
    if let Some(raw) = path.to_str() {
        let lowered = raw.to_ascii_lowercase();
        if lowered.starts_with(r"\\?\unc\") && raw.len() > 8 {
            let trimmed = &raw[8..];
            return PathBuf::from(format!(r"\\{}", trimmed));
        }
        if lowered.starts_with(r"\\?\") && raw.len() > 4 {
            return PathBuf::from(&raw[4..]);
        }
    }
    path
}

fn pick_video_path() -> Result<Option<PathBuf>> {
    let mut buffer = vec![0u16; 32768];
    let mut filter = "MP4 Video\0*.mp4\0All Files\0*.*\0".encode_utf16().collect::<Vec<u16>>();
    filter.push(0);

    let initial_dir = to_wide_null_str(r"C:\");
    let title = to_wide_null_str("Select a video file");

    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: HWND(ptr::null_mut()),
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(buffer.as_mut_ptr()),
        nMaxFile: buffer.len() as u32,
        lpstrInitialDir: PCWSTR(initial_dir.as_ptr()),
        lpstrTitle: PCWSTR(title.as_ptr()),
        Flags: OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };

    let result = unsafe { GetOpenFileNameW(&mut ofn) };
    if result.as_bool() {
        let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        let path = String::from_utf16(&buffer[..len])?;
        return Ok(Some(PathBuf::from(path)));
    }

    let err = unsafe { CommDlgExtendedError() };
    if err.0 == 0 {
        return Ok(None);
    }

    show_error(
        "Live Wallpaper",
        &format!("Open file dialog failed.\nCode: 0x{:08X}", err.0),
    );
    Ok(None)
}

fn run() -> Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    }

    let selected = pick_video_path()?;
    let path = match selected {
        Some(path) => path,
        None => unsafe {
            CoUninitialize();
            return Ok(());
        },
    };

    let path = normalize_windows_path(path);
    if !path.exists() {
        show_error(
            "Live Wallpaper",
            &format!("Video path does not exist:\n{}", path.display()),
        );
        unsafe {
            CoUninitialize();
        }
        std::process::exit(1);
    }

    unsafe {
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
    }

    let url = path_to_url(&path)?;
    let mut callbacks: Vec<IMFPMediaPlayerCallback> = Vec::new();
    let mut players: Vec<IMFPMediaPlayer> = Vec::new();
    let mut thumbnails: Vec<isize> = Vec::new();

    let mut monitors = get_monitors();
    if monitors.is_empty() {
        let x = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
        let y = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
        let width = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) };
        let height = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) };
        monitors.push(MonitorInfo {
            rect: RECT {
                left: x,
                top: y,
                right: x + width,
                bottom: y + height,
            },
            primary: true,
        });
    }

    let workerw = find_workerw();
    if workerw.0.is_null() {
        show_error("Live Wallpaper", "Failed to locate the desktop WorkerW window.");
        unsafe {
            MFShutdown()?;
            CoUninitialize();
        }
        std::process::exit(1);
    }

    let primary_index = monitors
        .iter()
        .position(|m| m.primary)
        .unwrap_or(0);
    let primary_rect = monitors[primary_index].rect;
    let source_hwnd = create_source_window(primary_rect)?;
    if source_hwnd.0.is_null() {
        show_error("Live Wallpaper", "Failed to create wallpaper host window.");
        unsafe {
            MFShutdown()?;
            CoUninitialize();
        }
        std::process::exit(1);
    }

    let player_slot = Arc::new(Mutex::new(None));
    let callback: IMFPMediaPlayerCallback = PlayerCallback {
        player: player_slot.clone(),
    }
    .into();

    let mut player: Option<IMFPMediaPlayer> = None;
    unsafe {
        MFPCreateMediaPlayer(
            PCWSTR(url.as_ptr()),
            true,
            MFP_CREATION_OPTIONS(0),
            &callback,
            source_hwnd,
            Some(&mut player),
        )?;
    }

    if let Some(player) = player.clone() {
        players.push(player);
    }
    callbacks.push(callback);

    if let Ok(mut guard) = player_slot.lock() {
        *guard = player;
    }

    for monitor in monitors.iter() {
        let rect = monitor.rect;
        let hwnd = create_wallpaper_window(rect)?;
        if hwnd.0.is_null() {
            show_error("Live Wallpaper", "Failed to create wallpaper host window.");
            unsafe {
                MFShutdown()?;
                CoUninitialize();
            }
            std::process::exit(1);
        }

        let thumb = unsafe { DwmRegisterThumbnail(hwnd, source_hwnd)? };
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_VISIBLE
                | DWM_TNP_RECTDESTINATION
                | DWM_TNP_OPACITY
                | DWM_TNP_SOURCECLIENTAREAONLY,
            rcDestination: RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            },
            opacity: 255,
            fVisible: BOOL(1),
            fSourceClientAreaOnly: BOOL(1),
            ..Default::default()
        };
        unsafe {
            DwmUpdateThumbnailProperties(thumb, &props)?;
        }

        let insert_after = if workerw.0.is_null() {
            HWND_BOTTOM
        } else {
            workerw
        };
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                insert_after,
                rect.left,
                rect.top,
                width,
                height,
                SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            );
        }

        thumbnails.push(thumb);
    }

    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, HWND(ptr::null_mut()), 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        for thumb in thumbnails {
            let _ = DwmUnregisterThumbnail(thumb);
        }

        MFShutdown()?;
        CoUninitialize();
    }

    Ok(())
}

fn main() {
    if let Err(err) = run() {
        let message = err.message();
        let detail = if message.is_empty() {
            format!("HRESULT: 0x{:08X}", err.code().0 as u32)
        } else {
            format!("{}\nHRESULT: 0x{:08X}", message, err.code().0 as u32)
        };
        show_error("Live Wallpaper", &detail);
    }
}
