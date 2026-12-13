import assert from 'node:assert/strict'
import { existsSync, readFileSync } from 'node:fs'
import { createRequire, registerHooks } from 'node:module'
import path from 'node:path'
import test from 'node:test'
import { fileURLToPath, pathToFileURL } from 'node:url'
import ts from 'typescript'

const TEST_DIR = path.dirname(fileURLToPath(import.meta.url))
const UI_DIR = path.resolve(TEST_DIR, '..')
const ROOT_DIR = path.resolve(UI_DIR, '..', '..')
const require = createRequire(import.meta.url)

registerHooks({
  resolve(specifier, context, nextResolve) {
    if (specifier === '@tauri-apps/api/core' || specifier === '@tauri-apps/api/event') {
      return { url: `stub:${specifier}`, shortCircuit: true }
    }
    if (specifier === '@mc/shared') {
      return {
        url: pathToFileURL(path.join(ROOT_DIR, 'packages', 'shared', 'src', 'index.ts')).href,
        shortCircuit: true,
      }
    }
    if ((specifier.startsWith('./') || specifier.startsWith('../')) && context.parentURL?.startsWith('file:')) {
      const parentDir = path.dirname(fileURLToPath(context.parentURL))
      const base = path.resolve(parentDir, specifier)
      for (const candidate of [`${base}.ts`, `${base}.tsx`, path.join(base, 'index.ts')]) {
        if (existsSync(candidate)) {
          return { url: pathToFileURL(candidate).href, shortCircuit: true }
        }
      }
    }
    try {
      return nextResolve(specifier, context)
    } catch {
      const parentPath = context.parentURL?.startsWith('file:') ? fileURLToPath(context.parentURL) : UI_DIR
      const resolved = require.resolve(specifier, { paths: [path.dirname(parentPath), UI_DIR, ROOT_DIR] })
      return { url: pathToFileURL(resolved).href, shortCircuit: true }
    }
  },
  load(url, context, nextLoad) {
    if (url === 'stub:@tauri-apps/api/core') {
      return {
        format: 'module',
        shortCircuit: true,
        source: `export async function invoke(cmd, args) { return globalThis.__tauriInvokeCalls.push({ cmd, args }), { cmd, args }; }
export function convertFileSrc(p) { return 'asset://' + p; }`,
      }
    }
    if (url === 'stub:@tauri-apps/api/event') {
      return {
        format: 'module',
        shortCircuit: true,
        source: `export async function listen() { return () => {}; }`,
      }
    }
    if (url.startsWith('file:') && (url.endsWith('.ts') || url.endsWith('.tsx'))) {
      const source = readFileSync(fileURLToPath(url), 'utf8')
      const { outputText } = ts.transpileModule(source, {
        compilerOptions: {
          module: ts.ModuleKind.ESNext,
          target: ts.ScriptTarget.ES2023,
          jsx: ts.JsxEmit.ReactJSX,
        },
        fileName: fileURLToPath(url),
      })
      return { format: 'module', shortCircuit: true, source: outputText }
    }
    return nextLoad(url, context)
  },
})

test('IPC invoke map matches Rust tauri commands and bridge wrapping', async () => {
  globalThis.__tauriInvokeCalls = []
  globalThis.window = globalThis

  const invokeMapSrc = readFileSync(path.join(ROOT_DIR, 'packages', 'shared', 'src', 'ipc', 'invoke-map.ts'), 'utf8')
  const libRsSrc = readFileSync(path.join(ROOT_DIR, 'src-tauri', 'src', 'lib.rs'), 'utf8')
  const channels = [...invokeMapSrc.matchAll(/'([a-zA-Z]+:[a-zA-Z]+)':\s*\{/g)].map((m) => m[1])
  const rustCommands = new Set([...libRsSrc.matchAll(/commands::([a-z0-9_]+)/g)].map((m) => m[1]))

  assert.ok(channels.length > 30)
  for (const ch of channels) {
    const cmd = ch.replace(':', '_').replace(/([A-Z])/g, '_$1').toLowerCase()
    assert.ok(rustCommands.has(cmd), `Missing Rust command '${cmd}' for IPC channel '${ch}'`)
  }

  const { initTauriBridge } = await import('../src/api/tauri-bridge.ts')
  initTauriBridge()

  await globalThis.window.launcher.invoke('settings:set', { language: 'en' })
  await globalThis.window.launcher.invoke('auth:completeMicrosoft', { deviceCode: 'd', userCode: 'u', verificationUri: 'https://example.com', expiresIn: 60, interval: 5, taskId: 't1' })
  await globalThis.window.launcher.invoke('accounts:updateSkin', { accountId: 'id-1', skinData: 'data:image/png;base64,AA==' })

  assert.deepEqual(globalThis.__tauriInvokeCalls[0], { cmd: 'settings_set', args: { patch: { language: 'en' } } })
  assert.deepEqual(globalThis.__tauriInvokeCalls[1], {
    cmd: 'auth_complete_microsoft',
    args: { req: { deviceCode: 'd', userCode: 'u', verificationUri: 'https://example.com', expiresIn: 60, interval: 5 }, taskId: 't1' },
  })
  assert.deepEqual(globalThis.__tauriInvokeCalls[2], {
    cmd: 'accounts_update_skin',
    args: { req: { accountId: 'id-1', skinData: 'data:image/png;base64,AA==' } },
  })
})

test('shared Zod schemas enforce security and numeric bounds', async () => {
  const {
    usernameSchema,
    memorySettingsSchema,
    instanceServersListRequestSchema,
    instanceContentEntrySchema,
  } = await import('@mc/shared')

  assert.equal(usernameSchema.safeParse('Steve_123').success, true)
  assert.equal(usernameSchema.safeParse('ab').success, false)
  assert.equal(usernameSchema.safeParse('bad user!').success, false)

  assert.equal(memorySettingsSchema.safeParse({ defaultMinMb: 1024, defaultMaxMb: 4096 }).success, true)
  assert.equal(memorySettingsSchema.safeParse({ defaultMinMb: 8192, defaultMaxMb: 2048 }).success, false)

  assert.equal(instanceServersListRequestSchema.safeParse({ instanceId: 'fabric-1.21' }).success, true)
  for (const bad of ['CON', '..', '.hidden', 'a/b']) {
    assert.equal(instanceServersListRequestSchema.safeParse({ instanceId: bad }).success, false, `must reject ${bad}`)
  }

  assert.equal(
    instanceContentEntrySchema.safeParse({
      provider: 'modrinth',
      projectId: 'sodium',
      versionId: 'v1',
      type: 'mod',
      fileName: 'sodium.jar',
      sha1: 'a'.repeat(40),
    }).success,
    true,
  )
  assert.equal(
    instanceContentEntrySchema.safeParse({
      provider: 'modrinth',
      projectId: 'sodium',
      versionId: 'v1',
      type: 'mod',
      fileName: 'sodium.jar',
      sha1: 'not-sha1',
    }).success,
    false,
  )
})

test('i18n dictionaries stay synchronized across keys and placeholders', async () => {
  const { en } = await import('../src/i18n/en.ts')
  const { id } = await import('../src/i18n/id.ts')

  const enKeys = Object.keys(en).sort()
  const idKeys = Object.keys(id).sort()
  assert.deepEqual(enKeys, idKeys)

  const placeholders = (text) => [...text.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort()
  for (const key of enKeys) {
    assert.deepEqual(placeholders(en[key]), placeholders(id[key]), `Placeholder mismatch on key '${key}'`)
  }
})

test('app-store skin isolation, task buffer, and launcher helpers behave deterministically', async () => {
  const {
    useAppStore,
    bufferTaskProgress,
    consumeBufferedTaskEvent,
  } = await import('../src/stores/app-store.ts')
  const { formatBytes, normalizeServerIcon, resolveActiveInstance } = await import('../src/utils/launcher-helpers.ts')

  const store = useAppStore.getState()
  store.setAccountSkinType('acc-1', 'alex')
  store.setPresetVariant('acc-1', 'alex', 'classic')
  store.setAccountCustomSkin('acc-2', 'data:image/png;base64,AA==')
  assert.equal(useAppStore.getState().accountSkinTypes['acc-1'], 'alex')
  assert.equal(useAppStore.getState().presetVariantsByAccount['acc-1']?.alex, 'classic')

  store.clearAccountSkinState('acc-1')
  assert.equal(useAppStore.getState().accountSkinTypes['acc-1'], undefined)
  assert.equal(useAppStore.getState().presetVariantsByAccount['acc-1'], undefined)
  assert.equal(useAppStore.getState().customSkinsByAccount['acc-2'], 'data:image/png;base64,AA==')

  bufferTaskProgress('task-99', { stage: 'Downloading', completed: 1, total: 2 })
  const buffered = consumeBufferedTaskEvent('task-99')
  assert.equal(buffered?.progress?.stage, 'Downloading')
  assert.equal(consumeBufferedTaskEvent('task-99'), undefined)

  assert.equal(formatBytes(0), '0 B')
  assert.equal(formatBytes(1536), '1.50 KB')
  assert.equal(normalizeServerIcon('  AAAA\r\n '), 'data:image/png;base64,AAAA')
  assert.equal(normalizeServerIcon('data:image/svg+xml;base64,AAAA'), null)
  assert.equal(
    resolveActiveInstance(
      [{ id: 'other', name: 'Other' }, { id: 'default', name: 'Default' }],
      null,
    )?.id,
    'default',
  )
})
