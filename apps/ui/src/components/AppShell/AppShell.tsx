import { Suspense, lazy, useEffect, useMemo, useRef } from 'react'
import type { ReactNode } from 'react'
import type { LogLine } from '@mc/shared'
import { useQueryClient } from '@tanstack/react-query'
import { Navigate, Route, Routes, useLocation } from 'react-router'
import { AnimatePresence, motion } from 'motion/react'
import { useI18n } from '../../i18n'
import { invoke } from '../../api/launcher'
import { queryKeys, useActiveAccount, useInstances } from '../../api/queries'
import {
  handleCleanupTaskDone,
  handleLaunchTaskDone,
  handleLaunchTaskError,
} from '../../api/task-registration'
import {
  bufferTaskDone,
  bufferTaskError,
  bufferTaskProgress,
  useAppStore,
} from '../../stores/app-store'
import type { BreadcrumbSegment } from '../../stores/app-store'
import { GlassSidebar } from '../GlassSidebar/GlassSidebar'
import { HintProvider } from '../Hint/Hint'
import { InstallDock } from '../InstallDock/InstallDock'
import { TitleBar } from '../TitleBar/TitleBar'
import { Toaster } from '../Toaster/Toaster'
import { Home } from '../../screens/Home'
import styles from './AppShell.module.css'

const CommandPalette = lazy(() =>
  import('../CommandPalette/CommandPalette').then((m) => ({ default: m.CommandPalette })),
)
const SettingsModal = lazy(() =>
  import('../SettingsModal/SettingsModal').then((m) => ({ default: m.SettingsModal })),
)

function SettingsRouteRedirect(): ReactNode {
  const openSettingsModal = useAppStore((state) => state.openSettingsModal)
  useEffect(() => {
    openSettingsModal('general')
  }, [openSettingsModal])
  return <Navigate to="/" replace />
}
const Servers = lazy(() =>
  import('../../screens/Servers').then((m) => ({ default: m.Servers })),
)
const Console = lazy(() =>
  import('../../screens/Console').then((m) => ({ default: m.Console })),
)
const Instances = lazy(() =>
  import('../../screens/Instances').then((m) => ({ default: m.Instances })),
)
const InstanceDetail = lazy(() =>
  import('../../screens/InstanceDetail').then((m) => ({ default: m.InstanceDetail })),
)
const Browse = lazy(() =>
  import('../../screens/Browse').then((m) => ({ default: m.Browse })),
)
const Accounts = lazy(() =>
  import('../../screens/Accounts').then((m) => ({ default: m.Accounts })),
)
const SkinSelector = lazy(() =>
  import('../../screens/SkinSelector').then((m) => ({ default: m.SkinSelector })),
)
const Screenshots = lazy(() =>
  import('../../screens/Screenshots').then((m) => ({ default: m.Screenshots })),
)

function ShellLayout(): ReactNode {
  const { t } = useI18n()
  const tRef = useRef(t)
  useEffect(() => {
    tRef.current = t
  }, [t])
  const location = useLocation()
  const queryClient = useQueryClient()
  const { account, isLoading } = useActiveAccount()
  const instancesQuery = useInstances()
  const pushConsoleLines = useAppStore((state) => state.pushConsoleLines)
  const pushLauncherLogs = useAppStore((state) => state.pushLauncherLogs)
  const setLauncherLogs = useAppStore((state) => state.setLauncherLogs)
  const setLaunchTaskId = useAppStore((state) => state.setLaunchTaskId)
  const setLaunchInstanceId = useAppStore((state) => state.setLaunchInstanceId)
  const setLaunchProgress = useAppStore((state) => state.setLaunchProgress)
  const setIsGameRunning = useAppStore((state) => state.setIsGameRunning)
  const pushToast = useAppStore((state) => state.pushToast)
  const upsertInstallJob = useAppStore((state) => state.upsertInstallJob)
  const removeInstallJob = useAppStore((state) => state.removeInstallJob)
  const deepTrail = useAppStore((state) => state.breadcrumb)
  const setBreadcrumb = useAppStore((state) => state.setBreadcrumb)

  const trail = useMemo<BreadcrumbSegment[]>(() => {
    const path = location.pathname
    if (path.startsWith('/browse')) {
      return deepTrail ?? [{ label: t('nav.browse') }]
    }
    if (path.startsWith('/instances/')) {
      const id = path.slice('/instances/'.length)
      const instance = (instancesQuery.data ?? []).find((entry) => entry.id === id)
      return [
        { label: t('nav.instances'), to: '/instances' },
        { label: instance?.name ?? t('instances.detail') },
      ]
    }
    if (path.startsWith('/instances')) return [{ label: t('nav.instances') }]
    if (path.startsWith('/servers')) return [{ label: t('nav.servers') }]
    if (path.startsWith('/settings')) return [{ label: t('nav.settings') }]
    if (path.startsWith('/accounts')) return [{ label: t('nav.accounts') }]
    if (path.startsWith('/skins')) return [{ label: t('nav.skins') }]
    if (path.startsWith('/screenshots')) return [{ label: t('nav.screenshots') }]
    if (path.startsWith('/console')) return [{ label: t('nav.console') }]
    return [{ label: t('nav.home') }]
  }, [deepTrail, instancesQuery.data, location.pathname, t])

  useEffect(() => {
    if (!location.pathname.startsWith('/browse') && deepTrail !== null) {
      setBreadcrumb(null)
    }
  }, [deepTrail, location.pathname, setBreadcrumb])

  useEffect(() => {
    let menuAnnounced = false
    let realmsNoted = false
    const instanceRefreshedTasks = new Set<string>()
    const exitedLaunchTaskIds = new Set<string>()
    const rememberExitedLaunchTask = (taskId: string): void => {
      if (exitedLaunchTaskIds.size >= 16) {
        const oldest = exitedLaunchTaskIds.values().next().value
        if (oldest) exitedLaunchTaskIds.delete(oldest)
      }
      exitedLaunchTaskIds.add(taskId)
    }
    const systemLine = (line: string): LogLine => ({
      stream: 'system',
      line,
      time: new Date().toISOString(),
    })

    const offProgress = window.launcher.on('task:progress', ({ taskId, progress }) => {
      const state = useAppStore.getState()
      if (state.launchTaskId === taskId) {
        setLaunchProgress(progress)
        return
      }
      if (state.updateTaskId === taskId) {
        state.setUpdateProgress(progress)
        return
      }
      if (exitedLaunchTaskIds.has(taskId)) {
        return
      }
      const job = state.installJobs.find((entry) => entry.taskId === taskId)
      if (job) {
        if (!instanceRefreshedTasks.has(taskId) && (progress.stageIndex ?? 0) >= 1) {
          instanceRefreshedTasks.add(taskId)
          void queryClient.invalidateQueries({ queryKey: queryKeys.instances })
        }
        upsertInstallJob({ taskId, title: job.title, progress })
        return
      }
      if (state.cleanupTaskId !== taskId) {
        bufferTaskProgress(taskId, progress)
      }
    })
    const offDone = window.launcher.on('task:done', ({ taskId, result }) => {
      const state = useAppStore.getState()
      if (state.cleanupTaskId === taskId) {
        handleCleanupTaskDone(result, tRef.current, queryClient)
        return
      }
      if (state.updateTaskId === taskId) {
        state.setUpdateTaskId(null)
        state.setUpdateProgress(null)
        return
      }
      if (state.launchTaskId === taskId) {
        handleLaunchTaskDone(queryClient)
        return
      }
      if (exitedLaunchTaskIds.has(taskId)) {
        exitedLaunchTaskIds.delete(taskId)
        void queryClient.invalidateQueries({ queryKey: queryKeys.instances })
        return
      }
      const job = state.installJobs.find((entry) => entry.taskId === taskId)
      if (job) {
        instanceRefreshedTasks.delete(taskId)
        void queryClient.invalidateQueries({ queryKey: queryKeys.instances })
        void queryClient.invalidateQueries({ queryKey: ['content'] })
        void queryClient.invalidateQueries({ queryKey: queryKeys.storageOverview })
        void queryClient.invalidateQueries({ queryKey: ['cleaner', 'scan'] })
        pushToast(tRef.current('browse.installDone', { title: job.title }))
        removeInstallJob(taskId)
        void result
        return
      }
      bufferTaskDone(taskId, result)
    })
    const offError = window.launcher.on('task:error', ({ taskId, error }) => {
      void invoke('logs:appendClient', {
        stream: 'stderr',
        line: `Task error (${taskId}): [${error.code}] ${error.message}`,
      }).catch(() => {})
      const state = useAppStore.getState()
      if (state.cleanupTaskId === taskId) {
        state.setCleanupTaskId(null)
        pushToast(error.message, 'error')
        return
      }
      if (state.updateTaskId === taskId) {
        state.setUpdateTaskId(null)
        state.setUpdateProgress(null)
        state.setUpdateErrorMsg(error.message)
        pushToast(error.message, 'error')
        return
      }
      if (state.launchTaskId === taskId) {
        handleLaunchTaskError(error)
        return
      }
      if (exitedLaunchTaskIds.has(taskId)) {
        exitedLaunchTaskIds.delete(taskId)
        return
      }
      const job = state.installJobs.find((entry) => entry.taskId === taskId)
      if (job) {
        instanceRefreshedTasks.delete(taskId)
        void queryClient.invalidateQueries({ queryKey: queryKeys.instances })
        pushToast(`${job.title}: ${error.message}`, 'error')
        removeInstallJob(taskId)
        return
      }
      bufferTaskError(taskId, error)
    })
    let mounted = true
    const beforeLogCount = useAppStore.getState().launcherLogs.length
    void invoke('logs:launcherHistory', undefined)
      .then((history) => {
        if (!mounted || !Array.isArray(history) || history.length === 0) return
        const current = useAppStore.getState().launcherLogs
        if (current.length <= beforeLogCount) {
          setLauncherLogs(history)
          return
        }
        const historyKeys = new Set(history.map((l) => `${l.time}|${l.stream}|${l.line}`))
        const newLiveLines = current
          .slice(beforeLogCount)
          .filter((l) => !historyKeys.has(`${l.time}|${l.stream}|${l.line}`))
        setLauncherLogs([...history, ...newLiveLines])
      })
      .catch(() => {})
    const offLauncherLog = window.launcher.on('launcher:log', (incoming) => {
      if (Array.isArray(incoming) && incoming.length > 0) {
        pushLauncherLogs(incoming)
      }
    })
    const deferredLogs: LogLine[] = []
    const flushDeferredLogs = (): void => {
      if (deferredLogs.length === 0) return
      const batch = deferredLogs.splice(0, deferredLogs.length)
      pushConsoleLines(batch)
    }
    const onVisibilityChange = (): void => {
      if (!document.hidden) {
        flushDeferredLogs()
      }
    }
    document.addEventListener('visibilitychange', onVisibilityChange)

    const offLog = window.launcher.on('game:log', (payload) => {
      const incoming = Array.isArray(payload) ? payload : payload.lines
      if (!Array.isArray(incoming) || incoming.length === 0) return
      const extras: LogLine[] = []
      for (const line of incoming) {
        // Game may stop logging once the main menu loads; add a ready marker.
        if (!menuAnnounced && /textures-atlas|Narrator library/i.test(line.line)) {
          menuAnnounced = true
          extras.push(systemLine(tRef.current('console.menuReached')))
        }
        // Offline accounts always trigger benign Realms authorization warnings.
        if (!realmsNoted && /Could not authorize you against Realms server|Failed to parse into SignedJWT/i.test(line.line)) {
          realmsNoted = true
          extras.push(systemLine(tRef.current('console.realmsIgnored')))
        }
      }
      const combined = extras.length > 0 ? [...incoming, ...extras] : incoming
      if (document.hidden && !window.location.hash.startsWith('#/console')) {
        deferredLogs.push(...combined)
        if (deferredLogs.length > 1_500) {
          deferredLogs.splice(0, deferredLogs.length - 1_500)
        }
        return
      }
      pushConsoleLines(combined)
    })
    const offExit = window.launcher.on('game:exit', ({ instanceId, code }) => {
      const store = useAppStore.getState()
      const activeLaunchId = store.launchInstanceId
      if (activeLaunchId !== null && instanceId !== activeLaunchId) {
        return
      }
      if (store.launchTaskId) {
        rememberExitedLaunchTask(store.launchTaskId)
      }
      flushDeferredLogs()
      menuAnnounced = false
      realmsNoted = false
      setLaunchTaskId(null)
      setLaunchProgress(null)
      setLaunchInstanceId(null)
      setIsGameRunning(false)
      const time = new Date().toISOString()
      const exitMsg = tRef.current('console.exitCode', {
        code: code === null ? tRef.current('common.unknown') : code,
      })
      if (code !== null && code !== 0) {
        useAppStore.getState().setLastLaunchError({ message: exitMsg, time })
      }
      pushConsoleLines([{
        stream: code !== null && code !== 0 ? 'stderr' : 'system',
        line: exitMsg,
        time,
      }])
    })
    return () => {
      mounted = false
      flushDeferredLogs()
      document.removeEventListener('visibilitychange', onVisibilityChange)
      offProgress()
      offDone()
      offError()
      offLauncherLog()
      offLog()
      offExit()
    }
  }, [pushConsoleLines, pushLauncherLogs, pushToast, queryClient, removeInstallJob, setIsGameRunning, setLaunchInstanceId, setLaunchProgress, setLaunchTaskId, setLauncherLogs, upsertInstallJob])

  return (
    <HintProvider>
      <div className={styles.shell} data-testid="app-shell">
        <TitleBar trail={trail} account={account} loading={isLoading} />
        <div className={styles.workspace}>
          <GlassSidebar />
          <main className={styles.content}>
            <AnimatePresence mode="wait" initial={false}>
              <motion.div
                key={location.pathname}
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                exit={{
                  opacity: 0,
                  transition: { duration: 0.1, ease: 'easeIn' },
                }}
                transition={{ duration: 0.15, ease: 'easeOut' }}
                className={styles.pageContainer}
              >
                <Suspense fallback={null}>
                  <Routes location={location}>
                    <Route path="/" element={<Home />} />
                    <Route path="/instances" element={<Instances />} />
                    <Route path="/instances/:id" element={<InstanceDetail />} />
                    <Route path="/browse" element={<Browse />} />
                    <Route path="/servers" element={<Servers />} />
                    <Route path="/skins" element={<SkinSelector />} />
                    <Route path="/screenshots" element={<Screenshots />} />
                    <Route path="/accounts" element={<Accounts />} />
                    <Route path="/settings" element={<SettingsRouteRedirect />} />
                    <Route path="/console" element={<Console />} />
                    <Route path="*" element={<Navigate to="/" replace />} />
                  </Routes>
                </Suspense>
              </motion.div>
            </AnimatePresence>
          </main>
        </div>
        <Toaster dismissLabel={t('common.dismiss')} />
        <InstallDock />
        <Suspense fallback={null}>
          <SettingsModal />
        </Suspense>
        <Suspense fallback={null}>
          <CommandPalette />
        </Suspense>
      </div>
    </HintProvider>
  )
}

/** Kerangka jendela: rail kiri, bilah judul, konten, dan toast global. */
export function AppShell(): ReactNode {
  return <ShellLayout />
}
