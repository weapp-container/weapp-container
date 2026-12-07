# @weapp-container/agent

MCP server and CLI for mini-program development. See the [vendor quickstart](https://github.com/weapp-container/weapp-container/blob/main/docs/vendor-onboarding.en.md) for standalone installation, branded projects, and host integration.

Run `npx playwright install chromium` before running browser scenario tests.

## CLI

```sh
npx weapp-container-agent init --project <project>
npx weapp-container-agent create --project <new-project> --name <display-name>
npx weapp-container-agent inspect --project <project>
npx weapp-container-agent build --project <project> --out <pack-directory>
npx weapp-container-agent preview start --project <project> --simulator-bin /abs/path/weapp-simulator
npx weapp-container-agent preview status --project <project>
npx weapp-container-agent preview stop --project <project>
npx weapp-container-agent test run --project <project> --scenario scenario.json
npx weapp-container-agent job status --project <project> --job <job-id>
npx weapp-container-agent release prepare --project <project> --version 1.0.0
npx weapp-container-agent release commit --project <project> --version 1.0.0 --confirm
npx weapp-container-agent release publish --project <project> --version 1.0.0 --confirm --private-key /abs/path/private.key
```

`build` uses the project's `weapp-vite` installation. `preview start` uses a locally built simulator from this repository, or the executable passed with `--simulator-bin` / `WEAPP_CONTAINER_SIMULATOR_BIN` when installed as a package.

`build --platform <target>` runs one compiler target. It creates a container portable pack only for `weapp`; other targets return their compiler output directory for validation with the matching platform tools.

## Mini-games and standalone apps

```sh
npx weapp-container-agent create --kind minigame --project ./tap-game --name 'Tap Game'
npx weapp-container-agent build --project ./tap-game --out ./tap-game-pack
npx weapp-container-agent preview start --project ./tap-game --simulator-bin /abs/path/weapp-simulator
npx weapp-container-agent preview stop --project ./tap-game
npx weapp-container-agent app export --platform android --pack ./tap-game-pack --out ./tap-game-android --bundle-id dev.example.tapgame --name 'Tap Game'
npx weapp-container-agent app export --platform ios --pack ./tap-game-pack --out ./tap-game-ios --bundle-id dev.example.tapgame --name 'Tap Game' --ios-sdk /abs/path/WeappContainer
```

For an existing game engine project, use `--game-dir <directory>` with `build`, `preview start`, or `release prepare` to provide the WeChat output containing `game.json` and `game.js`. Game preview builds a pack on startup. Restart the preview to apply edits.

The Android project includes a Gradle 8.13 Wrapper and requires JDK 17 and Android SDK 36. `app build` uses the wrapper by default and accepts a Gradle executable override via `--gradle`. The iOS project opens in Xcode as `SDKConsumer.xcodeproj`. Both exporters also accept mini-program packs. Public SDK `0.1.0-preview.7.2` supports mini-program startup. To build a schema v4 mini-game, use an SDK with native game presentation support. Pass the source-built Maven repository to Android builds with `--android-repository`. Pass the source-built Swift package to iOS exports with `--ios-sdk`.

Set `WEAPP_CONTAINER_ANDROID_STORE_PASSWORD` before signing on Android. Set `WEAPP_CONTAINER_ANDROID_KEY_PASSWORD` as well if the key password differs. For iOS, configure a signing identity and matching provisioning profile in Xcode and supply a test distribution `ExportOptions.plist`.

Archiving uses `--ios-team` or the `teamID` in `ExportOptions.plist`. For manual signing, set `CODE_SIGN_STYLE`, `CODE_SIGN_IDENTITY`, and `PROVISIONING_PROFILE_SPECIFIER` in a local `.xcconfig` and pass it with `--ios-archive-xcconfig`. IPA export uses the distribution settings in `ExportOptions.plist`.

Before delivering a test IPA, the build checks the Apple signature, signed application identifier, and the provisioning profile's expiration, device distribution eligibility, and certificate authorization. For development and testing distribution, confirm that the profile includes the target iPhone before installing.

```sh
npx weapp-container-agent app build --project ./tap-game-android --out ./android-delivery \
  --android-repository /abs/path/maven --android-keystore /abs/path/keystore.p12 --android-key-alias test
npx weapp-container-agent app build --project ./tap-game-ios --out ./ios-delivery \
  --ios-team ABCDE12345 --ios-export-options /abs/path/ExportOptions.plist
```

Omit signing options to produce `app-unsigned.apk` or `app.xcarchive`. A successful signed build produces `app.apk` or `app.ipa`. The `app-build.json` receipt records the bundle ID, portable pack integrity root, signing verification and SHA-256. For an unsigned iOS archive, the SHA-256 identifies the executable inside the archive.

Run `inspect` first for an existing native WeChat mini-program. The `compatibility.findings` field scans the actual JavaScript/TypeScript, WXML, and WXSS use sites and reports a file, line, `full`/`partial`/`unsupported`/`unknown` status, evidence, and a recommendation for each finding. This is a migration preflight. Static findings are not official DevTools or device conformance results.

The shortest local loop is:

```sh
npx weapp-container-agent inspect --project ./my-miniprogram
npx weapp-container-agent build --project ./my-miniprogram
npx weapp-container-agent preview start --project ./my-miniprogram --simulator-bin /abs/path/weapp-simulator
npx weapp-container-agent test run --project ./my-miniprogram --scenario scenario.json
npx weapp-container-agent preview stop --project ./my-miniprogram
```

`preview start` owns the simulator through a loopback daemon with a random token. `preview stop` refuses to guess ownership from a stale PID. Test jobs are persisted under `.weapp-container/agent/jobs` and return a job ID before the scenario runs.

The MCP tool set exposes project inspection, file listing, bounded source reads and atomic project-relative writes. An AI client can edit source, invoke a build, start a preview, drive a browser scenario, inspect durable job events, and prepare or upload a release through one project-scoped connection.

Scenario steps support `state`, `snapshot`, `bridge`, `browser`, and `wait`. Browser steps reuse one headless Playwright page and support `goto`, `locator`, `click`, `fill`, `press`, `wait`, and `screenshot`.

```json
{
  "browser": { "viewport": { "width": 390, "height": 844 } },
  "steps": [
    { "op": "browser", "action": "fill", "selector": "#todo-input", "value": "Review checkout" },
    { "op": "browser", "action": "click", "selector": "#todo-submit" },
    { "op": "browser", "action": "locator", "selector": ".todo-item", "property": "text", "expect": { "value": "Review checkout" } },
    { "op": "browser", "action": "screenshot", "path": "todo-created.png" }
  ]
}
```

`release prepare` saves the portable pack, the WeChat project from the same build, and the simulator receipt. Use `release preview --version <version> --out ../wechat-preview` and import that verified copy in WeChat DevTools. Before preparing a release, configure the AppID for that project type, install `miniprogram-ci` in the project, and point `WEAPP_CI_PRIVATE_KEY_PATH` to the key outside the project. `release publish --confirm` verifies and uploads the committed WeChat artifact. After upload, select the build as a trial version in the WeChat developer console.

Use `app export --project <project> --version <version>` to select a verified or committed release and specify the platform, output directory, bundle ID, and app name. The `release` field in `app-export.json` and `app-build.json` records the version, the portable pack digest, and the WeChat artifact digest when available. `app build` checks that the complete pack inside the native app matches the frozen release. To export an existing portable pack directly, use `--pack <directory>`.

An export from a frozen release uses the full release version for Android's `versionName` and its three numeric components for iOS's `CFBundleShortVersionString`. The `appVersion` field in the export receipt records the generated project's app version.

## MCP

Run `pnpm container:agent mcp --project <project>` and connect an MCP client over newline-delimited JSON-RPC. The server implements `initialize`, `tools/list`, and `tools/call` for project inspection, build, preview, testing jobs, and local release lifecycle.
