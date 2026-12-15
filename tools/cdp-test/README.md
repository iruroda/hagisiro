CDP 클라이언트(desktop/src-tauri/src/cdp.rs) 시험: 가짜 Chrome 서버로 HTTP·WebSocket·조각 메시지·ping·큰 메시지를 확인해요.

    python3 mock.py &            # 127.0.0.1:9333
    rustc -O --edition 2021 t.rs -o t && ./t 9333
