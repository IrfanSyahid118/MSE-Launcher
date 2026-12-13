import { Suspense, lazy, useEffect, useRef, useState } from 'react'
import type { ReactNode } from 'react'
import { useLocation, useNavigate } from 'react-router'
import { getVersion } from '@tauri-apps/api/app'
import {
  Camera,
  FolderOpen,
  Globe,
  MoreVertical,
  Plus,
  Settings,
  Settings2,
  Terminal,
  UserRound,
} from 'lucide-react'
import { DropdownMenu } from 'radix-ui'
import { useI18n } from '../../i18n'
import { errorMessage, invoke } from '../../api/launcher'
import { useInstances } from '../../api/queries'
import { useAppStore } from '../../stores/app-store'
import { InstanceIcon } from '../InstanceIcon/InstanceIcon'
import styles from './GlassSidebar.module.css'

const CreateInstanceDialog = lazy(() =>
  import('../CreateInstanceDialog/CreateInstanceDialog').then((m) => ({
    default: m.CreateInstanceDialog,
  })),
)

const FALLBACK_VERSION_LABEL = '1.3.0-beta'
const GITHUB_URL = 'https://github.com/IrfanSyahid118/MSE-Launcher'

/**
 * Rail instance kiri dengan ekspansi hover halus (floating glass drawer tanpa menggeser layout).
 */
export function GlassSidebar(): ReactNode {
  const { t } = useI18n()
  const navigate = useNavigate()
  const location = useLocation()
  const instancesQuery = useInstances()
  const instances = instancesQuery.data ?? []

  const selectedInstanceId = useAppStore((state) => state.selectedInstanceId)
  const setSelectedInstance = useAppStore((state) => state.setSelectedInstance)
  const launchInstanceId = useAppStore((state) => state.launchInstanceId)
  const launchTaskId = useAppStore((state) => state.launchTaskId)
  const isGameRunning = useAppStore((state) => state.isGameRunning)
  const sidebarExpanded = useAppStore((state) => state.sidebarExpanded)
  const settingsOpen = useAppStore((state) => state.settingsOpen)
  const openSettingsModal = useAppStore((state) => state.openSettingsModal)
  const pushToast = useAppStore((state) => state.pushToast)

  const [hovered, setHovered] = useState(false)
  const [appVersionLabel, setAppVersionLabel] = useState(FALLBACK_VERSION_LABEL)

  useEffect(() => {
    let active = true
    void invoke('system:appVersion', undefined)
      .then((ver) => (ver ? ver : getVersion()))
      .catch(() => getVersion())
      .then((ver) => {
        if (active && ver) setAppVersionLabel(ver)
      })
      .catch(() => {})
    return () => {
      active = false
    }
  }, [])
  const [openMenuInstanceId, setOpenMenuInstanceId] = useState<string | null>(null)
  const [createDialogOpen, setCreateDialogOpen] = useState(false)
  const closeTimerRef = useRef<number | null>(null)

  const isExpanded = hovered || sidebarExpanded || openMenuInstanceId !== null

  useEffect(() => {
    return () => {
      if (closeTimerRef.current !== null) {
        window.clearTimeout(closeTimerRef.current)
      }
    }
  }, [])

  const handleMouseEnter = (): void => {
    if (closeTimerRef.current !== null) {
      window.clearTimeout(closeTimerRef.current)
      closeTimerRef.current = null
    }
    setHovered(true)
  }

  const handleMouseLeave = (): void => {
    if (closeTimerRef.current !== null) {
      window.clearTimeout(closeTimerRef.current)
    }
    closeTimerRef.current = window.setTimeout(() => {
      setHovered(false)
      closeTimerRef.current = null
    }, 95)
  }

  const activeInstanceId =
    instances.find((inst) => inst.id === selectedInstanceId)?.id ??
    instances.find((inst) => inst.id === 'default')?.id ??
    instances[0]?.id ??
    null

  const handleSelectInstance = (id: string): void => {
    setSelectedInstance(id)
    if (
      location.pathname !== '/' &&
      !location.pathname.startsWith('/browse') &&
      !location.pathname.startsWith('/servers')
    ) {
      navigate('/')
    }
  }

  return (
    <div className={styles.railSlot}>
      <nav
        className={`${styles.sidebar} ${isExpanded ? styles.sidebarExpanded : ''}`}
        aria-label={t('nav.instances')}
        onMouseEnter={handleMouseEnter}
        onMouseLeave={handleMouseLeave}
        onFocusCapture={handleMouseEnter}
        onBlurCapture={(event) => {
          if (!event.currentTarget.contains(event.relatedTarget)) {
            handleMouseLeave()
          }
        }}
      >
        <div className={styles.topSection}>
          <button
            type="button"
            className={styles.addBtn}
            onClick={() => setCreateDialogOpen(true)}
            aria-label={t('home.newInstance')}
            title={t('home.newInstance')}
            data-testid="rail-add-instance"
          >
            <span className={styles.iconCell} aria-hidden>
              <Plus size={18} strokeWidth={2.2} />
            </span>
            <span className={styles.label}>{t('sidebar.addInstance')}</span>
          </button>

          <div className={styles.instanceList} role="list">
            {instances.map((inst) => {
              const isSelected = inst.id === activeInstanceId
              const running = Boolean(isGameRunning && launchInstanceId === inst.id)
              const launching = Boolean(launchTaskId && launchInstanceId === inst.id && !running)
              const statusLabel = running
                ? t('home.running')
                : launching
                  ? t('home.launching')
                  : t('sidebar.ready')

              return (
                <div
                  key={inst.id}
                  role="listitem"
                  className={`${styles.instanceRow} ${isSelected ? styles.instanceRowActive : ''}`}
                >
                  <button
                    type="button"
                    className={styles.instanceBtn}
                    onClick={() => handleSelectInstance(inst.id)}
                    aria-current={isSelected ? 'true' : undefined}
                    title={inst.name}
                    data-testid={`rail-instance-${inst.id}`}
                  >
                    <span className={styles.iconCell}>
                      <InstanceIcon instance={inst} size={32} className={styles.instanceAvatar} />
                    </span>
                    <span className={styles.instanceMeta}>
                      <span className={styles.instanceName}>{inst.name}</span>
                      <span className={styles.instanceStatus}>
                        <span
                          className={`${styles.statusDot} ${running || launching ? styles.statusDotBusy : ''}`}
                          aria-hidden
                        />
                        <span>{statusLabel}</span>
                      </span>
                    </span>
                  </button>

                  {isExpanded ? (
                    <DropdownMenu.Root
                      open={openMenuInstanceId === inst.id}
                      onOpenChange={(open) => setOpenMenuInstanceId(open ? inst.id : null)}
                    >
                      <DropdownMenu.Trigger asChild>
                        <button
                          type="button"
                          className={styles.instanceMenuTrigger}
                          aria-label={`${t('instances.detail')} ${inst.name}`}
                          onClick={(e) => e.stopPropagation()}
                        >
                          <MoreVertical size={14} aria-hidden />
                        </button>
                      </DropdownMenu.Trigger>
                      <DropdownMenu.Portal>
                        <DropdownMenu.Content
                          className={styles.menuContent}
                          side="right"
                          align="start"
                          sideOffset={6}
                        >
                          <DropdownMenu.Item
                            className={styles.menuItem}
                            onSelect={() => navigate(`/instances/${inst.id}`)}
                          >
                            <Settings2 size={14} aria-hidden />
                            <span>{t('instances.detail')}</span>
                          </DropdownMenu.Item>
                          <DropdownMenu.Item
                            className={styles.menuItem}
                            onSelect={() => {
                              void invoke('instances:openFolder', { id: inst.id }).catch((err) =>
                                pushToast(errorMessage(err, t('error.unknown')), 'error'),
                              )
                            }}
                          >
                            <FolderOpen size={14} aria-hidden />
                            <span>{t('instances.openFolder')}</span>
                          </DropdownMenu.Item>
                        </DropdownMenu.Content>
                      </DropdownMenu.Portal>
                    </DropdownMenu.Root>
                  ) : null}
                </div>
              )
            })}
          </div>
        </div>

        <div className={styles.footer}>
          <div className={styles.divider} role="presentation" />

          <button
            type="button"
            className={`${styles.utilBtn} ${location.pathname.startsWith('/screenshots') ? styles.utilBtnActive : ''}`}
            onClick={() => navigate('/screenshots')}
            aria-label={t('nav.screenshots')}
            title={t('nav.screenshots')}
            data-testid="nav-screenshots"
          >
            <span className={styles.iconCell} aria-hidden>
              <Camera size={17} />
            </span>
            <span className={styles.label}>{t('nav.screenshots')}</span>
          </button>

          <button
            type="button"
            className={`${styles.utilBtn} ${location.pathname.startsWith('/console') ? styles.utilBtnActive : ''}`}
            onClick={() => navigate('/console')}
            aria-label={t('nav.console')}
            title={t('nav.console')}
            data-testid="nav-console"
          >
            <span className={styles.iconCell} aria-hidden>
              <span className={styles.iconBadgeWrap}>
                <Terminal size={17} />
                {isGameRunning ? <span className={styles.liveDot} /> : null}
              </span>
            </span>
            <span className={styles.label}>{t('nav.console')}</span>
          </button>

          <button
            type="button"
            className={`${styles.utilBtn} ${location.pathname.startsWith('/accounts') ? styles.utilBtnActive : ''}`}
            onClick={() => navigate('/accounts')}
            aria-label={t('nav.accounts')}
            title={t('nav.accounts')}
            data-testid="nav-accounts"
          >
            <span className={styles.iconCell} aria-hidden>
              <UserRound size={17} />
            </span>
            <span className={styles.label}>{t('nav.accounts')}</span>
          </button>

          <button
            type="button"
            className={styles.utilBtn}
            onClick={() => {
              void invoke('shell:openExternal', { url: GITHUB_URL }).catch((err) =>
                pushToast(errorMessage(err, t('error.unknown')), 'error'),
              )
            }}
            aria-label="GitHub"
            title="GitHub"
          >
            <span className={styles.iconCell} aria-hidden>
              <Globe size={17} />
            </span>
            <span className={styles.label}>GitHub</span>
          </button>

          <button
            type="button"
            className={`${styles.utilBtn} ${settingsOpen ? styles.utilBtnActive : ''}`}
            onClick={() => openSettingsModal('general')}
            aria-label={t('nav.settings')}
            title={t('nav.settings')}
            data-testid="nav-settings"
          >
            <span className={styles.iconCell} aria-hidden>
              <Settings size={17} />
            </span>
            <span className={styles.label}>{t('nav.settings')}</span>
          </button>

          <div className={styles.versionFoot} title={`MSE Launcher ${appVersionLabel}`}>
            <span className={styles.versionCompact}>
              {isExpanded ? `Launcher ${appVersionLabel}` : appVersionLabel}
            </span>
          </div>
        </div>

        {createDialogOpen ? (
          <Suspense fallback={null}>
            <CreateInstanceDialog open={createDialogOpen} onOpenChange={setCreateDialogOpen} />
          </Suspense>
        ) : null}
      </nav>
    </div>
  )
}
