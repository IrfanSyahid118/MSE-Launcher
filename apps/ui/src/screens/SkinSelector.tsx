import { useEffect, useMemo, useRef, useState } from 'react'
import type { ChangeEvent, ReactNode } from 'react'
import { useNavigate } from 'react-router'
import { useQueryClient } from '@tanstack/react-query'
import {
  AlertTriangle,
  Check,
  ChevronDown,
  ChevronUp,
  Clock,
  Download,
  Move,
  Pencil,
  Plus,
  RefreshCw,
  Shield,
  ShieldOff,
  X,
} from 'lucide-react'
import { useI18n } from '../i18n'
import {
  useActiveAccount,
  useInstallContent,
  useInstances,
  useSetActiveCape,
  useSyncMinecraftProfile,
  useUpdateAccountSkin,
} from '../api/queries'
import { errorMessage, invoke } from '../api/launcher'
import { registerInstallTask } from '../api/task-registration'
import { getSkinScopeId, useAppStore } from '../stores/app-store'
import { resolveActiveInstance } from '../utils/launcher-helpers'
import { MinecraftSkin3D } from '../components/MinecraftSkin/MinecraftSkin3D'
import { SkinThumbnail } from '../components/MinecraftSkin/SkinThumbnail'
import { resolveSkinUrl, useActiveSkin } from '../components/MinecraftSkin/useActiveSkin'
import {
  extractCapeFaces,
  extractSkinFaces,
  getAlexSkinDataUrl,
  getSteveSkinDataUrl,
} from '../components/MinecraftSkin/skin-textures'
import { GlassDialog } from '../components/GlassDialog/GlassDialog'
import { RightSidebar } from '../components/RightSidebar/RightSidebar'
import styles from './SkinSelector.module.css'

interface SkinEntry {
  id: string
  name: string
  skinUrl: string
}

/** Model lengan: klasik 4 px atau slim 3 px. */
type ArmModel = 'classic' | 'slim'

const DEFAULT_STEVE: SkinEntry = { id: 'steve', name: 'Steve', skinUrl: getSteveSkinDataUrl() }
const DEFAULT_ALEX: SkinEntry = { id: 'alex', name: 'Alex', skinUrl: getAlexSkinDataUrl() }
const DEFAULT_SKINS: SkinEntry[] = [DEFAULT_STEVE, DEFAULT_ALEX]
const SKIN_UPDATE_COOLDOWN_MS = 3000

function getCapeDisplayName(alias: string | undefined, fallbackLabel: string): string {
  if (!alias) return fallbackLabel
  switch (alias.toLowerCase()) {
    case 'home':
      return 'Vanilla Cape'
    case 'copper':
      return '15th Anniversary'
    case 'menace':
      return 'TikTok Cape'
    case 'pan':
      return 'Pancake Cape'
    case 'common':
      return 'Twitch Cape'
    default:
      return alias
  }
}

function CapeThumbnail({ capeUrl, name }: { capeUrl?: string | undefined; name: string }): ReactNode {
  const [faceUrl, setFaceUrl] = useState<string | null>(null)

  useEffect(() => {
    let active = true
    if (!capeUrl) {
      setFaceUrl(null)
      return
    }
    void extractCapeFaces(capeUrl)
      .then((faces) => {
        if (!active) return
        setFaceUrl(faces ? faces.back : null)
      })
      .catch(() => {
        if (!active) return
        setFaceUrl(null)
      })
    return () => {
      active = false
    }
  }, [capeUrl])

  if (faceUrl) {
    return (
      <img
        src={faceUrl}
        alt={name}
        style={{
          width: 30,
          height: 46,
          imageRendering: 'pixelated',
          borderRadius: 3,
          boxShadow: '0 2px 6px rgba(0,0,0,0.3)',
        }}
      />
    )
  }

  return <Shield size={24} style={{ opacity: 0.6 }} />
}

export function SkinSelector(): ReactNode {
  const { t } = useI18n()
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const { account } = useActiveAccount()
  const activeSkin = useActiveSkin(account)
  const instancesQuery = useInstances()
  const installContent = useInstallContent()
  const updateAccountSkin = useUpdateAccountSkin()
  const syncProfile = useSyncMinecraftProfile()
  const setActiveCape = useSetActiveCape()
  const selectedInstanceId = useAppStore((state) => state.selectedInstanceId)

  const customSkinUrl = useAppStore((state) => state.customSkinUrl)
  const skinSlim = useAppStore((state) => state.skinSlim)
  const accountSkinType = useAppStore((state) =>
    account ? state.accountSkinTypes[account.id] : undefined,
  )
  const accountCustomSkin = useAppStore((state) =>
    account ? state.customSkinsByAccount[account.id] : undefined,
  )
  const skinScopeId = getSkinScopeId(account?.id)
  const mojangVariant = useAppStore((state) =>
    account ? state.mojangVariantsByAccount[account.id] : undefined,
  )
  const customVariant = useAppStore((state) => state.customVariantsByAccount[skinScopeId])
  const presetVariants = useAppStore((state) => state.presetVariantsByAccount[skinScopeId])
  const setSelectedSkin = useAppStore((state) => state.setSelectedSkin)
  const setSelectedSkinType = useAppStore((state) => state.setSelectedSkinType)
  const setAccountSkinType = useAppStore((state) => state.setAccountSkinType)
  const setAccountCustomSkin = useAppStore((state) => state.setAccountCustomSkin)
  const setMojangVariant = useAppStore((state) => state.setMojangVariant)
  const setCustomVariant = useAppStore((state) => state.setCustomVariant)
  const setPresetVariant = useAppStore((state) => state.setPresetVariant)
  const setSkinSlim = useAppStore((state) => state.setSkinSlim)
  const setCustomSkinUrl = useAppStore((state) => state.setCustomSkinUrl)
  const pushToast = useAppStore((state) => state.pushToast)

  const activeSkinTypeName =
    activeSkin.skinType === 'alex'
      ? 'Alex'
      : activeSkin.skinType === 'steve'
        ? 'Steve'
        : activeSkin.skinType === 'microsoft' && account
          ? `${account.username} (${t('settings.mojangBadge')})`
          : t('skin.customSkin')

  const [selection, setSelection] = useState<SkinEntry>({
    id: activeSkin.skinType,
    name: activeSkinTypeName,
    skinUrl: activeSkin.skinUrl,
  })
  const [armModel, setArmModel] = useState<ArmModel>(activeSkin.isSlim ? 'slim' : 'classic')
  const [viewBack, setViewBack] = useState(false)
  const [savedSkinsOpen, setSavedSkinsOpen] = useState(true)
  const [capesOpen, setCapesOpen] = useState(true)
  const [defaultSkinsOpen, setDefaultSkinsOpen] = useState(true)
  const [editDialogOpen, setEditDialogOpen] = useState(false)
  const [dialogArmModel, setDialogArmModel] = useState<ArmModel>('classic')
  const [installingCsl, setInstallingCsl] = useState(false)

  const fileInputRef = useRef<HTMLInputElement>(null)
  const capeFileInputRef = useRef<HTMLInputElement>(null)
  const isMountedRef = useRef(true)
  const activeAccountIdRef = useRef<string | null>(account?.id ?? null)
  activeAccountIdRef.current = account?.id ?? null

  useEffect(() => {
    isMountedRef.current = true
    return () => {
      isMountedRef.current = false
    }
  }, [])

  const [skinCooldownUntil, setSkinCooldownUntil] = useState(0)
  const [cooldownSecondsLeft, setCooldownSecondsLeft] = useState(0)
  const lastCooldownToastRef = useRef(0)

  const startMicrosoftCooldown = (accountType: string | undefined, targetAccountId: string): void => {
    if (
      accountType === 'microsoft' &&
      isMountedRef.current &&
      activeAccountIdRef.current === targetAccountId
    ) {
      setSkinCooldownUntil(Date.now() + SKIN_UPDATE_COOLDOWN_MS)
      setCooldownSecondsLeft(Math.ceil(SKIN_UPDATE_COOLDOWN_MS / 1000))
    }
  }

  // Cooldown terikat ke akun: berganti akun tidak boleh mewarisi sisa cooldown.
  useEffect(() => {
    setSkinCooldownUntil(0)
    setCooldownSecondsLeft(0)
  }, [account?.id])

  useEffect(() => {
    if (skinCooldownUntil <= Date.now()) {
      setCooldownSecondsLeft(0)
      return
    }
    let timer = 0
    const tick = (): void => {
      const remaining = skinCooldownUntil - Date.now()
      if (remaining <= 0) {
        setCooldownSecondsLeft(0)
        window.clearInterval(timer)
        return
      }
      setCooldownSecondsLeft(Math.ceil(remaining / 1000))
    }
    timer = window.setInterval(tick, 200)
    tick()
    return () => window.clearInterval(timer)
  }, [skinCooldownUntil])

  const cooldownActive = cooldownSecondsLeft > 0
  const cooldownNoticeText = cooldownActive
    ? t('skin.cooldownNotice', { seconds: cooldownSecondsLeft })
    : ''

  const isBusy =
    updateAccountSkin.isPending || setActiveCape.isPending || syncProfile.isPending

  const blockDuringCooldown = (): boolean => {
    if (!cooldownActive) return false
    const now = Date.now()
    if (now - lastCooldownToastRef.current > 700) {
      lastCooldownToastRef.current = now
      pushToast(cooldownNoticeText)
    }
    return true
  }

  useEffect(() => {
    setArmModel(activeSkin.isSlim ? 'slim' : 'classic')
    setSelection({
      id: activeSkin.skinType,
      name: activeSkinTypeName,
      skinUrl: activeSkin.skinUrl,
    })
  }, [activeSkin.isSlim, activeSkin.skinType, activeSkin.skinUrl, activeSkinTypeName])

  useEffect(() => {
    if (
      account?.type === 'microsoft' &&
      !mojangVariant &&
      account.skinUrl &&
      (account.skinUrl.startsWith('https://textures.minecraft.net/') ||
        account.skinUrl.startsWith('http://textures.minecraft.net/'))
    ) {
      setMojangVariant(account.id, account.skinVariant === 'slim' ? 'slim' : 'classic')
    }
  }, [account, mojangVariant, setMojangVariant])

  const isSlim = armModel === 'slim'

  const microsoftAccountSkin = useMemo<SkinEntry | null>(() => {
    if (account?.type !== 'microsoft' || !account.uuid) {
      return null
    }
    const cleanUuid = account.uuid.replace(/-/g, '').trim()
    if (!cleanUuid) {
      return null
    }
    const hasUsableMojangSkinUrl =
      account.skinUrl?.startsWith('https://textures.minecraft.net/') ||
      account.skinUrl?.startsWith('http://textures.minecraft.net/') ||
      account.skinUrl?.startsWith('data:image/')
    const skinUrl =
      (hasUsableMojangSkinUrl ? resolveSkinUrl(account.skinUrl) : null) ??
      `https://mc-heads.net/skin/${encodeURIComponent(cleanUuid)}`
    return {
      id: 'microsoft',
      name: `${account.username} (${t('settings.mojangBadge')})`,
      skinUrl,
    }
  }, [account, t])

  const persistedOfflineCustomSkin =
    account &&
    account.type !== 'microsoft' &&
    account.skinUrl &&
    account.skinUrl !== DEFAULT_ALEX.skinUrl &&
    account.skinUrl !== DEFAULT_STEVE.skinUrl
      ? (resolveSkinUrl(account.skinUrl) ?? account.skinUrl)
      : undefined
  const activeCustomSkin = account ? (accountCustomSkin ?? persistedOfflineCustomSkin) : customSkinUrl
  const savedSkins = useMemo<SkinEntry[]>(() => {
    const entries: SkinEntry[] = []
    if (microsoftAccountSkin) {
      entries.push(microsoftAccountSkin)
    }
    if (activeCustomSkin) {
      entries.push({ id: 'custom', name: t('skin.uploadedSkin'), skinUrl: activeCustomSkin })
    }
    return entries
  }, [activeCustomSkin, microsoftAccountSkin, t])

  const applySkin = async (entry: SkinEntry): Promise<void> => {
    if (isBusy) return
    const targetAccount = account
    const targetScopeId = skinScopeId
    if (entry.id === 'microsoft' && targetAccount?.type === 'microsoft') {
      if (blockDuringCooldown()) return
      await syncMojangAccount(false)
      return
    }
    if (entry.id === selection.id) {
      return
    }
    if (blockDuringCooldown()) return

    let nextArmModel: ArmModel = armModel
    if (entry.id === 'alex') {
      nextArmModel = presetVariants?.alex ?? 'slim'
    } else if (entry.id === 'steve') {
      nextArmModel = presetVariants?.steve ?? 'classic'
    } else if (entry.id === 'microsoft') {
      nextArmModel =
        (mojangVariant ?? (targetAccount?.skinVariant === 'slim' ? 'slim' : 'classic')) === 'slim'
          ? 'slim'
          : 'classic'
    } else if (entry.id === 'custom') {
      nextArmModel =
        customVariant ??
        (targetAccount
          ? targetAccount.skinVariant === 'slim'
            ? 'slim'
            : 'classic'
          : skinSlim
            ? 'slim'
            : 'classic')
    }

    if (targetAccount) {
      const isDisplayUrl =
        entry.skinUrl.startsWith('asset:') ||
        entry.skinUrl.startsWith('http://asset.localhost') ||
        entry.skinUrl.startsWith('https://asset.localhost')
      const fallbackPresetUrl = nextArmModel === 'slim' ? DEFAULT_ALEX.skinUrl : DEFAULT_STEVE.skinUrl
      const safeAccountSkinUrl =
        targetAccount.skinUrl &&
        (targetAccount.skinUrl.startsWith('data:image/') ||
          targetAccount.skinUrl.startsWith('https://') ||
          targetAccount.skinUrl.startsWith('http://'))
          ? targetAccount.skinUrl
          : undefined
      const skinData = isDisplayUrl ? (safeAccountSkinUrl ?? fallbackPresetUrl) : entry.skinUrl
      let updatedAcc
      try {
        updatedAcc = await updateAccountSkin.mutateAsync({
          accountId: targetAccount.id,
          skinData,
          skinVariant: nextArmModel === 'slim' ? 'slim' : 'classic',
          capeData: targetAccount.capeUrl,
        })
      } catch (err) {
        if (isMountedRef.current && activeAccountIdRef.current === targetAccount.id) {
          pushToast(
            t('skin.updateFailedToast', { error: errorMessage(err, t('common.unknown')) }),
            'error',
          )
        }
        return
      }
      if (!isMountedRef.current || activeAccountIdRef.current !== targetAccount.id) {
        return
      }
      startMicrosoftCooldown(targetAccount.type, targetAccount.id)
      if (entry.id === 'microsoft' && updatedAcc.type === 'microsoft' && updatedAcc.skinVariant) {
        setMojangVariant(updatedAcc.id, updatedAcc.skinVariant === 'slim' ? 'slim' : 'classic')
      }
    }

    setSelection(entry)
    setArmModel(nextArmModel)
    setSkinSlim(nextArmModel === 'slim')
    if (entry.id === 'alex') {
      setSelectedSkin('alex')
      setSelectedSkinType('alex')
      setPresetVariant(targetScopeId, 'alex', nextArmModel)
      if (targetAccount) setAccountSkinType(targetAccount.id, 'alex')
    } else if (entry.id === 'steve') {
      setSelectedSkin('steve')
      setSelectedSkinType('steve')
      setPresetVariant(targetScopeId, 'steve', nextArmModel)
      if (targetAccount) setAccountSkinType(targetAccount.id, 'steve')
    } else if (entry.id === 'microsoft') {
      setSelectedSkinType('microsoft')
      if (targetAccount) setAccountSkinType(targetAccount.id, 'microsoft')
    } else {
      setCustomVariant(targetScopeId, nextArmModel)
      setSelectedSkinType('custom')
      if (targetAccount) {
        setAccountCustomSkin(targetAccount.id, entry.skinUrl)
        setAccountSkinType(targetAccount.id, 'custom')
      }
    }

    pushToast(
      t('skin.appliedToast', {
        name: entry.name,
        arm: nextArmModel === 'slim' ? t('skin.armSlimShort') : t('skin.armClassicShort'),
      }),
    )
  }

  const applyArmModel = async (next: ArmModel): Promise<boolean> => {
    if (isBusy) return false
    if (next === armModel) return true
    if (blockDuringCooldown()) return false
    const targetAccount = account
    const targetScopeId = skinScopeId
    const targetSelection = selection
    const prevArmModel = armModel
    const prevSkinSlim = skinSlim
    const prevPresetVariant =
      targetSelection.id === 'alex' || targetSelection.id === 'steve'
        ? presetVariants?.[targetSelection.id]
        : undefined
    const prevMojangVariant = targetAccount ? mojangVariant : undefined
    const prevCustomVariant = customVariant
    setArmModel(next)
    setSkinSlim(next === 'slim')
    if (targetSelection.id === 'alex' || targetSelection.id === 'steve') {
      setPresetVariant(targetScopeId, targetSelection.id, next)
    } else if (targetSelection.id === 'microsoft' && targetAccount) {
      setMojangVariant(targetAccount.id, next)
    } else if (targetSelection.id === 'custom') {
      setCustomVariant(targetScopeId, next)
    }
    if (targetAccount) {
      const isPreset = targetSelection.id === 'alex' || targetSelection.id === 'steve'
      const candidateCustom = activeCustomSkin
      const rawCustom =
        candidateCustom &&
        !candidateCustom.startsWith('asset:') &&
        !candidateCustom.startsWith('http://asset.localhost') &&
        !candidateCustom.startsWith('https://asset.localhost')
          ? candidateCustom
          : undefined
      const safeMojangSkin =
        microsoftAccountSkin?.skinUrl &&
        (microsoftAccountSkin.skinUrl.startsWith('data:image/') ||
          microsoftAccountSkin.skinUrl.startsWith('https://') ||
          microsoftAccountSkin.skinUrl.startsWith('http://'))
          ? microsoftAccountSkin.skinUrl
          : undefined
      const fallbackPresetUrl = next === 'slim' ? DEFAULT_ALEX.skinUrl : DEFAULT_STEVE.skinUrl
      const skinData = isPreset
        ? targetSelection.skinUrl
        : targetSelection.id === 'custom'
          ? (rawCustom ?? targetAccount.skinUrl ?? fallbackPresetUrl)
          : (targetAccount.skinUrl ?? safeMojangSkin ?? rawCustom ?? fallbackPresetUrl)
      try {
        await updateAccountSkin.mutateAsync({
          accountId: targetAccount.id,
          skinData,
          skinVariant: next === 'slim' ? 'slim' : 'classic',
          capeData: targetAccount.capeUrl,
        })
        startMicrosoftCooldown(targetAccount.type, targetAccount.id)
        return true
      } catch (err) {
        if (isMountedRef.current && activeAccountIdRef.current === targetAccount.id) {
          setArmModel(prevArmModel)
          setSkinSlim(prevSkinSlim)
          pushToast(
            t('skin.updateFailedToast', { error: errorMessage(err, t('common.unknown')) }),
            'error',
          )
        }
        if (targetSelection.id === 'alex' || targetSelection.id === 'steve') {
          setPresetVariant(
            targetScopeId,
            targetSelection.id,
            prevPresetVariant ?? (targetSelection.id === 'alex' ? 'slim' : 'classic'),
          )
        } else if (targetSelection.id === 'microsoft') {
          setMojangVariant(targetAccount.id, prevMojangVariant ?? null)
        } else if (targetSelection.id === 'custom') {
          setCustomVariant(targetScopeId, prevCustomVariant ?? null)
        }
        return false
      }
    }
    return true
  }

  const handleFileUpload = (event: ChangeEvent<HTMLInputElement>): void => {
    const file = event.target.files?.[0]
    event.target.value = ''
    if (!file) return
    if (isBusy || blockDuringCooldown()) return
    if (!file.name.toLowerCase().endsWith('.png')) {
      pushToast(t('skin.pngOnlyError'), 'error')
      return
    }
    if (file.size > 2 * 1024 * 1024) {
      pushToast(t('skin.readFileError'), 'error')
      return
    }
    const targetAccount = account
    const targetScopeId = skinScopeId
    const reader = new FileReader()
    reader.onload = async (loadEvent) => {
      const dataUrl = loadEvent.target?.result
      if (typeof dataUrl !== 'string') {
        if (isMountedRef.current) {
          pushToast(t('skin.readFileError'), 'error')
        }
        return
      }
      const detectedFaces = await extractSkinFaces(dataUrl).catch(() => null)
      if (!isMountedRef.current || activeAccountIdRef.current !== (targetAccount?.id ?? null)) {
        return
      }
      const uploadSlim = detectedFaces ? detectedFaces.isSlim : isSlim
      const uploadVariant: ArmModel = uploadSlim ? 'slim' : 'classic'
      if (targetAccount) {
        try {
          await updateAccountSkin.mutateAsync({
            accountId: targetAccount.id,
            skinData: dataUrl,
            skinVariant: uploadVariant,
            capeData: targetAccount.capeUrl,
          })
        } catch (err) {
          if (isMountedRef.current && activeAccountIdRef.current === targetAccount.id) {
            pushToast(
              t('skin.updateFailedToast', { error: errorMessage(err, t('common.unknown')) }),
              'error',
            )
          }
          return
        }
        if (!isMountedRef.current || activeAccountIdRef.current !== targetAccount.id) {
          return
        }
        startMicrosoftCooldown(targetAccount.type, targetAccount.id)
        setAccountCustomSkin(targetAccount.id, dataUrl)
        setCustomVariant(targetAccount.id, uploadVariant)
        setAccountSkinType(targetAccount.id, 'custom')
      } else {
        setCustomSkinUrl(dataUrl)
        setCustomVariant(targetScopeId, uploadVariant)
      }
      setArmModel(uploadVariant)
      setSkinSlim(uploadSlim)
      setSelectedSkinType('custom')
      setSelection({ id: 'custom', name: t('skin.uploadedSkin'), skinUrl: dataUrl })
      pushToast(t('skin.addedSavedToast'))
    }
    reader.onerror = () => {
      if (isMountedRef.current) {
        pushToast(t('skin.readFileError'), 'error')
      }
    }
    reader.readAsDataURL(file)
  }

  const syncMojangAccount = async (silentOnError = false): Promise<boolean> => {
    const targetAccount = account
    if (!targetAccount || isBusy) return false
    try {
      const updated = await syncProfile.mutateAsync({ accountId: targetAccount.id })
      if (!isMountedRef.current || activeAccountIdRef.current !== targetAccount.id) {
        return false
      }
      setAccountSkinType(targetAccount.id, 'microsoft')
      setSelectedSkinType('microsoft')
      if (updated.skinUrl) {
        const resolvedUrl = resolveSkinUrl(updated.skinUrl) ?? updated.skinUrl
        setSelection({
          id: 'microsoft',
          name: `${updated.username} (${t('settings.mojangBadge')})`,
          skinUrl: resolvedUrl,
        })
      }
      if (updated.skinVariant) {
        const nextVar = updated.skinVariant === 'slim' ? 'slim' : 'classic'
        setMojangVariant(targetAccount.id, nextVar)
        setArmModel(nextVar)
        setSkinSlim(nextVar === 'slim')
      }
      const capeCount = updated.capes?.length ?? 0
      pushToast(
        t('skin.syncSuccessToast', { username: updated.username, count: capeCount }),
      )
      return true
    } catch (err) {
      if (!silentOnError && isMountedRef.current && activeAccountIdRef.current === targetAccount.id) {
        pushToast(t('skin.syncFailedToast', { error: errorMessage(err, t('error.unknown')) }), 'error')
      }
      return false
    }
  }

  const handleSyncMojang = async (): Promise<void> => {
    await syncMojangAccount(false)
  }

  const handleSelectCape = async (capeId: string | undefined): Promise<void> => {
    const targetAccount = account
    if (!targetAccount) {
      pushToast(t('skin.selectAccountFirst'), 'error')
      return
    }
    if (isBusy || blockDuringCooldown()) return

    try {
      await setActiveCape.mutateAsync({
        accountId: targetAccount.id,
        capeId,
      })
      if (!isMountedRef.current || activeAccountIdRef.current !== targetAccount.id) {
        return
      }
      setViewBack(true)
      if (capeId) {
        const found = targetAccount.capes?.find((c) => c.id === capeId)
        const name = getCapeDisplayName(found?.alias, t('skin.officialCape'))
        pushToast(t('skin.capeActivatedToast', { name }))
      } else {
        pushToast(t('skin.capeRemovedToast'))
      }
    } catch (err) {
      if (isMountedRef.current && activeAccountIdRef.current === targetAccount.id) {
        pushToast(t('skin.capeChangeFailedToast', { error: errorMessage(err, t('error.unknown')) }), 'error')
      }
    }
  }

  const handleCapeUpload = (event: ChangeEvent<HTMLInputElement>): void => {
    const file = event.target.files?.[0]
    event.target.value = ''
    if (!file) return
    if (isBusy || blockDuringCooldown()) return
    if (!file.name.toLowerCase().endsWith('.png')) {
      pushToast(t('skin.capePngOnlyError'), 'error')
      return
    }
    if (file.size > 2 * 1024 * 1024) {
      pushToast(t('skin.readFileError'), 'error')
      return
    }
    const targetAccount = account
    if (!targetAccount) {
      pushToast(t('skin.selectAccountFirst'), 'error')
      return
    }
    const reader = new FileReader()
    reader.onload = async (loadEvent) => {
      const dataUrl = loadEvent.target?.result
      if (typeof dataUrl !== 'string') {
        if (isMountedRef.current) {
          pushToast(t('skin.readFileError'), 'error')
        }
        return
      }
      if (!isMountedRef.current || activeAccountIdRef.current !== targetAccount.id) {
        return
      }
      try {
        await setActiveCape.mutateAsync({
          accountId: targetAccount.id,
          customCapeData: dataUrl,
        })
        if (isMountedRef.current && activeAccountIdRef.current === targetAccount.id) {
          setViewBack(true)
          pushToast(t('skin.customCapeInstalledToast'))
        }
      } catch (err) {
        if (isMountedRef.current && activeAccountIdRef.current === targetAccount.id) {
          pushToast(t('skin.customCapeFailedToast', { error: errorMessage(err, t('error.unknown')) }), 'error')
        }
      }
    }
    reader.onerror = () => {
      if (isMountedRef.current) {
        pushToast(t('skin.readFileError'), 'error')
      }
    }
    reader.readAsDataURL(file)
  }

  const requiresSignIn = account?.type !== 'microsoft'

  const targetInstance = useMemo(() => {
    const list = instancesQuery.data ?? []
    return resolveActiveInstance(list, selectedInstanceId)
  }, [instancesQuery.data, selectedInstanceId])

  const isVanillaTarget = targetInstance?.loader.type === 'vanilla'
  const hasCustomSkinLoader = useMemo(() => {
    if (!targetInstance) return false
    return targetInstance.content.some(
      (item) =>
        item.type === 'mod' &&
        !item.disabled &&
        (item.fileName.toLowerCase().includes('customskinloader') ||
          item.projectId.toLowerCase().includes('customskinloader')),
    )
  }, [targetInstance])

  const handleInstallCustomSkinLoader = async (): Promise<void> => {
    if (!targetInstance || isVanillaTarget || installingCsl) return
    setInstallingCsl(true)
    try {
      let projectId = 'customskinloader'
      let versions = await invoke('content:versions', {
        provider: 'modrinth',
        projectId,
        filter: {
          minecraftVersion: targetInstance.minecraftVersion,
          loader: targetInstance.loader.type,
        },
      }).catch(() => [])

      if (versions.length === 0) {
        const search = await invoke('content:search', {
          provider: 'modrinth',
          type: 'mod',
          text: 'CustomSkinLoader',
          page: 1,
          pageSize: 5,
          minecraftVersion: targetInstance.minecraftVersion,
          loader: targetInstance.loader.type,
        }).catch(() => null)
        const matched = search?.items.find((item) =>
          item.title.toLowerCase().includes('customskinloader') ||
          item.slug.toLowerCase().includes('customskinloader'),
        )
        if (matched) {
          projectId = matched.id
          versions = await invoke('content:versions', {
            provider: 'modrinth',
            projectId,
            filter: {
              minecraftVersion: targetInstance.minecraftVersion,
              loader: targetInstance.loader.type,
            },
          }).catch(() => [])
        }
      }

      const compatible = versions.find((v) => v.downloadUrl !== null)
      if (!compatible) {
        pushToast(
          t('skin.cslNoCompatibleVersion', {
            loader: targetInstance.loader.type,
            version: targetInstance.minecraftVersion,
          }),
          'error',
        )
        return
      }

      const res = await installContent.mutateAsync({
        instanceId: targetInstance.id,
        provider: 'modrinth',
        versionId: compatible.id,
      })
      registerInstallTask(res.taskId, 'CustomSkinLoader', queryClient, t)
    } catch (err) {
      pushToast(
        t('skin.cslInstallFailed', { error: errorMessage(err, t('error.unknown')) }),
        'error',
      )
    } finally {
      if (isMountedRef.current) {
        setInstallingCsl(false)
      }
    }
  }

  return (
    <div className={styles.page} data-testid="skin-selector-screen">
      <div className={styles.container}>
        <div className={styles.mainLayout}>
          <div className={styles.previewColumn}>
            <div className={styles.modelBox}>
              {!editDialogOpen ? (
                <MinecraftSkin3D
                  skinUrl={selection.skinUrl}
                  capeUrl={activeSkin.capeUrl}
                  isSlim={isSlim}
                  interactive
                  bare
                  zoom={1.32}
                  viewBack={viewBack}
                  className={styles.model}
                />
              ) : null}
            </div>

            <div className={styles.viewToggleRow} role="group" aria-label={t('skin.viewAngleAria')}>
              <button
                type="button"
                className={`${styles.viewToggleButton} ${!viewBack ? styles.viewToggleButtonActive : ''}`}
                onClick={() => setViewBack(false)}
              >
                {t('skin.viewFront')}
              </button>
              <button
                type="button"
                className={`${styles.viewToggleButton} ${viewBack ? styles.viewToggleButtonActive : ''}`}
                onClick={() => setViewBack(true)}
              >
                {t('skin.viewBack')}
              </button>
            </div>

            <p className={styles.dragHint}>
              <Move size={13} aria-hidden />
              <span>{t('skin.dragToRotate')}</span>
            </p>

            <div className={styles.armRow}>
              <span className={styles.armLabel}>{t('skin.armModelLabel')}</span>
              <div className={styles.armToggle} role="radiogroup" aria-label={t('skin.armModelLabel')}>
                <button
                  type="button"
                  role="radio"
                  aria-checked={armModel === 'classic'}
                  disabled={isBusy}
                  className={`${styles.armOption} ${armModel === 'classic' ? styles.armOptionActive : ''}`}
                  onClick={() => void applyArmModel('classic')}
                  data-testid="skin-model-classic"
                >
                  {t('skin.armClassic')}
                </button>
                <button
                  type="button"
                  role="radio"
                  aria-checked={armModel === 'slim'}
                  disabled={isBusy}
                  className={`${styles.armOption} ${armModel === 'slim' ? styles.armOptionActive : ''}`}
                  onClick={() => void applyArmModel('slim')}
                  data-testid="skin-model-slim"
                >
                  {t('skin.armSlim')}
                </button>
              </div>
              <span className={styles.armHint}>
                {isSlim ? t('skin.armHintSlim') : t('skin.armHintClassic')}
              </span>
            </div>

            {activeSkin.capeUrl ? (
              <div className={styles.armRow}>
                <span className={styles.armLabel}>{t('skin.capeLabel')}</span>
                <span className={styles.armHint} style={{ color: 'var(--color-brand-highlight)', fontWeight: 500 }}>
                  {t('skin.capeStatusActive', {
                    source:
                      account?.type === 'microsoft'
                        ? t('skin.capeSourceOfficial')
                        : t('skin.capeSourceCustom'),
                  })}
                </span>
              </div>
            ) : null}

            {account?.type === 'microsoft' ? (
              <button
                type="button"
                className={styles.syncMojangButton}
                onClick={handleSyncMojang}
                disabled={syncProfile.isPending}
                title={t('skin.syncMojangTitle')}
              >
                <RefreshCw size={13} className={syncProfile.isPending ? styles.spin : ''} aria-hidden />
                <span>{syncProfile.isPending ? t('skin.syncingMojang') : t('skin.syncMojang')}</span>
              </button>
            ) : null}

            <div className={styles.buttonRow}>
              <button
                type="button"
                className={styles.editSkinButton}
                onClick={() => setEditDialogOpen(true)}
              >
                <Pencil size={13} aria-hidden />
                <span>{t('skin.editSkin')}</span>
              </button>
            </div>
          </div>

          <div className={styles.skinsColumn}>
            {cooldownActive ? (
              <div className={styles.cooldownNotice} role="status" aria-live="polite">
                <Clock size={14} aria-hidden />
                <span>{cooldownNoticeText}</span>
              </div>
            ) : null}
            {requiresSignIn && targetInstance && (isVanillaTarget || !hasCustomSkinLoader) ? (
              <div className={styles.cslBanner} role="status">
                <div className={styles.cslBannerHeader}>
                  <AlertTriangle size={15} aria-hidden />
                  <span>
                    {isVanillaTarget
                      ? t('skin.cslVanillaBanner', {
                          instance: targetInstance.name,
                          version: targetInstance.minecraftVersion,
                        })
                      : t('skin.cslMissingBanner', {
                          instance: targetInstance.name,
                          loader: targetInstance.loader.type,
                          version: targetInstance.minecraftVersion,
                        })}
                  </span>
                </div>
                {!isVanillaTarget ? (
                  <div className={styles.cslBannerActions}>
                    <button
                      type="button"
                      className={styles.cslInstallBtn}
                      onClick={() => void handleInstallCustomSkinLoader()}
                      disabled={installingCsl}
                    >
                      <Download size={13} aria-hidden />
                      <span>
                        {installingCsl ? t('skin.cslInstalling') : t('skin.cslInstallButton')}
                      </span>
                    </button>
                    <button
                      type="button"
                      className={styles.cslBrowseBtn}
                      onClick={() => navigate('/browse')}
                    >
                      <span>{t('skin.cslBrowseMods')}</span>
                    </button>
                  </div>
                ) : null}
              </div>
            ) : null}
            {/* Jubah (Capes) Section */}
            <section className={styles.section}>
              <button
                type="button"
                className={styles.sectionHeader}
                onClick={() => setCapesOpen((prev) => !prev)}
                aria-expanded={capesOpen}
              >
                <span className={styles.sectionTitle}>
                  {t('skin.capesSection')}{' '}
                  {account?.capes && account.capes.length > 0
                    ? t('skin.officialCount', { count: account.capes.length })
                    : ''}
                </span>
                {capesOpen ? (
                  <ChevronUp size={15} aria-hidden />
                ) : (
                  <ChevronDown size={15} aria-hidden />
                )}
              </button>

              {capesOpen ? (
                <div className={styles.capeGrid}>
                  {/* Tanpa Jubah (No Cape) */}
                  <button
                    type="button"
                    disabled={isBusy}
                    className={`${styles.capeCard} ${!activeSkin.capeUrl ? styles.capeCardActive : ''}`}
                    onClick={() => void handleSelectCape(undefined)}
                    title={t('skin.noCape')}
                  >
                    {!activeSkin.capeUrl ? (
                      <span className={styles.checkBadge} aria-hidden>
                        <Check size={11} strokeWidth={3} />
                      </span>
                    ) : null}
                    <div className={styles.capeFigure}>
                      <ShieldOff size={24} style={{ opacity: 0.6 }} />
                    </div>
                    <span className={styles.capeName}>{t('skin.noCape')}</span>
                  </button>

                  {/* Official Mojang Capes */}
                  {account?.capes?.map((cape) => {
                    const isCapeActive = account.activeCapeId
                      ? account.activeCapeId === cape.id
                      : cape.state === 'ACTIVE' && Boolean(activeSkin.capeUrl)
                    const displayName = getCapeDisplayName(cape.alias, t('skin.officialCape'))
                    return (
                      <button
                        key={cape.id}
                        type="button"
                        disabled={isBusy}
                        className={`${styles.capeCard} ${isCapeActive ? styles.capeCardActive : ''}`}
                        onClick={() => void handleSelectCape(cape.id)}
                        title={displayName}
                      >
                        {isCapeActive ? (
                          <span className={styles.checkBadge} aria-hidden>
                            <Check size={11} strokeWidth={3} />
                          </span>
                        ) : null}
                        <div className={styles.capeFigure}>
                          <CapeThumbnail capeUrl={cape.url} name={displayName} />
                        </div>
                        <span className={styles.capeName}>{displayName}</span>
                      </button>
                    )
                  })}

                  {/* Unggah Jubah Kustom */}
                  <button
                    type="button"
                    disabled={isBusy}
                    className={`${styles.capeCard} ${account?.activeCapeId === 'custom' && activeSkin.capeUrl ? styles.capeCardActive : ''}`}
                    onClick={() => {
                      if (blockDuringCooldown()) return
                      capeFileInputRef.current?.click()
                    }}
                    style={{ borderStyle: 'dashed' }}
                    title={t('skin.uploadCustomCapeTitle')}
                  >
                    {account?.activeCapeId === 'custom' && activeSkin.capeUrl ? (
                      <span className={styles.checkBadge} aria-hidden>
                        <Check size={11} strokeWidth={3} />
                      </span>
                    ) : null}
                    <Plus size={20} className={styles.addIcon} aria-hidden />
                    <span className={styles.addTitle} style={{ fontSize: 11.5 }}>{t('skin.customCape')}</span>
                    <span className={styles.addSubtitle}>PNG 64×32</span>
                  </button>
                </div>
              ) : null}
            </section>

            <section className={styles.section}>
              <button
                type="button"
                className={styles.sectionHeader}
                onClick={() => setSavedSkinsOpen((prev) => !prev)}
                aria-expanded={savedSkinsOpen}
              >
                <span className={styles.sectionTitle}>{t('skin.savedSkins')}</span>
                {savedSkinsOpen ? (
                  <ChevronUp size={15} aria-hidden />
                ) : (
                  <ChevronDown size={15} aria-hidden />
                )}
              </button>

              {savedSkinsOpen ? (
                <div className={styles.savedGrid}>
                  <button
                    type="button"
                    disabled={isBusy}
                    className={styles.addSkinCard}
                    onClick={() => {
                      if (blockDuringCooldown()) return
                      fileInputRef.current?.click()
                    }}
                  >
                    <Plus size={20} className={styles.addIcon} aria-hidden />
                    <span className={styles.addTitle}>{t('skin.addSkin')}</span>
                    <span className={styles.addSubtitle}>PNG 64×64</span>
                  </button>

                  {savedSkins.map((skin) => (
                    <SkinCard
                      key={skin.id}
                      skin={skin}
                      isSlim={
                        skin.id === 'microsoft'
                          ? (mojangVariant ??
                              (account?.skinVariant === 'slim' ? 'slim' : 'classic')) === 'slim'
                          : customVariant
                            ? customVariant === 'slim'
                            : selection.id === 'custom'
                              ? isSlim
                              : account?.skinVariant === 'slim'
                      }
                      selected={selection.id === skin.id}
                      disabled={isBusy}
                      onSelect={() => applySkin(skin)}
                    />
                  ))}
                </div>
              ) : null}
            </section>

            <section className={styles.section}>
              <button
                type="button"
                className={styles.sectionHeader}
                onClick={() => setDefaultSkinsOpen((prev) => !prev)}
                aria-expanded={defaultSkinsOpen}
              >
                <span className={styles.sectionTitle}>{t('skin.defaultSkins')}</span>
                {defaultSkinsOpen ? (
                  <ChevronUp size={15} aria-hidden />
                ) : (
                  <ChevronDown size={15} aria-hidden />
                )}
              </button>

              {defaultSkinsOpen ? (
                <div className={styles.defaultGrid}>
                  {DEFAULT_SKINS.map((skin) => (
                    <SkinCard
                      key={skin.id}
                      skin={skin}
                      isSlim={
                        (presetVariants?.[skin.id as 'steve' | 'alex'] ??
                          (skin.id === 'alex' ? 'slim' : 'classic')) === 'slim'
                      }
                      selected={selection.id === skin.id}
                      disabled={isBusy}
                      onSelect={() => applySkin(skin)}
                    />
                  ))}
                </div>
              ) : null}
            </section>

            <p className={styles.gameNote}>
              {requiresSignIn ? t('skin.offlineGameNote') : t('skin.onlineGameNote')}
            </p>
          </div>
        </div>

        <RightSidebar mode="home" />
      </div>

      <input
        type="file"
        ref={fileInputRef}
        onChange={handleFileUpload}
        accept="image/png"
        style={{ display: 'none' }}
        aria-hidden
        tabIndex={-1}
      />

      <input
        type="file"
        ref={capeFileInputRef}
        onChange={handleCapeUpload}
        accept="image/png"
        style={{ display: 'none' }}
        aria-hidden
        tabIndex={-1}
      />

      <GlassDialog
        open={editDialogOpen}
        onOpenChange={(nextOpen) => {
          if (nextOpen) {
            setDialogArmModel(armModel)
          }
          setEditDialogOpen(nextOpen)
        }}
        title={t('skin.editingSkinTitle')}
        closeLabel={t('common.close')}
        size="lg"
        footer={
          <div className={styles.dialogActions}>
            <button
              type="button"
              className={styles.secondaryButton}
              onClick={() => setEditDialogOpen(false)}
            >
              <X size={13} aria-hidden />
              <span>{t('common.cancel')}</span>
            </button>
            <button
              type="button"
              className={styles.primaryButton}
              disabled={isBusy}
              onClick={async () => {
                const targetAccountId = account?.id ?? null
                const ok = await applyArmModel(dialogArmModel)
                if (ok && isMountedRef.current) {
                  setEditDialogOpen(false)
                  if (activeAccountIdRef.current === targetAccountId) {
                    pushToast(t('skin.savedForLauncherToast'))
                  }
                }
              }}
            >
              <Check size={13} aria-hidden />
              <span>{t('skin.done')}</span>
            </button>
          </div>
        }
      >
        <div className={styles.editLayout}>
          <div className={styles.editPreview}>
            <MinecraftSkin3D
              skinUrl={selection.skinUrl}
              capeUrl={activeSkin.capeUrl}
              isSlim={dialogArmModel === 'slim'}
              interactive
              bare
              zoom={1.32}
              viewBack={viewBack}
              className={styles.model}
            />
            <p className={styles.dragHint}>
              <Move size={13} aria-hidden />
              <span>{t('skin.dragToRotate')}</span>
            </p>
          </div>

          <div className={styles.capeColumn}>
            <span className={styles.capeLabel}>{t('skin.armModelLabel')}</span>
            <div className={styles.armToggle} role="radiogroup" aria-label={t('skin.armModelLabel')}>
              <button
                type="button"
                role="radio"
                aria-checked={dialogArmModel === 'classic'}
                className={`${styles.armOption} ${dialogArmModel === 'classic' ? styles.armOptionActive : ''}`}
                onClick={() => setDialogArmModel('classic')}
                data-testid="skin-dialog-model-classic"
              >
                {t('skin.armClassic')}
              </button>
              <button
                type="button"
                role="radio"
                aria-checked={dialogArmModel === 'slim'}
                className={`${styles.armOption} ${dialogArmModel === 'slim' ? styles.armOptionActive : ''}`}
                onClick={() => setDialogArmModel('slim')}
                data-testid="skin-dialog-model-slim"
              >
                {t('skin.armSlim')}
              </button>
            </div>
            <p className={styles.capeHint}>{t('skin.editArmHint')}</p>
          </div>
        </div>
      </GlassDialog>
    </div>
  )
}

interface SkinCardProps {
  skin: SkinEntry
  isSlim: boolean
  selected: boolean
  disabled?: boolean
  onSelect: () => void
}

function SkinCard({ skin, isSlim, selected, disabled = false, onSelect }: SkinCardProps): ReactNode {
  return (
    <button
      type="button"
      disabled={disabled}
      className={`${styles.skinCard} ${selected ? styles.skinCardActive : ''}`}
      onClick={onSelect}
      aria-pressed={selected}
      title={skin.name}
    >
      {selected ? (
        <span className={styles.checkBadge} aria-hidden>
          <Check size={11} strokeWidth={3} />
        </span>
      ) : null}
      <span className={styles.skinFigure}>
        <SkinThumbnail skinUrl={skin.skinUrl} isSlim={isSlim} />
      </span>
      <span className={styles.skinName}>{skin.name}</span>
    </button>
  )
}
