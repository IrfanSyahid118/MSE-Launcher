import { useState } from 'react'
import type { ReactNode } from 'react'
import type { InstanceContentEntry } from '@mc/shared'
import {
  contentEntryIconKey,
  useContentProject,
  useInstanceContentIcons,
} from '../../api/queries'

export interface ContentEntryIconProps {
  entry: InstanceContentEntry
  instanceId?: string | null | undefined
  size?: number
  fallback: ReactNode
}

function isSafeFallbackProjectId(projectId: string | null): projectId is string {
  if (!projectId) {
    return false
  }
  return (
    !projectId.includes('/') &&
    !projectId.includes('\\') &&
    !/\.(jar|zip|disabled)$/i.test(projectId)
  )
}

/** Menampilkan ikon asli proyek (mod, resource pack, shader, datapack) dengan fallback aman. */
export function ContentEntryIcon({
  entry,
  instanceId = null,
  size = 38,
  fallback,
}: ContentEntryIconProps): ReactNode {
  const [failedUrl, setFailedUrl] = useState<string | null>(null)
  const batchIconsQuery = useInstanceContentIcons(instanceId)
  const batchIconUrl = batchIconsQuery.data?.[contentEntryIconKey(entry)]?.trim() || null

  const projectId = entry.projectId?.trim() || null
  const shouldFetchSingle =
    !batchIconUrl &&
    (!instanceId || batchIconsQuery.isError || batchIconsQuery.isFetched) &&
    isSafeFallbackProjectId(projectId)
  const projectQuery = useContentProject(
    entry.provider,
    shouldFetchSingle ? projectId : null,
  )
  const iconUrl = batchIconUrl || projectQuery.data?.iconUrl?.trim() || null

  if (!iconUrl || failedUrl === iconUrl) {
    return fallback
  }

  return (
    <img
      src={iconUrl}
      alt=""
      width={size}
      height={size}
      loading="lazy"
      decoding="async"
      style={{
        width: '100%',
        height: '100%',
        objectFit: 'cover',
        borderRadius: 'inherit',
        display: 'block',
      }}
      onError={() => setFailedUrl(iconUrl)}
    />
  )
}
