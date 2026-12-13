import { useEffect, useMemo, useRef, useState } from 'react'
import type { ReactNode } from 'react'
import { getVersion } from '@tauri-apps/api/app'
import {
  AlertCircle,
  Check,
  Copy,
  Download,
  Eraser,
  ExternalLink,
  FolderOpen,
  Gamepad2,
  Globe,
  HardDrive,
  Info,
  LogOut,
  Palette,
  RefreshCw,
  Search,
  SlidersHorizontal,
  UserRound,
  X,
} from 'lucide-react'
import type { JvmPreset, Language, SettingsPatch, ThemeMode, UpdateCheckResult } from '@mc/shared'
import { useI18n } from '../i18n'
import { errorMessage, invoke } from '../api/launcher'
import {
  useAccounts,
  useActiveAccount,
  useJavaInstallations,
  useMemoryInfo,
  useSetActiveAccount,
  useSettings,
  useSignOut,
  useSyncMinecraftProfile,
  useUpdateSettings,
  useValidateJava,
} from '../api/queries'
import { registerUpdateTask } from '../api/task-registration'
import { useAppStore } from '../stores/app-store'
import type { SettingsSectionId } from '../stores/app-store'
import { formatBytes } from '../utils/launcher-helpers'
import mseLogo from '../assets/mse-logo.png'
import { AccountDialog } from '../components/AccountDialog/AccountDialog'
import { GlassButton } from '../components/GlassButton/GlassButton'
import { GlassSlider } from '../components/GlassSlider/GlassSlider'
import { GlassSwitch } from '../components/GlassSwitch/GlassSwitch'
import { PlayerHeadAvatar } from '../components/MinecraftSkin/PlayerHeadAvatar'
import { Spinner } from '../components/Spinner/Spinner'
import { CleanerPanel } from './settings/CleanerPanel'
import { StorageBreakdown } from './settings/StorageBreakdown'
import styles from './Settings.module.css'

const MEMORY_STEP = 256
const MEMORY_FLOOR = 512
const PARALLEL_MIN = 1
const PARALLEL_MAX = 16
const FALLBACK_APP_VERSION = '1.3.0-beta'
const GITHUB_RELEASES_URL = 'https://github.com/IrfanSyahid118/MSE-Launcher/releases'

function platformLabel(): string {
  const agent = navigator.userAgent
  if (/Windows NT 10/.test(agent)) return 'Windows 10 / 11'
  if (/Windows NT/.test(agent)) return 'Windows'
  if (/Mac OS X/.test(agent)) return 'macOS'
  if (/Linux/.test(agent)) return 'Linux'
  return 'Desktop'
}

export interface SettingsPanelProps {
  onClose?: () => void
  initialSection?: SettingsSectionId
}

/** Panel pengaturan terpadu dengan 9 kategori sesuai screenshot (tanpa Data & privacy maupun AI). */
export function SettingsPanel({ onClose, initialSection }: SettingsPanelProps): ReactNode {
  const { t } = useI18n()
  const settingsQuery = useSettings()
  const memoryQuery = useMemoryInfo()
  const javaQuery = useJavaInstallations()
  const validateJava = useValidateJava()
  const updateSettings = useUpdateSettings()
  const accountsQuery = useAccounts()
  const { account: activeAccount } = useActiveAccount()
  const setActiveAccount = useSetActiveAccount()
  const syncMinecraft = useSyncMinecraftProfile()
  const signOut = useSignOut()

  const updateTaskId = useAppStore((state) => state.updateTaskId)
  const updateProgress = useAppStore((state) => state.updateProgress)
  const updateErrorMsg = useAppStore((state) => state.updateErrorMsg)
  const setUpdateErrorMsg = useAppStore((state) => state.setUpdateErrorMsg)
  const pushToast = useAppStore((state) => state.pushToast)

  const [appVersion, setAppVersion] = useState(FALLBACK_APP_VERSION)
  const [activeCategory, setActiveCategory] = useState<SettingsSectionId>(
    initialSection ?? 'general',
  )
  const [searchText, setSearchText] = useState('')
  const [accountDialogOpen, setAccountDialogOpen] = useState(false)

  const settings = settingsQuery.data
  const totalMb = memoryQuery.data?.totalMb ?? null
  const freeMb = memoryQuery.data?.freeMb ?? null

  const [maxMb, setMaxMb] = useState(settings?.memory.defaultMaxMb ?? MEMORY_FLOOR)
  const [minMb, setMinMb] = useState(settings?.memory.defaultMinMb ?? MEMORY_FLOOR)
  const [parallelism, setParallelism] = useState(settings?.downloads.parallelism ?? 1)
  const [customPathInput, setCustomPathInput] = useState(settings?.java.customPath ?? '')
  const [customJvmArgsInput, setCustomJvmArgsInput] = useState(settings?.java.customJvmArgs ?? '')

  const customPathDirtyRef = useRef(false)
  const customJvmArgsDirtyRef = useRef(false)
  const customJvmArgsRef = useRef(customJvmArgsInput)
  customJvmArgsRef.current = customJvmArgsInput
  const updateSettingsMutateRef = useRef(updateSettings.mutate)
  updateSettingsMutateRef.current = updateSettings.mutate

  const [updateInfo, setUpdateInfo] = useState<UpdateCheckResult | null>(null)
  const [checkingUpdate, setCheckingUpdate] = useState(false)
  const [updateCheckedOnce, setUpdateCheckedOnce] = useState(false)
  const updateCheckInFlightRef = useRef(false)

  const contentPaneRef = useRef<HTMLDivElement | null>(null)
  const manualJumpUntilRef = useRef(0)
  const sectionRefs = useRef<Partial<Record<SettingsSectionId, HTMLElement | null>>>({})
  const isMountedRef = useRef(true)

  useEffect(() => {
    isMountedRef.current = true
    return () => {
      isMountedRef.current = false
    }
  }, [])

  useEffect(() => {
    let active = true
    void invoke('system:appVersion', undefined)
      .then((ver) => (ver ? ver : getVersion()))
      .catch(() => getVersion())
      .then((ver) => {
        if (active && ver) setAppVersion(ver)
      })
      .catch(() => {})
    return () => {
      active = false
    }
  }, [])

  const settingsLoaded = Boolean(settings)

  useEffect(() => {
    if (!initialSection || !settingsLoaded) return
    manualJumpUntilRef.current = Date.now() + 500
    setSearchText('')
    setActiveCategory(initialSection)
    const rafId = window.requestAnimationFrame(() => {
      const target = sectionRefs.current[initialSection]
      target?.scrollIntoView({ behavior: 'smooth', block: 'start' })
    })
    return () => window.cancelAnimationFrame(rafId)
  }, [initialSection, settingsLoaded])

  useEffect(() => {
    let active = true
    updateCheckInFlightRef.current = true
    void invoke('updater:check', undefined)
      .then((result) => {
        if (!active) return
        setUpdateInfo(result)
        setUpdateCheckedOnce(true)
      })
      .catch(() => {})
      .finally(() => {
        updateCheckInFlightRef.current = false
      })
    return () => {
      active = false
    }
  }, [])

  useEffect(() => {
    if (!settings) return
    const limit = totalMb ?? settings.memory.defaultMaxMb
    setMaxMb(Math.min(settings.memory.defaultMaxMb, limit))
    setMinMb(Math.min(settings.memory.defaultMinMb, limit))
    setParallelism(settings.downloads.parallelism)
    if (!customPathDirtyRef.current) {
      setCustomPathInput(settings.java.customPath ?? '')
    }
    if (!customJvmArgsDirtyRef.current) {
      setCustomJvmArgsInput(settings.java.customJvmArgs ?? '')
    }
  }, [settings, totalMb])

  useEffect(() => {
    return () => {
      if (customJvmArgsDirtyRef.current) {
        customJvmArgsDirtyRef.current = false
        updateSettingsMutateRef.current({ java: { customJvmArgs: customJvmArgsRef.current } })
      }
    }
  }, [])

  if (!settings) {
    return null
  }

  const save = (patch: SettingsPatch): void => {
    updateSettings.mutate(patch, {
      onError: (error) => {
        pushToast(errorMessage(error, t('toast.settingsError')), 'error')
      },
    })
  }

  const saveMemory = (max: number, min: number): void => {
    save({ memory: { defaultMaxMb: max, defaultMinMb: Math.min(min, max) } })
  }

  const isUpdating = updateTaskId !== null
  const modeLabel =
    updateInfo?.installMode === 'installer'
      ? t('settings.modeInstaller')
      : t('settings.modePortable')

  const handleCheckUpdates = async (): Promise<void> => {
    if (checkingUpdate || updateCheckInFlightRef.current || isUpdating) return
    updateCheckInFlightRef.current = true
    setCheckingUpdate(true)
    setUpdateErrorMsg(null)
    try {
      const result = await invoke('updater:check', undefined)
      if (!isMountedRef.current) return
      setUpdateInfo(result)
      setUpdateCheckedOnce(true)
    } catch (error) {
      const msg = errorMessage(error, t('settings.updateError'))
      setUpdateErrorMsg(msg)
      pushToast(msg, 'error')
    } finally {
      updateCheckInFlightRef.current = false
      if (isMountedRef.current) {
        setCheckingUpdate(false)
      }
    }
  }

  const handleInstallUpdate = async (): Promise<void> => {
    if (
      !updateInfo?.downloadUrl ||
      !updateInfo.assetName ||
      !updateInfo.sha256 ||
      updateInfo.canAutoInstall === false ||
      isUpdating
    ) {
      return
    }
    setUpdateErrorMsg(null)
    try {
      const res = await invoke('updater:install', {
        downloadUrl: updateInfo.downloadUrl,
        assetName: updateInfo.assetName,
        sha256: updateInfo.sha256,
        sizeBytes: updateInfo.sizeBytes,
      })
      registerUpdateTask(res.taskId)
    } catch (error) {
      const msg = errorMessage(error, t('settings.updateError'))
      setUpdateErrorMsg(msg)
      pushToast(msg, 'error')
    }
  }

  const updateProgressLabel = (() => {
    if (!isUpdating) return t('settings.updateNow')
    if (updateProgress && updateProgress.total > 0) {
      const pct = Math.min(100, Math.round((updateProgress.completed / updateProgress.total) * 100))
      return `${pct}%`
    }
    return t('settings.updating')
  })()

  const themeModes: { mode: ThemeMode; label: string; desc: string }[] = [
    { mode: 'dark', label: t('settings.dark'), desc: 'Slate & Emerald Green' },
    { mode: 'light', label: t('settings.light'), desc: 'Crisp Daylight Green' },
    { mode: 'system', label: t('settings.syncSystem'), desc: 'Follow OS preference' },
  ]

  const languages: { code: Language; label: string }[] = [
    { code: 'id', label: t('settings.language.id') },
    { code: 'en', label: t('settings.language.en') },
  ]

  const activeJava = javaQuery.data?.find((runtime) =>
    settings.java.customPath
      ? runtime.path === settings.java.customPath
      : settings.java.preferManaged
        ? runtime.managed
        : true,
  )
  const is32Bit = activeJava?.bits === 32
  const effectiveMaxAllowed = is32Bit ? Math.min(totalMb ?? 1024, 1024) : (totalMb ?? 262_144)
  const memoryHigh = totalMb !== null && maxMb > totalMb * 0.75

  const jvmPresets: { preset: JvmPreset; label: string }[] = [
    { preset: 'default', label: t('settings.jvmPresetDefault') },
    { preset: 'performance', label: t('settings.jvmPresetPerformance') },
    { preset: 'low-memory', label: t('settings.jvmPresetLowMemory') },
    { preset: 'custom', label: t('settings.jvmPresetCustom') },
  ]

  const categories: {
    id: SettingsSectionId
    label: string
    icon: ReactNode
    keywords: string
  }[] = [
    {
      id: 'general',
      label: t('settings.cat.general'),
      icon: <SlidersHorizontal size={16} aria-hidden />,
      keywords: 'general language discord rich presence bahasa',
    },
    {
      id: 'appearance',
      label: t('settings.cat.appearance'),
      icon: <Palette size={16} aria-hidden />,
      keywords: 'appearance theme dark light system transparency motion',
    },
    {
      id: 'accounts',
      label: t('settings.cat.accounts'),
      icon: <UserRound size={16} aria-hidden />,
      keywords: 'accounts microsoft offline sign out sync',
    },
    {
      id: 'updates',
      label: t('settings.cat.updates'),
      icon: <RefreshCw size={16} aria-hidden />,
      keywords: 'updates check version instance mods',
    },
    {
      id: 'game',
      label: t('settings.cat.game'),
      icon: <Gamepad2 size={16} aria-hidden />,
      keywords: 'game jvm arguments memory ram java runtime path',
    },
    {
      id: 'network',
      label: t('settings.cat.network'),
      icon: <Globe size={16} aria-hidden />,
      keywords: 'network downloads parallelism',
    },
    {
      id: 'storage',
      label: t('settings.cat.storage'),
      icon: <HardDrive size={16} aria-hidden />,
      keywords: 'storage cache cleanup clear temp',
    },
    {
      id: 'cleaner',
      label: t('settings.cat.cleaner'),
      icon: <Eraser size={16} aria-hidden />,
      keywords: 'cleaner clean junk sampah hapus orphan log crash',
    },
    {
      id: 'about',
      label: t('settings.cat.about'),
      icon: <Info size={16} aria-hidden />,
      keywords: 'about version copy logs folder mojang',
    },
  ]

  const q = searchText.trim().toLowerCase()
  const visibleCategories = q
    ? categories.filter(
        (cat) => cat.label.toLowerCase().includes(q) || cat.keywords.includes(q),
      )
    : categories
  const visibleSet = new Set(visibleCategories.map((c) => c.id))

  const jumpTo = (id: SettingsSectionId): void => {
    manualJumpUntilRef.current = Date.now() + 450
    setActiveCategory(id)
    const el = sectionRefs.current[id]
    el?.scrollIntoView({ behavior: 'smooth', block: 'start' })
  }

  const handleContentScroll = (): void => {
    if (Date.now() < manualJumpUntilRef.current) return
    const pane = contentPaneRef.current
    if (!pane || visibleCategories.length === 0) return

    if (pane.scrollTop <= 12) {
      const first = visibleCategories[0]?.id
      if (first && first !== activeCategory) setActiveCategory(first)
      return
    }

    if (pane.scrollTop + pane.clientHeight >= pane.scrollHeight - 12) {
      const last = visibleCategories[visibleCategories.length - 1]?.id
      if (last && last !== activeCategory) setActiveCategory(last)
      return
    }

    const paneTop = pane.getBoundingClientRect().top
    let current = visibleCategories[0]?.id
    for (const cat of visibleCategories) {
      const el = sectionRefs.current[cat.id]
      if (!el) continue
      const offset = el.getBoundingClientRect().top - paneTop
      if (offset <= 88) {
        current = cat.id
      }
    }
    if (current && current !== activeCategory) {
      setActiveCategory(current)
    }
  }

  const accounts = accountsQuery.data ?? []

  return (
    <div className={styles.shell} data-testid="settings-screen">
      <header className={styles.modalHeader}>
        <h1 className={styles.modalTitle}>{t('settings.title')}</h1>
        {onClose ? (
          <button
            type="button"
            className={styles.closeBtn}
            onClick={onClose}
            aria-label={t('common.close')}
          >
            <X size={18} aria-hidden />
          </button>
        ) : null}
      </header>

      <div className={styles.body}>
        <aside className={styles.sidebar} aria-label={t('settings.navAria')}>
          <div className={styles.searchWrap}>
            <Search size={14} className={styles.searchIcon} aria-hidden />
            <input
              type="text"
              className={styles.searchInput}
              value={searchText}
              onChange={(e) => setSearchText(e.target.value)}
              placeholder={t('settings.searchPlaceholder')}
              aria-label={t('settings.searchPlaceholder')}
            />
          </div>

          <nav className={styles.navList}>
            {visibleCategories.map((cat) => {
              const active = activeCategory === cat.id
              return (
                <button
                  key={cat.id}
                  type="button"
                  className={`${styles.navItem} ${active ? styles.navItemActive : ''}`}
                  onClick={() => jumpTo(cat.id)}
                  data-testid={`settings-nav-${cat.id}`}
                >
                  <span className={styles.navIcon}>{cat.icon}</span>
                  <span>{cat.label}</span>
                </button>
              )
            })}
          </nav>
        </aside>

        <div
          ref={contentPaneRef}
          className={styles.contentPane}
          onScroll={handleContentScroll}
        >
          {/* 1. General */}
          {visibleSet.has('general') ? (
            <section
              ref={(el) => {
                sectionRefs.current.general = el
              }}
              className={styles.card}
            >
              <div className={styles.cardHeader}>
                <SlidersHorizontal size={17} className={styles.cardHeaderIcon} aria-hidden />
                <h2 className={styles.cardTitle}>{t('settings.cat.general')}</h2>
              </div>

              <div className={styles.settingRow}>
                <div className={styles.settingText}>
                  <span className={styles.fieldLabel}>{t('settings.language')}</span>
                  <p className={styles.rowHint}>{t('settings.languageHint')}</p>
                </div>
                <select
                  className={styles.compactSelect}
                  value={settings.language}
                  onChange={(e) => save({ language: e.target.value as Language })}
                  aria-label={t('settings.language')}
                >
                  {languages.map((lang) => (
                    <option key={lang.code} value={lang.code}>
                      {lang.label}
                    </option>
                  ))}
                </select>
              </div>

              <div className={styles.divider} />

              <div className={styles.settingRow}>
                <div className={styles.settingText}>
                  <span className={styles.fieldLabel}>{t('settings.discordEnabled')}</span>
                  <p className={styles.rowHint}>{t('settings.discordEnabledHint')}</p>
                </div>
                <GlassSwitch
                  checked={settings.discord.enabled}
                  label={t('settings.discordEnabled')}
                  onCheckedChange={(checked) => save({ discord: { enabled: checked } })}
                />
              </div>

              {settings.discord.enabled ? (
                <>
                  <div className={styles.settingRow}>
                    <div className={styles.settingText}>
                      <span className={styles.fieldLabel}>{t('settings.discordShowIdle')}</span>
                      <p className={styles.rowHint}>{t('settings.discordShowIdleHint')}</p>
                    </div>
                    <GlassSwitch
                      checked={settings.discord.showIdle}
                      label={t('settings.discordShowIdle')}
                      onCheckedChange={(checked) => save({ discord: { showIdle: checked } })}
                    />
                  </div>
                  <div className={styles.settingRow}>
                    <div className={styles.settingText}>
                      <span className={styles.fieldLabel}>{t('settings.discordShowPlaying')}</span>
                      <p className={styles.rowHint}>{t('settings.discordShowPlayingHint')}</p>
                    </div>
                    <GlassSwitch
                      checked={settings.discord.showPlaying}
                      label={t('settings.discordShowPlaying')}
                      onCheckedChange={(checked) => save({ discord: { showPlaying: checked } })}
                    />
                  </div>
                </>
              ) : null}
            </section>
          ) : null}

          {/* 2. Appearance */}
          {visibleSet.has('appearance') ? (
            <section
              ref={(el) => {
                sectionRefs.current.appearance = el
              }}
              className={styles.card}
            >
              <div className={styles.cardHeader}>
                <Palette size={17} className={styles.cardHeaderIcon} aria-hidden />
                <h2 className={styles.cardTitle}>{t('settings.cat.appearance')}</h2>
              </div>

              <div className={styles.fieldBlock}>
                <span className={styles.fieldLabel}>{t('settings.colorTheme')}</span>
                <p className={styles.rowHint}>{t('settings.colorThemeHint')}</p>
              </div>

              <div className={styles.themeCardsGrid}>
                {themeModes.map(({ mode, label, desc }) => {
                  const selected = settings.theme.mode === mode
                  return (
                    <button
                      key={mode}
                      type="button"
                      className={`${styles.themePreviewCard} ${selected ? styles.themePreviewCardActive : ''}`}
                      onClick={() => save({ theme: { mode } })}
                      aria-pressed={selected}
                      data-testid={`theme-${mode}`}
                    >
                      <div className={`${styles.themeMock} ${styles[`mock_${mode}`]}`} aria-hidden>
                        <span className={styles.mockText}>Aa Text</span>
                        <span className={styles.mockBar} />
                        <span className={styles.mockPlay}>Play</span>
                      </div>
                      <div className={styles.themeMeta}>
                        <span className={styles.themeName}>
                          {label}{' '}
                          {selected ? (
                            <Check size={13} className={styles.themeCheck} aria-hidden />
                          ) : null}
                        </span>
                        <span className={styles.themeDesc}>{desc}</span>
                      </div>
                    </button>
                  )
                })}
              </div>

              <div className={styles.divider} />

              <div className={styles.settingRow}>
                <div className={styles.settingText}>
                  <span className={styles.fieldLabel}>{t('settings.reduceTransparency')}</span>
                  <p className={styles.rowHint}>{t('settings.reduceTransparencyHint')}</p>
                </div>
                <GlassSwitch
                  checked={settings.theme.reduceTransparency}
                  onCheckedChange={(checked) => save({ theme: { reduceTransparency: checked } })}
                  label={t('settings.reduceTransparency')}
                />
              </div>

              <div className={styles.settingRow}>
                <div className={styles.settingText}>
                  <span className={styles.fieldLabel}>{t('settings.reduceMotion')}</span>
                  <p className={styles.rowHint}>{t('settings.reduceMotionHint')}</p>
                </div>
                <GlassSwitch
                  checked={settings.theme.reduceMotion}
                  onCheckedChange={(checked) => save({ theme: { reduceMotion: checked } })}
                  label={t('settings.reduceMotion')}
                />
              </div>
            </section>
          ) : null}

          {/* 3. Accounts */}
          {visibleSet.has('accounts') ? (
            <section
              ref={(el) => {
                sectionRefs.current.accounts = el
              }}
              className={styles.card}
            >
              <div className={styles.cardHeader}>
                <UserRound size={17} className={styles.cardHeaderIcon} aria-hidden />
                <h2 className={styles.cardTitle}>{t('settings.cat.accounts')}</h2>
              </div>

              {activeAccount ? (
                <>
                  <div className={styles.accountHero}>
                    <PlayerHeadAvatar account={activeAccount} isActiveAccount size={46} />
                    <div>
                      <div className={styles.accountHeroName}>{activeAccount.username}</div>
                      <div className={styles.accountHeroSub}>
                        <span className={styles.greenDot} aria-hidden />
                        <span>
                          {activeAccount.type === 'offline'
                            ? t('account.type.offline')
                            : t('account.type.microsoft')}
                        </span>
                      </div>
                    </div>
                  </div>

                  <div className={styles.subCard}>
                    {accounts.map((acc) => {
                      const isActive = acc.id === activeAccount.id
                      return (
                        <div key={acc.id} className={styles.accountEntry}>
                          <PlayerHeadAvatar account={acc} isActiveAccount={isActive} size={32} />
                          <div className={styles.accountEntryInfo}>
                            <span className={styles.accountEntryName}>{acc.username}</span>
                            <span className={styles.accountEntryMeta}>
                              {acc.type === 'offline'
                                ? t('account.type.offline')
                                : t('account.type.microsoft')}
                              {isActive ? ` · ${t('common.active')}` : ''}
                            </span>
                          </div>

                          <div className={styles.accountEntryActions}>
                            {!isActive ? (
                              <button
                                type="button"
                                className={styles.textActionBtn}
                                onClick={() =>
                                  setActiveAccount.mutate(acc.id, {
                                    onSuccess: () =>
                                      pushToast(
                                        t('toast.accountActive', { username: acc.username }),
                                      ),
                                    onError: (err) =>
                                      pushToast(errorMessage(err, t('error.unknown')), 'error'),
                                  })
                                }
                              >
                                {t('settings.accountsSelect')}
                              </button>
                            ) : null}
                            {acc.type === 'microsoft' ? (
                              <button
                                type="button"
                                className={styles.textActionBtn}
                                disabled={syncMinecraft.isPending}
                                onClick={() =>
                                  syncMinecraft.mutate(
                                    { accountId: acc.id },
                                    {
                                      onError: (err) =>
                                        pushToast(
                                          errorMessage(err, t('error.unknown')),
                                          'error',
                                        ),
                                    },
                                  )
                                }
                              >
                                {t('settings.syncProfile')}
                              </button>
                            ) : null}
                            <button
                              type="button"
                              className={styles.textActionBtn}
                              disabled={signOut.isPending}
                              onClick={() =>
                                signOut.mutate(acc.id, {
                                  onSuccess: () =>
                                    pushToast(t('account.signedOut', { username: acc.username })),
                                  onError: (err) =>
                                    pushToast(errorMessage(err, t('error.unknown')), 'error'),
                                })
                              }
                            >
                              <LogOut size={13} aria-hidden />
                              <span>{t('account.signOut')}</span>
                            </button>
                          </div>
                        </div>
                      )
                    })}
                  </div>
                </>
              ) : (
                <p className={styles.rowHint}>{t('account.noneHint')}</p>
              )}

              <div className={styles.fieldBlock}>
                <span className={styles.fieldLabel}>{t('settings.anotherAccount')}</span>
                <p className={styles.rowHint}>{t('settings.accountsHint')}</p>
                <GlassButton
                  variant="primary"
                  onClick={() => setAccountDialogOpen(true)}
                  data-testid="settings-add-account"
                >
                  {t('settings.signInMicrosoft')}
                </GlassButton>
              </div>
            </section>
          ) : null}

          {/* 4. Updates */}
          {visibleSet.has('updates') ? (
            <section
              ref={(el) => {
                sectionRefs.current.updates = el
              }}
              className={styles.card}
            >
              <div className={styles.cardHeader}>
                <RefreshCw size={17} className={styles.cardHeaderIcon} aria-hidden />
                <h2 className={styles.cardTitle}>{t('settings.cat.updates')}</h2>
              </div>

              <div className={styles.subCardRow}>
                <div className={styles.subCardLeft}>
                  <img
                    src={mseLogo}
                    alt={t('app.name')}
                    width={34}
                    height={34}
                    className={styles.launcherLogo}
                  />
                  <div>
                    <div className={styles.fieldLabel}>{t('app.name')}</div>
                    <div className={styles.rowHint}>
                      {appVersion}
                      {updateInfo ? ` · ${modeLabel}` : ''}
                      {updateInfo?.updateAvailable
                        ? ` · ${t('settings.updateAvailable', {
                            version: updateInfo.latestVersion,
                            mode: modeLabel,
                          })}`
                        : updateCheckedOnce
                          ? ` · ${t('settings.upToDate')}`
                          : ''}
                    </div>
                    {isUpdating && updateProgress ? (
                      <div className={styles.rowHint}>
                        {updateProgress.detail ?? updateProgress.stage}
                        {updateProgress.total > 0
                          ? ` (${formatBytes(updateProgress.completed)} / ${formatBytes(updateProgress.total)})`
                          : ''}
                      </div>
                    ) : null}
                    {updateInfo?.updateAvailable &&
                    (!updateInfo.downloadUrl || !updateInfo.assetName || !updateInfo.sha256) ? (
                      <div className={styles.rowHint}>{t('settings.updateNoChecksum')}</div>
                    ) : updateInfo?.updateAvailable && updateInfo.canAutoInstall === false ? (
                      <div className={styles.rowHint}>{t('settings.updateManualPackage')}</div>
                    ) : null}
                    {updateErrorMsg ? (
                      <div className={styles.errorInline}>{updateErrorMsg}</div>
                    ) : null}
                  </div>
                </div>

                <div className={styles.subCardActions}>
                  {updateInfo?.updateAvailable &&
                  updateInfo.downloadUrl &&
                  updateInfo.assetName &&
                  updateInfo.sha256 &&
                  updateInfo.canAutoInstall !== false ? (
                    <GlassButton
                      size="sm"
                      variant="primary"
                      disabled={isUpdating}
                      icon={isUpdating ? <Spinner size={12} /> : <Download size={12} aria-hidden />}
                      onClick={() => void handleInstallUpdate()}
                      data-testid="update-install-btn"
                    >
                      {updateProgressLabel}
                    </GlassButton>
                  ) : updateInfo?.updateAvailable ? (
                    <GlassButton
                      size="sm"
                      variant="primary"
                      icon={<ExternalLink size={12} aria-hidden />}
                      onClick={() => {
                        void invoke('shell:openExternal', { url: GITHUB_RELEASES_URL }).catch((err) =>
                          pushToast(errorMessage(err, t('error.unknown')), 'error'),
                        )
                      }}
                    >
                      {t('settings.updateManual')}
                    </GlassButton>
                  ) : null}
                  <GlassButton
                    size="sm"
                    variant="ghost"
                    disabled={checkingUpdate || isUpdating}
                    onClick={() => void handleCheckUpdates()}
                    data-testid="update-check-btn"
                  >
                    {checkingUpdate ? t('settings.checkingUpdate') : t('settings.checkUpdate')}
                  </GlassButton>
                </div>
              </div>
            </section>
          ) : null}

          {/* 5. Game */}
          {visibleSet.has('game') ? (
            <section
              ref={(el) => {
                sectionRefs.current.game = el
              }}
              className={styles.card}
              data-testid="java-settings-card"
            >
              <div className={styles.cardHeader}>
                <Gamepad2 size={17} className={styles.cardHeaderIcon} aria-hidden />
                <h2 className={styles.cardTitle}>{t('settings.cat.game')}</h2>
              </div>

              <div className={styles.fieldBlock}>
                <span className={styles.fieldLabel}>{t('settings.jvmPreset')}</span>
                <p className={styles.rowHint}>{t('settings.jvmPresetHint')}</p>
                <div className={styles.presetRow}>
                  {jvmPresets.map(({ preset, label }) => {
                    const isSelected = settings.java.jvmPreset === preset
                    return (
                      <button
                        key={preset}
                        type="button"
                        className={`${styles.presetChip} ${isSelected ? styles.presetChipActive : ''}`}
                        aria-pressed={isSelected}
                        data-testid={`jvm-preset-${preset}`}
                        onClick={() => save({ java: { jvmPreset: preset } })}
                      >
                        {label}
                      </button>
                    )
                  })}
                </div>
              </div>

              {settings.java.jvmPreset === 'custom' ? (
                <div className={styles.fieldBlock}>
                  <span className={styles.fieldLabel}>{t('settings.customJvmArgs')}</span>
                  <p className={styles.rowHint}>{t('settings.customJvmArgsHint')}</p>
                  <input
                    type="text"
                    className={styles.textInput}
                    value={customJvmArgsInput}
                    placeholder="-XX:+UnlockExperimentalVMOptions ..."
                    onChange={(event) => {
                      customJvmArgsDirtyRef.current = true
                      setCustomJvmArgsInput(event.target.value)
                    }}
                    onBlur={() => {
                      if (!customJvmArgsDirtyRef.current) return
                      customJvmArgsDirtyRef.current = false
                      save({ java: { customJvmArgs: customJvmArgsInput } })
                    }}
                    onKeyDown={(event) => {
                      if (event.key === 'Enter') {
                        customJvmArgsDirtyRef.current = false
                        save({ java: { customJvmArgs: customJvmArgsInput } })
                      }
                    }}
                  />
                </div>
              ) : null}

              <div className={styles.divider} />

              {totalMb === null ? (
                <p className={styles.warning}>{t('settings.memoryUnknown')}</p>
              ) : (
                <>
                  <div className={styles.valueRow}>
                    <span className={styles.fieldLabel}>{t('settings.memoryMax')}</span>
                    <span className={styles.value}>{Math.min(maxMb, effectiveMaxAllowed)} MB</span>
                  </div>
                  <GlassSlider
                    value={Math.min(maxMb, effectiveMaxAllowed)}
                    min={MEMORY_FLOOR}
                    max={Math.max(MEMORY_FLOOR, effectiveMaxAllowed)}
                    step={MEMORY_STEP}
                    label={t('settings.memoryMax')}
                    onValueChange={(value) => setMaxMb(Math.min(value, effectiveMaxAllowed))}
                    onValueCommit={(value) => saveMemory(Math.min(value, effectiveMaxAllowed), minMb)}
                  />

                  <div className={styles.valueRow}>
                    <span className={styles.fieldLabel}>{t('settings.memoryMin')}</span>
                    <span className={styles.value}>
                      {Math.min(minMb, maxMb, effectiveMaxAllowed)} MB
                    </span>
                  </div>
                  <GlassSlider
                    value={Math.min(minMb, maxMb, effectiveMaxAllowed)}
                    min={MEMORY_FLOOR}
                    max={Math.max(MEMORY_FLOOR, Math.min(maxMb, effectiveMaxAllowed))}
                    step={MEMORY_STEP}
                    label={t('settings.memoryMin')}
                    onValueChange={setMinMb}
                    onValueCommit={(value) => saveMemory(Math.min(maxMb, effectiveMaxAllowed), value)}
                  />

                  <p className={styles.rowHint}>
                    {t('settings.memoryTotal', { total: totalMb })}
                    {freeMb === null ? '' : ` · ${t('settings.memoryFree', { free: freeMb })}`}
                  </p>
                  {memoryHigh ? <p className={styles.warning}>{t('settings.memoryHigh')}</p> : null}
                  {is32Bit ? (
                    <p className={styles.warning} data-testid="memory-32bit-warning">
                      {t('settings.java32BitWarning')}
                    </p>
                  ) : null}
                </>
              )}

              <div className={styles.divider} />

              <div className={styles.settingRow}>
                <div className={styles.settingText}>
                  <span className={styles.fieldLabel}>{t('settings.javaPreferManaged')}</span>
                  <p className={styles.rowHint}>{t('settings.javaPreferManagedHint')}</p>
                </div>
                <GlassSwitch
                  checked={settings.java.preferManaged}
                  onCheckedChange={(checked) => save({ java: { preferManaged: checked } })}
                  label={t('settings.javaPreferManaged')}
                />
              </div>

              <div className={styles.fieldBlock}>
                <div className={styles.valueRow}>
                  <span className={styles.fieldLabel}>{t('settings.javaDetected')}</span>
                  <GlassButton
                    size="sm"
                    variant="ghost"
                    icon={javaQuery.isFetching ? <Spinner size={12} /> : <RefreshCw size={12} aria-hidden />}
                    disabled={javaQuery.isFetching}
                    onClick={() => void javaQuery.refetch()}
                  >
                    {t('settings.javaRedetect')}
                  </GlassButton>
                </div>

                {javaQuery.data && javaQuery.data.length > 0 ? (
                  <ul className={styles.runtimeList} data-testid="java-runtimes-list">
                    {javaQuery.data.map((runtime) => {
                      const hasCustomPath = Boolean(settings.java.customPath?.trim())
                      const isSelected = hasCustomPath
                        ? settings.java.customPath === runtime.path
                        : settings.java.preferManaged && runtime.managed
                      return (
                        <li key={runtime.path} className={styles.runtimeItem}>
                          <div className={styles.runtimeText}>
                            <span className={styles.runtimeName}>
                              Java {runtime.majorVersion} ({runtime.version}) ·{' '}
                              {runtime.bits === 32 ? '32-bit' : '64-bit'}
                            </span>
                            <span className={styles.runtimeMeta}>{runtime.path}</span>
                          </div>
                          {isSelected ? (
                            <span className={styles.activePill}>{t('settings.accountsActive')}</span>
                          ) : (
                            <GlassButton
                              size="sm"
                              variant="ghost"
                              onClick={() =>
                                save({ java: { preferManaged: false, customPath: runtime.path } })
                              }
                            >
                              {t('settings.accountsSelect')}
                            </GlassButton>
                          )}
                        </li>
                      )
                    })}
                  </ul>
                ) : null}
              </div>

              <div className={styles.fieldBlock}>
                <span className={styles.fieldLabel}>{t('settings.javaCustomPath')}</span>
                <div className={styles.inputRow}>
                  <input
                    type="text"
                    className={styles.textInput}
                    value={customPathInput}
                    placeholder={t('settings.javaCustomPlaceholder')}
                    onChange={(event) => {
                      customPathDirtyRef.current = true
                      setCustomPathInput(event.target.value)
                    }}
                  />
                  <GlassButton
                    size="sm"
                    variant="ghost"
                    disabled={!customPathInput.trim() || validateJava.isPending}
                    onClick={() => {
                      validateJava.mutate(customPathInput.trim(), {
                        onSuccess: (result) => {
                          customPathDirtyRef.current = false
                          save({
                            java: { customPath: customPathInput.trim(), preferManaged: false },
                          })
                          pushToast(
                            t('settings.javaValid', {
                              version: result.version,
                              bits: result.bits,
                              vendor: result.vendor ?? 'Java',
                            }),
                          )
                        },
                        onError: (error) => {
                          pushToast(errorMessage(error, t('error.unknown')), 'error')
                        },
                      })
                    }}
                  >
                    {t('settings.javaValidate')}
                  </GlassButton>
                  {settings.java.customPath ? (
                    <GlassButton
                      size="sm"
                      variant="ghost"
                      onClick={() => {
                        customPathDirtyRef.current = false
                        setCustomPathInput('')
                        save({ java: { customPath: null, preferManaged: true } })
                      }}
                    >
                      {t('settings.javaReset')}
                    </GlassButton>
                  ) : null}
                </div>
              </div>

              {is32Bit ? (
                <div className={styles.warningBox}>
                  <AlertCircle size={15} aria-hidden />
                  <span>{t('settings.java32BitWarning')}</span>
                </div>
              ) : null}
            </section>
          ) : null}

          {/* 6. Network */}
          {visibleSet.has('network') ? (
            <section
              ref={(el) => {
                sectionRefs.current.network = el
              }}
              className={styles.card}
            >
              <div className={styles.cardHeader}>
                <Globe size={17} className={styles.cardHeaderIcon} aria-hidden />
                <h2 className={styles.cardTitle}>{t('settings.cat.network')}</h2>
              </div>

              <div className={styles.valueRow}>
                <span className={styles.fieldLabel}>{t('settings.parallelism')}</span>
                <span className={styles.value}>
                  {t('settings.parallelismValue', { count: parallelism })}
                </span>
              </div>
              <GlassSlider
                value={parallelism}
                min={PARALLEL_MIN}
                max={PARALLEL_MAX}
                step={1}
                label={t('settings.parallelism')}
                onValueChange={setParallelism}
                onValueCommit={(value) => save({ downloads: { parallelism: value } })}
              />
              <p className={styles.rowHint}>{t('settings.parallelismHint')}</p>
            </section>
          ) : null}

          {/* 7. Storage */}
          {visibleSet.has('storage') ? (
            <section
              ref={(el) => {
                sectionRefs.current.storage = el
              }}
              className={styles.card}
            >
              <div className={styles.cardHeader}>
                <HardDrive size={17} className={styles.cardHeaderIcon} aria-hidden />
                <h2 className={styles.cardTitle}>{t('settings.cat.storage')}</h2>
              </div>

              <StorageBreakdown />
            </section>
          ) : null}

          {/* 8. Cleaner */}
          {visibleSet.has('cleaner') ? (
            <section
              ref={(el) => {
                sectionRefs.current.cleaner = el
              }}
              className={styles.card}
            >
              <div className={styles.cardHeader}>
                <Eraser size={17} className={styles.cardHeaderIcon} aria-hidden />
                <h2 className={styles.cardTitle}>{t('settings.cat.cleaner')}</h2>
              </div>

              <CleanerPanel />
            </section>
          ) : null}

          {/* 9. About */}
          {visibleSet.has('about') ? (
            <section
              ref={(el) => {
                sectionRefs.current.about = el
              }}
              className={styles.card}
            >
              <div className={styles.cardHeader}>
                <Info size={17} className={styles.cardHeaderIcon} aria-hidden />
                <h2 className={styles.cardTitle}>{t('settings.cat.about')}</h2>
              </div>

              <div className={styles.subCardRow}>
                <div>
                  <div className={styles.fieldLabel}>{t('settings.version')}</div>
                  <div className={styles.rowHint}>
                    {t('app.name')} {appVersion} · {platformLabel()}
                  </div>
                </div>
                <GlassButton
                  size="sm"
                  variant="ghost"
                  icon={<Copy size={13} aria-hidden />}
                  onClick={() => {
                    if (!navigator.clipboard?.writeText) {
                      pushToast(t('error.unknown'), 'error')
                      return
                    }
                    void navigator.clipboard
                      .writeText(`MSE Launcher ${appVersion} (${platformLabel()})`)
                      .then(() => pushToast(t('settings.copied')))
                      .catch(() => pushToast(t('error.unknown'), 'error'))
                  }}
                >
                  {t('settings.copy')}
                </GlassButton>
              </div>

              <div className={styles.subCardRow}>
                <div>
                  <div className={styles.fieldLabel}>{t('settings.logsFolder')}</div>
                  <div className={styles.rowHint}>{t('settings.logsFolderHint')}</div>
                </div>
                <GlassButton
                  size="sm"
                  variant="ghost"
                  icon={<FolderOpen size={13} aria-hidden />}
                  onClick={() => {
                    void invoke('logs:openLauncherFolder', undefined).catch((err) =>
                      pushToast(errorMessage(err, t('error.unknown')), 'error'),
                    )
                  }}
                >
                  {t('settings.open')}
                </GlassButton>
              </div>

              <p className={styles.legalNote}>{t('settings.mojangDisclaimer')}</p>
            </section>
          ) : null}
        </div>
      </div>

      <AccountDialog open={accountDialogOpen} onOpenChange={setAccountDialogOpen} />
    </div>
  )
}
