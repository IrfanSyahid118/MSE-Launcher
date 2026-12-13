import { useCallback, useRef, useState } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import type { Account, Instance } from '@mc/shared'
import { useI18n } from '../i18n'
import { errorMessage, invoke } from '../api/launcher'
import { registerLaunchTask } from '../api/task-registration'
import { useAppStore } from '../stores/app-store'

export interface UseLaunchInstanceOptions {
  account: Account | null | undefined
}

export function useLaunchInstance({ account }: UseLaunchInstanceOptions) {
  const { t } = useI18n()
  const queryClient = useQueryClient()
  const launchInFlightRef = useRef(false)
  const [launchingId, setLaunchingId] = useState<string | null>(null)

  const launchTaskId = useAppStore((state) => state.launchTaskId)
  const launchInstanceId = useAppStore((state) => state.launchInstanceId)
  const isGameRunning = useAppStore((state) => state.isGameRunning)
  const setLaunchInstanceId = useAppStore((state) => state.setLaunchInstanceId)
  const setLastLaunchInstanceId = useAppStore((state) => state.setLastLaunchInstanceId)
  const setLaunchProgress = useAppStore((state) => state.setLaunchProgress)
  const setLastLaunchError = useAppStore((state) => state.setLastLaunchError)
  const clearConsole = useAppStore((state) => state.clearConsole)
  const pushConsoleLines = useAppStore((state) => state.pushConsoleLines)
  const pushToast = useAppStore((state) => state.pushToast)

  const isAnyLaunchBusy =
    launchingId !== null || launchTaskId !== null || isGameRunning

  const launchInstance = useCallback(
    async (instance: Instance, serverAddress?: string): Promise<boolean> => {
      const store = useAppStore.getState()
      if (launchInFlightRef.current || store.launchTaskId !== null || store.isGameRunning) {
        return false
      }
      if (!instance.minecraftVersion) {
        pushToast(t('home.play.unavailable'), 'error')
        return false
      }
      if (!account) {
        pushToast(t('play.reason.account'), 'error')
        return false
      }

      launchInFlightRef.current = true
      setLaunchingId(instance.id)
      setLaunchInstanceId(instance.id)
      setLastLaunchInstanceId(instance.id)
      setLastLaunchError(null)
      clearConsole()
      setLaunchProgress({ stage: t('home.launching'), completed: 0, total: 1000 })

      try {
        const res = await invoke('launch:start', {
          instanceId: instance.id,
          versionId: instance.minecraftVersion,
          ...(serverAddress ? { serverAddress } : {}),
        })
        registerLaunchTask(res.taskId, queryClient)
        return true
      } catch (err) {
        const msg = errorMessage(err, t('error.unknown'))
        const time = new Date().toISOString()
        setLaunchInstanceId(null)
        setLaunchProgress(null)
        setLastLaunchError({ message: msg, time })
        pushConsoleLines([{ stream: 'stderr', line: msg, time }])
        pushToast(msg, 'error')
        return false
      } finally {
        launchInFlightRef.current = false
        setLaunchingId(null)
      }
    },
    [
      account,
      clearConsole,
      pushConsoleLines,
      pushToast,
      queryClient,
      setLastLaunchError,
      setLastLaunchInstanceId,
      setLaunchInstanceId,
      setLaunchProgress,
      t,
    ],
  )

  return {
    launchInstance,
    launchingId,
    launchInstanceId,
    launchTaskId,
    isGameRunning,
    isAnyLaunchBusy,
  }
}
