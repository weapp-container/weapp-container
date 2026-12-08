import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { chmodSync, existsSync, mkdirSync, statSync, writeFileSync } from 'node:fs'
import { delimiter, dirname, join } from 'node:path'
import { CRATE_LIMIT, RUST_CRATES } from './rust-crates.ts'

export function run(command: string, args: string[], options: {
  cwd: string
  env?: NodeJS.ProcessEnv
  capture?: boolean
}): string {
  const result = spawnSync(command, args, {
    cwd: options.cwd,
    env: options.env,
    encoding: 'utf8',
    maxBuffer: 16 * 1024 * 1024,
    stdio: options.capture ? ['ignore', 'pipe', 'pipe'] : 'inherit',
  })
  if (result.error) throw result.error
  if (result.status !== 0) {
    throw Error(`${command} ${args.join(' ')} failed (${result.signal ?? result.status})\n${result.stdout ?? ''}${result.stderr ?? ''}`)
  }
  return result.stdout ?? ''
}

const ffiName = 'weapp-container-sdk-ffi'
const sdkName = 'weapp-container-sdk'

export function archivePath(target: string, name: string, version: string) {
  return join(target, 'package', `${name}-${version}.crate`)
}

function unpack(root: string, target: string, version: string) {
  for (const name of RUST_CRATES) {
    const archive = archivePath(target, name, version)
    assert(statSync(archive).size <= CRATE_LIMIT, `${name} exceeds the 10 MiB upload limit`)
    run('tar', ['-xzf', archive, '-C', root], { cwd: root })
    const dir = join(root, `${name}-${version}`)
    const licenses = ['core', 'bridge', 'ir'].some(suffix => name === `weapp-container-${suffix}`)
      ? ['LICENSE-MIT', 'LICENSE-APACHE']
      : ['LICENSE']
    const required = [...licenses, 'NOTICE', 'README.md', 'Cargo.toml', 'src/lib.rs']
    if (name === ffiName) required.push('include/weapp_container_sdk.h', 'include/weapp_container_sdk_gl.h')
    for (const path of required) assert(existsSync(join(dir, path)), `${name} is missing ${path}`)
  }

  const config = join(root, 'patches.toml')
  writeFileSync(config, `[patch.crates-io]\n${RUST_CRATES.map(name =>
    `${name} = { path = ${JSON.stringify(join(root, `${name}-${version}`))} }`).join('\n')}\n`)
  return config
}

export function verifyConsumers(directory: string, target: string, version: string, usePackages: boolean) {
  const consumer = join(directory, 'consumer')
  const src = join(consumer, 'src')
  const bin = join(directory, 'bin')
  mkdirSync(src, { recursive: true })
  mkdirSync(bin)
  // A build script that tries the workspace's JS tools fails in both consumer modes.
  for (const command of ['node', 'pnpm']) {
    const path = join(bin, command)
    writeFileSync(path, `#!/bin/sh\necho 'Unexpected ${command} invocation during a crate consumer build' >&2\nexit 1\n`)
    chmodSync(path, 0o755)
  }
  const env: NodeJS.ProcessEnv = { ...process.env, PATH: `${bin}${delimiter}${process.env.PATH}` }
  delete env.CARGO_REGISTRY_TOKEN
  if (!usePackages) env.CARGO_HOME = join(directory, 'cargo-home')
  const config = usePackages ? ['--config', unpack(directory, target, version)] : []
  const cargo = (args: string[], capture?: boolean) => run('cargo', [...args, ...config], {
    cwd: consumer, env, capture,
  })
  const build = ['--target-dir', target]
  writeFileSync(join(consumer, 'Cargo.toml'), `[package]
name = "weapp-rust-consumer"
version = "0.0.0"
edition = "2021"

[features]
default = ["sdk/default"]
v8 = ["sdk/v8-native"]
ffi = ["dep:ffi"]

[dependencies]
sdk = { package = "${sdkName}", version = "=${version}", default-features = false }
ffi = { package = "${ffiName}", version = "=${version}", optional = true }
`)
  writeFileSync(join(src, 'main.rs'), `fn main() {
    let (engine, name) = if cfg!(feature = "v8") {
        (sdk::EngineKind::V8, "v8")
    } else {
        (sdk::EngineKind::Quickjs, "quickjs")
    };
    let session = sdk::ContainerSession::new(sdk::ContainerConfig {
        engine,
        ..Default::default()
    }).expect("create a session with the selected engine");
    let capabilities = session.capabilities().expect("read SDK capabilities");
    assert_eq!(capabilities["sdkVersion"], "${version}");
    assert_eq!(capabilities["build"][name], true);
}
`)
  cargo(['run', ...build])
  cargo(['run', ...build, '--no-default-features', '--features', 'v8'])

  // Cargo reports the registry source location after it has authenticated the downloaded archive.
  const crates: { packages: { name: string; version: string; manifest_path: string; source: string | null }[] } =
    JSON.parse(cargo(['metadata', '--locked', '--format-version', '1', '--features', 'ffi'], true))
  const ffi = crates.packages.find(pkg => pkg.name === ffiName && pkg.version === version)
  assert(ffi, `The consumer did not resolve ${ffiName}@${version}`)
  if (!usePackages) assert.equal(ffi.source, 'registry+https://github.com/rust-lang/crates.io-index')
  cargo(['build', ...build, '--manifest-path', ffi.manifest_path, '--lib'])

  const cSource = join(consumer, 'ffi-smoke.c')
  writeFileSync(cSource, `#include "weapp_container_sdk.h"
#include <string.h>

int main(void) {
    return weapp_container_sdk_abi_version() != 1 ||
           strcmp(weapp_container_sdk_version(), "${version}") != 0;
}
`)
  const executable = join(consumer, 'ffi-smoke')
  const lib = join(target, 'debug')
  run('cc', [cSource, '-I', join(dirname(ffi.manifest_path), 'include'), '-L', lib,
    '-lweapp_container_sdk', `-Wl,-rpath,${lib}`, '-o', executable], { cwd: consumer, env })
  run(executable, [], { cwd: consumer, env })
}
