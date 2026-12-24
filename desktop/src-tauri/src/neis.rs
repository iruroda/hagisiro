// 나이스 출결 입력: 위젯이 직접 띄우는 '나이스' 창(위젯과 같은 엔진)에 tools/neis/fill.js 를 넣어 실행해요.
// 바깥 Chrome 의 원격 디버깅은 학교 PC 관리 정책으로 막혀 있을 수 있어서 쓰지 않아요.
// 창 안의 스크립트가 결과를 neis_back 으로 돌려줘요 (나이스 주소에서는 이 명령 하나만 부를 수 있어요: capabilities/neis.json)
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{atomic::{AtomicU32, Ordering}, mpsc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

const FILL_JS: &str = include_str!("../../../tools/neis/fill.js");
static SEQ: AtomicU32 = AtomicU32::new(0);
static WAIT: Mutex<Option<HashMap<u32, mpsc::Sender<Result<String, String>>>>> = Mutex::new(None);
/// 화면을 다 불러오고 로그인 버튼·인증서 창·나이스 화면 중 하나가 보이는지
const READY: &str = "document.readyState==='complete' && !!([...document.querySelectorAll('a,button')].some(b=>b.offsetParent&&/인증서\\s*로그인/.test(b.innerText||'')) || document.getElementById('certPassword') || document.querySelector('[role=gridcell]') || document.querySelector('input'))";

fn neis_url(edu: Option<&str>) -> String {
    // 교육청 나이스 주소 (예: cbe → https://cbe.neis.go.kr)
    match edu.filter(|e| e.len() == 3 && e.chars().all(|c| c.is_ascii_lowercase())) { Some(e) => format!("https://{}.neis.go.kr", e), None => "https://www.neis.go.kr".into() }
}

/// 나이스 창: 이미 있으면 앞으로 꺼내고, 없으면 새로 띄워요
fn window(app: &AppHandle, edu: Option<&str>) -> Result<WebviewWindow, String> {
    if let Some(w) = app.get_webview_window("neis") { let _ = w.unminimize(); let _ = w.show(); let _ = w.set_focus(); return Ok(w); }
    let dir = app.path().app_local_data_dir().map_err(|e| e.to_string())?; // 위젯 창과 같은 저장소 (같은 엔진 설정이어야 창이 열려요)
    let url = neis_url(edu).parse::<tauri::Url>().map_err(|e| e.to_string())?;
    let mut b = WebviewWindowBuilder::new(app, "neis", WebviewUrl::External(url))
        .title("나이스")
        .inner_size(1280.0, 860.0)
        .center()
        .data_directory(dir);
    if let Some(i) = app.default_window_icon() { b = b.icon(i.clone()).map_err(|e| e.to_string())?; } // 작업 표시줄에 빈 아이콘이 뜨지 않게 위젯 아이콘을 붙여요
    b.build()
        .map_err(|e| format!("나이스 창을 열지 못했어요: {}", e))
}

/// 나이스 창에서 식 하나를 실행하고 결과(문자열)를 기다려요. 화면이 바뀌는 중이면 답이 없어서 시간 초과로 끝나요
fn ask(w: &WebviewWindow, expr: &str, secs: u64) -> Result<String, String> {
    let id = SEQ.fetch_add(1, Ordering::SeqCst) + 1;
    let (tx, rx) = mpsc::channel();
    WAIT.lock().unwrap().get_or_insert_with(HashMap::new).insert(id, tx);
    let js = format!("(async()=>{{let ok=true,v;try{{v=await ({});v=typeof v==='string'?v:JSON.stringify(v===undefined?null:v);}}catch(e){{ok=false;v=String(e&&e.message||e);}}try{{await window.__TAURI_INTERNALS__.invoke('neis_back',{{id:{},ok:ok,v:v}});}}catch(e){{}}}})();", expr, id);
    let r = match w.eval(&js) { Ok(()) => rx.recv_timeout(Duration::from_secs(secs)).map_err(|_| "응답 없음".to_string()).and_then(|x| x), Err(e) => Err(e.to_string()) };
    if let Some(m) = WAIT.lock().unwrap().as_mut() { m.remove(&id); }
    r
}

#[tauri::command]
pub fn neis_back(id: u32, ok: bool, v: String) {
    if let Some(tx) = WAIT.lock().unwrap().as_mut().and_then(|m| m.remove(&id)) { let _ = tx.send(if ok { Ok(v) } else { Err(v) }); }
}

fn wait_page(w: &WebviewWindow) -> Result<(), String> {
    for _ in 0..40 {
        if ask(w, READY, 2).map_or(false, |v| v == "true") { return Ok(()); }
        std::thread::sleep(Duration::from_millis(500));
    }
    Err("나이스 화면 응답 없음".into())
}

/// 나이스 열기
#[tauri::command(async)]
pub fn neis_open(app: AppHandle, edu: Option<String>) -> Result<(), String> { window(&app, edu.as_deref()).map(|_| ()) }

/// plan: [{date, items:[{no,name,kind,reason,slots}]}], opts: {overwrite, edu, name}
#[tauri::command(async)]
pub fn neis_run(app: AppHandle, plan: Value, opts: Value, script: Option<String>) -> Result<Value, String> {
    let w = window(&app, opts["edu"].as_str())?;
    // 스크립트는 앱(웹)이 최신본을 넘겨줘요. 그래야 나이스 쪽 수정이 위젯 재설치 없이 반영돼요. 없으면 exe 안의 것을 써요
    let js = script.filter(|t| t.contains("HagisiroNeis")).unwrap_or_else(|| FILL_JS.to_string());
    let lib = format!("(()=>{{if(!window.HagisiroNeis){{\n{}\n}}return window.HagisiroNeis;}})()", js); // 매번 같이 보내서, 화면이 바뀌어 스크립트가 사라져도 다시 들어가요
    wait_page(&w)?;
    // 로그인 화면이면 저장해 둔 이름·비밀번호로 인증서 로그인 (비밀번호는 여기서만 꺼내 쓰고 웹 화면으로 돌려주지 않아요)
    let name = opts["name"].as_str().unwrap_or("").to_string();
    let pw = pw::get().unwrap_or_default();
    let st = ask(&w, &format!("{}.login({}, {})", lib, json!(name), json!(pw)), 90)?;
    if st == "clicked" {
        let probe = "({login: !!(document.getElementById('certPassword') && document.getElementById('certPassword').offsetParent) || [...document.querySelectorAll('a,button')].some(b=>b.offsetParent&&/인증서\\s*로그인/.test(b.innerText||'')), alert: window.__hgAlert||''})";
        let mut done = false;
        for _ in 0..60 {
            std::thread::sleep(Duration::from_millis(1000));
            let Ok(r) = ask(&w, probe, 2) else { continue }; // 화면이 넘어가는 중이면 답이 없어요
            let v: Value = serde_json::from_str(&r).unwrap_or(Value::Null);
            if let Some(a) = v["alert"].as_str().filter(|a| !a.is_empty()) { return Err(format!("나이스 로그인 실패: {}", a.trim())); }
            if v["login"] == false { done = true; break; }
        }
        if !done { return Err("나이스 로그인 시간 초과".into()); }
        std::thread::sleep(Duration::from_millis(2000));
        wait_page(&w)?;
    }
    // 스크립트가 메뉴를 눌러 화면을 옮기는 중이면 {again:true}를 돌려줘요. 그러면 새 화면이 뜰 때까지 기다렸다가 다시 불러요 (메뉴 찾아가기는 스크립트 쪽이라 위젯 재설치 없이 고칠 수 있어요)
    for _ in 0..8 {
        let out = ask(&w, &format!("{}.run({}, {})", lib, plan, opts), 1800)?;
        let v: Value = serde_json::from_str(&out).map_err(|e| format!("결과를 읽지 못했어요: {}", e))?;
        if v["again"] != true { return Ok(v); }
        std::thread::sleep(Duration::from_millis(1500));
        wait_page(&w)?;
    }
    Err("일일출결관리 화면을 찾지 못함".into())
}

// ---------- 나이스 로그인 비밀번호: 이 PC의 이 Windows 계정에서만 풀 수 있게 암호화(DPAPI)해서 저장해요. 웹 화면으로는 돌려주지 않아요 ----------
mod pw {
    use std::path::PathBuf;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB};

    fn file() -> Result<PathBuf, String> {
        Ok(std::env::var_os("APPDATA").map(PathBuf::from).ok_or("APPDATA 없음")?.join("Hagisiro").join("neis.pw"))
    }
    fn blob(b: &[u8]) -> CRYPT_INTEGER_BLOB { CRYPT_INTEGER_BLOB { cbData: b.len() as u32, pbData: b.as_ptr() as *mut u8 } }
    unsafe fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData as _);
        v
    }
    pub fn set(text: &str) -> Result<(), String> {
        let f = file()?;
        if text.is_empty() { let _ = std::fs::remove_file(&f); return Ok(()); }
        let enc = unsafe {
            let inb = blob(text.as_bytes());
            let mut out: CRYPT_INTEGER_BLOB = std::mem::zeroed();
            if CryptProtectData(&inb, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), 0, &mut out) == 0 { return Err("비밀번호를 암호화하지 못했어요".into()); }
            take(out)
        };
        if let Some(d) = f.parent() { std::fs::create_dir_all(d).map_err(|e| e.to_string())?; }
        std::fs::write(f, enc).map_err(|e| e.to_string())
    }
    pub fn has() -> bool { file().map(|f| f.exists()).unwrap_or(false) }
    pub fn get() -> Option<String> {
        let enc = std::fs::read(file().ok()?).ok()?;
        unsafe {
            let inb = blob(&enc);
            let mut out: CRYPT_INTEGER_BLOB = std::mem::zeroed();
            if CryptUnprotectData(&inb, std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), 0, &mut out) == 0 { return None; }
            String::from_utf8(take(out)).ok()
        }
    }
}

#[tauri::command(async)]
pub fn neis_pw_set(pw: String) -> Result<(), String> { pw::set(&pw) }
#[tauri::command(async)]
pub fn neis_pw_has() -> bool { pw::has() }
