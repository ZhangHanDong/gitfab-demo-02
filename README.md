# DEMO-02 · 任务清单

[需求原文](PRD.md) · [兼容性验收](milestones/delivery.md) · [下一版需求提案](specs/next.md)

## 本地运行

使用 Rust 1.100.0 与版本库中的 Cargo.lock。以下命令在仓库根目录运行。

```sh
PORT=8080 cargo run --locked
```

POST /tasks · GET /tasks · POST /tasks/{id}/complete · DELETE /tasks/{id}

## 规格和测试

确保 PATH 中的 `agent-spec --version` 为 `agent-spec 2.0.0`。可从 [agent-spec 固定提交](https://github.com/ZhangHanDong/agent-spec/tree/e67adf8ac8d02f48ddb4f0672847175dffb5dbe8) 执行 `cargo build --locked --bin agent-spec` 并将其 target/debug 加入 PATH。用干净的工作树复验。

```sh
cargo fetch --locked
CARGO_NET_OFFLINE=true bash ci/verify.sh
```

[项目流水线](.github/workflows/delivery.yml) 校验版本库中的 Rust 测试与每份里程碑，并在 `target/delivery-receipts/` 输出对应提交的报告。基线报告只覆盖已列出的行为。增量需求须由项目确认人在工坊确认，随后独立实现、审查、合入和发布。历史发布记录与原始 PRD 保持不变。
