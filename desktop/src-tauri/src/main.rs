// Hagisiro 바탕화면 위젯 (Tauri): 윈도우에 들어 있는 Edge 엔진(WebView2)으로 웹앱을 띄우는 투명한 창
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use serde::{Deserialize, Serialize};
use std::{fs, path::{Path, PathBuf}, sync::Mutex, time::Duration};
use tauri::image::Image;
use tauri::menu::{IconMenuItem, IsMenuItem, Menu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::webview::PageLoadEvent;
use tauri::{AppHandle, LogicalPosition, LogicalSize, Manager, PhysicalPosition, PhysicalSize, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent, Wry};
use tauri_plugin_notification::NotificationExt;

const URL: &str = "https://iruroda.github.io/hagisiro/app/?widget=1";
const INIT: &str = include_str!("init.js");
const SNAP: f64 = 3.0;
const MINH: f64 = 320.0;
static POPUPS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

#[derive(Clone, Copy, Serialize, Deserialize, Debug)]
struct Rect { x: f64, y: f64, width: f64, height: f64 }

/* widget.json: Electron 때와 같은 모양 { bounds, z } */
#[derive(Default, Serialize, Deserialize)]
struct Saved {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bounds: Option<Rect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    z: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    top: Option<bool>,
}

struct St {
    saved: Saved,
    file: PathBuf,
    raised: bool,             // exe를 또 열어 맨 앞으로 꺼낸 상태 (다른 곳을 누르면 원래대로)
    in_login: bool,           // 로그인 화면: 작은 창을 화면 가운데에
    login_saved: Option<Rect>,
    minw: f64,
    z_gen: u64,
}
type Shared = Mutex<St>;

impl St {
    fn z(&self) -> String {
        self.saved.z.clone().unwrap_or_else(|| if self.saved.top == Some(true) { "top".into() } else { "normal".into() })
    }
    fn save(&self) {
        if let Some(d) = self.file.parent() { let _ = fs::create_dir_all(d); }
        if let Ok(s) = serde_json::to_string(&self.saved) { let _ = fs::write(&self.file, s); }
    }
}

/* ---------- 화면(모니터) 정보: 윈도우 API ---------- */
mod neis;

mod w32 {
    use windows_sys::Win32::Foundation::{BOOL, LPARAM, POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, MonitorFromPoint, HDC, HMONITOR, MONITORINFO, MONITOR_DEFAULTTOPRIMARY};
    use windows_sys::Win32::UI::WindowsAndMessaging::{SetWindowPos, HWND_BOTTOM, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE};

    pub struct Mon { pub full: RECT, pub work: RECT }

    unsafe extern "system" fn each(h: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        let v = &mut *(data as *mut Vec<Mon>);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(h, &mut mi) != 0 { v.push(Mon { full: mi.rcMonitor, work: mi.rcWork }); }
        1
    }
    pub fn monitors() -> Vec<Mon> {
        let mut v: Vec<Mon> = Vec::new();
        unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(each), &mut v as *mut Vec<Mon> as LPARAM); }
        v
    }
    pub fn primary_work() -> RECT {
        unsafe {
            let h = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
            let mut mi: MONITORINFO = std::mem::zeroed();
            mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            GetMonitorInfoW(h, &mut mi);
            mi.rcWork
        }
    }
    /* 항상 다른 창 뒤(바탕화면 바로 위)로: 예전엔 PowerShell을 새로 띄워서 했는데 이제 바로 처리 */
    pub fn to_bottom(hwnd: isize) {
        unsafe { SetWindowPos(hwnd as _, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE); }
    }
    /* 파일로 저장: 윈도우 '다른 이름으로 저장' 창으로 저장 위치를 고름. 취소하면 None */
    pub fn save_dialog(owner: isize, name: &str, init_dir: &str) -> Option<std::path::PathBuf> {
        use windows_sys::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
        use windows_sys::Win32::UI::Controls::Dialogs::{GetSaveFileNameW, OPENFILENAMEW, OFN_EXPLORER, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST};
        let w = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
        let ext = name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
        let label = match ext.as_str() { "csv" => "CSV 파일", "json" => "JSON 파일", _ => "파일" };
        let filter: Vec<u16> = format!("{label}\0*.{ext}\0모든 파일\0*.*\0\0").encode_utf16().collect();
        let mut buf = vec![0u16; 1024];
        for (i, c) in name.encode_utf16().take(1000).enumerate() { buf[i] = c; }
        let dir = w(init_dir); let def = w(&ext);
        unsafe {
            CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as _);
            let mut o: OPENFILENAMEW = std::mem::zeroed();
            o.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
            o.hwndOwner = owner as _;
            o.lpstrFilter = filter.as_ptr();
            o.nFilterIndex = 1;
            o.lpstrFile = buf.as_mut_ptr();
            o.nMaxFile = buf.len() as u32;
            o.lpstrInitialDir = dir.as_ptr();
            if !ext.is_empty() { o.lpstrDefExt = def.as_ptr(); }
            o.Flags = OFN_EXPLORER | OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
            let ok = GetSaveFileNameW(&mut o) != 0;
            CoUninitialize();
            if !ok { return None; }
        }
        let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(std::path::PathBuf::from(String::from_utf16_lossy(&buf[..n])))
    }
}

fn sf(w: &WebviewWindow) -> f64 { w.scale_factor().unwrap_or(1.0) }
fn lrect(r: &windows_sys::Win32::Foundation::RECT, s: f64) -> Rect {
    Rect { x: r.left as f64 / s, y: r.top as f64 / s, width: (r.right - r.left) as f64 / s, height: (r.bottom - r.top) as f64 / s }
}
fn get_rect(w: &WebviewWindow) -> Rect {
    let s = sf(w);
    let p = w.outer_position().unwrap_or_default().to_logical::<f64>(s);
    let z = w.outer_size().unwrap_or_default().to_logical::<f64>(s);
    Rect { x: p.x, y: p.y, width: z.width, height: z.height }
}
fn set_rect(w: &WebviewWindow, r: Rect) {
    let _ = w.set_position(LogicalPosition::new(r.x, r.y));
    let _ = w.set_size(LogicalSize::new(r.width, r.height));
}

/* 저장해도 되는 창 상태인가: 최소화된 창은 윈도우가 위치를 화면 밖(-32000)·크기를 아주 작게 알려줘서, 그대로 저장하면 다음 실행 때 최소 크기로 열려요 */
fn bounds_ok(w: &WebviewWindow) -> bool {
    if w.is_minimized().unwrap_or(false) { return false; }
    let r = get_rect(w);
    r.x > -10000.0 && r.y > -10000.0 && r.width >= 200.0 && r.height >= 200.0
}

/* 처음엔 화면 정가운데, 저장된 자리가 지금 모니터들 밖이면 다시 가운데 */
fn initial_bounds(saved: &Saved, s: f64) -> Rect {
    let wa = lrect(&w32::primary_work(), s);
    let mid = |w: f64, h: f64| Rect { width: w, height: h, x: (wa.x + (wa.width - w) / 2.0).round(), y: (wa.y + (wa.height - h) / 2.0).round() };
    let mut b = saved.bounds.unwrap_or_else(|| mid(800.0, 620.0));
    b.width = b.width.max(300.0); b.height = b.height.max(MINH); // 이미 너무 작게 저장돼 있어도 최소 크기보단 크게
    let vis = w32::monitors().iter().any(|m| {
        let d = lrect(&m.full, s);
        b.x < d.x + d.width - 40.0 && b.x + b.width > d.x + 40.0 && b.y >= d.y - 10.0 && b.y < d.y + d.height - 40.0
    });
    if vis { keep_inside(b, s, 300.0) } else { mid(b.width, b.height) }
}

/* 창이 화면(작업 영역) 밖으로 삐져나가지 않게: 창이 가장 많이 걸친 모니터 하나 안으로 크기·위치를 맞춤
   (모니터를 합친 큰 사각형은 배치에 따라 실제 화면이 아닌 빈 곳이 생겨서 안 써요) */
fn work_of(b: Rect, s: f64) -> Option<Rect> {
    let ov = |w: &Rect| ((b.x + b.width).min(w.x + w.width) - b.x.max(w.x)).max(0.0) * ((b.y + b.height).min(w.y + w.height) - b.y.max(w.y)).max(0.0);
    w32::monitors().iter().map(|m| lrect(&m.work, s)).max_by(|a, c| ov(a).partial_cmp(&ov(c)).unwrap_or(std::cmp::Ordering::Equal))
}
fn keep_inside(b: Rect, s: f64, minw: f64) -> Rect {
    let Some(w) = work_of(b, s) else { return b };
    let width = b.width.min(w.width).max(minw.min(w.width));
    let height = b.height.min(w.height).max(MINH.min(w.height));
    let x = b.x.min(w.x + w.width - width).max(w.x);
    let y = b.y.min(w.y + w.height - height).max(w.y);
    Rect { x: x.round(), y: y.round(), width: width.round(), height: height.round() }
}

/* 마지막 보정: 실제 화면 픽셀 기준으로, 창이 가장 많이 걸친 모니터의 작업 영역 안에 완전히 들어오게.
   (모니터마다 배율이 다르면 논리 좌표 계산이 어긋나서 두 화면에 걸칠 수 있어요) */
fn fit_phys(w: &WebviewWindow) {
    let (Ok(p), Ok(z)) = (w.outer_position(), w.outer_size()) else { return };
    let (l, t, r, b) = (p.x as i64, p.y as i64, p.x as i64 + z.width as i64, p.y as i64 + z.height as i64);
    let mons = w32::monitors();
    let ov = |m: &w32::Mon| ((r.min(m.work.right as i64) - l.max(m.work.left as i64)).max(0)) * ((b.min(m.work.bottom as i64) - t.max(m.work.top as i64)).max(0));
    let Some(m) = mons.iter().max_by_key(|m| ov(m)) else { return };
    let (wl, wt, wr, wb) = (m.work.left as i64, m.work.top as i64, m.work.right as i64, m.work.bottom as i64);
    let width = (z.width as i64).min(wr - wl);
    let height = (z.height as i64).min(wb - wt);
    let x = (p.x as i64).min(wr - width).max(wl);
    let y = (p.y as i64).min(wb - height).max(wt);
    if width != z.width as i64 || height != z.height as i64 { let _ = w.set_size(PhysicalSize::new(width as u32, height as u32)); }
    if x != p.x as i64 || y != p.y as i64 { let _ = w.set_position(PhysicalPosition::new(x as i32, y as i32)); }
}

/* 이동·크기 변경: 화면(작업 영역) 가장자리에 자석처럼 붙임 */
fn snap_axis(v: f64, targets: &[f64]) -> Option<f64> {
    let mut best: Option<f64> = None;
    for t in targets {
        let d = t - v;
        if d.abs() <= SNAP && best.map_or(true, |b| d.abs() < b.abs()) { best = Some(d); }
    }
    best
}
fn snap_bounds(b: Rect, mode: &str, s: f64, minw: f64) -> Rect {
    let was: Vec<Rect> = w32::monitors().iter().map(|m| lrect(&m.work, s)).collect();
    let xs: Vec<f64> = was.iter().flat_map(|w| [w.x, w.x + w.width]).collect();
    let ys: Vec<f64> = was.iter().flat_map(|w| [w.y, w.y + w.height]).collect();
    let Rect { mut x, mut y, mut width, mut height } = b;
    if mode == "move" {
        let pick = |a: Option<f64>, b: Option<f64>| match (a, b) { (Some(a), Some(b)) => Some(if a.abs() <= b.abs() { a } else { b }), (a, None) => a, (None, b) => b };
        if let Some(d) = pick(snap_axis(x, &xs), snap_axis(x + width, &xs)) { x += d; }
        if let Some(d) = pick(snap_axis(y, &ys), snap_axis(y + height, &ys)) { y += d; }
    } else {
        if mode.contains('l') { if let Some(d) = snap_axis(x, &xs) { x += d; width -= d; } }
        if mode.contains('r') { if let Some(d) = snap_axis(x + width, &xs) { width += d; } }
        if mode.contains('t') { if let Some(d) = snap_axis(y, &ys) { y += d; height -= d; } }
        if mode.contains('b') { if let Some(d) = snap_axis(y + height, &ys) { height += d; } }
    }
    Rect { x: x.round(), y: y.round(), width: width.round().max(minw), height: height.round().max(MINH) }
}

/* ---------- 창 순서: top(항상 맨 앞) · normal(일반) · bottom(항상 다른 창 뒤) ---------- */
fn send_bottom(app: &AppHandle) {
    let Some(w) = app.get_webview_window("main") else { return };
    let gen = {
        let st = app.state::<Shared>();
        let mut s = st.lock().unwrap();
        if s.raised || s.z() != "bottom" { return; }
        s.z_gen += 1;
        s.z_gen
    };
    let Ok(h) = w.hwnd() else { return };
    let hwnd = h.0 as isize;
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(120));
        let st = app.state::<Shared>();
        let s = st.lock().unwrap();
        if s.z_gen != gen || s.raised || s.z() != "bottom" { return; } // 그 사이에 꺼내졌거나 바뀌었다면 보내지 않음
        drop(s);
        w32::to_bottom(hwnd);
    });
}

/* 이미 떠 있는 위젯이 있을 때 exe를 또 열면: 숨겨져 있든 가려져 있든 맨 앞으로 꺼냄. 다른 곳을 누르면 원래대로 */
fn reveal(app: &AppHandle) {
    let Some(w) = app.get_webview_window("main") else { return };
    app.state::<Shared>().lock().unwrap().raised = true;
    let _ = w.unminimize();
    let _ = w.show();
    let _ = w.set_always_on_top(true);
    let _ = w.set_focus();
    sync_tray(app);
    // 맨 위로 올린 뒤 곧바로 원래 창 순서로 돌려놔요. 트레이에서 열면 윈도우가 포커스를 안 줘서 '다른 곳 누름'이 오지 않으면 계속 맨 위에 남았어요
    let (h, w2) = (app.clone(), w.clone());
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(150));
        let top = h.state::<Shared>().lock().unwrap().z() == "top";
        let _ = w2.set_always_on_top(top);
    });
}
/* 창이 지금 보이는 상태인가 (숨김·최소화면 false) */
fn win_open(app: &AppHandle) -> bool {
    app.get_webview_window("main").map(|w| w.is_visible().unwrap_or(true) && !w.is_minimized().unwrap_or(false)).unwrap_or(true)
}
/* 트레이 메뉴의 '열기'·'숨기기' 항목: 메뉴를 갈아끼우지 않고 눌림 여부(회색)만 바꿔요 */
struct TrayItems(IconMenuItem<Wry>, IconMenuItem<Wry>);
fn sync_tray(app: &AppHandle) {
    if let Some(t) = app.try_state::<TrayItems>() {
        let open = win_open(app);
        let _ = t.0.set_enabled(!open);
        let _ = t.1.set_enabled(open);
    }
}
/* 메뉴 아이콘: 앱 안 메뉴와 같은 모양. 화면 배율에 맞는 크기(16~40px)와 밝은/어두운 메뉴 색에 맞는 아이콘을 골라요 */
macro_rules! menu_icon {
    ($name:literal, $dark:expr, $size:expr) => {{
        let (l, d): (&'static [u8], &'static [u8]) = match $size {
            16 => (&include_bytes!(concat!("../icons/menu/", $name, "-l-16.png"))[..], &include_bytes!(concat!("../icons/menu/", $name, "-d-16.png"))[..]),
            20 => (&include_bytes!(concat!("../icons/menu/", $name, "-l-20.png"))[..], &include_bytes!(concat!("../icons/menu/", $name, "-d-20.png"))[..]),
            24 => (&include_bytes!(concat!("../icons/menu/", $name, "-l-24.png"))[..], &include_bytes!(concat!("../icons/menu/", $name, "-d-24.png"))[..]),
            28 => (&include_bytes!(concat!("../icons/menu/", $name, "-l-28.png"))[..], &include_bytes!(concat!("../icons/menu/", $name, "-d-28.png"))[..]),
            32 => (&include_bytes!(concat!("../icons/menu/", $name, "-l-32.png"))[..], &include_bytes!(concat!("../icons/menu/", $name, "-d-32.png"))[..]),
            _ => (&include_bytes!(concat!("../icons/menu/", $name, "-l-40.png"))[..], &include_bytes!(concat!("../icons/menu/", $name, "-d-40.png"))[..]),
        };
        Image::from_bytes(if $dark { d } else { l }).ok()
    }};
}
/* ctx: 위젯 위 오른쪽 버튼 메뉴. 지금 해당 없는 항목('열기' 또는 '숨기기')은 아예 빼고, 아이콘 크기는 마우스가 있는 모니터의 배율로 골라요
   (모니터마다 배율이 다를 때 주 화면 기준 크기가 다른 화면에서 깨져 보이던 문제. 회색 항목 아이콘이 검은 네모로 나오던 것도 회색 항목을 없애서 피함) */
fn menu(app: &AppHandle, ctx: bool) -> tauri::Result<(Menu<Wry>, IconMenuItem<Wry>, IconMenuItem<Wry>)> {
    // 글자를 상태에 따라 바꾸지 않고 고정: 클릭하는 순간 메뉴를 갈아끼우면 빈 작은 상자만 뜨던 문제
    let (scale, dark) = app.get_webview_window("main")
        .map(|w| (w.scale_factor().unwrap_or(1.0), matches!(w.theme(), Ok(tauri::Theme::Dark))))
        .unwrap_or((1.0, false));
    let at_cursor = if ctx { app.cursor_position().ok().and_then(|p| app.monitor_from_point(p.x, p.y).ok().flatten()).map(|m| m.scale_factor()) } else { None };
    let want = if let Some(sc) = at_cursor {
        (16.0 * sc).round() as u32
    } else {
        // 아이콘을 몇 px로 그릴지: Windows 작은 아이콘 칸(SM_CXSMICON)과 주 화면 배율(16×배율) 중 큰 쪽. 한쪽이 100%로 잘못 읽혀도 작게 뽑히지 않게
        let sys = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetSystemMetrics(windows_sys::Win32::UI::WindowsAndMessaging::SM_CXSMICON) }.max(0) as u32;
        let mon = app.primary_monitor().ok().flatten().map(|m| m.scale_factor()).unwrap_or(scale);
        sys.max((16.0 * mon).round() as u32).max((16.0 * scale).round() as u32)
    };
    let size = [16u32, 20, 24, 28, 32, 40].into_iter().min_by_key(|s| s.abs_diff(want)).unwrap_or(20);
    let vis = win_open(app); // 이미 보이면 열기는, 숨겨져 있으면 숨기기는 회색(누를 수 없게)
    let (io, ih, iq) = (menu_icon!("open", dark, size), menu_icon!("hide", dark, size), menu_icon!("quit", dark, size));
    let o = IconMenuItem::with_id(app, "open", "열기", !vis, io.clone(), None::<&str>)?;
    let h = IconMenuItem::with_id(app, "hide", "숨기기", vis, ih.clone(), None::<&str>)?;
    let q = IconMenuItem::with_id(app, "quit", "종료", true, iq.clone(), None::<&str>)?;
    let (m, icons) = if ctx {
        if vis { (Menu::with_items(app, &[&h as &dyn IsMenuItem<Wry>, &q])?, vec![ih, iq]) }
        else { (Menu::with_items(app, &[&o as &dyn IsMenuItem<Wry>, &q])?, vec![io, iq]) }
    } else {
        (Menu::with_items(app, &[&o, &h, &q])?, vec![io, ih, iq])
    };
    menu_log(&format!("menu ctx={ctx} size={size} want={want} cursor_scale={at_cursor:?} win_scale={scale} dark={dark} vis={vis}"));
    big_menu_icons(&m, icons);
    Ok((m, o, h))
}

/* 메뉴 아이콘이 이상하게 나올 때 원인을 찾기 위한 기록 (임시 폴더의 hagisiro-menu.log, 마지막 몇 줄만) */
fn menu_log(line: &str) {
    use std::io::Write;
    let p = std::env::temp_dir().join("hagisiro-menu.log");
    let old = std::fs::read_to_string(&p).unwrap_or_default();
    let keep: Vec<&str> = old.lines().rev().take(30).collect::<Vec<_>>().into_iter().rev().collect();
    if let Ok(mut f) = std::fs::File::create(&p) {
        for l in keep { let _ = writeln!(f, "{l}"); }
        let _ = writeln!(f, "{line}");
    }
}

/* 메뉴 라이브러리(muda)는 아이콘을 무엇을 주든 16×16px로 줄여 그려요(화면 배율 무시). 그래서 만든 메뉴의 아이콘 칸을 우리가 직접 고른 크기의 그림으로 다시 끼워요.
   실패해도(메뉴 핸들을 못 얻는 등) 원래 아이콘이 그대로 남아요 */
fn big_menu_icons(m: &Menu<Wry>, icons: Vec<Option<Image<'static>>>) {
    use tauri::menu::ContextMenu;
    use windows_sys::Win32::Graphics::Gdi::{CreateDIBSection, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS};
    use windows_sys::Win32::UI::WindowsAndMessaging::{SetMenuItemInfoW, HMENU, MENUITEMINFOW, MIIM_BITMAP};
    let Ok(hm) = m.hpopupmenu() else { menu_log("hpopupmenu 실패"); return };
    for (i, img) in icons.iter().enumerate() {
        let Some(img) = img else { continue };
        let (w, h) = (img.width() as i32, img.height() as i32);
        let rgba = img.rgba();
        if w <= 0 || h <= 0 || rgba.len() < (w * h * 4) as usize { continue; }
        unsafe {
            let mut bi: BITMAPINFO = std::mem::zeroed();
            bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bi.bmiHeader.biWidth = w;
            bi.bmiHeader.biHeight = -h; // 위에서 아래로
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 32;
            bi.bmiHeader.biCompression = BI_RGB;
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let hbm = CreateDIBSection(std::ptr::null_mut(), &bi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            if hbm.is_null() || bits.is_null() { menu_log(&format!("CreateDIBSection 실패 i={i}")); continue; }
            let dst = std::slice::from_raw_parts_mut(bits as *mut u8, (w * h * 4) as usize);
            for (d, s) in dst.chunks_exact_mut(4).zip(rgba.chunks_exact(4)) {
                let a = s[3] as u32; // 메뉴 비트맵은 알파가 미리 곱해진 BGRA
                d[0] = (s[2] as u32 * a / 255) as u8;
                d[1] = (s[1] as u32 * a / 255) as u8;
                d[2] = (s[0] as u32 * a / 255) as u8;
                d[3] = a as u8;
            }
            let mut mii: MENUITEMINFOW = std::mem::zeroed();
            mii.cbSize = std::mem::size_of::<MENUITEMINFOW>() as u32;
            mii.fMask = MIIM_BITMAP;
            mii.hbmpItem = hbm;
            if SetMenuItemInfoW(hm as HMENU, i as u32, 1, &mii) == 0 { menu_log(&format!("SetMenuItemInfoW 실패 i={i}")); }
        }
    }
}

/* ---------- 시작 프로그램 (Windows 시작 시 실행) ---------- */
fn run_key() -> std::io::Result<winreg::RegKey> {
    use winreg::enums::*;
    winreg::RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(r"Software\Microsoft\Windows\CurrentVersion\Run", KEY_READ | KEY_WRITE)
}
fn exe_cmd() -> String { std::env::current_exe().map(|p| format!("\"{}\"", p.display())).unwrap_or_default() }
fn autostart_on() -> bool { run_key().and_then(|k| k.get_value::<String, _>("Hagisiro")).is_ok() }
/* 예전(Electron) 위젯이 켜 둔 시작 프로그램 항목은 지우고, 켜져 있었다면 새 위젯으로 이어서 켬 */
fn migrate_autostart() {
    let Ok(k) = run_key() else { return };
    let olds: Vec<String> = k.enum_values().filter_map(|r| r.ok())
        .filter(|(name, v)| name != "Hagisiro" && v.to_string().to_lowercase().contains("hagisiro.exe"))
        .map(|(name, _)| name).collect();
    if olds.is_empty() { return; }
    for n in &olds { let _ = k.delete_value(n); }
    let _ = k.set_value("Hagisiro", &exe_cmd());
}

/* ---------- 예전(Electron) 위젯의 데이터 옮기기: 로그인 상태·설정·위치 ---------- */
fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from)? {
        let e = e?;
        let p = e.path();
        let q = to.join(e.file_name());
        if e.file_type()?.is_dir() { copy_dir(&p, &q)?; } else { let _ = fs::copy(&p, &q); }
    }
    Ok(())
}
fn migrate_data(web_dir: &Path, state_file: &Path) {
    let Some(appdata) = std::env::var_os("APPDATA") else { return };
    let old = PathBuf::from(appdata).join("Hagisiro");
    if !old.exists() { return; }
    let prof = web_dir.join("EBWebView").join("Default");
    if !prof.join("Local Storage").exists() {
        for d in ["Local Storage", "IndexedDB"] {
            let from = old.join(d);
            if from.exists() { let _ = copy_dir(&from, &prof.join(d)); }
        }
    }
    let ow = old.join("widget.json");
    if !state_file.exists() && ow.exists() {
        if let Some(d) = state_file.parent() { let _ = fs::create_dir_all(d); }
        let _ = fs::copy(ow, state_file);
    }
}

/* ---------- 앱(웹)에서 부르는 기능 ---------- */
#[tauri::command]
fn wb_get(window: WebviewWindow) -> Rect { get_rect(&window) }
#[tauri::command]
fn wb_set(window: WebviewWindow, st: State<Shared>, b: Rect, mode: String) {
    let minw = st.lock().unwrap().minw;
    let k = sf(&window);
    let r = snap_bounds(b, &mode, k, minw);
    set_rect(&window, keep_inside(r, k, minw));
}
#[tauri::command]
fn wb_done(window: WebviewWindow, st: State<Shared>) {
    if !st.lock().unwrap().in_login { fit_phys(&window); } // 잠금을 푼 채로 창을 옮겨요 (Moved 이벤트가 같은 상태를 잠그려 해서)
    let mut s = st.lock().unwrap();
    if !s.in_login && bounds_ok(&window) { s.saved.bounds = Some(get_rect(&window)); s.save(); }
}
#[tauri::command]
fn installed() -> bool { // 설치한 위젯이면 true (설치 폴더에 제거 프로그램이 있음), 포터블은 false
    std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("uninstall.exe").exists())).unwrap_or(false)
}
#[tauri::command]
fn as_get() -> bool { autostart_on() }
#[tauri::command]
fn as_set(v: bool) -> bool {
    if let Ok(k) = run_key() { if v { let _ = k.set_value("Hagisiro", &exe_cmd()); } else { let _ = k.delete_value("Hagisiro"); } }
    autostart_on()
}
#[tauri::command]
fn min_w(window: WebviewWindow, st: State<Shared>, width: f64) {
    let (minw, in_login) = { let mut s = st.lock().unwrap(); s.minw = width.round().clamp(240.0, 900.0); (s.minw, s.in_login) };
    if in_login { return; }
    let _ = window.set_min_size(Some(LogicalSize::new(minw, MINH)));
    let r = get_rect(&window);
    if r.width < minw { set_rect(&window, Rect { width: minw, ..r }); }
}
#[tauri::command]
fn z_get(st: State<Shared>) -> String { st.lock().unwrap().z() }
#[tauri::command]
fn z_set(app: AppHandle, window: WebviewWindow, st: State<Shared>, z: String) -> String {
    if ["top", "normal", "bottom"].contains(&z.as_str()) {
        let mut s = st.lock().unwrap();
        s.saved.z = Some(z.clone()); s.saved.top = None; s.save();
        drop(s);
        let _ = window.set_always_on_top(z == "top");
        if z == "bottom" { send_bottom(&app); }
    }
    st.lock().unwrap().z()
}
#[tauri::command]
fn quit(app: AppHandle) { app.exit(0); }
#[tauri::command]
fn hide(window: WebviewWindow) { let _ = window.hide(); sync_tray(window.app_handle()); }
/* 로그인 화면: 저장된 위치와 상관없이 작은 창을 화면 가운데에 띄우고, 끝나면 원래 자리로 */
#[tauri::command]
fn login_mode(window: WebviewWindow, st: State<Shared>, v: bool) {
    // 상태는 잠깐만 잠그고, 창 크기·위치는 잠금을 푼 뒤에 바꿔요 (창을 옮기면 Moved 이벤트가 같은 상태를 잠그려 해서 멈춰요)
    let k = sf(&window);
    let plan = {
        let mut s = st.lock().unwrap();
        if v && !s.in_login {
            s.in_login = true;
            s.login_saved = Some(get_rect(&window));
            Some((None, {
                let wa = lrect(&w32::primary_work(), k);
                let (w, h) = (300.0, 310.0);
                Rect { x: (wa.x + (wa.width - w) / 2.0).round(), y: (wa.y + (wa.height - h) / 2.0).round(), width: w, height: h }
            }))
        } else if !v && s.in_login {
            s.in_login = false;
            let r = keep_inside(s.login_saved.take().unwrap_or_else(|| initial_bounds(&s.saved, k)), k, s.minw); // 돌아갈 크기가 최소 너비보다 좁거나 화면 밖이면 맞춰서
            Some((Some(s.minw), r))
        } else { None }
    };
    if let Some((minw, r)) = plan {
        match minw {
            None => { let _ = window.set_min_size(None::<LogicalSize<f64>>); }
            Some(m) => { let _ = window.set_min_size(Some(LogicalSize::new(m, MINH))); }
        }
        set_rect(&window, r);
    }
    // 로그인이 끝나면(로그인 화면을 벗어나면) 남아 있는 구글 로그인 창을 닫아요 (팝업이 스스로 닫히지 않을 때가 있어서)
    if !v {
        let pops: Vec<WebviewWindow> = window.app_handle().webview_windows().into_iter().filter(|(l, _)| l.starts_with("login")).map(|(_, w)| w).collect();
        if !pops.is_empty() {
            std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(300)); for w in pops { let _ = w.destroy(); } }); // close()로는 안 닫혀서 destroy
        }
    }
}
#[tauri::command]
fn notify(app: AppHandle, title: String, body: String) {
    let _ = app.notification().builder().title(title).body(body).show();
}
#[tauri::command]
fn ctx_menu(app: AppHandle, window: WebviewWindow) {
    if let Ok((m, _, _)) = menu(&app, true) { let _ = window.popup_menu(&m); }
}

/// 파일로 저장: 위젯(WebView2)은 웹의 다운로드를 처리하지 못해서, 윈도우 '다른 이름으로 저장' 창으로 위치를 고르게 하고 직접 씀. 취소하면 빈 문자열
#[tauri::command(async)]
fn save_file(window: WebviewWindow, name: String, text: String) -> Result<String, String> {
    let clean: String = name.chars().map(|c| if r#"\/:*?"<>|"#.contains(c) { '_' } else { c }).collect();
    let dir = std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join("Downloads").display().to_string()).unwrap_or_default();
    let owner = window.hwnd().map(|h| h.0 as isize).unwrap_or(0);
    let picked = std::thread::spawn(move || w32::save_dialog(owner, &clean, &dir)).join().map_err(|_| "저장 창 오류".to_string())?;
    let Some(p) = picked else { return Ok(String::new()) };
    fs::write(&p, text.as_bytes()).map_err(|e| e.to_string())?;
    Ok(p.display().to_string())
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| reveal(app)))
        .plugin(tauri_plugin_notification::init())
        .invoke_handler(tauri::generate_handler![wb_get, wb_set, wb_done, installed, as_get, as_set, min_w, z_get, z_set, quit, hide, login_mode, notify, ctx_menu, neis::neis_open, neis::neis_run, neis::neis_pw_set, neis::neis_pw_has, neis::neis_back, save_file])
        .on_menu_event(|app, e| match e.id().as_ref() {
            "open" => reveal(app),
            "hide" => { if let Some(w) = app.get_webview_window("main") { let _ = w.hide(); } sync_tray(app); }
            "quit" => app.exit(0),
            _ => {}
        })
        .setup(|app| {
            let h = app.handle().clone();
            let state_file = app.path().app_data_dir()?.join("widget.json");
            let web_dir = app.path().app_local_data_dir()?;
            migrate_data(&web_dir, &state_file);
            migrate_autostart();
            let saved: Saved = fs::read_to_string(&state_file).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
            let st = St { saved, file: state_file, raised: false, in_login: false, login_saved: None, minw: 300.0, z_gen: 0 };
            let top = st.z() == "top";
            let k = app.primary_monitor().ok().flatten().map(|m| m.scale_factor()).unwrap_or(1.0);
            let b = initial_bounds(&st.saved, k);
            app.manage(Mutex::new(st));

            let win = WebviewWindowBuilder::new(app, "main", WebviewUrl::External(URL.parse().unwrap()))
                .title("Hagisiro")
                .decorations(false)
                .transparent(true)
                .shadow(false)
                .resizable(false)
                .skip_taskbar(true)
                .always_on_top(top)
                .inner_size(b.width, b.height)
                .position(b.x, b.y)
                .min_inner_size(300.0, MINH)
                .data_directory(web_dir)
                .initialization_script(INIT)
                .on_page_load(|w, p| { if matches!(p.event(), PageLoadEvent::Finished) { send_bottom(w.app_handle()); } })
                .on_new_window({
                    // 구글 로그인 팝업은 앱 안의 작은 창으로 (위젯 창이 로그인 페이지로 넘어가지 않게), 다른 링크는 기본 브라우저로
                    let app2 = h.clone();
                    move |url, features| {
                        let u = url.as_str();
                        if u.contains("accounts.google.com") || u.contains("firebaseapp.com") || u == "about:blank" {
                            let n = POPUPS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            match WebviewWindowBuilder::new(&app2, format!("login{n}"), WebviewUrl::External(url.clone()))
                                .window_features(features)
                                .title("Hagisiro")
                                .inner_size(480.0, 640.0)
                                .center()
                                .visible(false) // 이미 로그인된 구글 계정이면 비밀번호 없이 몇 초 만에 끝나서, 빈 흰 창이 깜빡이지 않게 숨겨 두고 사용자가 직접 할 일이 있을 때만 보여요
                                .build()
                            {
                                Ok(window) => {
                                    let w2 = window.clone();
                                    std::thread::spawn(move || {
                                        let t0 = std::time::Instant::now();
                                        let mut seen: Option<std::time::Instant> = None;
                                        loop {
                                            std::thread::sleep(Duration::from_millis(120));
                                            let Ok(u) = w2.url() else { break }; // 창이 닫혔으면(로그인 끝) 그대로 끝
                                            if u.host_str().map(|h| h.contains("accounts.google.com")).unwrap_or(false) { if seen.is_none() { seen = Some(std::time::Instant::now()); } } else { seen = None; }
                                            // 구글 계정 화면이 0.9초 넘게 머물면(선택·비밀번호·동의가 필요한 때) 보여주고, 아무 일 없어도 5초가 지나면 안전하게 보여줘요
                                            if seen.map(|t| t.elapsed() > Duration::from_millis(900)).unwrap_or(false) || t0.elapsed() > Duration::from_secs(5) {
                                                let _ = w2.show(); let _ = w2.set_focus();
                                                break;
                                            }
                                        }
                                    });
                                    tauri::webview::NewWindowResponse::Create { window }
                                },
                                Err(_) => tauri::webview::NewWindowResponse::Allow,
                            }
                        } else {
                            let _ = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", u]).spawn();
                            tauri::webview::NewWindowResponse::Deny
                        }
                    }
                })
                .build()?;

            // 문제 확인용: 파일 이름에 debug가 들어간 exe로 실행하면 개발자 도구를 열어요
            if std::env::current_exe().ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase().contains("debug"))).unwrap_or(false) { win.open_devtools(); }
            fit_phys(&win);
            let _ = win.show();
            let _ = win.set_focus(); // 처음 켰을 때 투명 창이 그려지지 않고 안 보이던 것 방지
            let h2 = h.clone();
            let w2 = win.clone();
            win.on_window_event(move |e| match e {
                WindowEvent::Focused(false) => {
                    let st = h2.state::<Shared>();
                    let mut s = st.lock().unwrap();
                    if s.raised { s.raised = false; let top = s.z() == "top"; drop(s); let _ = w2.set_always_on_top(top); } else { drop(s); }
                    send_bottom(&h2);
                    sync_tray(&h2);
                }
                WindowEvent::Moved(_) => {
                    let st = h2.state::<Shared>();
                    if let Ok(mut s) = st.try_lock() { if !s.in_login && bounds_ok(&w2) { s.saved.bounds = Some(get_rect(&w2)); s.save(); } };
                }
                _ => {}
            });

            let (tray_menu, mi_open, mi_hide) = menu(&h, false)?;
            app.manage(TrayItems(mi_open, mi_hide));
            TrayIconBuilder::with_id("tray")
                .icon(app.default_window_icon().unwrap().clone())
                .tooltip("Hagisiro")
                .menu(&tray_menu)
                .show_menu_on_left_click(false)
                .on_tray_icon_event(|tray, e| {
                    let app = tray.app_handle();
                    match e {
                        TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } => reveal(app), // 트레이를 누르면 포커스가 넘어가서 '앞에 있는지' 판단이 안 맞아 숨기기만 되던 것: 왼쪽 클릭은 항상 꺼내기
                        _ => {}
                    }
                })
                .build(app)?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("Hagisiro 실행 실패");
}
