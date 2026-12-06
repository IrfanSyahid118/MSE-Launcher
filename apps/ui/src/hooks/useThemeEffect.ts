import { useEffect } from 'react'
import type { Settings } from '@mc/shared'

/**
 * Menerapkan tema ke <html> dan mengikuti perubahan tema OS saat mode
 * `system`. nativeTheme di main process sudah diset dari settings, jadi
 * matchMedia di renderer otomatis mengikuti.
 */
export function useThemeEffect(settings: Settings | undefined): void {
  const mode = settings?.theme.mode
  const reduceTransparency = settings?.theme.reduceTransparency
  const reduceMotion = settings?.theme.reduceMotion

  useEffect(() => {
    if (mode === undefined || reduceTransparency === undefined || reduceMotion === undefined) {
      return
    }
    const root = document.documentElement
    const media = window.matchMedia('(prefers-color-scheme: dark)')

    const apply = (): void => {
      const resolved = mode === 'system' ? (media.matches ? 'dark' : 'light') : mode
      root.dataset['theme'] = resolved
      root.dataset['transparency'] = reduceTransparency ? 'reduced' : 'full'
      root.dataset['motion'] = reduceMotion ? 'reduced' : 'full'
    }

    apply()

    if (mode !== 'system') {
      return
    }
    media.addEventListener('change', apply)
    return () => {
      media.removeEventListener('change', apply)
    }
  }, [mode, reduceTransparency, reduceMotion])
}
