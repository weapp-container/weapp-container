export const TEST_RUNTIME_TARGETS = Object.freeze({
  'aarch64-apple-darwin': Object.freeze({ directory: 'darwin-arm64', binary: 'weapp-test-host' }),
  'x86_64-apple-darwin': Object.freeze({ directory: 'darwin-x64', binary: 'weapp-test-host' }),
  'x86_64-unknown-linux-gnu': Object.freeze({ directory: 'linux-x64', binary: 'weapp-test-host' }),
  'aarch64-unknown-linux-gnu': Object.freeze({ directory: 'linux-arm64', binary: 'weapp-test-host' }),
  'x86_64-unknown-linux-musl': Object.freeze({ directory: 'linux-x64-musl', binary: 'weapp-test-host' }),
  'aarch64-unknown-linux-musl': Object.freeze({ directory: 'linux-arm64-musl', binary: 'weapp-test-host' }),
  'x86_64-pc-windows-msvc': Object.freeze({ directory: 'win32-x64', binary: 'weapp-test-host.exe' }),
  'aarch64-pc-windows-msvc': Object.freeze({ directory: 'win32-arm64', binary: 'weapp-test-host.exe' }),
});

const hostTargets = Object.freeze({
  'darwin-arm64': 'aarch64-apple-darwin',
  'darwin-x64': 'x86_64-apple-darwin',
  'linux-x64': 'x86_64-unknown-linux-gnu',
  'linux-arm64': 'aarch64-unknown-linux-gnu',
  'win32-arm64': 'aarch64-pc-windows-msvc',
  'win32-x64': 'x86_64-pc-windows-msvc',
});

export function runtimeTargetForHost(platform, arch, libc = 'glibc') {
  const target = platform === 'linux' && libc === 'musl'
    ? `${arch === 'x64' ? 'x86_64' : arch === 'arm64' ? 'aarch64' : arch}-unknown-linux-musl`
    : hostTargets[`${platform}-${arch}`];
  if (!target || !Object.hasOwn(TEST_RUNTIME_TARGETS, target)) throw new Error(`Unsupported host: ${platform}-${arch}`);
  return target;
}
