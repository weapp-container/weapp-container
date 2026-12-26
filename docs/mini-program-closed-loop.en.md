# Mini-program development loop

This path covers project inspection, compilation, portable packs, preview, scenario tests, and an auditable release. The container currently consumes a WeChat-compatible `weapp` build artifact.

## 1. Install

Use Node.js `24.22.2+` (24.x). Install the tools in the project with optional dependencies enabled.

```sh
pnpm add -D @weapp-container/vite vitest
pnpm add -D @weapp-container/agent
```

`@weapp-container/vite` brings the runtime and `weapp-vite@7.16.0`. `vite` is a peer dependency, and pnpm installs it with this package. The Agent resolves a prebuilt simulator and renderer assets from the matching platform runtime. Preview and scenario tests require no Rust or source checkout. Browser tests run headlessly, prefer installed Chrome and download Chromium when needed. Set `WEAPP_CONTAINER_BROWSER_EXECUTABLE_PATH` to use an existing browser.

The Vite plugin uses the project's `weapp-vite/test` when that version is inside the supported range `7.16.0`, and uses the bundled 7.16.0 when the project has no `weapp-vite`. A project version outside that range stops the plugin and asks you to upgrade `@weapp-container/vite`. Use `test run --wait` to wait for completion and obtain the scenario exit code. To create a project, follow the [vendor quickstart](vendor-onboarding.en.md).

### Query mini-program source with an agent (optional)

For source queries alone, run `pnpm install --frozen-lockfile` in the Container checkout with Node 24.22.2+ (24.x). Launch the read-only stdio LSP with `pnpm --silent container:lsp`, or run Node directly from the client to keep package manager logs off stdout. No build, simulator, or MCP server is needed.

For example, start OMP in a native mini-program directory with this `.omp/lsp.json` (replace the path with the absolute path to your Container checkout):

```json
{
  "servers": {
    "weapp-container": {
      "command": "node",
      "args": ["/path/to/weapp-container/tools/container-lsp/src/server.ts", "--stdio"],
      "fileTypes": [".wxml", ".js", ".ts", ".json"],
      "rootMarkers": ["app.json", "project.config.json"]
    }
  }
}
```

Initialize with the project root `file:` URI. Request `textDocument/definition` on a literal WXML `bind` / `catch` handler, `textDocument/references` on the returned JS/TS method name (`includeDeclaration: false` for bindings only), and `textDocument/diagnostic` on the WXML document. Ranges are zero-based, half-open UTF-16 positions. If the host picks only one primary server, route these queries in a dedicated mini-program session rather than replacing the global JS/TS service. Keep Volar for Vue SFCs.

Supported event forms are `bind`, `catch`, `mut-bind`, `capture-bind` and `capture-catch`. Events and data use the same-stem WXML file and a single JS or TS sibling. WXML syntax diagnostics do not require a script. Only provably absent static handlers on `Page` or `Component.methods` produce `missing-event-handler`. Standard LSP diagnostics include a repair suggestion in `data.hint`. Queries do not follow links inside the project or execute project code.

- Request definitions on `{{count}}` or `{{user.name}}` in text and attributes. Request references on declaration keys in `Page.data`, `Component.data` or `Component.properties`. Loop locals must not resolve to same-named page fields. Runtime `setData` can introduce fields; a missing static declaration is not proof of a missing field.
- Use the source directory containing `app.json` as the project root. Request component definitions on WXML tag names or JSON `usingComponents` keys and paths. Request references on the JSON declaration to find opening and closing names separately. Local aliases take precedence; global references visit only pages and subpackages declared by `app.json`, without scanning the project directory. Plugin and unresolved package paths are not guessed.

### Read-only MCP and JSON CLI

Run these commands in the Container checkout. Paths passed to `--file` are relative to `--project`. Lines and columns are zero-based as in LSP. References exclude the declaration.

```sh
app=examples/apps/devtools-loop-app
pnpm --silent container:source definition --project "$app" --file pages/index/index.wxml --line 3 --character 47
pnpm --silent container:source references --project "$app" --file pages/index/index.js --line 5 --character 2
pnpm --silent container:source diagnostics --project "$app" --file pages/index/index.wxml
```

**Agent clients** can use stdio MCP to query the same language server. The following JSON works with OMP's `.omp/mcp.json` and [Claude Code](https://code.claude.com/docs/en/mcp)'s project-level `.mcp.json`. Replace both absolute paths.

```json
{
  "mcpServers": {
    "weapp-source": {
      "command": "node",
      "args": ["/path/to/weapp-container/tools/container-lsp/src/cli.ts", "mcp", "--project", "/path/to/mini-program"]
    }
  }
}
```

- [OpenCode v2](https://opencode.ai/docs/mcp-servers/): under `mcp.servers.weapp-source` in `opencode.jsonc`, set `type: "local"` and combine `command` followed by each entry in `args` into a single `command` array.
- [Codex App](https://developers.openai.com/codex/mcp/): add a STDIO server with the command and arguments above, or configure `command` and `args` under `[mcp_servers.weapp-source]` in `config.toml`.

**Editors** can also host the integration. For example, put the JSON above in [Cursor](https://cursor.com/docs/mcp)'s `.cursor/mcp.json` for its agent to use. Configuring MCP does not enable native editor navigation or unsaved buffer synchronization.

`container_source_definition`, `container_source_references` and `container_source_diagnostics` accept `file`; the first two also require `line` and `character`. `container_source_trace` resolves errors to source positions. Requests cannot override the root set at startup. This service is separate from `weapp-container-agent mcp`, which can write, build, or publish.

CLI and MCP each start the same stdio LSP implementation and query saved sources. To analyze unsaved edits, call `weapp/sourceQuery` on the LSP connection that synchronizes the buffer, for example with `{"operation":"definition","file":"pages/index/index.wxml","line":3,"character":47}`. All three interfaces share these results:

- `locations` contain `file`, `range` and either a navigation `symbol` or the trace origin `via`; `diagnostics` contain `file`, `range`, `code`, `severity`, `message` and `hint`.
- `status: "ok"` means the query completed; still check the diagnostics. `not-found` means no matching navigation result. `skipped` means the analysis was inconclusive; `partial` means some results are available but incomplete. Check `reason` and `message` in `skipped[]`, for example `dynamic-event`, `has-behaviors` or `has-spread`. Do not add methods based on these alone. Use scenario tests to verify interactions.

### Data, components and error locations

```sh
app=examples/apps/devtools-loop-app
pnpm --silent container:source definition --project "$app" --file pages/index/index.wxml --line 2 --character 42
pnpm --silent container:source definition --project examples/apps/reference-app --file pages/home/index.wxml --line 6 --character 6
pnpm --silent container:source references --project examples/apps/reference-app --file pages/home/index.json --line 2 --character 5
```

Pass existing errors to `trace`, MCP `container_source_trace` or `weapp/sourceQuery` with `operation: "trace"`. `error` is a string, not a command. Tracing never starts a build, preview or simulator.

- `kind: "compile"`: supply the contents of a `container-pack --diagnostic-json` report, a compiler diagnostic with `loc`, or `file:line:column` / `file(line,column)` text. Text coordinates are one-based; Babel `loc` and modern View columns are zero-based. Embedded expressions without source offsets are not treated as document positions.
- `kind: "runtime"`: supply a device report with `sourceMapping`, a mapped stack annotated with `[generated …]`, or the raw stack and the project-relative `pack` directory for that generation. Raw frames use the pack manifest and SHA-256-verified source maps. Modern View also checks the source digest. See `skipped` for missing mappings or invalid positions; filenames alone never establish source locations.
- `range` is a zero-based UTF-16 source position; point locations have identical start and end. `generated` retains the original one-based stack coordinates.

```sh
pnpm --silent container:source trace --project . --kind compile --error "$(cat diagnostics.json)"
pnpm --silent container:source trace --project . --kind runtime --pack artifacts/pack --error "$(cat runtime-stack.txt)"
```

## 2. Configure Vite and Vitest

Create or update `vite.config.ts`:

```ts
import { defineConfig } from 'vitest/config'
import { weappContainer } from '@weapp-container/vite'

export default defineConfig({
  plugins: [weappContainer()],
  test: {
    environment: 'node',
  },
})
```

Use the real container fixture in tests:

```ts
import { expect, test } from '@weapp-container/vite/vitest'

test('the page completes an interaction', async ({ container }) => {
  const page = await container.renderPage('/pages/index/index')
  await (await page.query('#increment')).tap()
  expect(await page.data('count')).toBe(1)
})
```

`weappContainer()` participates in the Vite/Vitest lifecycle, calls `weapp-vite/test`, and turns each complete compilation generation into a container artifact. The same plugin packs a mini-game when `compileType` is `game` or the source directory has only `game.json`. A native mini-program that omits compiler roots but already has `app.json` and `app.js` is packed from the project directory. Watch mode reruns only the owning Vitest project after publishing a new generation. Compilation failures become test errors and never silently use stale output. `@weapp-container/vitest` still imports the same fixture.

Projects with an existing compiler or a fixed pack can use `weappContainerTest({ artifact })` from `@weapp-container/vitest/config`. That is the explicit artifact-factory path for an existing build system.

## 3. Inspect, build, preview, and test

Run this sequence in the project root:

```sh
pnpm exec weapp-container-agent inspect --project .
pnpm exec weapp-container-agent build --project .
pnpm exec weapp-container-agent preview start --project . --simulator-bin /abs/path/weapp-simulator
pnpm exec weapp-container-agent test run --project . --scenario scenario.json
pnpm exec weapp-container-agent job status --project . --job <job-id>
pnpm exec weapp-container-agent preview stop --project .
```

`inspect` is a static source compatibility preflight. `build` defaults to `weapp` and reports both the compiler output and portable pack. Preview uses a loopback control endpoint and a random project-owned token. `test run` returns a job ID. Check its result with `job status` before stopping the preview. Use the browser `screenshot` action with the default WebView preview to save a screenshot in the job artifact directory.

Minimal browser scenario:

```json
{
  "browser": { "viewport": { "width": 390, "height": 844 } },
  "steps": [
    { "op": "browser", "action": "goto", "url": "/" },
    { "op": "browser", "action": "click", "frame": "#domScreen iframe:visible", "selector": "#increment" },
    { "op": "browser", "action": "wait", "frame": "#domScreen iframe:visible", "selector": "#count:text-is('1')" },
    { "op": "browser", "action": "locator", "frame": "#domScreen iframe:visible", "selector": "#count", "property": "text", "expect": { "value": "1" } },
    { "op": "browser", "action": "screenshot", "path": "counter.png" }
  ]
}
```

An MCP client can run `pnpm exec weapp-container-agent mcp --project .` and use the same project-scoped inspection, file, build, preview, scenario, and release operations.

## 4. Single-target compilation

Configure the project for each target before building it. Alipay uses `mini.project.json`, and Baidu uses `project.swan.json`.

```sh
pnpm exec weapp-container-agent build --project . --platform weapp
pnpm exec weapp-container-agent build --project . --platform alipay
pnpm exec weapp-container-agent build --project . --platform swan
pnpm exec weapp-container-agent build --project . --platform tt
pnpm exec weapp-container-agent build --project . --platform jd
pnpm exec weapp-container-agent build --project . --platform xhs
```

These are independent single-target builds. The portable pack entry point and container runtime currently use the `weapp`-compatible output, so other targets need their platform-specific artifact and validation tools. Web, Desktop, Android, iOS, Harmony, Flutter, and React Native host checks are orthogonal to compiler targets and must not be presented as an unexecuted full cross-product matrix. Official developer tools, GPU, and physical-device results also require separate evidence.

## 5. Auditable release

The repository's WeChat acceptance projects are the [mini-program](../examples/apps/devtools-loop-app) and the [Tap Counter mini-game](../examples/apps/tap-counter-game). Each `project.config.json` records its AppID and base library version.

Prepare and commit a local version:

```sh
pnpm exec weapp-container-agent release prepare --project . --version 0.1.0
pnpm exec weapp-container-agent release commit --project . --version 0.1.0 --confirm
```

`prepare` saves `pack/` and `wechat/` from the same build under the release directory. It runs the simulator smoke on the release copy of `pack/` and saves the result in `runtime-smoke.json`. The release record includes the source digest, compiler identity and both artifact digests. Hand `pack/` to a host SDK. For a standalone app, select the frozen version with `app export --project <project> --version <version>`. `app build` verifies the pack inside the app and records the WeChat artifact digest for that version. `commit` revalidates the source and artifacts before updating the current-version pointer.

Use `release preview` to stage a verified copy, then import `../wechat-preview/` in WeChat DevTools. DevTools saves its local settings in the copy. For a pinned base library, set `libVersion` in `project.config.json` before preparing the release.

```sh
pnpm exec weapp-container-agent release preview --project . --version 0.1.0 --out ../wechat-preview
```

Roll back with the following command.

```sh
pnpm exec weapp-container-agent release rollback --project . --version 0.1.0 --confirm
```

With a code-upload private key and the project upload dependency installed, upload the developer version:

```sh
export WEAPP_CI_PRIVATE_KEY_PATH=/secure/path/private.key
pnpm exec weapp-container-agent release publish --project . --version 0.1.0 --confirm
```

The WeChat upload uses the release's `wechat/` directory. Set the real AppID in `project.config.json` and install `miniprogram-ci` in your project before preparing the release. The CLI waits for an upload receipt. When calling `container_release_publish` over MCP, query the returned job ID for its status. If the upload key is missing, the CLI returns `ERR_PUBLISH_CREDENTIALS` and the MCP job reports `blocked`. The receipt confirms a developer upload. Select the uploaded build as a trial version in the WeChat developer console.

## 6. Maintainer checks

Run the smallest repository baseline after changes:

```sh
pnpm conformance:verify
pnpm api:inventory:verify
node scripts/check-toolchain.ts --strict --json
```

Then run the affected packages' build, typecheck, test, test:types, and lint commands before expanding to workspace checks. Auxiliary runtimes, headless browsers, and local tests do not replace official developer-tool or physical-device evidence.
