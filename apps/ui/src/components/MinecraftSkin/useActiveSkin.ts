import type { ChangeEvent } from 'react'
import type { Account } from '@mc/shared'
import { useI18n } from '../../i18n'
import { errorMessage } from '../../api/launcher'
import { useSyncMinecraftProfile, useUpdateAccountSkin } from '../../api/queries'
import { getSkinScopeId, GUEST_SKIN_SCOPE, useAppStore } from '../../stores/app-store'
import type { SkinModel, SkinType } from '../../stores/app-store'
import { getAlexSkinDataUrl, getSteveSkinDataUrl } from './skin-textures'

export interface ActiveSkinInfo {
  skinUrl: string
  isSlim: boolean
  skinType: SkinType
  model: SkinModel
  isMicrosoft: boolean
  hasCustom: boolean
  capeUrl?: string | undefined
}

export function resolveSkinUrl(pathOrUrl: string | undefined | null): string | undefined {
  const trimmed = pathOrUrl?.trim()
  if (!trimmed) return undefined
  const lower = trimmed.toLowerCase()
  if (
    lower.startsWith('data:') ||
    lower.startsWith('blob:') ||
    lower.startsWith('asset:')
  ) {
    return trimmed
  }
  if (lower.startsWith('http://') || lower.startsWith('https://')) {
    if (lower.startsWith('http://textures.minecraft.net/')) {
      return `https://${trimmed.slice('http://'.length)}`
    }
    return trimmed
  }
  const tauriInternals = (
    window as unknown as {
      __TAURI_INTERNALS__?: {
        convertFileSrc?: (path: string, protocol?: string) => string
      }
    }
  ).__TAURI_INTERNALS__

  if (typeof tauriInternals?.convertFileSrc === 'function') {
    return tauriInternals.convertFileSrc(trimmed, 'asset')
  }
  return trimmed
}

/**
 * Tekstur skin aktif dan model lengannya.
 *
 * Prioritas mengikuti pilihan per-akun (jika ada), lalu data akun tersimpan
 * (Microsoft -> Crafatar/Mojang, Offline + upload -> custom, Offline -> Steve/Alex).
 */
export function useActiveSkin(account: Account | null | undefined): ActiveSkinInfo {
  const skinScopeId = getSkinScopeId(account?.id)
  const selectedSkin = useAppStore((state) => state.selectedSkin)
  const selectedSkinType = useAppStore((state) => state.selectedSkinType)
  const accountSkinType = useAppStore((state) =>
    account ? state.accountSkinTypes[account.id] : undefined,
  )
  const accountCustomSkin = useAppStore((state) =>
    account ? state.customSkinsByAccount[account.id] : undefined,
  )
  const mojangVariant = useAppStore((state) =>
    account ? state.mojangVariantsByAccount[account.id] : undefined,
  )
  const customVariant = useAppStore((state) => state.customVariantsByAccount[skinScopeId])
  const presetVariants = useAppStore((state) => state.presetVariantsByAccount[skinScopeId])
  const skinSlim = useAppStore((state) => state.skinSlim)
  const customSkinUrl = useAppStore((state) => state.customSkinUrl)

  const steveUrl = getSteveSkinDataUrl()
  const alexUrl = getAlexSkinDataUrl()

  if (!account) {
    const resolvedGuestCustom = resolveSkinUrl(customSkinUrl)
    if (selectedSkinType === 'custom' && resolvedGuestCustom) {
      const guestCustomSlim =
        (customVariant ?? (skinSlim ? 'slim' : 'classic')) === 'slim'
      return {
        skinUrl: resolvedGuestCustom,
        isSlim: guestCustomSlim,
        skinType: 'custom',
        model: guestCustomSlim ? 'alex' : 'steve',
        isMicrosoft: false,
        hasCustom: true,
        capeUrl: undefined,
      }
    }
    const guestAlex =
      selectedSkinType === 'alex' || (selectedSkin === 'alex' && selectedSkinType !== 'steve')
    const guestPresetType: 'steve' | 'alex' = guestAlex ? 'alex' : 'steve'
    const guestPresetSlim =
      (presetVariants?.[guestPresetType] ?? (guestAlex ? 'slim' : 'classic')) === 'slim'
    return {
      skinUrl: guestAlex ? alexUrl : steveUrl,
      isSlim: guestPresetSlim,
      skinType: guestPresetType,
      model: guestPresetSlim ? 'alex' : 'steve',
      isMicrosoft: false,
      hasCustom: Boolean(resolvedGuestCustom),
      capeUrl: undefined,
    }
  }

  const isMicrosoftAccount = account.type === 'microsoft' && Boolean(account.uuid)
  const resolvedAccountSkin = resolveSkinUrl(account.skinUrl)
  const resolvedPerAccountCustom = resolveSkinUrl(accountCustomSkin)
  const capeUrl = resolveSkinUrl(account.capeUrl)

  const isPresetSteve = account.skinUrl === steveUrl
  const isPresetAlex = account.skinUrl === alexUrl
  const hasPersistedCustomSkin = Boolean(resolvedAccountSkin && !isPresetSteve && !isPresetAlex)

  const customSkinSource =
    resolvedPerAccountCustom ?? (hasPersistedCustomSkin ? resolvedAccountSkin : undefined)

  const hasCustom = Boolean(
    resolvedPerAccountCustom ||
      (accountSkinType === 'custom' && hasPersistedCustomSkin) ||
      (!isMicrosoftAccount && hasPersistedCustomSkin),
  )

  let effectiveType: SkinType
  if (accountSkinType === 'microsoft' && isMicrosoftAccount) {
    effectiveType = 'microsoft'
  } else if (accountSkinType === 'steve') {
    effectiveType = 'steve'
  } else if (accountSkinType === 'alex') {
    effectiveType = 'alex'
  } else if (accountSkinType === 'custom' && customSkinSource) {
    effectiveType = 'custom'
  } else if (isPresetSteve) {
    effectiveType = 'steve'
  } else if (isPresetAlex) {
    effectiveType = 'alex'
  } else if (isMicrosoftAccount) {
    effectiveType = 'microsoft'
  } else if (hasPersistedCustomSkin) {
    effectiveType = 'custom'
  } else if (account.skinVariant === 'slim') {
    effectiveType = 'alex'
  } else {
    effectiveType = 'steve'
  }

  const savedPresetVariant =
    effectiveType === 'steve' || effectiveType === 'alex'
      ? presetVariants?.[effectiveType]
      : undefined
  const isCurrentlyAppliedPreset =
    !isMicrosoftAccount &&
    ((effectiveType === 'steve' && isPresetSteve) || (effectiveType === 'alex' && isPresetAlex))

  const isSlim =
    effectiveType === 'microsoft'
      ? mojangVariant
        ? mojangVariant === 'slim'
        : account.skinVariant === 'slim'
      : effectiveType === 'custom'
        ? customVariant
          ? customVariant === 'slim'
          : account.skinVariant
            ? account.skinVariant === 'slim'
            : skinSlim
        : savedPresetVariant
          ? savedPresetVariant === 'slim'
          : isCurrentlyAppliedPreset && account.skinVariant
            ? account.skinVariant === 'slim'
            : effectiveType === 'alex'
              ? true
              : effectiveType === 'steve'
                ? false
                : skinSlim

  if (effectiveType === 'steve') {
    return {
      skinUrl: steveUrl,
      isSlim,
      skinType: 'steve',
      model: isSlim ? 'alex' : 'steve',
      isMicrosoft: isMicrosoftAccount,
      hasCustom,
      capeUrl,
    }
  }

  if (effectiveType === 'alex') {
    return {
      skinUrl: alexUrl,
      isSlim,
      skinType: 'alex',
      model: isSlim ? 'alex' : 'steve',
      isMicrosoft: isMicrosoftAccount,
      hasCustom,
      capeUrl,
    }
  }

  if (effectiveType === 'custom' && customSkinSource) {
    return {
      skinUrl: customSkinSource,
      isSlim,
      skinType: 'custom',
      model: isSlim ? 'alex' : 'steve',
      isMicrosoft: isMicrosoftAccount,
      hasCustom: true,
      capeUrl,
    }
  }

  if (isMicrosoftAccount) {
    const cleanUuid = account.uuid.replace(/-/g, '').trim()
    return {
      skinUrl: resolvedAccountSkin || `https://mc-heads.net/skin/${encodeURIComponent(cleanUuid)}`,
      isSlim,
      skinType: 'microsoft',
      model: isSlim ? 'alex' : 'steve',
      isMicrosoft: true,
      hasCustom,
      capeUrl,
    }
  }

  return {
    skinUrl: isSlim ? alexUrl : steveUrl,
    isSlim,
    skinType: isSlim ? 'alex' : 'steve',
    model: isSlim ? 'alex' : 'steve',
    isMicrosoft: false,
    hasCustom,
    capeUrl,
  }
}

/** Memilih tipe skin untuk akun tertentu (atau tamu bila belum masuk). */
export function useSelectSkinType(account: Account | null | undefined): (type: SkinType) => void {
  const { t } = useI18n()
  const updateAccountSkin = useUpdateAccountSkin()
  const syncMinecraft = useSyncMinecraftProfile()
  const pushToast = useAppStore((state) => state.pushToast)
  const setSelectedSkin = useAppStore((state) => state.setSelectedSkin)
  const setSelectedSkinType = useAppStore((state) => state.setSelectedSkinType)
  const setAccountSkinType = useAppStore((state) => state.setAccountSkinType)
  const setSkinSlim = useAppStore((state) => state.setSkinSlim)

  return (type: SkinType) => {
    const store = useAppStore.getState()
    const prevSelectedSkin = store.selectedSkin
    const prevSelectedType = store.selectedSkinType
    const prevSkinSlim = store.skinSlim
    const prevAccountType = account ? store.accountSkinTypes[account.id] : undefined

    const scopeId = getSkinScopeId(account?.id)
    const presetVariant: 'classic' | 'slim' | undefined =
      type === 'steve' || type === 'alex'
        ? (store.presetVariantsByAccount[scopeId]?.[type] ??
          (type === 'alex' ? 'slim' : 'classic'))
        : undefined

    if (type === 'steve' && presetVariant) {
      setSelectedSkin('steve')
      setSkinSlim(presetVariant === 'slim')
    } else if (type === 'alex' && presetVariant) {
      setSelectedSkin('alex')
      setSkinSlim(presetVariant === 'slim')
    }
    setSelectedSkinType(type)

    if (account) {
      setAccountSkinType(account.id, type)
      if ((type === 'steve' || type === 'alex') && presetVariant) {
        updateAccountSkin.mutate(
          {
            accountId: account.id,
            skinData: type === 'alex' ? getAlexSkinDataUrl() : getSteveSkinDataUrl(),
            skinVariant: presetVariant,
            capeData: account.capeUrl,
          },
          {
            onError: (error) => {
              setSelectedSkin(prevSelectedSkin)
              setSelectedSkinType(prevSelectedType)
              setSkinSlim(prevSkinSlim)
              setAccountSkinType(account.id, prevAccountType ?? null)
              pushToast(errorMessage(error, t('error.unknown')), 'error')
            },
          },
        )
      } else if (type === 'microsoft' && account.type === 'microsoft') {
        syncMinecraft.mutate(
          { accountId: account.id },
          {
            onError: (error) => {
              setSelectedSkinType(prevSelectedType)
              setAccountSkinType(account.id, prevAccountType ?? null)
              pushToast(errorMessage(error, t('error.unknown')), 'error')
            },
          },
        )
      } else if (type === 'custom') {
        const steveUrl = getSteveSkinDataUrl()
        const alexUrl = getAlexSkinDataUrl()
        const persistedCustom =
          account.skinUrl &&
          account.skinUrl !== steveUrl &&
          account.skinUrl !== alexUrl &&
          (account.skinUrl.startsWith('data:image/') ||
            account.skinUrl.startsWith('https://') ||
            account.skinUrl.startsWith('http://'))
            ? account.skinUrl
            : undefined
        const customData = store.customSkinsByAccount[account.id] ?? persistedCustom
        if (customData) {
          const customVariant =
            store.customVariantsByAccount[account.id] ??
            (account.skinVariant === 'slim' ? 'slim' : 'classic')
          setSkinSlim(customVariant === 'slim')
          updateAccountSkin.mutate(
            {
              accountId: account.id,
              skinData: customData,
              skinVariant: customVariant,
              capeData: account.capeUrl,
            },
            {
              onError: (error) => {
                setSelectedSkinType(prevSelectedType)
                setSkinSlim(prevSkinSlim)
                setAccountSkinType(account.id, prevAccountType ?? null)
                pushToast(errorMessage(error, t('error.unknown')), 'error')
              },
            },
          )
        }
      }
    }
  }
}

/** Mengunggah file skin PNG untuk akun aktif (atau tamu) dan menyimpannya ke profil akun. */
export function useUploadAccountSkin(
  account: Account | null | undefined,
  isSlim: boolean,
): (event: ChangeEvent<HTMLInputElement>) => void {
  const { t } = useI18n()
  const updateAccountSkin = useUpdateAccountSkin()
  const pushToast = useAppStore((state) => state.pushToast)
  const setSelectedSkinType = useAppStore((state) => state.setSelectedSkinType)
  const setAccountSkinType = useAppStore((state) => state.setAccountSkinType)
  const setAccountCustomSkin = useAppStore((state) => state.setAccountCustomSkin)
  const setCustomVariant = useAppStore((state) => state.setCustomVariant)
  const setCustomSkinUrl = useAppStore((state) => state.setCustomSkinUrl)

  return (e: ChangeEvent<HTMLInputElement>): void => {
    const file = e.target.files?.[0]
    e.target.value = ''
    if (!file) return
    if (file.type && file.type !== 'image/png' && !file.name.toLowerCase().endsWith('.png')) {
      pushToast(t('skin.pngOnlyError'), 'error')
      return
    }
    if (file.size > 2 * 1024 * 1024) {
      pushToast(t('skin.readFileError'), 'error')
      return
    }
    const targetAccount = account
    const targetSlim = isSlim
    const reader = new FileReader()
    reader.onerror = () => {
      pushToast(t('error.unknown'), 'error')
    }
    reader.onload = (event) => {
      const dataUrl = event.target?.result
      if (typeof dataUrl !== 'string') return
      if (targetAccount) {
        const store = useAppStore.getState()
        const prevCustomSkin = store.customSkinsByAccount[targetAccount.id]
        const prevCustomVariant = store.customVariantsByAccount[targetAccount.id]
        const prevAccountType = store.accountSkinTypes[targetAccount.id]
        const prevSelectedType = store.selectedSkinType
        const nextVariant: 'classic' | 'slim' = targetSlim ? 'slim' : 'classic'

        setAccountCustomSkin(targetAccount.id, dataUrl)
        setCustomVariant(targetAccount.id, nextVariant)
        setAccountSkinType(targetAccount.id, 'custom')
        setSelectedSkinType('custom')
        updateAccountSkin.mutate(
          {
            accountId: targetAccount.id,
            skinData: dataUrl,
            skinVariant: nextVariant,
            capeData: targetAccount.capeUrl,
          },
          {
            onSuccess: () => {
              pushToast(t('account.skin.loaded'))
            },
            onError: (error) => {
              setAccountCustomSkin(targetAccount.id, prevCustomSkin ?? null)
              setCustomVariant(targetAccount.id, prevCustomVariant ?? null)
              setAccountSkinType(targetAccount.id, prevAccountType ?? null)
              setSelectedSkinType(prevSelectedType)
              pushToast(errorMessage(error, t('error.unknown')), 'error')
            },
          },
        )
      } else {
        setCustomSkinUrl(dataUrl)
        setCustomVariant(GUEST_SKIN_SCOPE, targetSlim ? 'slim' : 'classic')
        setSelectedSkinType('custom')
        pushToast(t('account.skin.loaded'))
      }
    }
    reader.readAsDataURL(file)
  }
}
