use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

// A concurrent spawn can briefly inherit the port reservation before exec.
// Keep other child launches out until this service is actually listening.
static STARTUP: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct Service {
    child: Child,
    port: u16,
}
impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Service {
    fn start() -> Self {
        let launch = STARTUP
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let port = TcpListener::bind(("127.0.0.1", 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let child = Command::new(env!("CARGO_BIN_EXE_demo02"))
            .arg("serve")
            .env_clear()
            .env("PORT", port.to_string())
            .env("DEMO_RELEASE_VERSION", "v2.1.7")
            .env("DEMO_GIT_SHA", COMMIT)
            .stdin(Stdio::null())
            .spawn()
            .unwrap();
        let mut server = Self { child, port };
        let deadline = Instant::now() + Duration::from_secs(10);
        while TcpStream::connect(("127.0.0.1", port)).is_err() {
            assert!(
                Instant::now() < deadline && server.child.try_wait().unwrap().is_none(),
                "server did not start"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        drop(launch);
        server
    }

    fn request(&self, method: &str, path: &str, body: &[u8], expected: u16) -> String {
        let mut tcp = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        tcp.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        tcp.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
        write!(tcp,"{method} {path} HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n",body.len()).unwrap();
        tcp.write_all(body).unwrap();
        let mut response = String::new();
        tcp.take(2 * 1024 * 1024)
            .read_to_string(&mut response)
            .unwrap();
        let (headers, result) = response.split_once("\r\n\r\n").unwrap();
        assert_eq!(
            headers
                .split_whitespace()
                .nth(1)
                .unwrap()
                .parse::<u16>()
                .unwrap(),
            expected,
            "{method} {path}"
        );
        result.to_owned()
    }
}

use serde_json::{Value, json};

fn parse(text: String) -> Value {
    serde_json::from_str(&text).unwrap()
}

// @spec: delivery/crud
#[test]
fn task_lifecycle() {
    let server = Service::start();
    let new = parse(server.request(
        "POST",
        "/tasks",
        r#"{"title":"  核验发布  "}"#.as_bytes(),
        201,
    ));
    assert_eq!(new["title"], "核验发布");
    assert_eq!(new["completed"], false);
    assert_eq!(new["id"], 1);
    assert_eq!(parse(server.request("GET", "/tasks/1", b"", 200)), new);
    let done = parse(server.request("POST", "/tasks/1/complete", b"", 200));
    assert_eq!(done["completed"], true);
    assert_eq!(
        parse(server.request("POST", "/tasks/1/complete", b"", 200)),
        done
    );
    assert!(server.request("DELETE", "/tasks/1", b"", 204).is_empty());
    assert_eq!(
        parse(server.request("GET", "/tasks/1", b"", 404))["error"],
        "not_found"
    );
    assert_eq!(
        parse(server.request("POST", "/tasks", br#"{"title":"another"}"#, 201))["id"],
        2
    );
    drop(server);
    assert_eq!(
        parse(Service::start().request("GET", "/tasks", b"", 200)),
        json!([])
    );
}

// @spec: delivery/limits
#[test]
fn rejects_invalid_titles() {
    let server = Service::start();
    for (body, error) in [
        ("!".to_owned(), "invalid_json"),
        (json!({"title":" \t"}).to_string(), "title_empty"),
        (
            json!({"title":"项".repeat(201)}).to_string(),
            "title_too_long",
        ),
    ] {
        assert_eq!(
            parse(server.request("POST", "/tasks", body.as_bytes(), 400))["error"],
            error
        );
    }
    let title = "项".repeat(200);
    let saved = parse(server.request(
        "POST",
        "/tasks",
        json!({"title":title}).to_string().as_bytes(),
        201,
    ));
    assert_eq!(saved["title"], title);
    assert_eq!(saved["id"], 1);
}
