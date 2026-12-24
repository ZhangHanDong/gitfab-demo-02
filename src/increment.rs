use super::{Reply, Store, handle};
use serde_json::{Value, json};
use std::{env, io::Read, process::ExitCode};
use tiny_http::{Header, Response, Server};

const JSON_TYPE: &str = "application/json; charset=utf-8";

type HttpReply = (u16, &'static str, Vec<u8>);

fn json_reply((status, value): Reply) -> HttpReply {
    let bytes = if status == 204 {
        Vec::new()
    } else {
        value.to_string().into_bytes()
    };
    (status, JSON_TYPE, bytes)
}

fn dispatch(
    store: &mut Store,
    version: &Value,
    method: &str,
    url: &str,
    body: &[u8],
) -> HttpReply {
    let path = url.split('?').next().unwrap_or_default();
    let asset = match (method, path) {
        ("GET", "/" | "/index.html") => {
            Some(("text/html; charset=utf-8", include_str!("index.html")))
        }
        ("GET", "/app.js") => {
            Some(("text/javascript; charset=utf-8", include_str!("app.js")))
        }
        ("GET", "/app.css") => {
            Some(("text/css; charset=utf-8", include_str!("app.css")))
        }
        _ => None,
    };
    if let Some((content_type, source)) = asset {
        return (200, content_type, source.as_bytes().to_vec());
    }
    json_reply(match (method, path) {
        ("GET", "/health") => (200, json!({"status": "ok"})),
        ("GET", "/version") => (200, version.clone()),
        _ => handle(store, method, path, body),
    })
}

fn read_body(reader: impl Read, length: Option<usize>, limit: usize) -> Result<Vec<u8>, Reply> {
    let too_large = || (413, json!({"error": "payload_too_large"}));
    if length.is_some_and(|n| n > limit) {
        return Err(too_large());
    }
    let mut body = Vec::new();
    reader.take(limit as u64 + 1).read_to_end(&mut body)
        .map_err(|_| (400, json!({"error": "invalid_body"})))?;
    if body.len() > limit {
        return Err(too_large());
    }
    Ok(body)
}

pub(super) fn serve(limit: usize, store: &mut Store) -> ExitCode {
    let Ok(port) = env::var("PORT")
        .unwrap_or_else(|_| "8080".into())
        .parse::<u16>()
    else {
        eprintln!("Invalid PORT");
        return ExitCode::from(2);
    };
    let Ok(server) = Server::http(("0.0.0.0", port)) else {
        eprintln!("Could not bind listener");
        return ExitCode::from(2);
    };
    let version = json!({
        "version": env::var("DEMO_RELEASE_VERSION").unwrap_or_else(|_| "dev".into()),
        "git_sha": env::var("DEMO_GIT_SHA").unwrap_or_else(|_| "unknown".into())
    });
    for mut req in server.incoming_requests() {
        let length = req.body_length();
        let (status, content_type, bytes) = match read_body(req.as_reader(), length, limit) {
            Ok(body) => dispatch(store, &version, req.method().as_str(), req.url(), &body),
            Err(error) => json_reply(error),
        };
        let header = Header::from_bytes("Content-Type", content_type).unwrap();
        let _ = req.respond(
            Response::from_data(bytes)
                .with_status_code(status)
                .with_header(header),
        );
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod http_tests {
    use super::*;

    #[test]
    fn same_origin_assets_are_explicit_get_routes() {
        let mut store = Store::new();
        let version = json!({"version": "test", "git_sha": "abc"});
        for (path, mime, source) in [
            ("/", "text/html; charset=utf-8", include_str!("index.html")),
            ("/index.html", "text/html; charset=utf-8", include_str!("index.html")),
            ("/app.js?test=1", "text/javascript; charset=utf-8", include_str!("app.js")),
            ("/app.css", "text/css; charset=utf-8", include_str!("app.css")),
        ] {
            assert_eq!(
                dispatch(&mut store, &version, "GET", path, b""),
                (200, mime, source.as_bytes().to_vec())
            );
        }
        for (method, path) in [
            ("POST", "/"), ("DELETE", "/app.js"), ("POST", "/app.css"),
            ("GET", "/src/main.rs"), ("GET", "/../index.html"),
            ("GET", "/app.js/extra"), ("GET", "/%2e%2e/app.css"),
        ] {
            assert_eq!(
                dispatch(&mut store, &version, method, path, b""),
                json_reply((404, json!({"error": "not_found"})))
            );
        }
        assert_eq!(
            dispatch(&mut store, &version, "GET", "/health", b""),
            json_reply((200, json!({"status": "ok"})))
        );
        assert_eq!(
            dispatch(&mut store, &version, "GET", "/version", b""),
            json_reply((200, version.clone()))
        );
        assert_eq!(store.next_id, 1);
    }

    #[test]
    fn body_limit_applies_with_and_without_declared_length() {
        let limit = crate::BODY_LIMIT;
        let bytes = vec![b'x'; limit + 1];
        assert_eq!(read_body(&bytes[..limit], Some(limit), limit).unwrap().len(), limit);
        for length in [None, Some(limit + 1)] {
            assert_eq!(
                read_body(bytes.as_slice(), length, limit),
                Err((413, json!({"error": "payload_too_large"})))
            );
        }
    }

    #[test]
    fn page_and_views_share_the_original_store() {
        let mut store = Store::new();
        let version = Value::Null;
        let mut tasks = Vec::new();
        for title in ["整理文档", "核对清单"] {
            let body = json!({"title": title}).to_string();
            let (status, mime, bytes) = dispatch(&mut store, &version, "POST", "/tasks", body.as_bytes());
            assert_eq!((status, mime), (201, JSON_TYPE));
            tasks.push(serde_json::from_slice::<Value>(&bytes).unwrap());
        }
        tasks[0]["completed"] = json!(true);
        for _ in 0..2 {
            assert_eq!(
                dispatch(&mut store, &version, "POST", "/tasks/1/complete", b""),
                json_reply((200, tasks[0].clone()))
            );
        }
        assert_eq!(dispatch(&mut store, &version, "GET", "/", b"").0, 200);
        for (key, items) in [
            ("all", json!(tasks)),
            ("open", json!([tasks[1]])),
            ("done", json!([tasks[0]])),
        ] {
            let path = format!("/tasks/view/{key}");
            assert_eq!(
                dispatch(&mut store, &version, "GET", &path, b""),
                json_reply((200, json!({
                    "items": items, "counts": {"all": 2, "open": 1, "done": 1}
                })))
            );
            assert_eq!(
                dispatch(&mut store, &version, "GET", "/tasks", b""),
                json_reply((200, json!(tasks)))
            );
        }
        assert_eq!(store.next_id, 3);
        assert_eq!(
            dispatch(&mut store, &version, "DELETE", "/tasks/1", b""),
            (204, JSON_TYPE, Vec::new())
        );
        assert_eq!(
            dispatch(&mut store, &version, "GET", "/tasks/1", b""),
            json_reply((404, json!({"error": "not_found"})))
        );
    }
}

pub(super) fn view(store: &Store, filter: &str) -> Reply {
    let completed = match filter {
        "all" => None,
        "open" => Some(false),
        "done" => Some(true),
        _ => return (400, json!({"error": "invalid_filter"})),
    };
    let all = store.tasks.len();
    let mut done = 0usize;
    let mut items = Vec::new();
    for task in store.tasks.values() {
        if task.completed {
            done += 1;
        }
        if completed.is_none_or(|value| value == task.completed) {
            items.push(task.to_json());
        }
    }
    (
        200,
        json!({
            "items": items,
            "counts": {"all": all, "open": all - done, "done": done}
        }),
    )
}

#[cfg(test)]
mod page_tests {
    use crate::{Store, handle};
    use serde_json::json;

    const HTML: &str = include_str!("index.html");
    const JS: &str = include_str!("app.js");
    const CSS: &str = include_str!("app.css");

    #[test]
    fn draft_is_outside_the_replaceable_list_and_filter_controls() {
        let (form, rest) = HTML.split_once("</form>").unwrap();
        assert_eq!(HTML.matches("id=\"draft\"").count(), 1);
        assert!(form.contains("<input id=\"draft\""));
        assert!(!form.contains("data-filter="));
        assert!(rest.contains("<ul id=\"tasks\""));
        assert!(HTML.contains("src=\"./app.js\""));
        assert!(HTML.contains("href=\"./app.css\""));
        assert!(!CSS.trim().is_empty());
        for key in ["all", "open", "done"] {
            let selector = format!("type=\"button\" data-filter=\"{key}\"");
            assert_eq!(rest.matches(selector.as_str()).count(), 1);
            assert!(rest.contains(&format!("id=\"count-{key}\"")));
        }
        let (_, handlers) = JS.split_once("function render(view) {").unwrap();
        let (filter_path, _) = handlers.split_once("form.addEventListener('submit'").unwrap();
        assert!(filter_path.contains("list.replaceChildren(rows)"));
        assert!(filter_path.contains("/tasks/view/${filter}"));
        assert!(!filter_path.contains("draft.value"));
        assert!(!filter_path.contains("form.reset("));
        assert!(!filter_path.contains("innerHTML"));
    }

    #[test]
    fn browser_regression_uses_real_filter_controls_and_read_only_views() {
        assert!(JS.contains("#test-chinese-draft"));
        assert!(JS.contains("button.click()"));
        assert!(JS.contains("current !== draft || current.value !== sample"));
        let mut store = Store::new();
        let body = json!({"title": "已保存的中文任务"}).to_string();
        let (status, saved) = handle(&mut store, "POST", "/tasks", body.as_bytes());
        assert_eq!(status, 201);
        for filter in ["all", "open", "done", "all"] {
            let path = format!("/tasks/view/{filter}");
            let (status, view) = handle(&mut store, "GET", &path, b"");
            assert_eq!(status, 200);
            assert_eq!(view["counts"], json!({"all": 1, "open": 1, "done": 0}));
            let expected = if filter == "done" { json!([]) } else { json!([saved]) };
            assert_eq!(view["items"], expected);
            assert_eq!(handle(&mut store, "GET", "/tasks", b""), (200, json!([saved])));
            assert_eq!(store.next_id, 2);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{Store, handle};
    use serde_json::{Value, json};

    fn create(store: &mut Store, title: &str) -> Value {
        let body = json!({"title": title}).to_string();
        let (status, task) = handle(store, "POST", "/tasks", body.as_bytes());
        assert_eq!(status, 201);
        task
    }

    fn assert_empty_views(store: &mut Store) {
        for filter in ["all", "open", "done"] {
            let path = format!("/tasks/view/{filter}");
            assert_eq!(
                handle(store, "GET", &path, b""),
                (200, json!({"items": [], "counts": {"all": 0, "open": 0, "done": 0}}))
            );
        }
    }

    mod behavior {
        use super::*;

        #[test]
        fn count_before_filter() {
            let mut store = Store::new();
            let mut first = create(&mut store, "整理文档");
            let second = create(&mut store, "核对清单");
            first["completed"] = json!(true);
            for _ in 0..2 {
                assert_eq!(
                    handle(&mut store, "POST", "/tasks/1/complete", b""),
                    (200, first.clone())
                );
            }
            let original = json!([first, second]);
            assert_eq!(
                handle(&mut store, "GET", "/tasks", b""),
                (200, original.clone())
            );
            for (filter, items) in [
                ("all", original.clone()),
                ("open", json!([second])),
                ("done", json!([first])),
            ] {
                let path = format!("/tasks/view/{filter}");
                assert_eq!(
                    handle(&mut store, "GET", &path, b""),
                    (200, json!({
                        "items": items,
                        "counts": {"all": 2, "open": 1, "done": 1}
                    }))
                );
                assert_eq!(
                    handle(&mut store, "GET", "/tasks", b""),
                    (200, original.clone())
                );
            }
        }
    }

    mod limits {
        use super::*;

        #[test]
        fn never_change_on_filter() {
            let mut store = Store::new();
            assert_empty_views(&mut store);
            let title = "界".repeat(200);
            let task = create(&mut store, &title);
            assert_eq!(task["title"], json!(title));
            let original = json!([task]);
            for filter in ["unknown", "OPEN", "", "done/extra"] {
                let path = format!("/tasks/view/{filter}");
                assert_eq!(
                    handle(&mut store, "GET", &path, b""),
                    (400, json!({"error": "invalid_filter"}))
                );
                assert_eq!(
                    handle(&mut store, "GET", "/tasks", b""),
                    (200, original.clone())
                );
            }
            assert_eq!(
                handle(&mut store, "GET", "/tasks/view/open", b""),
                (200, json!({
                    "items": original,
                    "counts": {"all": 1, "open": 1, "done": 0}
                }))
            );
            assert_eq!(
                handle(&mut store, "GET", "/tasks/view/done", b""),
                (200, json!({
                    "items": [],
                    "counts": {"all": 1, "open": 1, "done": 0}
                }))
            );
            let oversized = json!({"title": "界".repeat(201)}).to_string();
            assert_eq!(
                handle(&mut store, "POST", "/tasks", oversized.as_bytes()),
                (400, json!({"error": "title_too_long"}))
            );
            assert_eq!(
                handle(&mut store, "DELETE", "/tasks/1", b""),
                (204, Value::Null)
            );
            assert_empty_views(&mut store);
            assert_eq!(handle(&mut store, "GET", "/tasks", b""), (200, json!([])));
            assert_eq!(
                handle(&mut store, "GET", "/tasks/1", b""),
                (404, json!({"error": "not_found"}))
            );
            assert_eq!(create(&mut store, "下一项")["id"], json!(2));
        }
    }
}
