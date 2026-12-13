import { useEffect, useState } from 'react'
import { convertFileSrc } from '@tauri-apps/api/core'
import type { Instance } from '@mc/shared'

export function resolveActiveInstance(
  instances: Instance[],
  selectedId: string | null,
): Instance | null {
  if (instances.length === 0) return null
  if (selectedId) {
    const selected = instances.find((inst) => inst.id === selectedId)
    if (selected) return selected
  }
  return instances.find((inst) => inst.id === 'default') ?? instances[0] ?? null
}

export function formatLoaderBadge(instance: Instance): string {
  if (instance.loader.type === 'vanilla') {
    return 'Vanilla'
  }
  return instance.loader.version
    ? `${instance.loader.type.toUpperCase()} ${instance.loader.version}`
    : instance.loader.type.toUpperCase()
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) {
    return '0 B'
  }
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  let value = bytes
  let unit = 0
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024
    unit += 1
  }
  const digits = unit === 0 ? 0 : value >= 10 ? 1 : 2
  return `${value.toFixed(digits)} ${units[unit]}`
}

export function screenshotSrc(filePath: string): string {
  try {
    return convertFileSrc(filePath)
  } catch {
    return filePath
  }
}

export function normalizeServerIcon(raw: string | null | undefined): string | null {
  if (!raw) return null
  const clean = raw.replace(/[\r\n]/g, '').trim()
  if (!clean) return null
  const lower = clean.toLowerCase()
  if (lower.startsWith('data:')) {
    const allowed =
      lower.startsWith('data:image/png;base64,') ||
      lower.startsWith('data:image/jpeg;base64,') ||
      lower.startsWith('data:image/jpg;base64,') ||
      lower.startsWith('data:image/webp;base64,') ||
      lower.startsWith('data:image/gif;base64,')
    return allowed ? clean : null
  }
  return `data:image/png;base64,${clean}`
}

export function useDebouncedValue<T>(value: T, delayMs: number): T {
  const [debounced, setDebounced] = useState(value)

  useEffect(() => {
    const timer = window.setTimeout(() => setDebounced(value), delayMs)
    return () => window.clearTimeout(timer)
  }, [value, delayMs])

  return debounced
}
