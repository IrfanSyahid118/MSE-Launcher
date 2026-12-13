import { Suspense, lazy, useEffect, useMemo, useRef, useState } from 'react'
import type { ReactNode } from 'react'
import { useNavigate } from 'react-router'
import { useQueryClient } from '@tanstack/react-query'
import {
  Check,
  FolderOpen,
  MoreHorizontal,
  MoreVertical,
  Pencil,
  Play,
  Plus,
  Puzzle,
  RefreshCw,
  Search,
  Server,
  SlidersHorizontal,
  Sparkles,
  Square,
  Sun,
  Terminal,
  Trash2,
} from 'lucide-react'
import { DropdownMenu, Popover } from 'radix-ui'
import type {
  ContentProviderId,
  Instance,
  InstanceContentEntry,
  InstanceScreenshot,
} from '@mc/shared'
import { useI18n } from '../i18n'
import {
  useActiveAccount,
  useContentUpdates,
  useContentWorlds,
  useInstanceScreenshots,
  useInstanceServers,
  useInstances,
  useJavaInstallations,
  useRemoveContent,
  useSettings,
  useToggleContent,
} from '../api/queries'
import { useLaunchInstance } from '../hooks/useLaunchInstance'
import { useAppStore } from '../stores/app-store'
import { formatLoaderBadge, resolveActiveInstance, screenshotSrc } from '../utils/launcher-helpers'
import { InstanceIcon } from '../components/InstanceIcon/InstanceIcon'
import { ContentEntryIcon } from '../components/ContentEntryIcon/ContentEntryIcon'
import { ServerFavicon } from '../components/ServerFavicon/ServerFavicon'
import { GlassButton } from '../components/GlassButton/GlassButton'
import { GlassDialog } from '../components/GlassDialog/GlassDialog'
import { GlassSwitch } from '../components/GlassSwitch/GlassSwitch'
import { Spinner } from '../components/Spinner/Spinner'
import { errorMessage, invoke } from '../api/launcher'
import styles from './Home.module.css'

const CreateInstanceDialog = lazy(() =>
  import('../components/CreateInstanceDialog/CreateInstanceDialog').then((m) => ({
    default: m.CreateInstanceDialog,
  })),
)

const EMPTY_INSTANCES: Instance[] = []
type HomeTab = 'mods' | 'worlds' | 'servers' | 'resourcepacks' | 'shaders' | 'screenshots' | 'log'

export function Home(): ReactNode {
  const { t, language } = useI18n()
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const [createDialogOpen, setCreateDialogOpen] = useState(false)
  const instancesQuery = useInstances()
  const javaQuery = useJavaInstallations()
  const settingsQuery = useSettings()
  const { account } = useActiveAccount()
  const { launchInstance: startLaunchInstance } = useLaunchInstance({ account })

  const selectedInstanceId = useAppStore((state) => state.selectedInstanceId)
  const setSelectedInstance = useAppStore((state) => state.setSelectedInstance)
  const launchInstanceId = useAppStore((state) => state.launchInstanceId)
  const pushToast = useAppStore((state) => state.pushToast)
  const launchTaskId = useAppStore((state) => state.launchTaskId)
  const launchProgress = useAppStore((state) => state.launchProgress)
  const isGameRunning = useAppStore((state) => state.isGameRunning)
  const consoleLines = useAppStore((state) => state.consoleLines)

  const [selectorOpen, setSelectorOpen] = useState(false)
  const [activeTab, setActiveTab] = useState<HomeTab>('mods')
  const [filterText, setFilterText] = useState('')
  const [previewShot, setPreviewShot] = useState<InstanceScreenshot | null>(null)
  const [serverFavicons, setServerFavicons] = useState<Record<string, string>>({})
  const pingedServerIpsRef = useRef<Set<string>>(new Set())
  const activeInstanceIdRef = useRef<string>('')
  const logBoxRef = useRef<HTMLDivElement>(null)

  const instances = instancesQuery.data ?? EMPTY_INSTANCES

  const selectedInstance = useMemo(
    () => resolveActiveInstance(instances, selectedInstanceId),
    [instances, selectedInstanceId],
  )

  useEffect(() => {
    if (selectedInstance && selectedInstance.id !== selectedInstanceId) {
      setSelectedInstance(selectedInstance.id)
    }
  }, [selectedInstance, selectedInstanceId, setSelectedInstance])

  const activeId = selectedInstance?.id ?? ''
  activeInstanceIdRef.current = activeId
  const worldsQuery = useContentWorlds(selectedInstance?.id ?? null, Boolean(selectedInstance))
  const serversQuery = useInstanceServers(activeId)
  const screenshotsQuery = useInstanceScreenshots(activeId || undefined)
  const updatesQuery = useContentUpdates(activeId, Boolean(selectedInstance))
  const toggleContent = useToggleContent()
  const removeContent = useRemoveContent()

  useEffect(() => {
    pingedServerIpsRef.current.clear()
    setServerFavicons({})
  }, [activeId])

  useEffect(() => {
    if (activeTab !== 'servers' || !activeId) return
    const list = serversQuery.data ?? []
    for (const srv of list) {
      if (pingedServerIpsRef.current.has(srv.ip)) continue
      pingedServerIpsRef.current.add(srv.ip)
      const targetInstId = activeId
      void invoke('servers:ping', { instanceId: targetInstId, ip: srv.ip })
        .then((status) => {
          if (activeInstanceIdRef.current !== targetInstId || !status.favicon) return
          const favicon = status.favicon
          setServerFavicons((prev) => ({ ...prev, [srv.ip]: favicon }))
          void queryClient.invalidateQueries({ queryKey: ['servers', targetInstId] })
        })
        .catch(() => {})
    }
  }, [activeId, activeTab, queryClient, serversQuery.data])

  const isSelectedRunning = Boolean(isGameRunning && launchInstanceId === selectedInstance?.id)
  const isSelectedLaunching = Boolean(
    launchTaskId && launchInstanceId === selectedInstance?.id && !isSelectedRunning,
  )
  const isOtherGameBusy = Boolean(
    (launchTaskId || isGameRunning) && launchInstanceId !== selectedInstance?.id,
  )

  const disabledReason = useMemo(() => {
    if (!account) return t('play.reason.account')
    if (instances.length === 0) return t('home.instances.empty')
    if (!selectedInstance) return t('home.instances.empty')
    if (!selectedInstance.minecraftVersion) return t('home.play.unavailable')
    const preferManaged = settingsQuery.data?.java?.preferManaged ?? true
    const customJava =
      selectedInstance.java?.mode === 'custom' && selectedInstance.java?.path
        ? selectedInstance.java.path
        : settingsQuery.data?.java?.customPath
    if (!preferManaged && !customJava) {
      if (javaQuery.isLoading) return t('play.reason.loading')
      if (!javaQuery.data || javaQuery.data.length === 0) return t('play.reason.unavailable')
    }
    if (isOtherGameBusy) return t('home.otherInstanceBusy')
    return null
  }, [
    account,
    instances.length,
    isOtherGameBusy,
    javaQuery.data,
    javaQuery.isLoading,
    selectedInstance,
    settingsQuery.data,
    t,
  ])

  const launchInstance = (instance: Instance, serverAddress?: string): void => {
    setSelectedInstance(instance.id)
    if (!instance.minecraftVersion) {
      void startLaunchInstance(instance, serverAddress)
      navigate(`/instances/${instance.id}`)
      return
    }
    void startLaunchInstance(instance, serverAddress)
  }

  const startGame = (): void => {
    if (!selectedInstance) return
    launchInstance(selectedInstance)
  }

  const stopGame = (): void => {
    const instanceId = launchInstanceId ?? selectedInstance?.id
    if (!instanceId) return
    void invoke('launch:kill', { instanceId }).catch((error: unknown) => {
      pushToast(errorMessage(error, t('error.unknown')), 'error')
    })
  }

  const cancelLaunch = (): void => {
    if (!launchTaskId) return
    void invoke('tasks:cancel', { taskId: launchTaskId }).catch((error: unknown) => {
      pushToast(errorMessage(error, t('error.unknown')), 'error')
    })
  }

  const lastPlayedText = useMemo(() => {
    if (!selectedInstance?.lastPlayedAt) return t('instances.neverPlayed')
    const d = new Date(selectedInstance.lastPlayedAt)
    return Number.isNaN(d.getTime())
      ? t('instances.neverPlayed')
      : t('instances.lastPlayed', {
          date: new Intl.DateTimeFormat(language, {
            dateStyle: 'medium',
            timeStyle: 'short',
          }).format(d),
        })
  }, [language, selectedInstance?.lastPlayedAt, t])

  const content = selectedInstance?.content ?? []
  const mods = useMemo(() => content.filter((entry) => entry.type === 'mod'), [content])
  const resourcePacks = useMemo(
    () => content.filter((entry) => entry.type === 'resourcepack'),
    [content],
  )
  const shaders = useMemo(() => content.filter((entry) => entry.type === 'shader'), [content])
  const worlds = worldsQuery.data ?? []
  const servers = serversQuery.data ?? []
  const visibleServers = useMemo(() => servers.filter((s) => !s.hideFromHome), [servers])
  const screenshots = screenshotsQuery.data ?? []

  const updatesMap = useMemo(() => {
    const map = new Map<string, string>()
    for (const item of updatesQuery.data ?? []) {
      map.set(`${item.provider}:${item.projectId}`, item.latestVersionNumber)
    }
    return map
  }, [updatesQuery.data])

  const q = filterText.trim().toLowerCase()
  const filterContent = (items: InstanceContentEntry[]) =>
    q ? items.filter((item) => item.fileName.toLowerCase().includes(q)) : items

  const filteredMods = useMemo(() => filterContent(mods), [mods, q])
  const filteredResourcePacks = useMemo(() => filterContent(resourcePacks), [resourcePacks, q])
  const filteredShaders = useMemo(() => filterContent(shaders), [shaders, q])
  const filteredWorlds = useMemo(
    () =>
      q
        ? worlds.filter(
            (w) => w.name.toLowerCase().includes(q) || w.folder.toLowerCase().includes(q),
          )
        : worlds,
    [q, worlds],
  )
  const filteredServers = useMemo(
    () =>
      q
        ? visibleServers.filter(
            (s) => s.name.toLowerCase().includes(q) || s.ip.toLowerCase().includes(q),
          )
        : visibleServers,
    [q, visibleServers],
  )
  const filteredScreenshots = useMemo(
    () =>
      q ? screenshots.filter((s) => s.fileName.toLowerCase().includes(q)) : screenshots,
    [q, screenshots],
  )
  const filteredLogs = useMemo(() => {
    const tail = consoleLines.slice(-160)
    return q ? tail.filter((l) => l.line.toLowerCase().includes(q)) : tail
  }, [consoleLines, q])

  useEffect(() => {
    if (activeTab !== 'log' || !logBoxRef.current) return
    logBoxRef.current.scrollTop = logBoxRef.current.scrollHeight
  }, [activeTab, filteredLogs.length])

  const handleToggle = (
    provider: ContentProviderId,
    projectId: string,
    enabled: boolean,
    fileName: string,
  ): void => {
    if (!selectedInstance) return
    toggleContent.mutate(
      { instanceId: selectedInstance.id, provider, projectId, enabled },
      {
        onSuccess: () => {
          pushToast(
            enabled
              ? t('instance.modEnabledToast', { name: fileName })
              : t('instance.modDisabledToast', { name: fileName }),
          )
        },
        onError: (err) => {
          pushToast(errorMessage(err, t('error.unknown')), 'error')
        },
      },
    )
  }

  const handleRemove = (provider: ContentProviderId, projectId: string): void => {
    if (!selectedInstance) return
    removeContent.mutate(
      { instanceId: selectedInstance.id, provider, projectId },
      {
        onSuccess: () => pushToast(t('instance.contentRemoved')),
        onError: (err) =>
          pushToast(errorMessage(err, t('instance.contentRemoveFailed')), 'error'),
      },
    )
  }

  const tabs: { id: HomeTab; label: string; count?: number }[] = [
    { id: 'mods', label: t('home.tab.installedMods'), count: mods.length },
    { id: 'worlds', label: t('instance.tabs.worlds'), count: worlds.length },
    { id: 'servers', label: t('instance.tabs.servers'), count: visibleServers.length },
    { id: 'resourcepacks', label: t('instance.tabs.resourcePacks'), count: resourcePacks.length },
    { id: 'shaders', label: t('instance.tabs.shaders'), count: shaders.length },
    { id: 'screenshots', label: t('nav.screenshots'), count: screenshots.length },
    { id: 'log', label: t('home.tab.log') },
  ]

  const summaryText = (() => {
    if (!selectedInstance) return ''
    switch (activeTab) {
      case 'mods':
        return t('home.summary.mods', { count: mods.length, name: selectedInstance.name })
      case 'worlds':
        return t('home.summary.worlds', { count: worlds.length, name: selectedInstance.name })
      case 'servers':
        return t('home.summary.servers', { count: visibleServers.length, name: selectedInstance.name })
      case 'resourcepacks':
        return t('home.summary.resourcePacks', {
          count: resourcePacks.length,
          name: selectedInstance.name,
        })
      case 'shaders':
        return t('home.summary.shaders', { count: shaders.length, name: selectedInstance.name })
      case 'screenshots':
        return t('home.summary.screenshots', {
          count: screenshots.length,
          name: selectedInstance.name,
        })
      case 'log':
        return t('home.summary.log', { count: consoleLines.length })
    }
  })()

  const browseTypeForTab =
    activeTab === 'resourcepacks'
      ? 'resourcepack'
      : activeTab === 'shaders'
        ? 'shader'
        : activeTab === 'worlds'
          ? 'world'
          : 'mod'

  const renderContentRows = (
    items: InstanceContentEntry[],
    emptyTitle: string,
    icon: ReactNode,
  ): ReactNode => {
    if (items.length === 0) {
      return (
        <div className={styles.panelEmpty}>
          <p>{emptyTitle}</p>
          <GlassButton
            size="sm"
            variant="outline"
            icon={<Plus size={14} aria-hidden />}
            onClick={() => navigate(`/browse?type=${browseTypeForTab}`)}
          >
            {t('home.findMods')}
          </GlassButton>
        </div>
      )
    }

    return (
      <div className={styles.rowList}>
        {items.map((entry) => {
          const isEnabled = !entry.disabled
          const updateVer = updatesMap.get(`${entry.provider}:${entry.projectId}`)
          const cleanName = entry.fileName.replace(/\.(disabled|jar|zip)$/gi, '')
          return (
            <div key={`${entry.provider}:${entry.projectId}:${entry.fileName}`} className={styles.contentRow}>
              <div className={styles.rowIcon}>
                <ContentEntryIcon
                  entry={entry}
                  instanceId={selectedInstance?.id}
                  size={38}
                  fallback={icon}
                />
              </div>
              <div className={styles.rowBody}>
                <span className={styles.rowTitle}>{cleanName}</span>
                <span className={styles.rowSub}>
                  {entry.fileName} · {entry.provider === 'modrinth' ? 'Modrinth' : 'CurseForge'}
                </span>
              </div>

              <div className={styles.rowRight}>
                <span className={styles.providerBadge}>
                  {entry.provider === 'modrinth' ? 'Modrinth' : 'CurseForge'}
                </span>
                <span
                  className={`${styles.readyBadge} ${
                    updateVer
                      ? styles.updateBadge
                      : !isEnabled
                        ? styles.readyBadgeDisabled
                        : ''
                  }`}
                >
                  <span className={styles.readyDot} aria-hidden />
                  {updateVer
                    ? t('instance.updateAvailable', { version: updateVer })
                    : isEnabled
                      ? t('sidebar.ready')
                      : t('instance.disabled')}
                </span>

                <GlassSwitch
                  checked={isEnabled}
                  disabled={isSelectedRunning || toggleContent.isPending}
                  onCheckedChange={(checked) =>
                    handleToggle(entry.provider, entry.projectId, checked, entry.fileName)
                  }
                  label={cleanName}
                />

                <DropdownMenu.Root>
                  <DropdownMenu.Trigger asChild>
                    <button
                      type="button"
                      className={styles.rowMoreBtn}
                      aria-label={entry.fileName}
                    >
                      <MoreVertical size={15} aria-hidden />
                    </button>
                  </DropdownMenu.Trigger>
                  <DropdownMenu.Portal>
                    <DropdownMenu.Content
                      className={styles.menuPanel}
                      side="bottom"
                      align="end"
                      sideOffset={4}
                    >
                      <DropdownMenu.Item
                        className={`${styles.menuItem} ${styles.menuItemDanger}`}
                        disabled={isSelectedRunning || removeContent.isPending}
                        onSelect={() => handleRemove(entry.provider, entry.projectId)}
                      >
                        <Trash2 size={14} aria-hidden />
                        <span>{t('instances.delete')}</span>
                      </DropdownMenu.Item>
                    </DropdownMenu.Content>
                  </DropdownMenu.Portal>
                </DropdownMenu.Root>
              </div>
            </div>
          )
        })}
      </div>
    )
  }

  return (
    <div className={styles.page} data-testid="home-screen">
      {instancesQuery.isLoading ? (
        <div className={styles.emptyHero}>
          <Spinner size={24} />
          <p>{t('home.loadingInstances')}</p>
        </div>
      ) : instancesQuery.isError ? (
        <div className={styles.emptyHero} role="alert">
          <h1 className={styles.heroTitle}>{t('home.instances.error')}</h1>
          <GlassButton
            variant="primary"
            icon={<RefreshCw size={14} aria-hidden />}
            onClick={() => void instancesQuery.refetch()}
          >
            {t('common.retry')}
          </GlassButton>
        </div>
      ) : !selectedInstance ? (
        <div className={styles.emptyHero} data-testid="home-library-empty">
          <h1 className={styles.heroTitle}>{t('instances.empty')}</h1>
          <p className={styles.heroSubtitle}>{t('instances.createFirst')}</p>
          <GlassButton
            variant="primary"
            icon={<Plus size={15} aria-hidden />}
            onClick={() => setCreateDialogOpen(true)}
            data-testid="home-create-instance"
          >
            {t('instances.create')}
          </GlassButton>
        </div>
      ) : (
        <>
          <section className={styles.heroStage} aria-label={t('home.instanceSelect')}>
            <div className={styles.heroTopRow}>
              <div className={styles.heroIdentity}>
                <InstanceIcon instance={selectedInstance} size={52} />
                <div className={styles.heroHeading}>
                  <h1 className={styles.heroTitle} data-testid="home-title">
                    <span data-testid="summary-instance">{selectedInstance.name}</span>
                  </h1>
                  <p className={styles.heroSubtitle}>
                    <span>{formatLoaderBadge(selectedInstance)}</span>
                    <span className={styles.dot}>·</span>
                    <span data-testid="summary-version">
                      Minecraft {selectedInstance.minecraftVersion}
                    </span>
                    <span className={styles.dot}>·</span>
                    <span>{lastPlayedText}</span>
                  </p>
                </div>
              </div>

              <div className={styles.heroMetaActions}>
                <button
                  type="button"
                  className={styles.metaChip}
                  onClick={() => void updatesQuery.refetch()}
                  disabled={updatesQuery.isFetching}
                >
                  <RefreshCw
                    size={14}
                    className={updatesQuery.isFetching ? styles.spin : ''}
                    aria-hidden
                  />
                  <span>
                    {updatesMap.size > 0
                      ? t('home.updatesFound', { count: updatesMap.size })
                      : t('home.latestVersion')}
                  </span>
                </button>

                <button
                  type="button"
                  className={styles.metaChip}
                  onClick={() => navigate(`/instances/${selectedInstance.id}`)}
                >
                  <SlidersHorizontal size={14} aria-hidden />
                  <span>{t('instances.detail')}</span>
                </button>
              </div>
            </div>

            <div className={styles.heroControlsRow}>
              <div className={styles.playCluster}>
                {isSelectedRunning || isSelectedLaunching ? (
                  <button
                    type="button"
                    className={styles.stopButton}
                    onClick={isSelectedRunning ? stopGame : cancelLaunch}
                    aria-label={isSelectedRunning ? t('home.stop') : t('home.cancelLaunch')}
                    title={isSelectedRunning ? t('home.stopHint') : t('home.cancelHint')}
                  >
                    <Square size={15} fill="currentColor" aria-hidden />
                  </button>
                ) : null}

                <div className={styles.playSplit}>
                  <button
                    type="button"
                    className={`${styles.playButton} ${isSelectedLaunching ? styles.playButtonBusy : ''}`}
                    disabled={
                      Boolean(disabledReason) || isSelectedRunning || isSelectedLaunching
                    }
                    onClick={startGame}
                    data-testid="play-button"
                    title={disabledReason || undefined}
                  >
                    {isSelectedLaunching ? (
                      <span>{t('home.launching')}</span>
                    ) : (
                      <>
                        <Play size={16} fill="currentColor" aria-hidden />
                        <span>{isSelectedRunning ? t('home.running') : t('home.play')}</span>
                      </>
                    )}
                  </button>

                  <Popover.Root open={selectorOpen} onOpenChange={setSelectorOpen}>
                    <Popover.Trigger asChild>
                      <button
                        type="button"
                        className={styles.playDropdownTrigger}
                        aria-label={t('home.instanceSelect')}
                        data-testid="instance-selector-trigger"
                        title={t('home.selectInstanceHint')}
                      >
                        <MoreHorizontal size={16} aria-hidden />
                      </button>
                    </Popover.Trigger>
                    <Popover.Portal>
                      <Popover.Content
                        className={styles.popoverContent}
                        side="bottom"
                        align="start"
                        sideOffset={6}
                      >
                        <div
                          className={styles.popoverPanel}
                          data-testid="instance-selector"
                          role="group"
                          aria-label={t('home.instanceSelect')}
                        >
                          {instances.map((instance) => {
                            const isSelected = instance.id === selectedInstance.id
                            return (
                              <button
                                key={instance.id}
                                type="button"
                                className={styles.optionItem}
                                onClick={() => {
                                  setSelectedInstance(instance.id)
                                  setSelectorOpen(false)
                                }}
                                aria-pressed={isSelected}
                                data-testid={`instance-option-${instance.id}`}
                              >
                                <InstanceIcon instance={instance} size={24} />
                                <div className={styles.optionText}>
                                  <span className={styles.optionName}>{instance.name}</span>
                                  <span className={styles.optionVersion}>
                                    {instance.minecraftVersion} · {formatLoaderBadge(instance)}
                                  </span>
                                </div>
                                {isSelected ? <Check size={14} aria-hidden /> : null}
                              </button>
                            )
                          })}

                          <button
                            type="button"
                            className={styles.manageInstancesBtn}
                            onClick={() => {
                              setSelectorOpen(false)
                              navigate('/instances')
                            }}
                          >
                            <Plus size={14} aria-hidden />
                            <span>{t('home.manageInstances')}</span>
                          </button>
                        </div>
                      </Popover.Content>
                    </Popover.Portal>
                  </Popover.Root>
                </div>

                <button
                  type="button"
                  className={styles.squareAction}
                  onClick={() => {
                    void invoke('instances:openFolder', { id: selectedInstance.id }).catch(
                      (err: unknown) => {
                        pushToast(errorMessage(err, t('error.unknown')), 'error')
                      },
                    )
                  }}
                  aria-label={t('instances.openFolder')}
                  title={t('instances.openFolder')}
                >
                  <FolderOpen size={17} aria-hidden />
                </button>

                <button
                  type="button"
                  className={styles.squareAction}
                  onClick={() => navigate(`/instances/${selectedInstance.id}`)}
                  aria-label={t('instances.detail')}
                  title={t('instances.detail')}
                >
                  <Pencil size={17} aria-hidden />
                </button>
              </div>
            </div>

            {isSelectedLaunching && launchProgress ? (
              <div className={styles.launchProgressWrap}>
                <div className={styles.progressMeta}>
                  <span>{launchProgress.stage}</span>
                  {launchProgress.total ? (
                    <span>
                      {Math.min(
                        100,
                        Math.round((launchProgress.completed / launchProgress.total) * 100),
                      )}
                      %
                    </span>
                  ) : null}
                </div>
                <div className={styles.progressStrip}>
                  <div
                    className={styles.progressFill}
                    style={{
                      width: launchProgress.total
                        ? `${Math.min(100, Math.round((launchProgress.completed / launchProgress.total) * 100))}%`
                        : '50%',
                    }}
                  />
                </div>
              </div>
            ) : null}
          </section>

          <section className={styles.cockpitPanel} aria-label={selectedInstance.name}>
            <div className={styles.cockpitTabs} role="tablist">
              {tabs.map((tab) => {
                const active = activeTab === tab.id
                return (
                  <button
                    key={tab.id}
                    type="button"
                    role="tab"
                    aria-selected={active}
                    className={`${styles.cockpitTab} ${active ? styles.cockpitTabActive : ''}`}
                    onClick={() => setActiveTab(tab.id)}
                    data-testid={`home-tab-${tab.id}`}
                  >
                    <span>{tab.label}</span>
                    {typeof tab.count === 'number' ? (
                      <span className={styles.tabCount}>{tab.count}</span>
                    ) : null}
                  </button>
                )
              })}
            </div>

            <div className={styles.cockpitToolbar}>
              <span className={styles.toolbarSummary}>{summaryText}</span>

              <div className={styles.toolbarRight}>
                <div className={styles.filterBox}>
                  <Search size={14} className={styles.filterIcon} aria-hidden />
                  <input
                    type="text"
                    className={styles.filterInput}
                    value={filterText}
                    onChange={(e) => setFilterText(e.target.value)}
                    placeholder={t('home.filterInstalled')}
                    aria-label={t('home.filterInstalled')}
                  />
                </div>

                {activeTab === 'servers' ? (
                  <button
                    type="button"
                    className={styles.findBtn}
                    onClick={() => navigate('/servers')}
                  >
                    <Plus size={14} aria-hidden />
                    <span>{t('servers.manage')}</span>
                  </button>
                ) : activeTab === 'log' ? (
                  <button
                    type="button"
                    className={styles.findBtn}
                    onClick={() => navigate('/console')}
                  >
                    <Terminal size={14} aria-hidden />
                    <span>{t('nav.console')}</span>
                  </button>
                ) : (
                  <button
                    type="button"
                    className={styles.findBtn}
                    onClick={() => navigate(`/browse?type=${browseTypeForTab}`)}
                    data-testid="home-find-mods"
                  >
                    <Plus size={14} aria-hidden />
                    <span>{t('home.findMods')}</span>
                  </button>
                )}
              </div>
            </div>

            <div className={styles.cockpitBody}>
              {activeTab === 'mods'
                ? renderContentRows(
                    filteredMods,
                    t('instance.emptyMods'),
                    <Puzzle size={18} aria-hidden />,
                  )
                : null}

              {activeTab === 'resourcepacks'
                ? renderContentRows(
                    filteredResourcePacks,
                    t('instance.emptyResourcePacks'),
                    <Sparkles size={18} aria-hidden />,
                  )
                : null}

              {activeTab === 'shaders'
                ? renderContentRows(
                    filteredShaders,
                    t('instance.emptyShaders'),
                    <Sun size={18} aria-hidden />,
                  )
                : null}

              {activeTab === 'worlds' ? (
                filteredWorlds.length === 0 ? (
                  <div className={styles.panelEmpty}>
                    <p>{t('instance.emptyWorlds')}</p>
                    <GlassButton
                      size="sm"
                      variant="outline"
                      icon={<FolderOpen size={14} aria-hidden />}
                      onClick={() => {
                        void invoke('instances:openFolder', {
                          id: selectedInstance.id,
                          subfolder: 'saves',
                        }).catch((error: unknown) => {
                          pushToast(errorMessage(error, t('error.unknown')), 'error')
                        })
                      }}
                    >
                      {t('instances.openFolder')}
                    </GlassButton>
                  </div>
                ) : (
                  <div className={styles.rowList}>
                    {filteredWorlds.map((world) => (
                      <div key={world.folder} className={styles.contentRow}>
                        <div className={styles.rowIcon}>
                          <FolderOpen size={18} aria-hidden />
                        </div>
                        <div className={styles.rowBody}>
                          <span className={styles.rowTitle}>{world.name}</span>
                          <span className={styles.rowSub}>{world.folder}</span>
                        </div>
                        <div className={styles.rowRight}>
                          <GlassButton
                            size="sm"
                            variant="ghost"
                            onClick={() => {
                              void invoke('instances:openFolder', {
                                id: selectedInstance.id,
                                subfolder: 'saves',
                              }).catch((error: unknown) => {
                                pushToast(errorMessage(error, t('error.unknown')), 'error')
                              })
                            }}
                          >
                            {t('instances.openFolder')}
                          </GlassButton>
                        </div>
                      </div>
                    ))}
                  </div>
                )
              ) : null}

              {activeTab === 'servers' ? (
                filteredServers.length === 0 ? (
                  <div className={styles.panelEmpty}>
                    <p>{t('servers.empty')}</p>
                    <GlassButton
                      size="sm"
                      variant="outline"
                      icon={<Server size={14} aria-hidden />}
                      onClick={() => navigate('/servers')}
                    >
                      {t('servers.manage')}
                    </GlassButton>
                  </div>
                ) : (
                  <div className={styles.rowList}>
                    {filteredServers.map((srv, idx) => (
                      <div key={`${srv.ip}-${idx}`} className={styles.contentRow}>
                        <div className={styles.rowIcon}>
                          <ServerFavicon
                            icon={serverFavicons[srv.ip] ?? srv.icon}
                            size={38}
                            fallbackSize={18}
                          />
                        </div>
                        <div className={styles.rowBody}>
                          <span className={styles.rowTitle}>{srv.name}</span>
                          <span className={styles.rowSub}>{srv.ip}</span>
                        </div>
                        <div className={styles.rowRight}>
                          <GlassButton
                            size="sm"
                            variant="primary"
                            disabled={
                              Boolean(disabledReason) ||
                              isSelectedRunning ||
                              isSelectedLaunching
                            }
                            onClick={() => launchInstance(selectedInstance, srv.ip)}
                          >
                            {t('home.play')}
                          </GlassButton>
                        </div>
                      </div>
                    ))}
                  </div>
                )
              ) : null}

              {activeTab === 'screenshots' ? (
                filteredScreenshots.length === 0 ? (
                  <div className={styles.panelEmpty}>
                    <p>{t('screenshots.empty')}</p>
                  </div>
                ) : (
                  <div className={styles.shotGrid}>
                    {filteredScreenshots.slice(0, 12).map((shot) => (
                      <button
                        key={shot.filePath}
                        type="button"
                        className={styles.shotCard}
                        onClick={() => setPreviewShot(shot)}
                      >
                        <img
                          src={screenshotSrc(shot.filePath)}
                          alt={shot.fileName}
                          width={220}
                          height={124}
                          loading="lazy"
                        />
                        <span className={styles.shotName}>{shot.fileName}</span>
                      </button>
                    ))}
                  </div>
                )
              ) : null}

              {activeTab === 'log' ? (
                filteredLogs.length === 0 ? (
                  <div className={styles.panelEmpty}>
                    <p>{t('console.empty')}</p>
                  </div>
                ) : (
                  <div ref={logBoxRef} className={styles.logBox}>
                    {filteredLogs.map((entry, idx) => (
                      <div key={`${entry.time}-${idx}`} className={styles.logLine}>
                        <span
                          className={`${styles.logStream} ${
                            entry.stream === 'stderr' ? styles.logStreamStderr : ''
                          }`}
                        >
                          {entry.stream}
                        </span>
                        <span
                          className={`${styles.logMsg} ${
                            entry.stream === 'stderr' ? styles.logMsgStderr : ''
                          }`}
                        >
                          {entry.line}
                        </span>
                      </div>
                    ))}
                  </div>
                )
              ) : null}
            </div>
          </section>
        </>
      )}

      <span id="play-disabled-reason" data-testid="play-reason" style={{ display: 'none' }}>
        {disabledReason}
      </span>

      <GlassDialog
        open={previewShot !== null}
        onOpenChange={(open) => {
          if (!open) setPreviewShot(null)
        }}
        title={previewShot?.fileName ?? t('nav.screenshots')}
        closeLabel={t('common.close')}
        size="lg"
      >
        {previewShot ? (
          <img
            src={screenshotSrc(previewShot.filePath)}
            alt={previewShot.fileName}
            className={styles.shotPreviewImg}
          />
        ) : null}
      </GlassDialog>

      {createDialogOpen ? (
        <Suspense fallback={null}>
          <CreateInstanceDialog open={createDialogOpen} onOpenChange={setCreateDialogOpen} />
        </Suspense>
      ) : null}
    </div>
  )
}
