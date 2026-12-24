use super::{Reply, Store};
use serde_json::json;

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
