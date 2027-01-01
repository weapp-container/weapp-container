use super::{
    bench::{self, effect, measure, stats},
    compute::{Images, Mode},
    game::{BOARD, PLAY},
    workloads::FUEL,
    Page, Result,
};
use serde_json::Value;
use std::process::Command;

// Only these modes have a known, stable tier from the first play call.
const IMAGE_MODES: &[Mode] = &[
    Mode::Interpreter,
    #[cfg(feature = "jit")]
    Mode::Aot,
];
const BACKENDS: usize = 1 + IMAGE_MODES.len();
const ROUNDS: usize = 2 * BACKENDS;

// Node only erases types from the two embedded fixtures. Join their fixed
// module boundary in a closure; all game execution stays in the measured VMs.
fn javascript() -> Result<String> {
    let output = Command::new("node")
        .env_remove("NODE_OPTIONS")
        .args([
            "-e",
            r#"
            if (parseInt(process.versions.node, 10) < 24) throw Error('Node.js >=24 required');
            const { stripTypeScriptTypes } = require('node:module');
            const board = stripTypeScriptTypes(process.argv[1]).replace(/^export /gm, '');
            const play = stripTypeScriptTypes(process.argv[2])
                .replace("import { Board, mulberry32 } from './board';", '')
                .replace('export function play', 'function play');
            process.stdout.write(`(() => { 'use strict';\n${board}\n${play}\nreturn play; })()`);
            "#,
            "--",
            BOARD,
            PLAY,
        ])
        .output()
        .map_err(|e| format!("board.ts: cannot start Node.js >=24: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "board.ts type erasure failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }
    Ok(String::from_utf8(output.stdout)?)
}

fn sample(
    page: &mut Page,
    cases: &[(i32, Value)],
    local: bool,
    mut play: impl FnMut(i32) -> Result<String>,
) -> Result<(u128, u128)> {
    let case = |tick: u32| &cases[tick as usize % cases.len()];
    let direct = measure(
        |tick| play(case(tick).0),
        |tick, text| {
            let (seed, expected) = case(tick);
            assert_eq!(
                &serde_json::from_str::<Value>(text).unwrap(),
                expected,
                "play({seed})"
            );
        },
    )?;
    let to_page = measure(
        |tick| {
            let seed = case(tick).0;
            if local {
                page.call("localBoard", vec![Value::from(seed)])?;
            } else {
                page.call("publishItems", vec![Value::String(play(seed)?)])?;
            }
            page.drain()
        },
        |tick, batch| {
            let (seed, expected) = case(tick);
            assert_eq!(effect(batch), expected, "play({seed}) patch");
        },
    )?;
    Ok((direct, to_page))
}

pub(super) fn run() -> Result<()> {
    let js = javascript()?;
    let bridge = bench::page_module()
        + "\nconst playBoard = "
        + &js
        + ";\nexports.localBoard = seed => exports.publishItems(playBoard(seed));";
    let cases = bench::board_cases();
    let images = Images::game()?;
    let mut direct = [[0; ROUNDS]; BACKENDS];
    let mut to_page = [[0; ROUNDS]; BACKENDS];
    let runtime = rquickjs::Runtime::new()?;
    runtime.set_memory_limit(64 << 20);
    let context = rquickjs::Context::full(&runtime)?;
    context.with(|ctx| -> Result<()> {
        let quick: rquickjs::Function = ctx.eval(js)?;
        for round in 0..ROUNDS {
            let mut page = Page::new(&bridge)?;
            for offset in 0..BACKENDS {
                let i = (round + offset) % BACKENDS;
                (direct[i][round], to_page[i][round]) = if i == 0 {
                    sample(&mut page, &cases, true, |seed| Ok(quick.call((seed,))?))?
                } else {
                    let mode = IMAGE_MODES[i - 1];
                    let mut guest = mode.guest();
                    guest.load_compiled(&images.get(mode).module)?;
                    let play = guest.get_func::<(i32,), String>("play")?;
                    let mut first = true;
                    sample(&mut page, &cases, false, |seed| {
                        guest.set_fuel(FUEL);
                        let text = play.call(&mut guest, (seed,))?;
                        if first {
                            mode.check_first(&guest, &["play"]);
                            first = false;
                        }
                        Ok(text)
                    })?
                };
            }
        }
        Ok(())
    })?;
    println!("board.ts play(7/42/1234): {ROUNDS} rotated rounds, median [min,max] ns/call; direct includes stringify; page includes parse + setData + patch drain");
    println!(
        "QuickJs: direct={} local_page={}",
        stats(direct[0]),
        stats(to_page[0])
    );
    for (i, mode) in IMAGE_MODES.iter().enumerate() {
        println!(
            "Nshs({mode:?}): direct={} guest_to_page={}",
            stats(direct[i + 1]),
            stats(to_page[i + 1])
        );
    }
    Ok(())
}
