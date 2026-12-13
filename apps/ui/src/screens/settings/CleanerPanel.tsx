import { useEffect, useMemo, useState } from 'react'
import type { ReactNode } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { RefreshCw, ShieldCheck, Trash2, TriangleAlert } from 'lucide-react'
import { useI18n } from '../../i18n'
import type { MessageKey } from '../../i18n'
import { errorMessage, invoke } from '../../api/launcher'
import { useCleanerScan } from '../../api/queries'
import { registerCleanupTask } from '../../api/task-registration'
import { useAppStore } from '../../stores/app-store'
import { GlassButton } from '../../components/GlassButton/GlassButton'
import { GlassDialog } from '../../components/GlassDialog/GlassDialog'
import { formatBytes } from '../../utils/launcher-helpers'
import styles from './SettingsPanels.module.css'

const DAY_OPTIONS = [7, 30] as const

function categoryLabel(id: string): MessageKey {
  return `settings.cleaner.category.${id}` as MessageKey
}

function categoryDescription(id: string): MessageKey {
  return `settings.cleaner.desc.${id}` as MessageKey
}

export function CleanerPanel(): ReactNode {
  const { t } = useI18n()
  const queryClient = useQueryClient()
  const cleanupTaskId = useAppStore((state) => state.cleanupTaskId)
  const cleanupStarting = useAppStore((state) => state.cleanupStarting)
  const setCleanupStarting = useAppStore((state) => state.setCleanupStarting)
  const pushToast = useAppStore((state) => state.pushToast)

  const [olderThanDays, setOlderThanDays] = useState<number>(7)
  const [scanEnabled, setScanEnabled] = useState(false)
  const [selectedIds, setSelectedIds] = useState<Set<string>>(() => new Set())
  const [expandedIds, setExpandedIds] = useState<Set<string>>(() => new Set())
  const [confirmOpen, setConfirmOpen] = useState(false)

  const scan = useCleanerScan(olderThanDays, scanEnabled)
  const isCleaning = cleanupTaskId !== null || cleanupStarting

  const categories = useMemo(
    () =>
      (scan.data ?? []).filter(
        (category) => category.bytes > 0 || category.files > 0 || category.disabledReason,
      ),
    [scan.data],
  )

  useEffect(() => {
    if (!scan.data) return
    const available = scan.data.filter(
      (category) =>
        !category.disabledReason && (category.bytes > 0 || category.files > 0),
    )
    const availableIds = new Set(available.map((category) => category.id))
    setSelectedIds((previous) => {
      const next = new Set([...previous].filter((id) => availableIds.has(id)))
      if (next.size === 0) {
        return new Set(
          available
            .filter((category) => category.risk === 'safe')
            .map((category) => category.id),
        )
      }
      return next.size === previous.size ? previous : next
    })
  }, [scan.data])

  const selectedCategories = categories.filter((category) => selectedIds.has(category.id))
  const selectedBytes = selectedCategories.reduce((sum, category) => sum + category.bytes, 0)
  const selectedFiles = selectedCategories.reduce((sum, category) => sum + category.files, 0)
  const immediateBytes = selectedCategories
    .filter((category) => !category.appliesOnRestart)
    .reduce((sum, category) => sum + category.bytes, 0)
  const immediateFiles = selectedCategories
    .filter((category) => !category.appliesOnRestart)
    .reduce((sum, category) => sum + category.files, 0)
  const restartBytes = selectedBytes - immediateBytes
  const restartFiles = selectedFiles - immediateFiles
  const hasRestartSelected = restartBytes > 0 || restartFiles > 0
  const hasReviewSelected = selectedCategories.some((category) => category.risk === 'review')

  const handleScan = (): void => {
    if (scanEnabled) {
      void scan.refetch()
    } else {
      setScanEnabled(true)
    }
  }

  const handleDaysChange = (days: number): void => {
    setOlderThanDays(days)
  }

  const toggleCategory = (id: string): void => {
    setSelectedIds((previous) => {
      const next = new Set(previous)
      if (next.has(id)) {
        next.delete(id)
      } else {
        next.add(id)
      }
      return next
    })
  }

  const toggleExpanded = (id: string): void => {
    setExpandedIds((previous) => {
      const next = new Set(previous)
      if (next.has(id)) {
        next.delete(id)
      } else {
        next.add(id)
      }
      return next
    })
  }

  const selectSafe = (): void => {
    setSelectedIds(
      new Set(
        categories
          .filter((category) => category.risk === 'safe' && !category.disabledReason)
          .map((category) => category.id),
      ),
    )
  }

  const selectAll = (): void => {
    setSelectedIds(
      new Set(
        categories
          .filter((category) => !category.disabledReason)
          .map((category) => category.id),
      ),
    )
  }

  const clearSelection = (): void => {
    setSelectedIds(new Set())
  }

  const handleRun = async (): Promise<void> => {
    const store = useAppStore.getState()
    if (store.cleanupTaskId !== null || store.cleanupStarting) return
    if (selectedIds.size === 0) {
      pushToast(t('settings.cleaner.nothingSelected'), 'error')
      return
    }
    setConfirmOpen(false)
    setCleanupStarting(true)
    try {
      const res = await invoke('cleaner:run', {
        ids: [...selectedIds],
        olderThanDays,
      })
      registerCleanupTask(res.taskId, t, queryClient)
    } catch (error) {
      pushToast(errorMessage(error, t('error.unknown')), 'error')
    } finally {
      setCleanupStarting(false)
    }
  }

  return (
    <>
      <p className={styles.cleanerIntro}>{t('settings.cleaner.intro')}</p>

      <div className={styles.cleanerControls}>
        <div className={styles.controlGroup}>
          <label className={styles.controlLabel} htmlFor="cleaner-age">
            {t('settings.cleaner.olderThan')}
          </label>
          <select
            id="cleaner-age"
            className={styles.compactSelect}
            value={olderThanDays}
            onChange={(event) => handleDaysChange(Number(event.target.value))}
          >
            {DAY_OPTIONS.map((days) => (
              <option key={days} value={days}>
                {days === 7 ? t('settings.cleaner.days7') : t('settings.cleaner.days30')}
              </option>
            ))}
          </select>
        </div>
        <GlassButton
          size="sm"
          variant="primary"
          icon={
            scan.isFetching ? <RefreshCw size={13} className={styles.spin} aria-hidden /> : <RefreshCw size={13} aria-hidden />
          }
          disabled={scan.isFetching || isCleaning}
          onClick={handleScan}
          data-testid="cleaner-scan-btn"
        >
          {scan.isFetching
            ? t('settings.cleaner.scanning')
            : scanEnabled
              ? t('settings.cleaner.rescan')
              : t('settings.cleaner.scan')}
        </GlassButton>
      </div>

      {!scanEnabled ? (
        <p className={styles.emptyState}>{t('settings.cleaner.idle')}</p>
      ) : scan.isLoading ? (
        <p className={styles.mutedText}>{t('settings.cleaner.scanning')}</p>
      ) : scan.isError ? (
        <p className={styles.errorText}>
          {errorMessage(scan.error, t('error.unknown'))}
        </p>
      ) : categories.length === 0 ? (
        <p className={styles.emptyState}>{t('settings.cleaner.empty')}</p>
      ) : (
        <>
          <div className={styles.cleanerSummary}>
            <span className={styles.selectedTotal}>
              {hasRestartSelected
                ? t('settings.cleaner.selectedTotalMixed', {
                    size: formatBytes(immediateBytes),
                    files: immediateFiles,
                    restartSize: formatBytes(restartBytes),
                    restartFiles,
                  })
                : t('settings.cleaner.selectedTotal', {
                    size: formatBytes(selectedBytes),
                    files: selectedFiles,
                  })}
            </span>
            <div className={styles.cleanerActions}>
              <GlassButton size="sm" variant="ghost" onClick={selectSafe}>
                {t('settings.cleaner.selectSafe')}
              </GlassButton>
              <GlassButton size="sm" variant="ghost" onClick={selectAll}>
                {t('settings.cleaner.selectAll')}
              </GlassButton>
              <GlassButton size="sm" variant="ghost" onClick={clearSelection}>
                {t('settings.cleaner.clearSelection')}
              </GlassButton>
              <GlassButton
                size="sm"
                variant="danger"
                icon={<Trash2 size={13} aria-hidden />}
                disabled={selectedIds.size === 0 || isCleaning}
                onClick={() => setConfirmOpen(true)}
                data-testid="cleaner-clean-btn"
              >
                {isCleaning ? t('settings.cleaner.cleaning') : t('settings.cleaner.cleanSelected')}
              </GlassButton>
            </div>
          </div>

          <div className={styles.categoryList} data-testid="cleaner-categories">
            {categories.map((category) => {
              const selected = selectedIds.has(category.id)
              const expanded = expandedIds.has(category.id)
              const disabled = Boolean(category.disabledReason) || isCleaning
              return (
                <div
                  key={category.id}
                  className={`${styles.categoryRow} ${selected ? styles.categoryRowSelected : ''}`}
                >
                  <input
                    type="checkbox"
                    className={styles.categoryCheckbox}
                    checked={selected}
                    disabled={disabled}
                    aria-label={t(categoryLabel(category.id))}
                    onChange={() => toggleCategory(category.id)}
                  />
                  <div className={styles.categoryBody}>
                    <div className={styles.categoryTop}>
                      <span className={styles.categoryName}>
                        {t(categoryLabel(category.id))}
                      </span>
                      <span
                        className={`${styles.riskBadge} ${
                          category.risk === 'safe' ? styles.riskSafe : styles.riskReview
                        }`}
                      >
                        {category.risk === 'safe'
                          ? t('settings.cleaner.risk.safe')
                          : t('settings.cleaner.risk.review')}
                      </span>
                      <span className={styles.categorySize}>
                        {formatBytes(category.bytes)}
                      </span>
                    </div>
                    <p className={styles.categoryDesc}>
                      {t(categoryDescription(category.id))}
                    </p>
                    {category.disabledReason ? (
                      <p className={styles.disabledReason}>
                        {t('settings.cleaner.disabled', { reason: category.disabledReason })}
                      </p>
                    ) : (
                      <div className={styles.categoryMeta}>
                        <span>{t('settings.cleaner.files', { files: category.files })}</span>
                        {category.appliesOnRestart ? (
                          <span>{t('settings.cleaner.appliesOnRestart')}</span>
                        ) : null}
                        {category.entries.length > 0 ? (
                          <button
                            type="button"
                            className={styles.expandBtn}
                            aria-expanded={expanded}
                            aria-controls={`cleaner-entries-${category.id}`}
                            onClick={() => toggleExpanded(category.id)}
                          >
                            {expanded
                              ? t('settings.cleaner.collapse')
                              : t('settings.cleaner.expand')}
                          </button>
                        ) : null}
                      </div>
                    )}
                    {expanded && category.entries.length > 0 ? (
                      <ul
                        id={`cleaner-entries-${category.id}`}
                        className={styles.entriesList}
                      >
                        {category.entries.map((entry, idx) => (
                          <li key={`${entry.label}-${idx}`} className={styles.entryItem}>
                            <span className={styles.entryLabel} title={entry.label}>
                              {entry.label}
                            </span>
                            <span className={styles.entryBytes}>
                              {formatBytes(entry.bytes)}
                            </span>
                          </li>
                        ))}
                      </ul>
                    ) : null}
                  </div>
                </div>
              )
            })}
          </div>
        </>
      )}

      <GlassDialog
        open={confirmOpen}
        onOpenChange={setConfirmOpen}
        title={t('settings.cleaner.confirmTitle')}
        closeLabel={t('common.close')}
        size="sm"
        footer={
          <>
            <GlassButton variant="ghost" onClick={() => setConfirmOpen(false)}>
              {t('common.cancel')}
            </GlassButton>
            <GlassButton
              variant="danger"
              disabled={isCleaning}
              onClick={() => void handleRun()}
              data-testid="cleaner-confirm-btn"
            >
              {t('settings.cleaner.confirm')}
            </GlassButton>
          </>
        }
      >
        <div className={styles.confirmBody}>
          {immediateFiles > 0 ? (
            <p className={styles.confirmSummary}>
              {t('settings.cleaner.confirmBody', {
                files: immediateFiles,
                size: formatBytes(immediateBytes),
              })}
            </p>
          ) : null}
          {hasRestartSelected ? (
            <p className={styles.confirmDeferred}>
              <RefreshCw size={15} aria-hidden />
              <span>
                {t('settings.cleaner.confirmDeferred', {
                  files: restartFiles,
                  size: formatBytes(restartBytes),
                })}
              </span>
            </p>
          ) : null}
          {hasReviewSelected ? (
            <p className={styles.confirmWarning}>
              <TriangleAlert size={15} aria-hidden />
              <span>{t('settings.cleaner.confirmReview')}</span>
            </p>
          ) : (
            <p className={styles.confirmSafe}>
              <ShieldCheck size={15} aria-hidden />
              <span>{t('settings.cleaner.confirmSafe')}</span>
            </p>
          )}
        </div>
      </GlassDialog>
    </>
  )
}
