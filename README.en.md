# Weapp Container

Create a branded mini-program, preview it locally, and embed one portable pack in Android and iOS hosts. Existing projects can start with compatibility inspection. [Vendor quickstart](docs/vendor-onboarding.en.md)

[简体中文](README.md) · **English**

An independent open-source portable runtime for loading mini-program-shaped pages, components, scripts, and styles in a controlled process. It also accepts unpacked, unencrypted mini-game output through a schema-v4 manifest, with a Canvas 2D subset and host-delivered platform-neutral game events. The repository contains a manifest packer, Rust runtime, QuickJS/V8 engines, a simulator, and Node test bindings.

This community-developed project is not affiliated with, officially authorized or endorsed by, or commercially partnered with Tencent/WeChat, Ant Group/Alipay, or their platforms and services. Platform names, marks, and API identifiers describe compatibility targets or upstream sample sources. All rights in those marks remain with their respective owners. Third-party open-source code is distributed under the licenses included with each component.

## Download and use

Use the desktop DevTools from the [download page](https://container.weapp.dev/downloads/). Choose the installer for your operating system and processor, then open an existing mini-program project. You can also try fixed samples in the [online demo](https://container.weapp.dev/) without downloading project source.

For application integration, start with the public SDK package or release archive for your platform. See the [SDK release status](docs/public-sdk-release.en.md).

For Rust and C ABI embedding, see the Cargo packages and installation instructions in the [Rust crate release guide](docs/rust-crate-release.en.md).

### Node test integration

Install the Node bindings directly from npm. Supported Node versions are `22.23.4+` and `24.22.1+`. npm selects the matching QuickJS runtime for the current platform without Rust.

```sh
npm install -D @weapp-container/vite
```

For tests, run `npm install -D @weapp-container/test vitest`. Import `weappContainer` from `@weapp-container/test/config` in your config and `test` and `expect` from `@weapp-container/test` in your tests. See the [counter example](packages/test/README.en.md).

`@weapp-container/vite` installs the QuickJS runtime and `weapp-vite@7.16.0`. This release supports the `weapp-vite` range `7.16.0`. When the project's version is outside that range, the plugin asks you to upgrade `@weapp-container/vite`. `vite` is a peer dependency, and npm 7+ and pnpm install it alongside this package. Configure `weappContainer()` in `vite.config.ts` or `vitest.config.ts`. Install `vitest` when writing tests, and import `test` and `expect` from `@weapp-container/vite/vitest`. `@weapp-container/vitest` re-exports that same entry. Projects that already have a portable pack and only drive the runtime can install `@weapp-container/node` on its own. See [`packages/node/README.en.md`](packages/node/README.en.md), [`packages/vite/README.en.md`](packages/vite/README.en.md), and [`packages/vitest/README.en.md`](packages/vitest/README.en.md) for the API and lifecycle contract.

## Repository development checks

These commands are for maintainers and contributors, not required to install or preview the application.

```sh
pnpm install
pnpm container:manifest:test
pnpm conformance:verify
pnpm api:inventory:verify
```

The Node bindings consume source directories or prebuilt portable packs. Callers choose and manage any compiler, host service, or external network integration themselves.

Application developers can start with the [mini-program development loop](docs/mini-program-closed-loop.en.md), which connects inspection, compilation, preview, scenario testing, and auditable release in one path.

## Native SDK Examples and Release Status

Reference consumers for Android, iOS, React Native, Flutter, and Desktop live in the `sdk/` submodules. They cover pack loading, sessions, views, messages, navigation, storage, and lifecycle ownership. Public registries still provide the native SDKs as the `0.1.0-preview.7.1` prerelease. DevTools and the core runtime also have no stable release. `@weapp-container` additionally publishes non-prerelease toolchain packages; those are toolchain releases, and a stable product release is still unpublished. See the [SDK release status](docs/public-sdk-release.en.md) and each SDK README for normal installation methods, limitations, and runnable examples. The [source build guide](docs/sdk-source-build.en.md) is for SDK maintainers rebuilding release artifacts.

- [Android example app](sdk/android/consumer/README.en.md)
- [iOS UIKit example app](sdk/ios/examples/consumer/README.en.md)
- [React Native example app](sdk/react-native/example/README.en.md)
- [Flutter example app](sdk/flutter/example/README.en.md)
- [Desktop consumer example](sdk/desktop/consumer/README.en.md)
- [Contract C ABI host example](sdk/contract/examples/consumer/README.en.md)

## DevTools preview

The desktop DevTools packages include pinned Node.js, weapp-vite, the manifest packer and the simulator. After installation, choose a project directory. The launcher checks `project.config.json`, either the mini-program source `app.json` and declared pages or the mini-game `game.json` and `game.js`, the compiler compatibility matrix and project dependencies before starting the Web Player, Desktop Player, or both. A mini-game session watches its sources and repacks after an edit. The launcher remembers recent projects, the initial page, page query, and the viewport. It can install missing dependencies or restart the current player, embeds the running preview, and shows route, diagnostics, mini-program console output, the page stack, page data, and local storage while a preview is running. While a player is running, the launcher can write or delete current page data, and write, remove, or clear local storage. Startup and in-session page opens can include a query string, and the page stack shows those query values. While a player is running, the launcher can open, push, or redirect a declared page, switch to a tabBar page, or go back. Push and redirect cannot open a tabBar page. Desktop Player also publishes the loopback control surface, so the default desktop session can show diagnostics and change pages from the launcher. The Web Player and Desktop Player paint the navigation bar and tabBar from the runtime page chrome. A tabBar click switches to that page, and the back button returns to the previous page. Development sessions send real HTTP for `wx.request`, `wx.uploadFile`, and `wx.downloadFile`, and `wx.connectSocket` opens a real WebSocket whose server messages reach the page `onMessage` callback. `wx.chooseImage` and `wx.chooseMedia` wait for a local file selection, write the chosen bytes to a temporary file, and then call the page back. Cancel reaches the page fail callback. `wx.scanCode` waits for the launcher or player to submit a scan result, and cancel reaches the fail callback. Development `wx.getLocation` returns the simulated location set in the launcher or player. The default latitude and longitude are both 0. `wx.chooseLocation` waits for the launcher or player to submit a place, and cancel reaches the fail callback. `wx.openLocation` succeeds immediately and shows the opened place in the launcher or player. After `wx.startLocationUpdate`, `wx.onLocationChange` receives the current simulated location. Setting the simulated location again notifies the page once more, and `wx.stopLocationUpdate` stops further notifications. The launcher and player show the current clipboard and can write clipboard text, and a later `wx.getClipboardData` reads that text. The launcher and player show the current network type and can set it to `wifi`, `5g`, `4g`, `3g`, `2g`, `unknown`, or `none`. `wx.getNetworkType` and `wx.onNetworkStatusChange` see that change. The launcher and player show brightness, battery, keep-screen-on, and the latest vibration, and they can change brightness and battery. A later `wx.getScreenBrightness` or `wx.getBatteryInfo` reads the new values. A development session starts with location and camera granted. The launcher and player can inspect and deny location, camera, clipboard, device, and profile permissions, and a denied `wx` call then fails. Console output from a successful scan or image pick stays in the development session. The launcher lists the method, URL, status, and duration. Opening a record shows the request headers, request body, response headers, and response. Authorization and Cookie values are shown as `***`. An upload reads the file from the current session, and a download writes the response to a temporary file before the page callback. A failed request or connection stays in that list, and the page keeps running. The current production samples are `examples/apps/community/miniprogram-demo-text`, `ant-design-button`, `taro-blended`, and `examples/apps/shop-demo`.

Each package includes `weapp-devtools.json` with source, compiler, Node, compatibility and file-hash metadata. Stable releases use a signed update manifest, Developer ID signing and notarization for macOS, and Authenticode signing for Windows MSI. The release workflow fails before publishing when stable signing inputs are missing. Preview releases do not participate in stable updates. Release signing, platform installation and official-tool evidence remain platform-specific and are not replaced by local headless checks.

Maintainers can exercise the launcher, project preflight, Web Player rendering and interaction, in-place WXSS reload, JS restart, failed-build retention and recovery with the repository's minimal project:

```sh
pnpm devtools:loop:smoke
```

The report defaults to `~/.codex/private-validation/weapp-container/devtools-loop/report.json`. Pass `--project <dir>` to preflight, launch and inspect the first screen of another supported project. The full hot-reload regression uses the repository's minimal project. This check uses the locally built simulator and headless Chromium. It covers the local Web development loop. The official WeChat DevTools baseline and real devices remain separate gates.

### Launch unsigned prereleases

The current GitHub prerelease macOS and Windows installers are not platform-signed, so the first launch may show an operating-system warning. Download only from the matching GitHub Release and compare the file with the `SHA256SUMS` entry published there before removing the download marker.

On macOS, choose the `.dmg` that matches the processor architecture. Choose `macos-arm64` for Apple Silicon and `macos-x86_64` for Intel Macs. Open the DMG, drag `Weapp Container DevTools.app` to Applications, then run:

```sh
shasum -a 256 "$HOME/Downloads/weapp-container-devtools-macos-arm64.dmg"
xattr -dr com.apple.quarantine "/Applications/Weapp Container DevTools.app"
open "/Applications/Weapp Container DevTools.app"
```

The website marks the matching DMG when the browser exposes a reliable architecture hint. Safari and browsers without a reliable hint show both options for manual selection. Portable `.tar.gz` and `.zip` archives remain in the GitHub Release, while the website exposes only directly installable DMG, DEB, and MSI packages.

`xattr` removes only this app's macOS quarantine metadata. It does not create a signature or notarization. Replace the path when the app is installed elsewhere. Do not disable Gatekeeper globally to run a prerelease.

For the Windows MSI, verify the hash, remove that file's Zone Identifier, and start it from PowerShell:

```powershell
Get-FileHash "$env:USERPROFILE\Downloads\weapp-container-devtools-windows-x86_64.msi" -Algorithm SHA256
Unblock-File -Path "$env:USERPROFILE\Downloads\weapp-container-devtools-windows-x86_64.msi"
Start-Process "$env:USERPROFILE\Downloads\weapp-container-devtools-windows-x86_64.msi"
```

For a ZIP package, run `Unblock-File` on the ZIP before extracting it. If SmartScreen still appears, choose **More info** > **Run anyway** only after the release source and hash have been verified. `Unblock-File` removes only the downloaded file's Zone Identifier. It does not create an Authenticode signature. Do not disable Defender or SmartScreen globally. Platform-signed stable packages, with notarization on macOS, should not require these manual steps.

## Mini-games

**[Qianfan Du: from a nautical chart to an importable mini-game](examples/apps/qianfan-du/)**. After installing dependencies, run `pnpm demo:fleet` at the repository root to build the same TypeScript game for browsers and for the container (`artifacts/qianfan-du/qianfan-du.zip`). The example uses `@wevu/pixijs` from npm and includes original atlases, a first-frame loading scene, formation changes, multi-touch and saved progress. See the [case study](examples/apps/qianfan-du/README.en.md).

**[Xing Tang Xiao: a match-3 mini-game in the container](examples/apps/xing-tang-xiao/)**. Run `pnpm demo:match3` to build a browser playable and an importable `artifacts/xing-tang-xiao/xing-tang-xiao.zip`. The game includes swipe swaps, special candies, cascades, level goals and saved progress. See the [case study](examples/apps/xing-tang-xiao/README.en.md).

Pack and run an unpacked mini-game build with the QuickJS simulator:

```sh
pnpm container:pack -- ./game-dist --game --out ./artifacts/game
cargo run -p container-simulator --features quickjs-native -- \
  run --pack ./artifacts/game --snapshot ./artifacts/game/snapshot.json
```

This path requires `game.json` and `game.js`. It does not decrypt platform packages. The portable game runtime provides a Canvas 2D subset, frame scheduling, and normalized host events through `game.event` for touch, keyboard, sensor, audio interruption and memory warnings. App visibility uses `app.lifecycle`; viewport updates resize the game Canvas and notify `wx.onWindowResize`. Event payloads follow [`schemas/game-event-v1.schema.json`](schemas/game-event-v1.schema.json). API support remains capability-negotiated. Official DevTools, GPU and device parity remain unverified.

The macOS simulator enables `native-webgl` by default. QuickJS games and WebView pages with `<canvas type="webgl">` can use native OpenGL via `getContext('webgl')` or `getContext('webgl2')`. The WebGL 2 subset covers VAOs, instancing, 32-bit indices, std140 and GLSL ES 3.00 lowering, not full specification parity. Clears, draws and buffer uploads use a binary interface. Check `gl.getParameter(gl.RENDERER)` to identify the backend. Requests for stencil, unavailable acceleration and `WEAPP_CONTAINER_WEBGL_GPU=0` use software rendering. Interactive preview paces `requestAnimationFrame` with display refresh, falling back to timers for missing display signals or virtual clocks. Set `WEAPP_CONTAINER_WEBGL_TRACE=1` and `WEAPP_CONTAINER_DISPLAY_TRACE=1` for draw and refresh diagnostics.

On macOS, use `weapp-simulator dev --project <project> --renderer webview --metal-window` or `weapp-simulator dev --pack <game-pack> --metal-window`. This separate native window hosts WebKit in the simulator process. It requires loopback and cannot be combined with `--open` or `--software`.

Mac builds of Eta with the native Metal host automatically share textures inside the preview panel without `--metal-window`. In both modes WebGL writes into an IOSurface sampled directly by Metal, avoiding per-frame CPU pixel transfers, not GPU composition or synchronization. The web page never receives native handles. Up to four sibling WebGL canvases and eight solid rectangular foregrounds per canvas can stay native when page paint order is known. Native layers clip opaque rectangles and the GPU blends translucent ones. Complex occlusion or ambiguous stacking uses bitmap presentation; explicit `readPixels` still reads pixels back. Ordinary browsers and unpaired hosts continue to use binary frames.

## Open-source mini-program examples

`examples/apps/community/` contains three curated runnable snapshots: an upstream `miniprogram-demo` text page, an Ant Design Mini button component, and a Taro blended-basic page. Each sample retains its upstream MIT license. Its directory guide and `SOURCES.json` record the repository, pinned commit, and local adaptations.

```sh
pnpm --dir vendor/weapp-vite exec wv build \
  "$PWD/examples/apps/community/miniprogram-demo-text" -p weapp \
  --outDir "$PWD/artifacts/community/miniprogram-demo-text/raw"
pnpm container:pack -- artifacts/community/miniprogram-demo-text/raw \
  --out artifacts/community/miniprogram-demo-text/pack \
  --compiler-commit "$(git -C vendor/weapp-vite rev-parse HEAD)"
cp examples/apps/community/miniprogram-demo-text/LICENSE.upstream \
  artifacts/community/miniprogram-demo-text/pack/LICENSE.upstream
pnpm simulator:dev:smoke -- \
  --project examples/apps/community/miniprogram-demo-text
```

Replace `miniprogram-demo-text` with `ant-design-button` or `taro-blended` for the other samples. See [`examples/apps/community/README.en.md`](examples/apps/community/README.en.md) for the complete sample list, commands, and source records.

To keep the simulator running in a browser:

```sh
cargo run -p container-simulator --features quickjs-native -- \
  dev --project examples/apps/community/miniprogram-demo-text --surface web
```

## License

Apache-2.0. See [NOTICE](NOTICE) and [SECURITY](SECURITY.en.md).
