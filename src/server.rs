//! 只监听 127.0.0.1 的接收端：口令不对就拒绝，对了永远回空的 200。
use serde_json::Value;
use std::io::Read;
use std::sync::{mpsc::Sender, Arc};
use tiny_http::{Response, Server};

const MAX_BODY: u64 = 64 << 20;

fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

pub fn start<T: Send + 'static>(port: u16, token: String, tx: Sender<T>, wrap: fn(String, Value) -> T) -> Result<u16, String> {
    let srv = Arc::new(Server::http(("127.0.0.1", port)).map_err(|e| e.to_string())?);
    let port = srv.server_addr().to_ip().map_or(port, |a| a.port());
    for _ in 0..4 {
        let (srv, token, tx) = (srv.clone(), token.clone(), tx.clone());
        std::thread::spawn(move || while let Ok(mut rq) = srv.recv() {
            let ok = rq.headers().iter().any(|h| h.field.equiv("X-AgentInsight-Token") && same(h.value.as_str().as_bytes(), token.as_bytes()));
            if !ok { let _ = rq.respond(Response::empty(403)); continue; }
            let mut body = Vec::new();
            let _ = rq.as_reader().take(MAX_BODY).read_to_end(&mut body);
            let ev = rq.url().rsplit('/').next().unwrap_or("").to_string();
            // 先交给处理线程再回应，保证同一会话的事件按顺序进队
            if let Ok(v) = serde_json::from_slice(&body) { let _ = tx.send(wrap(ev, v)); }
            let _ = rq.respond(Response::empty(200));
        });
    }
    Ok(port)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    fn post(port: u16, tok: &str) -> String {
        let mut c = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(c, "POST /agentinsight/Stop HTTP/1.1\r\nHost: x\r\nConnection: close\r\nX-AgentInsight-Token: {tok}\r\nContent-Length: 7\r\n\r\n{{\"a\":1}}").unwrap();
        let mut s = String::new();
        c.read_to_string(&mut s).unwrap();
        s
    }
    #[test]
    fn token_and_empty_reply() {
        let (tx, rx) = std::sync::mpsc::channel();
        let port = start(0, "secret".into(), tx, |e, v| (e, v)).unwrap();
        assert!(post(port, "nope").starts_with("HTTP/1.1 403"));
        assert!(rx.try_recv().is_err());
        let r = post(port, "secret");
        assert!(r.starts_with("HTTP/1.1 200") && r.ends_with("\r\n\r\n"), "{r}");
        assert_eq!(rx.recv().unwrap().0, "Stop");
    }
}
