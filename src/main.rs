mod runtime;

use runtime::{Reply, missing};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

const BODY_LIMIT: usize = 65536;
const MAX_TITLE_CHARS: usize = 200;

#[derive(Debug, Clone)]
struct Task {
    id: u64,
    title: String,
    completed: bool,
    created_at: String,
}

impl Task {
    fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "title": self.title,
            "completed": self.completed,
            "created_at": self.created_at,
        })
    }
}

struct Store {
    tasks: BTreeMap<u64, Task>,
    next_id: u64,
}

impl Store {
    fn new() -> Self {
        Store {
            tasks: BTreeMap::new(),
            next_id: 1,
        }
    }

    fn create(&mut self, title: String) -> Task {
        let id = self.next_id;
        self.next_id += 1;
        let task = Task {
            id,
            title,
            completed: false,
            created_at: now_rfc3339(),
        };
        self.tasks.insert(id, task.clone());
        task
    }
}

fn now_rfc3339() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let dt = chrono::DateTime::<chrono::Utc>::from_timestamp(secs as i64, 0)
        .expect("timestamp within range");
    dt.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// Validate the request body for POST /tasks; returns the trimmed title on success.
fn parse_title(body: &[u8]) -> Result<String, Reply> {
    let text = match std::str::from_utf8(body) {
        Ok(t) => t,
        Err(_) => return Err((400, json!({"error": "invalid_json"}))),
    };
    let value: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(_) => return Err((400, json!({"error": "invalid_json"}))),
    };
    let obj = match value.as_object() {
        Some(o) => o,
        None => return Err((400, json!({"error": "invalid_json"}))),
    };
    let raw = match obj.get("title").and_then(Value::as_str) {
        Some(s) => s,
        None => return Err((400, json!({"error": "invalid_json"}))),
    };
    let title = raw.trim().to_string();
    if title.is_empty() {
        return Err((400, json!({"error": "title_empty"})));
    }
    if title.chars().count() > MAX_TITLE_CHARS {
        return Err((400, json!({"error": "title_too_long"})));
    }
    Ok(title)
}

/// Strictly parse a positive integer id: ASCII digits only, no sign, no overflow, >= 1.
fn parse_id(segment: &str) -> Option<u64> {
    if segment.is_empty()
        || !segment.bytes().all(|b| b.is_ascii_digit())
        || segment.len() > 1 && segment.starts_with('0')
    {
        // Allow "0" to be parsed then rejected as non-positive; reject leading zeros
        // of multi-digit ids is not required, but keeping it strict is harmless for
        // lookup since no task has such an id. Simpler: just parse digits.
    }
    if segment.is_empty() || !segment.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let id: u64 = segment.parse().ok()?;
    if id == 0 {
        return None;
    }
    Some(id)
}

fn handle(store: &mut Store, method: &str, path: &str, body: &[u8]) -> Reply {
    match (method, path) {
        ("POST", "/tasks") => match parse_title(body) {
            Ok(title) => (201, store.create(title).to_json()),
            Err(err) => err,
        },
        ("GET", "/tasks") => (
            200,
            Value::Array(store.tasks.values().map(Task::to_json).collect()),
        ),
        ("DELETE", "/tasks") => missing(),
        _ => {
            let rest = match path.strip_prefix("/tasks/") {
                Some(r) => r,
                None => return missing(),
            };
            if let Some(id_str) = rest.strip_suffix("/complete") {
                if method != "POST" {
                    return missing();
                }
                let id = match parse_id(id_str) {
                    Some(i) => i,
                    None => return missing(),
                };
                match store.tasks.get_mut(&id) {
                    Some(task) => {
                        task.completed = true;
                        (200, task.to_json())
                    }
                    None => missing(),
                }
            } else {
                if rest.contains('/') {
                    return missing();
                }
                let id = match parse_id(rest) {
                    Some(i) => i,
                    None => return missing(),
                };
                match method {
                    "GET" => match store.tasks.get(&id) {
                        Some(task) => (200, task.to_json()),
                        None => missing(),
                    },
                    "DELETE" => {
                        if store.tasks.remove(&id).is_some() {
                            (204, Value::Null)
                        } else {
                            missing()
                        }
                    }
                    _ => missing(),
                }
            }
        }
    }
}

fn main() -> ExitCode {
    let mut store = Store::new();
    runtime::serve(BODY_LIMIT, |method, path, body| {
        handle(&mut store, method, path, body)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn create(store: &mut Store, title: &str) -> Value {
        let body = json!({"title": title}).to_string();
        let (status, v) = handle(store, "POST", "/tasks", body.as_bytes());
        assert_eq!(status, 201);
        v
    }

    #[test]
    fn create_get_complete_delete_flow() {
        let mut s = Store::new();
        let t = create(&mut s, "  buy milk  ");
        assert_eq!(t["id"], 1);
        assert_eq!(t["title"], "buy milk");
        assert_eq!(t["completed"], false);
        assert!(t["created_at"].is_string());

        let (status, v) = handle(&mut s, "GET", "/tasks/1", b"");
        assert_eq!(status, 200);
        assert_eq!(v["title"], "buy milk");

        let (status, v) = handle(&mut s, "POST", "/tasks/1/complete", b"");
        assert_eq!(status, 200);
        assert_eq!(v["completed"], true);

        // complete is idempotent
        let (status, v2) = handle(&mut s, "POST", "/tasks/1/complete", b"");
        assert_eq!(status, 200);
        assert_eq!(v2["completed"], true);

        let (status, _) = handle(&mut s, "DELETE", "/tasks/1", b"");
        assert_eq!(status, 204);

        let (status, v) = handle(&mut s, "GET", "/tasks/1", b"");
        assert_eq!(status, 404);
        assert_eq!(v, json!({"error": "not_found"}));
    }

    #[test]
    fn list_sorted_by_id_and_ids_not_reused() {
        let mut s = Store::new();
        create(&mut s, "a");
        create(&mut s, "b");
        create(&mut s, "c");
        let (status, v) = handle(&mut s, "DELETE", "/tasks/2", b"");
        assert_eq!(status, 204);

        let (status, v) = handle(&mut s, "GET", "/tasks", b"");
        assert_eq!(status, 200);
        let arr = v.as_array().unwrap();
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[0]["id"], 1);
        assert_eq!(arr[1]["id"], 3);

        let t = create(&mut s, "d");
        assert_eq!(t["id"], 4);
    }

    #[test]
    fn invalid_json_variants() {
        let mut s = Store::new();
        for body in [b"not json".as_slice(), b"[]".as_slice(), b"\"str\"".as_slice(), b"{}".as_slice(), b"{\"title\":5}".as_slice(), b"{\"title\":null}".as_slice(), &[0xff, 0xfe]] {
            let (status, v) = handle(&mut s, "POST", "/tasks", body);
            assert_eq!(status, 400, "body: {:?}", body);
            assert_eq!(v, json!({"error": "invalid_json"}));
        }
    }

    #[test]
    fn title_empty_and_too_long() {
        let mut s = Store::new();
        let (status, v) = handle(&mut s, "POST", "/tasks", b"{\"title\":\"   \"}");
        assert_eq!(status, 400);
        assert_eq!(v, json!({"error": "title_empty"}));

        // unicode whitespace is trimmed
        let (status, v) = handle(&mut s, "POST", "/tasks", b"{\"title\":\"\u{00A0}\u{3000} \"}");
        assert_eq!(status, 400);
        assert_eq!(v, json!({"error": "title_empty"}));

        let long = "x".repeat(201);
        let body = json!({"title": long}).to_string();
        let (status, v) = handle(&mut s, "POST", "/tasks", body.as_bytes());
        assert_eq!(status, 400);
        assert_eq!(v, json!({"error": "title_too_long"}));
    }

    #[test]
    fn multibyte_char_count_boundaries() {
        let mut s = Store::new();
        let ok = "汉".repeat(200);
        let body = json!({"title": ok}).to_string();
        let (status, _) = handle(&mut s, "POST", "/tasks", body.as_bytes());
        assert_eq!(status, 201);

        let over = "汉".repeat(201);
        let body = json!({"title": over}).to_string();
        let (status, v) = handle(&mut s, "POST", "/tasks", body.as_bytes());
        assert_eq!(status, 400);
        assert_eq!(v, json!({"error": "title_too_long"}));
    }

    #[test]
    fn not_found_and_bad_ids() {
        let mut s = Store::new();
        create(&mut s, "a");
        for path in [
            "/tasks/2",
            "/tasks/0",
            "/tasks/-1",
            "/tasks/+1",
            "/tasks/abc",
            "/tasks/1.0",
            "/tasks/18446744073709551616", // u64 overflow
            "/nope",
            "/tasks/1/extra",
        ] {
            let (status, v) = handle(&mut s, "GET", path, b"");
            assert_eq!(status, 404, "path: {}", path);
            assert_eq!(v, json!({"error": "not_found"}));
        }
        let (status, _) = handle(&mut s, "POST", "/tasks/2/complete", b"");
        assert_eq!(status, 404);
        let (status, _) = handle(&mut s, "DELETE", "/tasks/99", b"");
        assert_eq!(status, 404);
    }

    #[test]
    fn created_at_is_rfc3339_z() {
        let mut s = Store::new();
        let t = create(&mut s, "x");
        let ts = t["created_at"].as_str().unwrap();
        assert!(ts.ends_with('Z'));
        let parsed = chrono::DateTime::parse_from_rfc3339(ts);
        assert!(parsed.is_ok(), "bad timestamp: {}", ts);
        assert_eq!(ts.len(), 20);
    }

    #[test]
    fn extra_fields_ignored() {
        let mut s = Store::new();
        let (status, v) = handle(
            &mut s,
            "POST",
            "/tasks",
            b"{\"title\":\"t\",\"completed\":true,\"id\":99}",
        );
        assert_eq!(status, 201);
        assert_eq!(v["completed"], false);
        assert_eq!(v["id"], 1);
    }
}
