import { useEffect, useMemo, useRef, useState } from 'react'
import type { ReactNode } from 'react'
import { useNavigate } from 'react-router'
import { useQueryClient } from '@tanstack/react-query'
import {
  Pencil,
  Play,
  Plus,
  RefreshCw,
  Server,
  Trash2,
  Wifi,
  WifiOff,
} from 'lucide-react'
import type { InstanceServerEntry, ServerPingStatus, ServerResourcePackPolicy } from '@mc/shared'
import { useI18n } from '../i18n'
import { errorMessage } from '../api/launcher'
import {
  useActiveAccount,
  useAddInstanceServer,
  useEditInstanceServer,
  useInstanceServers,
  useInstances,
  usePingInstanceServer,
  useRemoveInstanceServer,
} from '../api/queries'
import { useLaunchInstance } from '../hooks/useLaunchInstance'
import { useAppStore } from '../stores/app-store'
import { resolveActiveInstance } from '../utils/launcher-helpers'
import { GlassButton } from '../components/GlassButton/GlassButton'
import { GlassDialog } from '../components/GlassDialog/GlassDialog'
import { InstanceIcon } from '../components/InstanceIcon/InstanceIcon'
import { ServerFavicon } from '../components/ServerFavicon/ServerFavicon'
import styles from './Servers.module.css'

export function Servers(): ReactNode {
  const { t } = useI18n()
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const instancesQuery = useInstances()
  const { account } = useActiveAccount()

  const selectedInstanceId = useAppStore((state) => state.selectedInstanceId)
  const pushToast = useAppStore((state) => state.pushToast)
  const { launchInstance, isAnyLaunchBusy, isGameRunning } = useLaunchInstance({ account })

  const instances = instancesQuery.data ?? []
  const selectedInstance = useMemo(
    () => resolveActiveInstance(instances, selectedInstanceId),
    [instances, selectedInstanceId],
  )
  const activeInstanceIdRef = useRef<string | null>(selectedInstance?.id ?? null)
  const isMountedRef = useRef(true)

  useEffect(() => {
    isMountedRef.current = true
    return () => {
      isMountedRef.current = false
    }
  }, [])

  const serversQuery = useInstanceServers(selectedInstance?.id ?? '')
  const addServer = useAddInstanceServer()
  const editServer = useEditInstanceServer()
  const removeServer = useRemoveInstanceServer()
  const pingServer = usePingInstanceServer()
  const { mutateAsync: pingServerMutate } = pingServer

  const [statuses, setStatuses] = useState<Record<string, ServerPingStatus | 'loading'>>({})
  const autoPingedIpsRef = useRef<Set<string>>(new Set())
  const [dialogOpen, setDialogOpen] = useState(false)
  const [dialogMode, setDialogMode] = useState<'add' | 'edit'>('add')
  const [editingOldIp, setEditingOldIp] = useState('')
  const [nameInput, setNameInput] = useState('')
  const [ipInput, setIpInput] = useState('')
  const [rpPolicy, setRpPolicy] = useState<ServerResourcePackPolicy>('prompt')
  const [hideFromHome, setHideFromHome] = useState(false)

  const servers = useMemo(() => serversQuery.data ?? [], [serversQuery.data])

  useEffect(() => {
    activeInstanceIdRef.current = selectedInstance?.id ?? null
    autoPingedIpsRef.current.clear()
    setStatuses({})
  }, [selectedInstance?.id])

  const pingOne = async (ip: string): Promise<void> => {
    const targetId = selectedInstance?.id ?? null
    if (!targetId) return
    setStatuses((prev) => ({ ...prev, [ip]: 'loading' }))
    try {
      const res = await pingServer.mutateAsync({
        instanceId: targetId,
        ip,
      })
      if (!isMountedRef.current || activeInstanceIdRef.current !== targetId) return
      setStatuses((prev) => ({ ...prev, [ip]: res }))
      if (res.favicon) {
        void queryClient.invalidateQueries({ queryKey: ['servers', targetId] })
      }
    } catch {
      if (!isMountedRef.current || activeInstanceIdRef.current !== targetId) return
      setStatuses((prev) => ({
        ...prev,
        [ip]: {
          ip,
          online: false,
          latencyMs: null,
          playersOnline: null,
          playersMax: null,
          motd: null,
          versionName: null,
          favicon: null,
          checkedAt: new Date().toISOString(),
        },
      }))
    }
  }

  useEffect(() => {
    const targetId = selectedInstance?.id
    if (!targetId || servers.length === 0) return
    for (const entry of servers) {
      if (autoPingedIpsRef.current.has(entry.ip)) continue
      autoPingedIpsRef.current.add(entry.ip)
      const ip = entry.ip
      setStatuses((prev) => ({ ...prev, [ip]: 'loading' }))
      void pingServerMutate({ instanceId: targetId, ip })
        .then((res) => {
          if (!isMountedRef.current || activeInstanceIdRef.current !== targetId) return
          setStatuses((prev) => ({ ...prev, [ip]: res }))
          if (res.favicon) {
            void queryClient.invalidateQueries({ queryKey: ['servers', targetId] })
          }
        })
        .catch(() => {
          if (!isMountedRef.current || activeInstanceIdRef.current !== targetId) return
          setStatuses((prev) => ({
            ...prev,
            [ip]: {
              ip,
              online: false,
              latencyMs: null,
              playersOnline: null,
              playersMax: null,
              motd: null,
              versionName: null,
              favicon: null,
              checkedAt: new Date().toISOString(),
            },
          }))
        })
    }
  }, [pingServerMutate, queryClient, selectedInstance?.id, servers])

  const pingAll = (): void => {
    for (const s of servers) {
      void pingOne(s.ip)
    }
  }

  const openAdd = (): void => {
    setDialogMode('add')
    setNameInput('')
    setIpInput('')
    setRpPolicy('prompt')
    setHideFromHome(false)
    setEditingOldIp('')
    setDialogOpen(true)
  }

  const openEdit = (entry: InstanceServerEntry): void => {
    setDialogMode('edit')
    setNameInput(entry.name)
    setIpInput(entry.ip)
    setRpPolicy(entry.resourcePackPolicy ?? 'prompt')
    setHideFromHome(Boolean(entry.hideFromHome))
    setEditingOldIp(entry.ip)
    setDialogOpen(true)
  }

  const handleSave = async (e: React.FormEvent): Promise<void> => {
    e.preventDefault()
    if (!selectedInstance || !nameInput.trim() || !ipInput.trim()) return
    const targetId = selectedInstance.id
    const trimmedName = nameInput.trim()
    const trimmedIp = ipInput.trim()
    try {
      if (dialogMode === 'add') {
        await addServer.mutateAsync({
          instanceId: targetId,
          name: trimmedName,
          ip: trimmedIp,
          resourcePackPolicy: rpPolicy,
          hideFromHome,
        })
      } else {
        await editServer.mutateAsync({
          instanceId: targetId,
          oldIp: editingOldIp,
          name: trimmedName,
          newIp: trimmedIp,
          resourcePackPolicy: rpPolicy,
          hideFromHome,
        })
        if (isMountedRef.current && activeInstanceIdRef.current === targetId && editingOldIp && editingOldIp !== trimmedIp) {
          autoPingedIpsRef.current.delete(editingOldIp)
          setStatuses((prev) => {
            if (!(editingOldIp in prev)) return prev
            const next = { ...prev }
            delete next[editingOldIp]
            return next
          })
        }
      }
      pushToast(t('instance.saved'))
      if (isMountedRef.current && activeInstanceIdRef.current === targetId) {
        setDialogOpen(false)
      }
    } catch (err) {
      pushToast(errorMessage(err, t('error.unknown')), 'error')
    }
  }

  const handleJoin = async (ip: string): Promise<void> => {
    if (!selectedInstance) return
    await launchInstance(selectedInstance, ip)
  }

  return (
    <div className={styles.page} data-testid="servers-screen">
      <header className={styles.header}>
        <div>
          <h1 className={styles.title}>{t('nav.servers')}</h1>
          <p className={styles.subtitle}>
            {selectedInstance
              ? t('servers.subtitleForInstance', { name: selectedInstance.name })
              : t('instances.empty')}
          </p>
        </div>

        {selectedInstance ? (
          <div className={styles.headerActions}>
            <div className={styles.targetChip}>
              <InstanceIcon instance={selectedInstance} size={22} />
              <span>{selectedInstance.name}</span>
            </div>
            <GlassButton
              size="sm"
              variant="ghost"
              icon={<RefreshCw size={14} aria-hidden />}
              onClick={pingAll}
              disabled={servers.length === 0}
            >
              {t('servers.refreshPing')}
            </GlassButton>
            <GlassButton
              size="sm"
              variant="primary"
              icon={<Plus size={14} aria-hidden />}
              onClick={openAdd}
            >
              {t('servers.add')}
            </GlassButton>
          </div>
        ) : null}
      </header>

      {!selectedInstance ? (
        <div className={styles.empty}>
          <p>{t('instances.empty')}</p>
          <GlassButton variant="primary" onClick={() => navigate('/instances')}>
            {t('instances.title')}
          </GlassButton>
        </div>
      ) : servers.length === 0 ? (
        <div className={styles.empty}>
          <Server size={32} className={styles.emptyIcon} aria-hidden />
          <p>{t('servers.empty')}</p>
          <GlassButton variant="primary" icon={<Plus size={14} aria-hidden />} onClick={openAdd}>
            {t('servers.add')}
          </GlassButton>
        </div>
      ) : (
        <div className={styles.list}>
          {servers.map((entry, idx) => {
            const st = statuses[entry.ip]
            const loadingPing = st === 'loading'
            const resolved = st && st !== 'loading' ? st : null
            const online = resolved ? resolved.online : null
            const serverIcon = resolved?.favicon ?? entry.icon ?? null

            return (
              <div key={`${entry.ip}-${idx}`} className={styles.card}>
                <div className={styles.cardIcon}>
                  <ServerFavicon icon={serverIcon} size={40} fallbackSize={20} />
                </div>

                <div className={styles.cardInfo}>
                  <span className={styles.cardName}>{entry.name}</span>
                  <span className={styles.cardIp}>{entry.ip}</span>
                </div>

                <div className={styles.cardStatus}>
                  {loadingPing ? (
                    <span className={styles.pingPending}>{t('common.loading')}</span>
                  ) : online === true && resolved ? (
                    <span className={styles.pingOnline}>
                      <Wifi size={13} aria-hidden />
                      <span>
                        {resolved.playersOnline ?? 0}/{resolved.playersMax ?? 0}
                        {typeof resolved.latencyMs === 'number' ? ` · ${resolved.latencyMs}ms` : ''}
                      </span>
                    </span>
                  ) : online === false ? (
                    <span className={styles.pingOffline}>
                      <WifiOff size={13} aria-hidden />
                      <span>Offline</span>
                    </span>
                  ) : null}
                </div>

                <div className={styles.cardActions}>
                  <GlassButton
                    size="sm"
                    variant="primary"
                    icon={<Play size={13} aria-hidden />}
                    disabled={isAnyLaunchBusy || !selectedInstance.minecraftVersion}
                    onClick={() => void handleJoin(entry.ip)}
                  >
                    {t('servers.join')}
                  </GlassButton>
                  <button
                    type="button"
                    className={styles.iconBtn}
                    onClick={() => void pingOne(entry.ip)}
                    aria-label={t('servers.refreshPing')}
                    title={t('servers.refreshPing')}
                  >
                    <RefreshCw size={14} aria-hidden />
                  </button>
                  <button
                    type="button"
                    className={styles.iconBtn}
                    disabled={isGameRunning}
                    onClick={() => openEdit(entry)}
                    aria-label={t('servers.edit')}
                    title={t('servers.edit')}
                  >
                    <Pencil size={14} aria-hidden />
                  </button>
                  <button
                    type="button"
                    className={`${styles.iconBtn} ${styles.iconBtnDanger}`}
                    disabled={removeServer.isPending || isAnyLaunchBusy}
                    onClick={() => {
                      void removeServer
                        .mutateAsync({ instanceId: selectedInstance.id, ip: entry.ip })
                        .catch((err) => pushToast(errorMessage(err, t('error.unknown')), 'error'))
                    }}
                    aria-label={t('instances.delete')}
                    title={t('instances.delete')}
                  >
                    <Trash2 size={14} aria-hidden />
                  </button>
                </div>
              </div>
            )
          })}
        </div>
      )}

      <GlassDialog
        open={dialogOpen}
        onOpenChange={setDialogOpen}
        title={dialogMode === 'add' ? t('servers.add') : t('servers.edit')}
        closeLabel={t('common.close')}
      >
        <form className={styles.form} onSubmit={(e) => void handleSave(e)}>
          <label className={styles.field}>
            <span>{t('instance.name')}</span>
            <input
              type="text"
              required
              value={nameInput}
              onChange={(e) => setNameInput(e.target.value)}
              placeholder="Survival SMP"
            />
          </label>
          <label className={styles.field}>
            <span>{t('servers.address')}</span>
            <input
              type="text"
              required
              value={ipInput}
              onChange={(e) => setIpInput(e.target.value)}
              placeholder="play.example.net"
            />
          </label>
          <label className={styles.field}>
            <span>{t('servers.resourcePack')}</span>
            <select
              value={rpPolicy}
              onChange={(e) => setRpPolicy(e.target.value as ServerResourcePackPolicy)}
            >
              <option value="prompt">{t('instance.serverResourcePackPrompt')}</option>
              <option value="enabled">{t('instance.serverResourcePackEnabled')}</option>
              <option value="disabled">{t('instance.serverResourcePackDisabled')}</option>
            </select>
          </label>
          <label className={styles.checkboxRow}>
            <input
              type="checkbox"
              checked={hideFromHome}
              onChange={(e) => setHideFromHome(e.target.checked)}
            />
            <span>{t('instance.serverHideFromHome')}</span>
          </label>
          <div className={styles.formActions}>
            <GlassButton type="button" variant="ghost" onClick={() => setDialogOpen(false)}>
              {t('common.cancel')}
            </GlassButton>
            <GlassButton
              type="submit"
              variant="primary"
              disabled={addServer.isPending || editServer.isPending}
            >
              {t('common.save')}
            </GlassButton>
          </div>
        </form>
      </GlassDialog>
    </div>
  )
}
