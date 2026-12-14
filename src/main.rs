mod runtime;

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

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
}

fn now_rfc3339() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let dt = chrono::DateTime::<chrono::Utc>::from_timestamp(secs, 0)
        .unwrap_or(chrono::DateTime::<chrono::Utc>::UNIX_EPOCH);
    dt.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

fn parse_id(path: &str, prefix: &str, suffix: &str) -> Option<u64> {
    let rest = path.strip_prefix(prefix)?;
    let id_part = rest.strip_suffix(suffix)?;
    if id_part.is_empty()
        || !id_part.bytes().all(|b| b.is_ascii_digit())
        || id_part.len() > 1 && id_part.starts_with('0')
    {
        return None;
    }
    let id: u64 = id_part.parse().ok()?;
    if id == 0 {
        return None;
    }
    Some(id)
}

fn handle(store: &mut Store, method: &str, path: &str, body: &[u8]) -> runtime::Reply {
    match (method, path) {
        ("POST", "/tasks") => {
            let parsed: Result<Value, _> = serde_json::from_slice(body);
            let title = match parsed {
                Ok(Value::Object(map)) => match map.get("title") {
                    Some(Value::String(s)) => s.trim().to_string(),
                    _ => return (400, json!({"error":"invalid_json"})),
                },
                _ => return (400, json!({"error":"invalid_json"})),
            };
            if title.is_empty() {
                return (400, json!({"error":"title_empty"}));
            }
            if title.chars().count() > 200 {
                return (400, json!({"error":"title_too_long"}));
            }
            let id = store.next_id;
            store.next_id = store.next_id.saturating_add(1);
            let task = Task {
                id,
                title,
                completed: false,
                created_at: now_rfc3339(),
            };
            let out = task.to_json();
            store.tasks.insert(id, task);
            (201, out)
        }
        ("GET", "/tasks") => {
            let list: Vec<Value> = store.tasks.values().map(Task::to_json).collect();
            (200, Value::Array(list))
        }
        ("DELETE", p) if p.starts_with("/tasks/") => match parse_id(p, "/tasks/", "") {
            Some(id) => {
                if store.tasks.remove(&id).is_some() {
                    (204, Value::Null)
                } else {
                    runtime::missing()
                }
            }
            None => runtime::missing(),
        },
        ("POST", p) if p.starts_with("/tasks/") && p.ends_with("/complete") => {
            match parse_id(p, "/tasks/", "/complete") {
                Some(id) => match store.tasks.get_mut(&id) {
                    Some(task) => {
                        task.completed = true;
                        (200, task.to_json())
                    }
                    None => runtime::missing(),
                },
                None => runtime::missing(),
            }
        }
        ("GET", p) if p.starts_with("/tasks/") => match parse_id(p, "/tasks/", "") {
            Some(id) => match store.tasks.get(&id) {
                Some(task) => (200, task.to_json()),
                None => runtime::missing(),
            },
            None => runtime::missing(),
        },
        _ => runtime::missing(),
    }
}

fn main() -> ExitCode {
    let mut store = Store::new();
    runtime::serve(65536, move |method, path, body| {
        handle(&mut store, method, path, body)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create(store: &mut Store, title: &str) -> (u16, Value) {
        let body = serde_json::to_vec(&json!({"title": title})).unwrap();
        handle(store, "POST", "/tasks", &body)
    }

    #[test]
    fn create_get_complete_delete_flow() {
        let mut s = Store::new();
        let (status, task) = create(&mut s, "  买牛奶  ");
        assert_eq!(status, 201);
        assert_eq!(task["id"], 1);
        assert_eq!(task["title"], "买牛奶");
        assert_eq!(task["completed"], false);
        let created = task["created_at"].as_str().unwrap().to_string();
        assert!(created.ends_with('Z'));
        assert!(created.contains('T'));

        let (status, got) = handle(&mut s, "GET", "/tasks/1", &[]);
        assert_eq!(status, 200);
        assert_eq!(got["title"], "买牛奶");

        let (status, done) = handle(&mut s, "POST", "/tasks/1/complete", &[]);
        assert_eq!(status, 200);
        assert_eq!(done["completed"], true);

        // 完成幂等
        let (status2, done2) = handle(&mut s, "POST", "/tasks/1/complete", &[]);
        assert_eq!(status2, 200);
        assert_eq!(done2, done);

        let (status, _) = handle(&mut s, "DELETE", "/tasks/1", &[]);
        assert_eq!(status, 204);
        let (status, err) = handle(&mut s, "GET", "/tasks/1", &[]);
        assert_eq!(status, 404);
        assert_eq!(err, json!({"error":"not_found"}));
    }

    #[test]
    fn list_sorted_by_id_and_ids_not_reused() {
        let mut s = Store::new();
        create(&mut s, "a");
        create(&mut s, "b");
        create(&mut s, "c");
        let (status, list) = handle(&mut s, "GET", "/tasks", &[]);
        assert_eq!(status, 200);
        let arr = list.as_array().unwrap();
        assert_eq!(arr.len(), 3);
        assert_eq!(arr[0]["id"], 1);
        assert_eq!(arr[1]["id"], 2);
        assert_eq!(arr[2]["id"], 3);

        handle(&mut s, "DELETE", "/tasks/2", &[]);
        let (status, task) = create(&mut s, "d");
        assert_eq!(status, 201);
        assert_eq!(task["id"], 4);

        let (_, list) = handle(&mut s, "GET", "/tasks", &[]);
        let ids: Vec<u64> = list
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["id"].as_u64().unwrap())
            .collect();
        assert_eq!(ids, vec![1, 3, 4]);
    }

    #[test]
    fn invalid_json_cases() {
        let mut s = Store::new();
        // 畸形 JSON
        let (status, err) = handle(&mut s, "POST", "/tasks", b"{not json");
        assert_eq!(status, 400);
        assert_eq!(err, json!({"error":"invalid_json"}));
        // 非对象
        let (status, err) = handle(&mut s, "POST", "/tasks", b"[1,2]");
        assert_eq!(status, 400);
        assert_eq!(err, json!({"error":"invalid_json"}));
        // 缺少 title
        let (status, err) = handle(&mut s, "POST", "/tasks", b"{}");
        assert_eq!(status, 400);
        assert_eq!(err, json!({"error":"invalid_json"}));
        // title 不是字符串
        let (status, err) = handle(&mut s, "POST", "/tasks", b"{\"title\":42}");
        assert_eq!(status, 400);
        assert_eq!(err, json!({"error":"invalid_json"}));
    }

    #[test]
    fn title_validation() {
        let mut s = Store::new();
        let (status, err) = create(&mut s, "   \t\n ");
        assert_eq!(status, 400);
        assert_eq!(err, json!({"error":"title_empty"}));

        let ok200: String = "汉".repeat(200);
        let (status, task) = create(&mut s, &ok200);
        assert_eq!(status, 201);
        assert_eq!(task["title"].as_str().unwrap().chars().count(), 200);

        let long201: String = "汉".repeat(201);
        let (status, err) = create(&mut s, &long201);
        assert_eq!(status, 400);
        assert_eq!(err, json!({"error":"title_too_long"}));
    }

    #[test]
    fn non_integer_and_zero_ids_not_found() {
        let mut s = Store::new();
        create(&mut s, "x");
        for bad in [
            "/tasks/abc",
            "/tasks/-1",
            "/tasks/+1",
            "/tasks/0",
            "/tasks/01",
            "/tasks/1.0",
            "/tasks/99999999999999999999999999",
            "/tasks/",
        ] {
            let (status, err) = handle(&mut s, "GET", bad, &[]);
            assert_eq!(status, 404, "path {bad}");
            assert_eq!(err, json!({"error":"not_found"}));
        }
        let (status, _) = handle(&mut s, "POST", "/tasks/abc/complete", &[]);
        assert_eq!(status, 404);
        let (status, _) = handle(&mut s, "DELETE", "/tasks/+2", &[]);
        assert_eq!(status, 404);
    }

    #[test]
    fn not_found_cases() {
        let mut s = Store::new();
        let (status, _) = handle(&mut s, "GET", "/tasks/5", &[]);
        assert_eq!(status, 404);
        let (status, _) = handle(&mut s, "POST", "/tasks/5/complete", &[]);
        assert_eq!(status, 404);
        let (status, _) = handle(&mut s, "DELETE", "/tasks/5", &[]);
        assert_eq!(status, 404);
        let (status, _) = handle(&mut s, "GET", "/unknown", &[]);
        assert_eq!(status, 404);
    }

    #[test]
    fn created_at_format_is_rfc3339_z() {
        let mut s = Store::new();
        let (_, task) = create(&mut s, "time");
        let ts = task["created_at"].as_str().unwrap();
        assert_eq!(ts.len(), 20);
        assert!(ts.ends_with('Z'));
        assert_eq!(&ts[4..5], "-");
        assert_eq!(&ts[10..11], "T");
        let parsed = chrono::DateTime::parse_from_rfc3339(ts);
        assert!(parsed.is_ok());
    }
}
