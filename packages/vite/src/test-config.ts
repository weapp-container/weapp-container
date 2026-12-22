import type { ContainerOptions } from '@weapp-container/node'
import type { ArtifactFactory } from '@weapp-container/node/artifact'
import type { VitestPluginContext } from 'vitest/node'
import type { ArtifactContext } from './types.ts'
import { configureVitest, ARTIFACT_KEY } from './vitest.ts'

export type { ArtifactContext }
export { ARTIFACT_KEY }

export interface WeappContainerTestOptions {
  artifact?: ArtifactFactory
  container?: Omit<ContainerOptions, 'host' | 'signal'>
  disposeArtifacts?: boolean
}

declare module 'vitest' {
  interface ProvidedContext { weappContainerArtifact?: ArtifactContext }
}

/** Config entry never loads Vitest's worker-only APIs. */
export function weappContainerTest(options: WeappContainerTestOptions = {}) {
  return {
    name: 'weapp-container:vitest',
    configureVitest(context: VitestPluginContext) {
      const factory = options.artifact
      if (!factory) throw new Error('weappContainerTest requires an explicit artifact factory. Use weappContainer() from @weapp-container/vite for the built-in compiler.')
      return configureVitest(factory, options, context)
    },
  }
}
