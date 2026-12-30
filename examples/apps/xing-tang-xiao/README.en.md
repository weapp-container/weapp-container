# Xing Tang Xiao: an addictive match-3 in the container

[简体中文](README.md) · **English**

This portrait match-3 game is written in Chinese. Swipe or tap neighboring candies to swap them; three of a color clear. A line of four creates a striped candy, a line of five creates a rainbow candy, and an L or T shape creates a bomb. Cascades raise the combo multiplier, and later levels add frost. Wins award stars from the score, and hosts with storage save progress.

<a id="build"></a>
## Build and run

Use Node.js 24.22.2+ (24.x) and pnpm 12.11.2 at the core repository root. Installation fetches the pinned prerelease `@wevu/pixijs@0.1.1-dev.20261219.1` from npm.

```sh
pnpm install --frozen-lockfile
pnpm demo:match3
pnpm exec vite preview --outDir artifacts/xing-tang-xiao/web --host 127.0.0.1
```

Open the URL printed by Vite. The container version requires Rust and the [simulator build prerequisites](../../../crates/container-simulator/README.en.md):

```sh
cargo run -p container-simulator --features quickjs-native -- \
  dev --pack artifacts/xing-tang-xiao/pack --viewport 360x696
```

The [build script](build.mjs) checks types, then uses Vite to produce the browser page in `web/` and the mini-game in `game/`. The repository packer reads `game.json` and `game.js` with `mode: 'game'` to produce a schema v4 `pack/` and an importable `xing-tang-xiao.zip`. All outputs are under `artifacts/xing-tang-xiao/`. The browser uses its own Canvas and is not a native container test.

<a id="implementation"></a>
## From a swap to a cascade

1. The [entry](src/games/match.ts) uses `getViewportContent()` to subtract safe areas, then maps canvas pointers into the 360 × 696 scene. Tap, swipe and keyboard can all swap candies. Backgrounding pauses the run.
2. [Board rules](src/games/match/board.ts) handle matches, special candies, gravity, refill and reshuffles. [Levels](src/games/match/levels.ts) use score, collect and ice goals.
3. The [container entry](src/container.ts) receives pointers through `startContainerGame`. The [Web entry](src/web.ts) uses `startWebGame`. Candies are drawn with scene-graph primitives and do not need an external atlas.

<a id="sources"></a>
## Sources and license

The graphics library uses the public `/2d` and `/game` entries of [@wevu/pixijs](https://www.npmjs.com/package/@wevu/pixijs) and keeps the [MIT license](graphics/LICENSE.upstream). Gameplay, levels and drawing are original to this example.
