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

fn tab_path() -> Result<String, String> {
    let body = cdp::http_get(PORT, "/json")?;
    let v: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    for t in v.as_array().ok_or("탭 목록 형식이 달라요")? {
        let is_neis = t["type"] == "page" && t["url"].as_str().map_or(false, |u| u.contains("neis.go.kr"));
        if !is_neis { continue; }
        if let Some(w) = t["webSocketDebuggerUrl"].as_str() {
            let i = w.find("/devtools").ok_or("탭 주소 형식이 달라요")?;
            return Ok(w[i..].to_string());
        }
    }
    Err("나이스 탭을 찾지 못했어요. '나이스 열기'로 연 창에서 로그인하고 출결관리 화면(일일출결관리)을 열어 주세요.".into())
}

/// 나이스 열기: 위젯 전용 Chrome 창을 (이미 떠 있으면 그대로) 띄워요
#[tauri::command(async)]
pub fn neis_open() -> Result<(), String> {
    if cdp::http_get(PORT, "/json/version").is_ok() { return Ok(()); }
    let exe = browser().ok_or("Chrome 이나 Edge 를 찾지 못했어요")?;
    let base = std::env::var_os("APPDATA").map(PathBuf::from).ok_or("APPDATA 없음")?.join("Hagisiro").join("neis-browser");
    std::fs::create_dir_all(&base).map_err(|e| e.to_string())?;
    std::process::Command::new(exe)
        .arg(format!("--remote-debugging-port={}", PORT))
        .arg("--remote-allow-origins=http://127.0.0.1")
        .arg(format!("--user-data-dir={}", base.display()))
        .arg("https://www.neis.go.kr")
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

/// plan: [{date, items:[{no,name,kind,reason,slots}]}], opts: {overwrite}
#[tauri::command(async)]
pub fn neis_run(plan: Value, opts: Value, script: Option<String>) -> Result<Value, String> {
    neis_open()?; // 위젯 전용 나이스 창이 없으면 먼저 띄워요
    let path = tab_path()?;
    let mut ws = cdp::Ws::open(PORT, &path, 1800)?;
    // 스크립트는 앱(웹)이 최신본을 넘겨줘요. 그래야 나이스 쪽 수정이 위젯 재설치 없이 반영돼요. 없으면 exe 안의 것을 써요
    let js = script.filter(|t| t.contains("HagisiroNeis")).unwrap_or_else(|| FILL_JS.to_string());
    eval(&mut ws, 1, &js, false)?;
    let expr = format!("(async()=>JSON.stringify(await window.HagisiroNeis.run({}, {})))()", plan, opts);
    let out = eval(&mut ws, 2, &expr, true)?;
    serde_json::from_str(&out).map_err(|e| format!("결과를 읽지 못했어요: {}", e))
}
