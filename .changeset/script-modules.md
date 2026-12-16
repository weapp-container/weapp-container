---
"@weapp-container/container-manifest": patch
---

AppService 默认接受 TypeScript、ESM 和 CommonJS 脚本。页面、组件、应用和小游戏入口按 `.js`、`.mjs`、`.cjs`、`.ts`、`.mts`、`.cts` 解析，已有 `.js` 优先；TypeScript 只做类型擦除。
