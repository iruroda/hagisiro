// 나이스 출결 입력: Chrome(원격 디버깅)으로 연 나이스 탭에 tools/neis/fill.js 를 넣어 실행해요.
// 위젯 전용 프로필(--user-data-dir)로 Chrome 을 따로 띄우므로 평소 쓰는 Chrome 과 섞이지 않아요.
use crate::cdp;
use serde_json::{json, Value};
use std::path::PathBuf;

const FILL_JS: &str = include_str!("../../../tools/neis/fill.js");
const PORT: u16 = 9222;

fn browser() -> Option<PathBuf> {
    let mut c: Vec<PathBuf> = Vec::new();
    for k in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
        if let Some(b) = std::env::var_os(k) {
            let b = PathBuf::from(b);
            c.push(b.join("Google/Chrome/Application/chrome.exe"));
            c.push(b.join("Microsoft/Edge/Application/msedge.exe"));
        }
    }
    c.into_iter().find(|p| p.exists())
}

fn tab_path(url: &str) -> Result<String, String> {
    // 방금 띄운 브라우저는 나이스 탭이 생길 때까지 잠깐 걸려요. 그래도 없으면(첫 실행 안내 화면 등) 나이스 탭을 새로 열어요
    let mut seen = false;
    for n in 0..40 {
        if n == 6 { let _ = cdp::http_put(PORT, &format!("/json/new?{}", url)); }
        if let Ok(body) = cdp::http_get(PORT, "/json") {
            seen = true;
            if let Ok(v) = serde_json::from_str::<Value>(&body) {
                for t in v.as_array().into_iter().flatten() {
                    let is_neis = t["type"] == "page" && t["url"].as_str().map_or(false, |u| u.contains("neis.go.kr"));
                    if !is_neis { continue; }
                    if let Some(w) = t["webSocketDebuggerUrl"].as_str() {
                        if let Some(i) = w.find("/devtools") { return Ok(w[i..].to_string()); }
                    }
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    Err(if seen { "나이스 창 없음".into() } else { "브라우저 연결 안 됨".into() })
}

/// 나이스 열기: 위젯 전용 Chrome 창을 (이미 떠 있으면 그대로) 띄워요
fn neis_url(edu: Option<&str>) -> String {
    // 교육청 나이스 주소 (예: cbe → https://cbe.neis.go.kr)
    match edu.filter(|e| e.len() == 3 && e.chars().all(|c| c.is_ascii_lowercase())) { Some(e) => format!("https://{}.neis.go.kr", e), None => "https://www.neis.go.kr".into() }
}
#[tauri::command(async)]
pub fn neis_open(edu: Option<String>) -> Result<(), String> {
    if cdp::http_get(PORT, "/json/version").is_ok() { return Ok(()); }
    let url = neis_url(edu.as_deref());
    let exe = browser().ok_or("Chrome 이나 Edge 를 찾지 못했어요")?;
    let base = std::env::var_os("APPDATA").map(PathBuf::from).ok_or("APPDATA 없음")?.join("Hagisiro").join("neis-browser");
    std::fs::create_dir_all(&base).map_err(|e| e.to_string())?;
    std::process::Command::new(exe)
        .arg(format!("--remote-debugging-port={}", PORT))
        .arg("--remote-allow-origins=http://127.0.0.1")
        .arg(format!("--user-data-dir={}", base.display()))
        .arg("--no-first-run") // 새 프로필의 'Chrome에 로그인하세요' 첫 화면을 건너뛰어요
        .arg("--no-default-browser-check")
        .arg(url)
        .spawn().map_err(|e| format!("브라우저를 열지 못했어요: {}", e))?;
    Ok(())
}

fn eval(ws: &mut cdp::Ws, id: u32, expr: &str, wait: bool) -> Result<String, String> {
    let p = json!({ "expression": expr, "awaitPromise": wait, "returnByValue": true }).to_string();
    let r: Value = serde_json::from_str(&ws.call(id, "Runtime.evaluate", &p)?).map_err(|e| e.to_string())?;
    if let Some(d) = r["result"]["exceptionDetails"].as_object() {
        return Err(format!("나이스 화면에서 오류: {}", d.get("exception").and_then(|e| e["description"].as_str()).or(d.get("text").and_then(|t| t.as_str())).unwrap_or("")));
    }
    if let Some(e) = r["error"]["message"].as_str() { return Err(e.to_string()); }
    Ok(r["result"]["result"]["value"].as_str().unwrap_or("").to_string())
}

/// 화면을 다 불러오고 로그인 버튼·인증서 창·출결 표 중 하나가 보일 때까지 기다려요 (최대 30초, 불러오는 중 오류는 무시)
fn wait_page(ws: &mut cdp::Ws, next: &mut impl FnMut() -> u32) {
    let probe = "document.readyState==='complete' && !!([...document.querySelectorAll('a,button')].some(b=>b.offsetParent&&/인증서\\s*로그인/.test(b.innerText||'')) || document.getElementById('certPassword') || document.querySelector('[role=gridcell]') || document.querySelector('input'))";
    for _ in 0..60 {
        let p = json!({ "expression": probe, "returnByValue": true }).to_string();
        if let Ok(t) = ws.call(next(), "Runtime.evaluate", &p) {
            if serde_json::from_str::<Value>(&t).map_or(false, |v| v["result"]["result"]["value"] == true) { return; }
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}

/// plan: [{date, items:[{no,name,kind,reason,slots}]}], opts: {overwrite, edu, name}
#[tauri::command(async)]
pub fn neis_run(plan: Value, opts: Value, script: Option<String>) -> Result<Value, String> {
    neis_open(opts["edu"].as_str().map(|s| s.to_string()))?; // 위젯 전용 나이스 창이 없으면 먼저 띄워요
    let path = tab_path(&neis_url(opts["edu"].as_str()))?;
    let mut ws = cdp::Ws::open(PORT, &path, 1800)?;
    // 스크립트는 앱(웹)이 최신본을 넘겨줘요. 그래야 나이스 쪽 수정이 위젯 재설치 없이 반영돼요. 없으면 exe 안의 것을 써요
    let js = script.filter(|t| t.contains("HagisiroNeis")).unwrap_or_else(|| FILL_JS.to_string());
    let mut id = 1;
    let mut next = || { id += 1; id };
    wait_page(&mut ws, &mut next);
    // 로그인 화면이면 저장해 둔 이름·비밀번호로 인증서 로그인 (비밀번호는 여기서만 꺼내 쓰고 웹 화면으로 돌려주지 않아요)
    let name = opts["name"].as_str().unwrap_or("").to_string();
    let pw = pw::get().unwrap_or_default();
    let st = eval(&mut ws, next(), &format!("{}\n;(async()=>await window.HagisiroNeis.login({}, {}))()", js, json!(name), json!(pw)), true)?;
    if st == "clicked" {
        let mut done = false;
        for _ in 0..60 {
            std::thread::sleep(std::time::Duration::from_millis(1000));
            let probe = "JSON.stringify({login: !!(document.getElementById('certPassword') && document.getElementById('certPassword').offsetParent) || [...document.querySelectorAll('a,button')].some(b=>b.offsetParent&&/인증서\\s*로그인/.test(b.innerText||'')), alert: window.__hgAlert||''})";
            let Ok(r) = eval(&mut ws, next(), probe, false) else { continue };
            let v: Value = serde_json::from_str(&r).unwrap_or(Value::Null);
            if let Some(a) = v["alert"].as_str().filter(|a| !a.is_empty()) { return Err(format!("나이스 로그인 실패: {}", a.trim())); }
            if v["login"] == false { done = true; break; }
        }
        if !done { return Err("나이스 로그인 시간 초과".into()); }
        std::thread::sleep(std::time::Duration::from_millis(2000));
        wait_page(&mut ws, &mut next);
    }
    // 스크립트 넣기와 실행을 한 번에 해요 (그 사이에 화면이 바뀌어 스크립트가 사라지는 일이 없게)
    let expr = format!("{}\n;(async()=>JSON.stringify(await window.HagisiroNeis.run({}, {})))()", js, plan, opts);
    let out = eval(&mut ws, next(), &expr, true)?;
    serde_json::from_str(&out).map_err(|e| format!("결과를 읽지 못했어요: {}", e))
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
