// Chrome 원격 디버깅(CDP) 최소 클라이언트: 표준 라이브러리만 사용 (HTTP 한 번 + WebSocket)
// 나이스 탭을 찾아 그 안에서 스크립트를 실행하는 데 씁니다. 127.0.0.1 로만 연결해요.
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn b64(data: &[u8]) -> String {
    let mut o = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        o.push(B64[(n >> 18) as usize & 63] as char);
        o.push(B64[(n >> 12) as usize & 63] as char);
        o.push(if c.len() > 1 { B64[(n >> 6) as usize & 63] as char } else { '=' });
        o.push(if c.len() > 2 { B64[n as usize & 63] as char } else { '=' });
    }
    o
}

fn connect(port: u16, secs: u64) -> Result<TcpStream, String> {
    let addr = ("127.0.0.1", port).to_socket_addrs().map_err(|e| e.to_string())?.next().ok_or("주소 없음")?;
    let s = TcpStream::connect_timeout(&addr, Duration::from_millis(1500)).map_err(|e| format!("Chrome 디버깅 포트({})에 연결하지 못했어요: {}", port, e))?;
    s.set_read_timeout(Some(Duration::from_secs(secs))).ok();
    s.set_write_timeout(Some(Duration::from_secs(5))).ok();
    s.set_nodelay(true).ok();
    Ok(s)
}

/// 127.0.0.1:port 에서 path 를 읽어 본문(JSON)을 돌려줘요. (HTTP/1.0 이라 조각나지 않고 한 번에 와요)
pub fn http_get(port: u16, path: &str) -> Result<String, String> { http(port, "GET", path) }
/// 새 탭 열기(/json/new)는 PUT 으로만 받아요
pub fn http_put(port: u16, path: &str) -> Result<String, String> { http(port, "PUT", path) }
fn http(port: u16, method: &str, path: &str) -> Result<String, String> {
    let mut s = connect(port, 5)?;
    let req = format!("{} {} HTTP/1.0\r\nHost: 127.0.0.1:{}\r\nContent-Length: 0\r\n\r\n", method, path, port);
    s.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).map_err(|e| e.to_string())?;
    let txt = String::from_utf8_lossy(&buf).to_string();
    let i = txt.find("\r\n\r\n").ok_or("응답 형식이 달라요")?;
    if !txt.starts_with("HTTP/1.1 200") && !txt.starts_with("HTTP/1.0 200") { return Err(format!("응답 {}", txt.lines().next().unwrap_or(""))); }
    Ok(txt[i + 4..].to_string())
}

pub struct Ws { s: TcpStream, seed: u32 }

impl Ws {
    /// ws://127.0.0.1:port{path} 로 연결 (Origin 헤더를 보내지 않으면 Chrome 이 받아줘요)
    pub fn open(port: u16, path: &str, secs: u64) -> Result<Ws, String> {
        let mut s = connect(port, secs)?;
        let key = b64(b"hagisiro-cdp-key");
        let req = format!("GET {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {}\r\nSec-WebSocket-Version: 13\r\n\r\n", path, port, key);
        s.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
        let mut head = Vec::new();
        let mut b = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            if s.read(&mut b).map_err(|e| e.to_string())? == 0 { return Err("연결이 끊겼어요".into()); }
            head.push(b[0]);
            if head.len() > 8192 { return Err("응답이 너무 길어요".into()); }
        }
        let h = String::from_utf8_lossy(&head);
        if !h.starts_with("HTTP/1.1 101") { return Err(format!("WebSocket 연결이 거절됐어요: {}", h.lines().next().unwrap_or(""))); }
        Ok(Ws { s, seed: 0x9e37_79b9 })
    }

    fn mask(&mut self) -> [u8; 4] {
        self.seed ^= self.seed << 13; self.seed ^= self.seed >> 17; self.seed ^= self.seed << 5;
        self.seed.to_be_bytes()
    }

    fn send_frame(&mut self, op: u8, data: &[u8]) -> Result<(), String> {
        let mut f = vec![0x80 | op];
        let n = data.len();
        if n < 126 { f.push(0x80 | n as u8); } else if n < 65536 { f.push(0x80 | 126); f.extend_from_slice(&(n as u16).to_be_bytes()); } else { f.push(0x80 | 127); f.extend_from_slice(&(n as u64).to_be_bytes()); }
        let m = self.mask();
        f.extend_from_slice(&m);
        f.extend(data.iter().enumerate().map(|(i, b)| b ^ m[i % 4]));
        self.s.write_all(&f).map_err(|e| e.to_string())
    }

    pub fn send_text(&mut self, text: &str) -> Result<(), String> { self.send_frame(0x1, text.as_bytes()) }

    fn read_exact(&mut self, n: usize) -> Result<Vec<u8>, String> {
        let mut v = vec![0u8; n];
        self.s.read_exact(&mut v).map_err(|e| format!("응답을 받지 못했어요: {}", e))?;
        Ok(v)
    }

    /// 텍스트 메시지 하나를 받아요 (조각난 메시지는 이어 붙이고, ping 에는 pong 으로 답해요)
    pub fn recv_text(&mut self) -> Result<String, String> {
        let mut msg: Vec<u8> = Vec::new();
        loop {
            let h = self.read_exact(2)?;
            let fin = h[0] & 0x80 != 0;
            let op = h[0] & 0x0f;
            let mut len = (h[1] & 0x7f) as u64;
            if len == 126 { let b = self.read_exact(2)?; len = u16::from_be_bytes([b[0], b[1]]) as u64; }
            else if len == 127 { let b = self.read_exact(8)?; len = u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]); }
            if len > 64 * 1024 * 1024 { return Err("응답이 너무 커요".into()); }
            let data = self.read_exact(len as usize)?; // 서버가 보내는 프레임은 마스크가 없어요
            match op {
                0x8 => return Err("Chrome 이 연결을 닫았어요".into()),
                0x9 => { self.send_frame(0xA, &data)?; }
                0xA => {}
                _ => { msg.extend_from_slice(&data); if fin { return Ok(String::from_utf8_lossy(&msg).to_string()); } }
            }
        }
    }

    /// CDP 명령 하나를 보내고, 같은 id 의 응답이 올 때까지 기다려요 (중간에 오는 알림은 버려요)
    pub fn call(&mut self, id: u32, method: &str, params_json: &str) -> Result<String, String> {
        self.send_text(&format!("{{\"id\":{},\"method\":\"{}\",\"params\":{}}}", id, method, params_json))?;
        loop {
            let m = self.recv_text()?;
            if let Some(r) = m.strip_prefix("{\"id\":") {
                let n: String = r.trim_start().chars().take_while(|c| c.is_ascii_digit()).collect();
                if n.parse::<u32>().ok() == Some(id) { return Ok(m); }
            }
        }
    }
}
