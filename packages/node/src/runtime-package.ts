export function runtimePackageName(platform: string, arch: string, libc: 'glibc' | 'musl' = 'glibc') {
  const suffix = platform === 'linux' && libc === 'musl' ? '-musl' : '';
  return `@weapp-container/runtime-${platform}-${arch}${suffix}`;
}
