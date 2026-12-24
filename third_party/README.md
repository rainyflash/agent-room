# 仓库里自带的第三方 crate

这里放的是我们打过补丁的第三方 crate，由根目录 `Cargo.toml` 的 `[patch.crates-io]` 换掉 crates.io 上的同名版本。它们不是 workspace 的成员：不跑 fmt、clippy 和它们自己的测试。

镜像只拷要用的目录，`infra` 下编 Rust 的 Containerfile 都要 `COPY third_party ./third_party`，不然 cargo 找不到补丁指的路径（`tools/tests/test_vendored_advisories.py` 卡着）。

只在升不上去、又必须补的时候才这样做；能升级就升级，升上去以后把这里的那一份删掉。

## 现在有哪些

一个也没有。以前有两个，都是因为 Matrix SDK 0.18 只认旧版本、升级又卡在 SQLite 只能链接一份上（#101），2026-12 升到 Matrix SDK 0.21 时删掉了：

- vodozemac 0.10.0，补的是 RUSTSEC-2026-0510 和 RUSTSEC-2026-0451；
- ruma-identifiers-validation 0.12.1，补的是 RUSTSEC-2026-0588 和 RUSTSEC-2026-0589。

它们的回归测试留着：`crates/matrix-adapter/tests/malformed_signing_keys.rs`、`malformed_identifiers.rs`。

再要自带一个时：放进这个目录，在根目录 `Cargo.toml` 里写 `[patch.crates-io]` 和 workspace 的 `exclude`，在 `vendored.toml` 里记上 `[[crate]]` 和看过的公告，这里写明为什么自带、从哪来、补了什么、什么时候删。

## 安全公告

cargo-deny 只拿 crates.io 来的包对公告，这里的它不查。`tools/vendored_advisories.py` 接在 `cargo deny check` 后面（每天的依赖安全检查和发版前的完整 CI 都跑），读 cargo-deny 刚拉下来的 RustSec 公告库：这里的 crate 只要有一条没记在 [`vendored.toml`](./vendored.toml) 里的公告就失败。

出了新公告：看它影不影响自带的这一份。影响就照上游的修复补上，记成 `patched`；不影响记成 `unaffected`，写上理由。
