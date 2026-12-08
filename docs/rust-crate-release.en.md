# Publishing Rust crates

[简体中文](rust-crate-release.md) · **English**

The initial release is `0.1.0-preview.7.2`. The entry points are
`weapp-container-sdk` for Rust and `weapp-container-sdk-ffi` for the C ABI.
IR, Core, Bridge, QuickJS, V8, the Skia renderer, and Runtime ship at the
same version. Platform hosts and the Simulator ship through their
existing source and distribution channels.

## Install from crates.io

Once the version is published, add the SDK to an application. Rust code
imports it as `container_sdk`.

```sh
cargo add 'weapp-container-sdk@=0.1.0-preview.7.2' --rename container-sdk
```

The SDK defaults to QuickJS. To select V8, append
`--no-default-features --features v8-native` to the `cargo add` command.
The V8 build downloads its native archive. Add the FFI crate with
`cargo add 'weapp-container-sdk-ffi@=0.1.0-preview.7.2'`. It defaults to
QuickJS and Skia and ships
`include/weapp_container_sdk.h` and `include/weapp_container_sdk_gl.h`.
The library name is `weapp_container_sdk`. A build needs Rust and the
target's C/C++ toolchain. The release checks build and run a Rust consumer
and a C ABI probe on Linux x86_64.
[Rust SDK](../crates/container-sdk/README.en.md) · [C ABI](../crates/container-sdk-ffi/README.en.md)

## Prepare a release

1. In the release PR, update all nine crate versions, the exact versions on
   dependencies between published crates, and `Cargo.lock`. The SDK and FFI
   versions also feed the existing SDK version contract.
2. After changing guest TypeScript, licenses, or the contract headers,
   run `pnpm rust:assets:generate` and commit the outputs.
   `pnpm rust:assets:check` verifies that the outputs match their sources.
3. Wait for `Checks` and `Publication security` to pass on the merged
   `main` commit. Push `crates-v<version>` for that commit. The
   `runtime-v*`, DevTools, npm, and native SDK releases use their existing
   entry points.

Run `pnpm rust:package:check` from a clean checkout. While developing,
use `node scripts/rust-crates.ts verify --allow-dirty` to check local
changes. The check runs a Cargo dry run and builds unpacked SDK and FFI
consumers outside the workspace.

## Publish the first version and later releases

1. Create the `crates-io-bootstrap` and `crates-io` GitHub Environments.
   Require maintainer review and restrict deployments to `crates-v*` tags
   for both environments. Restrict creation, updates, and deletion of
   matching tags. Create a short-lived crates.io `publish-new` token as the
   `CRATES_IO_BOOTSTRAP_TOKEN` secret on `crates-io-bootstrap`.
2. Push `crates-v0.1.0-preview.7.2` to run preflight. Start the upload with
   `gh workflow run rust-crates.yml --ref crates-v0.1.0-preview.7.2` and
   approve the deployment in GitHub. New-name rate limits can stretch the
   first upload beyond 40 minutes.
3. After all nine crates pass the registry consumer check, configure Trusted
   Publishing for each crate. Set the GitHub owner and repository to
   `weapp-container`, the workflow filename to `rust-crates.yml`, and the
   Environment to `crates-io`. Revoke the bootstrap token and remove the
   GitHub secret. Each subsequent version tag starts the OIDC release.

After a partial upload or index delay, rerun the same tag and commit. The
workflow verifies the SHA-256 of existing archives before continuing.
Resolve archive conflicts or yanked versions with a new version. The Actions
summary records each upload and the consumer check.
[Trusted Publishing](https://crates.io/docs/trusted-publishing) · [Publication limits](https://crates.io/docs/rate-limits)
