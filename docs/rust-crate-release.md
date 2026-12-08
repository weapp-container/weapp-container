# 发布 Rust crate

**简体中文** · [English](rust-crate-release.en.md)

首发版本为 `0.1.0-preview.7.2`。公开入口是 Rust API 包
`weapp-container-sdk` 和 C ABI 包 `weapp-container-sdk-ffi`。发布集合还包含
IR、Core、Bridge、QuickJS、V8、Skia renderer 和 Runtime。各包共享同一版本。
平台 host 和 Simulator 随源码或各自的发行渠道交付。

## 从 crates.io 接入

对应版本发布后，在应用中添加 Rust SDK。现有 Rust 代码继续用 `container_sdk` 导入。

```sh
cargo add 'weapp-container-sdk@=0.1.0-preview.7.2' --rename container-sdk
```

SDK 默认启用 QuickJS。在 `cargo add` 命令中追加
`--no-default-features --features v8-native` 可启用 V8，构建时会下载对应的 V8 原生归档。
通过 `cargo add 'weapp-container-sdk-ffi@=0.1.0-preview.7.2'` 接入 FFI。它默认启用 QuickJS 和 Skia，随包携带
`include/weapp_container_sdk.h` 和 `include/weapp_container_sdk_gl.h`，
库名为 `weapp_container_sdk`。构建需要 Rust 和目标平台的 C/C++ 工具链。
发布检查在 Linux x86_64 构建并运行 Rust 消费者和 C ABI 探针。
[Rust SDK](../crates/container-sdk/README.md) · [C ABI](../crates/container-sdk-ffi/README.md)

## 准备发布

1. 在源码 PR 里一起更新 9 个 crate 的版本、公开 crate 间的精确依赖版本和
   `Cargo.lock`。SDK 与 FFI 的版本也用于现有的 SDK 版本契约。
2. 改动 guest TypeScript、许可证或合约头文件后，运行 `pnpm rust:assets:generate`
   并提交生成物。用 `pnpm rust:assets:check` 检查生成物是否同步。
3. 等合入 `main` 的提交通过 `Checks` 和 `Publication security`，再为该提交
   推送 `crates-v<version>` tag。`runtime-v*`、DevTools、npm 和原生 SDK
   各自沿用现有发布入口。

本地可在干净的 checkout 执行 `pnpm rust:package:check`。开发中可用
`node scripts/rust-crates.ts verify --allow-dirty` 检查当前改动。
检查会运行 Cargo dry-run，并在工作区外编译解包后的 SDK 和 FFI。

## 首次上传和后续发行

1. 在 GitHub 创建 `crates-io-bootstrap` 与 `crates-io` Environment。
   为两个环境配置维护者审批及 `crates-v*` tag 限制。限制该前缀 tag 的创建、
   更新和删除权限。创建限时的 crates.io `publish-new` token，并保存为
   `crates-io-bootstrap` 的 `CRATES_IO_BOOTSTRAP_TOKEN`。
2. 推送首发 tag。`crates-v0.1.0-preview.7.2` 的 push 只执行预检。首次上传用
   `gh workflow run rust-crates.yml --ref crates-v0.1.0-preview.7.2` 启动，
   在 GitHub 审批后开始上传。crates.io 对新包有速率限制，首次上传可能超过 40 分钟。
3. 9 个包都通过 registry 消费检查后，在 crates.io 为每个包配置 Trusted Publishing。
   GitHub owner 和 repository 均为 `weapp-container`，workflow 文件名是
   `rust-crates.yml`，Environment 为 `crates-io`。撤销首发 token，
   删除 GitHub 的对应 secret。后续版本由对应 tag push 触发 OIDC 发布。

遇到部分发布或索引延迟时，保留同一个 tag 和提交并重跑。流程会校验已存在归档的
SHA-256 后继续未发布的包。若发现归档冲突或版本已 yank，先确认 registry 状态，
再通过新版本修正。Actions 汇总会记录每个上传与消费者检查的结果。
[Trusted Publishing](https://crates.io/docs/trusted-publishing) · [发布速率限制](https://crates.io/docs/rate-limits)
