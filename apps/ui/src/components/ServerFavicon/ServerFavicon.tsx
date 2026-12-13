import { useEffect, useState } from 'react'
import type { ReactNode } from 'react'
import { Server } from 'lucide-react'
import { normalizeServerIcon } from '../../utils/launcher-helpers'

export interface ServerFaviconProps {
  icon?: string | null | undefined
  size?: number
  fallbackSize?: number
  className?: string | undefined
}

/** Menampilkan ikon server asli (PNG base64) dengan fallback aman ke ikon Server generik bila gagal dimuat. */
export function ServerFavicon({
  icon,
  size = 38,
  fallbackSize = 18,
  className,
}: ServerFaviconProps): ReactNode {
  const src = normalizeServerIcon(icon)
  const [failedSrc, setFailedSrc] = useState<string | null>(null)

  useEffect(() => {
    setFailedSrc(null)
  }, [src])

  if (!src || failedSrc === src) {
    return <Server size={fallbackSize} aria-hidden />
  }

  return (
    <img
      src={src}
      alt=""
      width={size}
      height={size}
      className={className}
      onError={() => setFailedSrc(src)}
    />
  )
}
