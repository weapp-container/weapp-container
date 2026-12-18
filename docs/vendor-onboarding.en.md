# Vendor mini-program quickstart

[简体中文](vendor-onboarding.md)

Use Node.js `24.22.2+` (24.x) with optional dependencies enabled. The Agent installs the matching native simulator and supported compiler, so Rust and a source checkout are unnecessary. Desktop DevTools remains available from the [download page](https://container.weapp.dev/downloads/).

```sh
npx --package @weapp-container/agent weapp-container-agent create --project ./my-mini-program --name "My Brand"
cd my-mini-program
npm install
```

Edit the navigation title and colors in `src/app.json`. Edit the homepage content and logo path in `src/pages/index/brand.js`. Place brand images in `src/assets/` and set `logo` to an app-relative path such as `/assets/logo.png`. Set global and page colors in the corresponding WXSS files.

```sh
npm run preview
npx weapp-container-agent preview status --project .
npm run build
npm test
npm run preview:stop
```

Open the `url` shown by preview. Host fixtures map names to responses, for example `{"company.getProfile":{"resolve":{"displayName":"Preview user"}}}` or `{"company.getProfile":{"reject":"Profile access denied"}}`. Restart preview after editing the fixture. If a build fails, check the preview log and save a fix to trigger a rebuild.

The default build directory is managed by the tool. An explicit `build --out` requires a fresh destination. Record the reported `integrityRoot` and give the full pack directory to each host. Register `company.getProfile` before loading the pack and let the host application handle identity and permissions. [Runnable Android and iOS examples](../examples/hosts/vendor-onboarding/README.md)

For an existing project, run `npx --package @weapp-container/agent weapp-container-agent inspect --project /path/to/project --json`. Look at `diagnostics` for suggested fixes and `compatibility.findings` for source locations and evidence. Install the project's weapp-vite dependencies, then use the same preview and build commands. You can also open the existing project folder directly in DevTools.
