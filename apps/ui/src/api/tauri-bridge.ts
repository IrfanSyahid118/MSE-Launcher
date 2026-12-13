import { invoke as tauriInvoke } from '@tauri-apps/api/core'
import { listen as tauriListen } from '@tauri-apps/api/event'

function channelToCommand(channel: string): string {
  return channel
    .replace(':', '_')
    .replace(/([A-Z])/g, '_$1')
    .toLowerCase()
}

const REQ_WRAPPED_CHANNELS = new Set([
  'instances:create',
  'instances:update',
  'loaders:versions',
  'accounts:updateSkin',
  'accounts:syncMinecraft',
  'accounts:setActiveCape',
  'content:search',
  'content:project',
  'content:versions',
  'content:plan',
  'content:install',
  'content:remove',
  'content:toggle',
  'content:installModpack',
  'servers:add',
  'servers:remove',
  'servers:edit',
  'servers:ping',
])

interface TauriErrorPayload {
  code?: string
  message?: string
  retryable?: boolean
  details?: Record<string, unknown>
}

export function initTauriBridge(): void {
  const isTauri =
    typeof window !== 'undefined' &&
    ('__TAURI_INTERNALS__' in window || '__TAURI__' in window)

  if (isTauri || !window.launcher) {
    window.launcher = {
      invoke: async (channel: string, request: unknown) => {
        try {
          const commandName = channelToCommand(channel)
          let args: Record<string, unknown> = {}
          if (request !== null && typeof request === 'object' && !Array.isArray(request)) {
            if (channel === 'settings:set') {
              args = { patch: request }
            } else if (channel === 'auth:completeMicrosoft') {
              const { taskId, ...deviceCode } = request as Record<string, unknown>
              args = {
                req: deviceCode,
                ...(taskId !== undefined ? { taskId } : {}),
              }
            } else if (REQ_WRAPPED_CHANNELS.has(channel)) {
              args = { req: request }
            } else {
              args = request as Record<string, unknown>
            }
          } else if (request !== undefined && request !== null) {
            args = { request }
          }

          const data = await tauriInvoke(commandName, args)
          return { ok: true, data }
        } catch (err: unknown) {
          const tErr = err && typeof err === 'object' ? (err as TauriErrorPayload) : null
          return {
            ok: false,
            error: {
              code: tErr?.code ?? 'INTERNAL',
              message: tErr?.message ?? String(err),
              ...(tErr?.retryable === undefined ? {} : { retryable: tErr.retryable }),
              details: tErr?.details,
            },
          }
        }
      },
      on: (channel: string, callback: (payload: unknown) => void) => {
        let disposed = false
        let unlistenFn: (() => void) | null = null
        if (isTauri) {
          void tauriListen(channel, (event) => {
            if (!disposed) {
              callback(event.payload)
            }
          })
            .then((unlisten) => {
              if (disposed) {
                try {
                  unlisten()
                } catch {
                }
              } else {
                unlistenFn = unlisten
              }
            })
            .catch((err) => {
              console.warn(`[tauri-bridge] Gagal listen channel ${channel}:`, err)
            })
        }
        return () => {
          disposed = true
          if (unlistenFn) {
            const fn = unlistenFn
            unlistenFn = null
            try {
              fn()
            } catch {
            }
          }
        }
      },
    } as unknown as typeof window.launcher
  }
}
