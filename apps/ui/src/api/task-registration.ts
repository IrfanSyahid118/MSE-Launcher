import type { CleanupSummary, LauncherErrorData } from '@mc/shared'
import type { QueryClient } from '@tanstack/react-query'
import type { Translate } from '../i18n'
import { consumeBufferedTaskEvent, useAppStore } from '../stores/app-store'
import { formatBytes } from '../utils/launcher-helpers'
import { queryKeys } from './queries'

export function handleCleanupTaskDone(
  result: unknown,
  t: Translate,
  queryClient?: QueryClient,
): void {
  const { setCleanupTaskId, pushToast } = useAppStore.getState()
  setCleanupTaskId(null)
  if (queryClient) {
    void queryClient.invalidateQueries({ queryKey: queryKeys.downloadCacheStats })
    void queryClient.invalidateQueries({ queryKey: queryKeys.storageOverview })
    void queryClient.invalidateQueries({ queryKey: ['cleaner', 'scan'] })
  }
  const summary = result as CleanupSummary | undefined
  const files = summary?.removedFiles ?? 0
  const size = formatBytes(summary?.freedBytes ?? 0)
  const scheduledFiles = summary?.scheduledFiles ?? 0
  const scheduledBytes = summary?.scheduledBytes ?? 0
  if (scheduledFiles > 0 || scheduledBytes > 0) {
    pushToast(
      t('instances.cleanupDoneScheduled', {
        files,
        size,
        scheduledFiles,
        scheduledSize: formatBytes(scheduledBytes),
      }),
    )
    return
  }
  pushToast(t('instances.cleanupDone', { files, size }))
}

export function handleLaunchTaskDone(queryClient: QueryClient): void {
  const { launchInstanceId, setLaunchTaskId, setLaunchProgress, setIsGameRunning } =
    useAppStore.getState()
  setLaunchTaskId(null)
  setLaunchProgress(null)
  if (launchInstanceId !== null) {
    setIsGameRunning(true)
  }
  void queryClient.invalidateQueries({ queryKey: queryKeys.instances })
}

export function handleLaunchTaskError(error: LauncherErrorData): void {
  const {
    setLaunchTaskId,
    setLaunchProgress,
    setLaunchInstanceId,
    setLastLaunchError,
    pushConsoleLines,
    pushToast,
  } = useAppStore.getState()
  setLaunchTaskId(null)
  setLaunchProgress(null)
  setLaunchInstanceId(null)
  const time = new Date().toISOString()
  setLastLaunchError({ message: error.message, time })
  pushConsoleLines([{
    stream: 'stderr',
    line: error.message,
    time,
  }])
  pushToast(error.message, 'error')
}

export function registerLaunchTask(taskId: string, queryClient: QueryClient): void {
  const store = useAppStore.getState()
  const buffered = consumeBufferedTaskEvent(taskId)
  if (buffered?.error) {
    handleLaunchTaskError(buffered.error)
    return
  }
  if (buffered?.done) {
    handleLaunchTaskDone(queryClient)
    return
  }
  if (store.launchInstanceId === null) {
    // Game already exited before launch:start resolved; avoid leaving a dangling launchTaskId.
    void queryClient.invalidateQueries({ queryKey: queryKeys.instances })
    return
  }
  store.setLaunchTaskId(taskId)
  if (buffered?.progress) {
    store.setLaunchProgress(buffered.progress)
  }
  if (buffered?.logs && buffered.logs.length > 0) {
    store.restoreLaunchLogs(buffered.logs)
  }
}

export function registerCleanupTask(
  taskId: string,
  t: Translate,
  queryClient?: QueryClient,
): void {
  const store = useAppStore.getState()
  const buffered = consumeBufferedTaskEvent(taskId)
  if (buffered?.error) {
    store.setCleanupTaskId(null)
    store.pushToast(buffered.error.message, 'error')
    return
  }
  if (buffered?.done) {
    handleCleanupTaskDone(buffered.done.result, t, queryClient)
    return
  }
  store.setCleanupTaskId(taskId)
}

export function registerUpdateTask(taskId: string): void {
  const store = useAppStore.getState()
  const buffered = consumeBufferedTaskEvent(taskId)
  if (buffered?.error) {
    store.setUpdateTaskId(null)
    store.setUpdateProgress(null)
    store.setUpdateErrorMsg(buffered.error.message)
    store.pushToast(buffered.error.message, 'error')
    return
  }
  if (buffered?.done) {
    store.setUpdateTaskId(null)
    store.setUpdateProgress(null)
    return
  }
  store.setUpdateTaskId(taskId)
  store.setUpdateProgress(buffered?.progress ?? null)
}

export function registerInstallTask(
  taskId: string,
  title: string,
  queryClient: QueryClient,
  t: Translate,
): 'active' | 'done' | 'error' {
  const store = useAppStore.getState()
  const buffered = consumeBufferedTaskEvent(taskId)
  if (buffered?.error) {
    store.pushToast(`${title}: ${buffered.error.message}`, 'error')
    return 'error'
  }
  if (buffered?.done) {
    void queryClient.invalidateQueries({ queryKey: queryKeys.instances })
    void queryClient.invalidateQueries({ queryKey: ['content'] })
    store.pushToast(t('browse.installDone', { title }))
    return 'done'
  }
  store.upsertInstallJob({
    taskId,
    title,
    progress: buffered?.progress ?? null,
    ...(buffered?.logs ? { logs: buffered.logs } : {}),
  })
  return 'active'
}
