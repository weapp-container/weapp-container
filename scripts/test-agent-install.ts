#!/usr/bin/env node
/** Detached installation check. No source checkout, Cargo, or global agent is used by the consumer. */
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { chmod, mkdir, mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { runtimeTargetForHost } from './lib/test-runtime-targets.ts';
import { agentInstallPackagePaths, loadAgentInstallPackages, packAgentInstallPackages } from './lib/agent-install-packages.ts';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const args = process.argv.slice(2);
const registry = args.includes('--registry');
const value = name => args.includes(name) ? args[args.indexOf(name) + 1] : undefined;
const libc = process.report?.getReport?.().header?.glibcVersionRuntime ? 'glibc' : 'musl';
const hostTarget = runtimeTargetForHost(process.platform, process.arch, libc);
const archives = value('--archives');
const packOnly = args.includes('--pack-only');
assert.ok(!registry || !archives, '--registry and --archives cannot be combined');
assert.ok(!value('--target') || packOnly, '--target is only supported when preparing archives');
if (packOnly) {
  assert.ok(archives, '--pack-only requires --archives');
  await packAgentInstallPackages(root, value('--target') ?? hostTarget, archives);
  console.log(`Prepared Agent installation archives under ${resolve(archives)}`);
  process.exit(0);
}
const paths = agentInstallPackagePaths(hostTarget);
const temp = await mkdtemp(join(value('--work-dir') ?? tmpdir(), 'weapp-agent-install-'));
const env = { ...process.env, CARGO: join(temp, 'cargo-must-not-run') };
for (const key of ['WEAPP_CONTAINER_TEST_BINARY', 'WEAPP_CONTAINER_SIMULATOR_BIN', 'WEAPP_CONTAINER_WV_BIN', 'WEAPP_CONTAINER_PLAYWRIGHT_MODULE', 'WEAPP_CONTAINER_RENDERER_ASSETS']) delete env[key];
const report = { status: 'running', source: registry ? 'npm' : 'local-tarballs', platform: `${process.platform}-${process.arch}`, target: hostTarget, checks: [] };
const ownedProjects = new Set();
let failure;
let cleanupFailure;

function run(command, argv, cwd, options = {}) {
  return execFileSync(command, argv, { cwd, env, encoding: 'utf8', maxBuffer: 8 * 1024 * 1024, timeout: 900_000, ...options });
}
function cli(project, argv) {
  return JSON.parse(run(process.execPath, [join(project, 'node_modules/@weapp-container/agent/dist/cli.mjs'), ...argv, ...(argv.includes('--project') ? [] : ['--project', project]), '--json'], project));
}
function script(project, name) {
  const pkg = JSON.parse(readFileSync(join(project, 'package.json'), 'utf8'));
  const command = pkg.scripts[name];
  assert.ok(command.startsWith('weapp-container-agent '), command);
  // Execute the exact generated script through npm, including local bin resolution.
  return run(process.platform === 'win32' ? 'npm.cmd' : 'npm', ['run', '--silent', name], project, { shell: process.platform === 'win32' });
}
async function until(check, description, timeout = 120_000) {
  const deadline = Date.now() + timeout;
  do {
    if (await check()) return;
    await new Promise(resolvePromise => setTimeout(resolvePromise, 100));
  } while (Date.now() < deadline);
  throw new Error(`Timed out waiting for ${description}`);
}
function alive(pid) {
  try { process.kill(pid, 0); return true; } catch (error) { if (error.code === 'ESRCH') return false; throw error; }
}
async function stop(project, session) {
  const result = cli(project, ['preview', 'stop']);
  assert.equal(result.status, 'closed');
  if (session) await until(() => !alive(session.pid) && !alive(session.daemonPid), 'owned preview processes to exit', 15_000);
  assert.equal(cli(project, ['preview', 'status']).status, 'closed');
  ownedProjects.delete(project);
}

try {
  const guard = join(temp, 'guard');
  await mkdir(guard);
  const cargo = join(guard, process.platform === 'win32' ? 'cargo.cmd' : 'cargo');
  await writeFile(cargo, process.platform === 'win32' ? '@echo Cargo must not run in the consumer >&2\r\n@exit /b 99\r\n' : '#!/bin/sh\necho "Cargo must not run in the consumer" >&2\nexit 99\n');
  await chmod(cargo, 0o755);
  let dependencies;
  if (registry) {
    dependencies = {};
    for (const path of paths) {
      const pkg = JSON.parse(await readFile(join(root, path, 'package.json'), 'utf8'));
      dependencies[pkg.name] = 'latest';
    }
  } else {
    if (!archives) await packAgentInstallPackages(root, hostTarget, temp);
    dependencies = await loadAgentInstallPackages(archives ?? temp, hostTarget);
  }
  // Packing is complete. The consumer can no longer discover Cargo through PATH.
  env.PATH = `${guard}${process.platform === 'win32' ? ';' : ':'}${env.PATH}`;
  const bootstrap = join(temp, 'bootstrap');
  await mkdir(bootstrap);
  const overrides = registry ? undefined : Object.fromEntries(Object.keys(dependencies).map(name => [name, `$${name}`]));
  await writeFile(join(bootstrap, 'package.json'), JSON.stringify({ private: true, dependencies, overrides }));
  const npm = process.platform === 'win32' ? 'npm.cmd' : 'npm';
  run(npm, ['install', '--ignore-scripts', '--no-audit', '--no-fund'], bootstrap, { shell: process.platform === 'win32' });
  const watchAdapter = join(bootstrap, 'node_modules/@weapp-container/agent/dist/toolchain/simulator-watch.mjs');
  const watchEntry = spawnSync(process.execPath, [watchAdapter, '--invalid'], { cwd: bootstrap, env, encoding: 'utf8' });
  assert.equal(watchEntry.status, 1, `Installed watcher did not execute its CLI: ${JSON.stringify(watchEntry)}`);
  assert.match(watchEntry.stderr, /invalid watch adapter argument/);

  for (const kind of ['miniprogram', 'minigame']) {
    const project = join(temp, `${kind} with spaces`);
    cli(bootstrap, ['create', '--kind', kind, '--name', 'Installed starter', '--project', project]);
    const manifest = join(project, 'package.json');
    const pkg = JSON.parse(await readFile(manifest, 'utf8'));
    pkg.devDependencies = { ...pkg.devDependencies, ...dependencies };
    pkg.overrides = overrides;
    // Windows CI provisions the native simulator while several Rust matrix
    // jobs compete for disk and CPU. Give this consumer readiness smoke more
    // headroom than the interactive CLI's ordinary two-minute default.
    pkg.scripts.preview = `${pkg.scripts.preview} --timeout-ms 300000`;
    await writeFile(manifest, JSON.stringify(pkg, null, 2));
    run(npm, ['install', '--no-audit', '--no-fund'], project, { shell: process.platform === 'win32' });
    JSON.parse(script(project, 'build'));
    ownedProjects.add(project);
    const preview = JSON.parse(script(project, 'preview'));
    assert.equal(preview.status, 'ready');
    const session = JSON.parse(await readFile(join(project, '.weapp-container/preview.json'), 'utf8'));
    const tools = JSON.parse(await readFile(join(project, '.weapp-container/preview/toolchain.json'), 'utf8'));
    assert.match(tools.watchAdapter, /simulator-watch\.mjs$/);
    run(process.execPath, ['--check', tools.watchAdapter], project);
    for (const path of [tools.packer, tools.watchAdapter, tools.compiler, tools.rendererAssets]) {
      assert.ok(path.includes('node_modules'), `Consumer used a source resource ${path}`);
      assert.ok(!path.startsWith(root), `Consumer used this checkout ${path}`);
    }
    const initial = await fetch(new URL('/api/state', preview.url)).then(response => response.json());
    assert.equal(initial.status, 'ready');
    assert.equal(JSON.parse(script(project, 'test')).status, 'passed');
    const scenarioDirectory = join(project, '.weapp-container', 'agent', 'test-scenarios');
    await mkdir(scenarioDirectory, { recursive: true });
    const failureScenario = join(scenarioDirectory, 'failure.json');
    await writeFile(failureScenario, JSON.stringify({ steps: [{ op: 'state', expect: { status: 'impossible' } }] }));
    const failed = spawnSync(process.execPath, [join(project, 'node_modules/@weapp-container/agent/dist/cli.mjs'), 'test', 'run', '--project', project, '--scenario', failureScenario, '--wait'], { cwd: project, env, encoding: 'utf8', timeout: 120_000 });
    assert.equal(failed.status, 1, failed.stderr);
    assert.match(failed.stderr, /ERR_SCENARIO_ASSERTION/);
    if (kind === 'miniprogram') {
      // Job records and preview state are tooling outputs. Exercise their
      // creation above, then ensure they do not invalidate the live app.
      const deadline = Date.now() + 1500;
      do {
        const state = await fetch(new URL('/api/state', preview.url)).then(response => response.json());
        assert.equal(state.status, 'ready', 'Agent metadata triggered a source rebuild');
        assert.equal(state.revision, initial.revision, 'Agent metadata published another app generation');
        await new Promise(resolvePromise => setTimeout(resolvePromise, 100));
      } while (Date.now() < deadline);
      report.checks.push({ name: 'agent metadata does not rebuild source', status: 'passed' });
      const previewStatus = cli(project, ['preview', 'status']);
      assert.equal(previewStatus.status, 'ready', `Preview became unavailable after npm test: ${JSON.stringify(previewStatus)}`);
      const browserScenario = join(scenarioDirectory, 'browser.json');
      await writeFile(browserScenario, JSON.stringify({ browser: { headless: true }, steps: [
        { op: 'browser', action: 'wait', frame: '#domScreen iframe:visible', selector: '#brand-title' },
        { op: 'browser', action: 'locator', frame: '#domScreen iframe:visible', selector: '#brand-title', expect: { value: 'Installed starter' } },
        { op: 'browser', action: 'click', frame: '#domScreen iframe:visible', selector: '#load-profile' },
        { op: 'browser', action: 'wait', frame: '#domScreen iframe:visible', selector: '#profile-name' },
        { op: 'browser', action: 'locator', frame: '#domScreen iframe:visible', selector: '#profile-name', expect: { value: '预览用户' } },
      ] }));
      assert.equal(cli(project, ['test', 'run', '--scenario', browserScenario, '--wait']).status, 'passed');
      report.checks.push({ name: 'headless browser first frame and host interaction', status: 'passed' });
      // Run browser interaction against a settled generation. A source edit can
      // schedule overlapping compiler and packer events while the UI reloads,
      // which makes an interaction smoke test sensitive to host timing rather
      // than to browser startup or the fixture bridge it is meant to verify.
      const source = join(project, 'src/pages/index/index.wxml');
      await writeFile(source, (await readFile(source, 'utf8')).replace('id="brand-title"', 'id="installed-reload-title"'));
      await until(async () => {
        const state = await fetch(new URL('/api/state', preview.url)).then(response => response.json());
        return state.status === 'ready' && state.revision > initial.revision;
      }, 'installed source reload');
      report.checks.push({ name: 'installed source reload', status: 'passed' });
    }
    await stop(project, session);
    // A test-created preview must also be closed on successful completion.
    assert.equal(JSON.parse(script(project, 'test')).status, 'passed');
    assert.equal(cli(project, ['preview', 'status']).status, 'closed');
    report.checks.push({ name: `${kind} install, build, preview, test exit codes and shutdown`, status: 'passed' });
  }
  report.status = 'passed';
} catch (error) {
  report.status = 'failed';
  report.error = error.stack ?? String(error);
  report.diagnostics = [];
  for (const project of ownedProjects) {
    const session = JSON.parse(await readFile(join(project, '.weapp-container/preview.json'), 'utf8').catch(() => 'null'));
    let previewStatus;
    try { previewStatus = cli(project, ['preview', 'status']); } catch (statusError) { previewStatus = { error: statusError.message }; }
    report.diagnostics.push({
      project: project.slice(temp.length + 1),
      expectedProject: resolve(project),
      previewStatus,
      previewError: JSON.parse(await readFile(join(project, '.weapp-container/preview.json.error'), 'utf8').catch(() => 'null')),
      session: session && {
        pid: session.pid,
        daemonPid: session.daemonPid,
        project: session.project,
        projectMatches: session.project === resolve(project),
        controlUrl: session.controlUrl,
        controlUrlValid: /^http:\/\/127\.0\.0\.1:\d+\/$/.test(session.controlUrl ?? ''),
        tokenValid: /^[a-f0-9]{64}$/i.test(session.token ?? ''),
        startedAt: session.startedAt,
      },
    });
    const directory = join(project, '.weapp-container/preview');
    for (const file of await readdir(directory).catch(() => [])) {
      if (file.endsWith('.log')) report.diagnostics.push({ project: project.slice(temp.length + 1), file, log: await readFile(join(directory, file), 'utf8') });
    }
  }
  failure = error;
} finally {
  const cleanupErrors = [];
  for (const project of ownedProjects) {
    try {
      const session = JSON.parse(await readFile(join(project, '.weapp-container/preview.json'), 'utf8').catch(() => 'null'));
      await stop(project, session);
    } catch (error) { cleanupErrors.push(error); }
  }
  if (cleanupErrors.length) report.cleanupErrors = cleanupErrors.map(error => error.message);
  if (value('--out')) await writeFile(resolve(value('--out')), JSON.stringify(report, null, 2) + '\n');
  console.log(JSON.stringify(report, null, 2));
  if (cleanupErrors.length) cleanupFailure = new AggregateError(cleanupErrors, `Consumer cleanup failed under ${temp}`);
  else await rm(temp, { recursive: true, force: true });
}

if (cleanupFailure) throw cleanupFailure;
if (failure) throw failure;
