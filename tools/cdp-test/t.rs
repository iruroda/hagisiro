#[path = "../../desktop/src-tauri/src/cdp.rs"]
mod cdp;
fn main() {
    let port: u16 = std::env::args().nth(1).unwrap().parse().unwrap();
    let v = cdp::http_get(port, "/json/version").unwrap();
    println!("HTTP: {}", v.trim());
    let mut ws = cdp::Ws::open(port, "/devtools/page/ABC", 5).unwrap();
    let r = ws.call(1, "Runtime.evaluate", "{\"expression\":\"1+1\"}").unwrap();
    println!("CALL1: {}", &r[..r.len().min(120)]);
    let r2 = ws.call(2, "Runtime.evaluate", "{\"expression\":\"big\"}").unwrap();
    println!("CALL2 len={} head={}", r2.len(), &r2[..40]);
    let long = "가".repeat(30000); // 한글 90KB: 127 길이 프레임으로 보내기
    let r3 = ws.call(3, "Echo", &format!("{{\"t\":\"{}\"}}", long)).unwrap();
    println!("CALL3 len={}", r3.len());
    match ws.call(4, "Close", "{}") { Ok(_) => println!("UNEXPECTED"), Err(e) => println!("CLOSE: {}", e) }
}
