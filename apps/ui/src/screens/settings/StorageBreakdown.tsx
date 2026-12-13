import { useMemo } from 'react'
import type { ReactNode } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { FolderOpen, RefreshCw } from 'lucide-react'
import { useI18n } from '../../i18n'
import type { MessageKey } from '../../i18n'
import { errorMessage, invoke } from '../../api/launcher'
import { useDownloadCacheStats, useStorageOverview } from '../../api/queries'
import { registerCleanupTask } from '../../api/task-registration'
import { useAppStore } from '../../stores/app-store'
import { GlassButton } from '../../components/GlassButton/GlassButton'
import { formatBytes } from '../../utils/launcher-helpers'
import styles from './SettingsPanels.module.css'

const ITEM_ORDER = [
  'instances',
  'assets',
  'libraries',
  'runtimes',
  'versions',
  'cache',
  'temp',
  'logs',
  'skins',
  'exports',
  'webview',
  'other',
] as const

const ITEM_COLORS: Record<string, string> = {
  instances: '#3b82f6',
  assets: '#22c55e',
  libraries: '#eab308',
  runtimes: '#f97316',
  versions: '#a855f7',
  cache: '#06b6d4',
  temp: '#ef4444',
  logs: '#64748b',
  skins: '#ec4899',
  exports: '#14b8a6',
  webview: '#8b5cf6',
  other: '#94a3b8',
}

function itemLabel(id: string): MessageKey {
  return `settings.storage.${id}` as MessageKey
}

export function StorageBreakdown(): ReactNode {
  const { t } = useI18n()
  const queryClient = useQueryClient()
  const overview = useStorageOverview()
  const cacheStats = useDownloadCacheStats()
  const cleanupTaskId = useAppStore((state) => state.cleanupTaskId)
  const cleanupStarting = useAppStore((state) => state.cleanupStarting)
  const setCleanupStarting = useAppStore((state) => state.setCleanupStarting)
  const pushToast = useAppStore((state) => state.pushToast)
  const isCleaning = Boolean(cleanupTaskId) || cleanupStarting

  const items = useMemo(() => {
    const known = new Map((overview.data?.items ?? []).map((item) => [item.id, item]))
    return ITEM_ORDER.map(
      (id) => known.get(id) ?? { id, bytes: 0, files: 0 },
    )
  }, [overview.data])

  const totalBytes = overview.data?.totalBytes ?? 0
  const totalFiles = overview.data?.totalFiles ?? 0
  const positiveItems = items.filter((item) => item.bytes > 0)

  const openDataFolder = (): void => {
    void invoke('storage:openData', undefined).catch((error: unknown) => {
      pushToast(errorMessage(error, t('error.unknown')), 'error')
    })
  }

  const handleQuickCleanup = async (): Promise<void> => {
    const store = useAppStore.getState()
    if (store.cleanupTaskId || store.cleanupStarting) return
    setCleanupStarting(true)
    try {
      const res = await invoke('downloads:cleanup', undefined)
      registerCleanupTask(res.taskId, t, queryClient)
    } catch (error) {
      pushToast(errorMessage(error, t('error.unknown')), 'error')
    } finally {
      setCleanupStarting(false)
    }
  }

  return (
    <>
      {overview.isLoading && !overview.data ? (
        <p className={styles.mutedText}>{t('settings.storage.loading')}</p>
      ) : overview.isError ? (
        <p className={styles.errorText}>
          {errorMessage(overview.error, t('settings.storage.error'))}
        </p>
      ) : (
        <>
          <div className={styles.storageSummary}>
            <div className={styles.storageTotalBlock}>
              <span className={styles.storageTotal}>{formatBytes(totalBytes)}</span>
              <span className={styles.storageTotalHint}>
                {t('settings.storage.total')} · {t('settings.storage.files', { files: totalFiles })}
              </span>
            </div>
            <div className={styles.storageActions}>
              <GlassButton
                size="sm"
                variant="ghost"
                icon={<RefreshCw size={13} aria-hidden />}
                disabled={overview.isFetching}
                onClick={() => void overview.refetch()}
                data-testid="storage-recount"
              >
                {t('settings.storage.recalc')}
              </GlassButton>
              <GlassButton
                size="sm"
                variant="ghost"
                icon={<FolderOpen size={13} aria-hidden />}
                onClick={openDataFolder}
                data-testid="storage-open-data"
              >
                {t('settings.storage.openData')}
              </GlassButton>
            </div>
          </div>

          <div
            className={styles.distributionBar}
            role="img"
            aria-label={`${t('settings.storage.breakdown')}: ${formatBytes(totalBytes)}`}
          >
            {positiveItems.map((item) => (
              <span
                key={item.id}
                className={styles.distributionSegment}
                style={{
                  width: `${totalBytes > 0 ? (item.bytes / totalBytes) * 100 : 0}%`,
                  backgroundColor: ITEM_COLORS[item.id] ?? ITEM_COLORS.other,
                }}
                title={`${t(itemLabel(item.id))}: ${formatBytes(item.bytes)}`}
              />
            ))}
          </div>

          <ul className={styles.storageLegend} data-testid="storage-legend">
            {items.map((item) => (
              <li key={item.id} className={styles.storageLegendItem}>
                <span
                  className={styles.legendDot}
                  style={{ backgroundColor: ITEM_COLORS[item.id] ?? ITEM_COLORS.other }}
                  aria-hidden
                />
                <span className={styles.legendName}>{t(itemLabel(item.id))}</span>
                <span className={styles.legendFiles}>
                  {t('settings.storage.files', { files: item.files })}
                </span>
                <span className={styles.legendValue}>{formatBytes(item.bytes)}</span>
              </li>
            ))}
          </ul>
        </>
      )}

      <div className={styles.divider} />

      <div className={styles.subCardRow}>
        <div className={styles.subCardLeft}>
          <div>
            <div className={styles.fieldLabel}>{t('settings.launcherCaches')}</div>
            <p className={styles.rowHint}>{t('settings.launcherCachesHint')}</p>
            {cacheStats.isError ? (
              <p className={styles.errorText}>
                {errorMessage(cacheStats.error, t('error.unknown'))}
              </p>
            ) : (
              <p className={styles.cacheEstimateText}>
                {cacheStats.isLoading
                  ? t('settings.cacheEstimating')
                  : (cacheStats.data?.files ?? 0) === 0
                    ? t('settings.cacheEmpty')
                    : t('settings.cacheEstimate', {
                        mb: ((cacheStats.data?.bytes ?? 0) / (1024 * 1024)).toFixed(1),
                        files: cacheStats.data?.files ?? 0,
                      })}
              </p>
            )}
          </div>
        </div>

        <div className={styles.cacheActions}>
          <GlassButton
            size="sm"
            variant="ghost"
            icon={<RefreshCw size={13} aria-hidden />}
            disabled={cacheStats.isFetching || isCleaning}
            onClick={() => void cacheStats.refetch()}
          >
            {t('settings.cacheRecount')}
          </GlassButton>
          <GlassButton
            size="sm"
            variant="ghost"
            disabled={isCleaning}
            onClick={() => void handleQuickCleanup()}
          >
            {isCleaning ? t('settings.clearing') : t('settings.storage.quickCleanup')}
          </GlassButton>
        </div>
      </div>
    </>
  )
}
