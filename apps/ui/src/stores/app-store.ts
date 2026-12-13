import { create } from 'zustand'
import type { LauncherErrorData, LogLine, ProgressEvent } from '@mc/shared'

export type ToastTone = 'info' | 'error'

export type SettingsSectionId =
  | 'general'
  | 'appearance'
  | 'accounts'
  | 'updates'
  | 'game'
  | 'network'
  | 'storage'
  | 'cleaner'
  | 'about'

export interface ToastItem {
  id: number
  message: string
  tone: ToastTone
}

export type SkinModel = 'steve' | 'alex'
export type SkinType = 'steve' | 'alex' | 'microsoft' | 'custom'

/** Satu potongan jejak navigasi di bilah judul. */
export interface BreadcrumbSegment {
  label: string
  /** Rute tujuan; segmen terakhir tidak punya tujuan karena sedang dibuka. */
  to?: string
  /** Aksi kembali untuk halaman yang tidak punya rute sendiri. */
  onClick?: () => void
}

/** Satu pekerjaan instalasi/unduhan yang tampil di dock bawah. */
export interface InstallJob {
  taskId: string
  title: string
  progress: ProgressEvent | null
  logs?: string[]
}

const MAX_PROGRESS_LOG_LINES = 40
const EARLY_EVENT_TTL_MS = 60_000
const MAX_EARLY_EVENTS = 32

export interface BufferedTaskEvent {
  progress?: ProgressEvent
  logs: string[]
  done?: { result: unknown }
  error?: LauncherErrorData
  updatedAt: number
}

const earlyTaskBuffer = new Map<string, BufferedTaskEvent>()

function pruneEarlyBuffer(now: number): void {
  for (const [id, entry] of earlyTaskBuffer) {
    if (now - entry.updatedAt > EARLY_EVENT_TTL_MS) {
      earlyTaskBuffer.delete(id)
    }
  }
  while (earlyTaskBuffer.size >= MAX_EARLY_EVENTS) {
    const oldestKey = earlyTaskBuffer.keys().next().value
    if (!oldestKey) break
    earlyTaskBuffer.delete(oldestKey)
  }
}

export function bufferTaskProgress(taskId: string, progress: ProgressEvent): void {
  const now = Date.now()
  const existing = earlyTaskBuffer.get(taskId)
  if (existing) {
    earlyTaskBuffer.delete(taskId)
  }
  pruneEarlyBuffer(now)
  const logs = appendProgressLog(existing?.logs, progress.detail ?? progress.stage)
  earlyTaskBuffer.set(taskId, {
    ...existing,
    progress,
    logs,
    updatedAt: now,
  })
}

export function bufferTaskDone(taskId: string, result: unknown): void {
  const now = Date.now()
  const existing = earlyTaskBuffer.get(taskId)
  if (existing) {
    earlyTaskBuffer.delete(taskId)
  }
  pruneEarlyBuffer(now)
  earlyTaskBuffer.set(taskId, {
    logs: existing?.logs ?? [],
    ...existing,
    done: { result },
    updatedAt: now,
  })
}

export function bufferTaskError(taskId: string, error: LauncherErrorData): void {
  const now = Date.now()
  const existing = earlyTaskBuffer.get(taskId)
  if (existing) {
    earlyTaskBuffer.delete(taskId)
  }
  pruneEarlyBuffer(now)
  earlyTaskBuffer.set(taskId, {
    logs: existing?.logs ?? [],
    ...existing,
    error,
    updatedAt: now,
  })
}

export function consumeBufferedTaskEvent(taskId: string): BufferedTaskEvent | undefined {
  const entry = earlyTaskBuffer.get(taskId)
  if (!entry) return undefined
  earlyTaskBuffer.delete(taskId)
  if (Date.now() - entry.updatedAt > EARLY_EVENT_TTL_MS) {
    return undefined
  }
  return entry
}

function appendProgressLog(prev: string[] | undefined, line: string | undefined): string[] {
  const base = prev ?? []
  const trimmed = line?.trim()
  if (!trimmed) return base
  if (base[base.length - 1] === trimmed) return base
  const next = [...base, trimmed]
  return next.length > MAX_PROGRESS_LOG_LINES
    ? next.slice(next.length - MAX_PROGRESS_LOG_LINES)
    : next
}

export interface LaunchErrorSummary {
  message: string
  time: string
}

interface AppState {
  /** Instance yang dipilih di Home; Play selalu memakai instance ini. */
  selectedInstanceId: string | null
  /** Model skin yang dipilih ('steve' atau 'alex'). */
  selectedSkin: SkinModel
  /** Tipe sumber skin (steve, alex, microsoft, atau custom); null = ikuti akun aktif. */
  selectedSkinType: SkinType | null
  /** Pilihan tipe sumber skin per akun (`account.id -> SkinType`). */
  accountSkinTypes: Record<string, SkinType>
  /** Skin kustom per akun (`account.id -> data URL`), dipertahankan lintas muat ulang. */
  customSkinsByAccount: Record<string, string>
  /** Varian model lengan asli profil Mojang per akun (`classic` | `slim`). */
  mojangVariantsByAccount: Record<string, 'classic' | 'slim'>
  /** Varian model lengan skin kustom unggahan per cakupan akun/tamu (`classic` | `slim`). */
  customVariantsByAccount: Record<string, 'classic' | 'slim'>
  /** Varian model lengan pilihan pengguna untuk preset bawaan (`steve` | `alex`) per akun/tamu. */
  presetVariantsByAccount: Record<string, Partial<Record<'steve' | 'alex', 'classic' | 'slim'>>>
  /**
   * Model lengan karakter: `false` = klasik (4 px), `true` = slim (3 px).
   * Terpisah dari tekstur skin, karena tekstur yang sama bisa dipakai
   * kedua model.
   */
  skinSlim: boolean
  /** Data URL tekstur skin custom (.png) yang diunggah pengguna (saat tanpa akun). */
  customSkinUrl: string | null
  /** Instance yang proses game-nya sedang disiapkan/berjalan. */
  launchInstanceId: string | null
  /** Instance terakhir yang pernah diluncurkan (tetap tersimpan saat game keluar). */
  lastLaunchInstanceId: string | null
  launchTaskId: string | null
  launchProgress: ProgressEvent | null
  launchLogs: string[]
  cleanupTaskId: string | null
  cleanupStarting: boolean
  updateTaskId: string | null
  updateProgress: ProgressEvent | null
  updateErrorMsg: string | null
  isGameRunning: boolean
  consoleLines: LogLine[]
  launcherLogs: LogLine[]
  lastLaunchError: LaunchErrorSummary | null
  toasts: ToastItem[]
  /** Pekerjaan instalasi aktif, ditampilkan sebagai dock di bawah layar. */
  installJobs: InstallJob[]
  /** Jejak halaman mendalam (mis. Discover modpacks > proyek > versi). */
  breadcrumb: BreadcrumbSegment[] | null
  /** Status modal Settings overlay & section aktif. */
  settingsOpen: boolean
  settingsSection: SettingsSectionId
  /** Status drawer sidebar kiri (untuk pin/keyboard toggle selain hover). */
  sidebarExpanded: boolean
  /** Status Command Palette (dibuka dari Search Ctrl K di topbar). */
  commandPaletteOpen: boolean
  setBreadcrumb: (trail: BreadcrumbSegment[] | null) => void
  openSettingsModal: (section?: SettingsSectionId) => void
  closeSettingsModal: () => void
  setSidebarExpanded: (expanded: boolean) => void
  setCommandPaletteOpen: (open: boolean) => void
  upsertInstallJob: (job: InstallJob) => void
  removeInstallJob: (taskId: string) => void
  setSelectedInstance: (instanceId: string | null) => void
  setSelectedSkin: (skin: SkinModel) => void
  setSelectedSkinType: (type: SkinType | null) => void
  setAccountSkinType: (accountId: string, type: SkinType | null) => void
  setAccountCustomSkin: (accountId: string, url: string | null) => void
  setMojangVariant: (accountId: string, variant: 'classic' | 'slim' | null) => void
  setCustomVariant: (accountId: string, variant: 'classic' | 'slim' | null) => void
  setPresetVariant: (
    scopeId: string,
    preset: 'steve' | 'alex',
    variant: 'classic' | 'slim',
  ) => void
  clearAccountSkinState: (accountId: string) => void
  setSkinSlim: (slim: boolean) => void
  setCustomSkinUrl: (url: string | null) => void
  setLaunchInstanceId: (instanceId: string | null) => void
  setLastLaunchInstanceId: (instanceId: string | null) => void
  setLaunchTaskId: (taskId: string | null) => void
  setLaunchProgress: (progress: ProgressEvent | null) => void
  restoreLaunchLogs: (logs: string[]) => void
  setCleanupTaskId: (taskId: string | null) => void
  setCleanupStarting: (starting: boolean) => void
  setUpdateTaskId: (taskId: string | null) => void
  setUpdateProgress: (progress: ProgressEvent | null) => void
  setUpdateErrorMsg: (msg: string | null) => void
  setIsGameRunning: (running: boolean) => void
  pushConsoleLines: (lines: LogLine[]) => void
  clearConsole: () => void
  pushLauncherLogs: (lines: LogLine[]) => void
  setLauncherLogs: (lines: LogLine[]) => void
  clearLauncherLogs: () => void
  setLastLaunchError: (err: LaunchErrorSummary | null) => void
  pushToast: (message: string, tone?: ToastTone) => void
  dismissToast: (id: number) => void
}

let nextToastId = 1

function readLocalStorage(key: string): string | null {
  if (typeof window === 'undefined') return null
  try {
    return window.localStorage?.getItem(key) ?? null
  } catch {
    return null
  }
}

const initialSkin: SkinModel =
  readLocalStorage('mc_selected_skin') === 'alex' ? 'alex' : 'steve'

const VALID_SKIN_TYPES = new Set<SkinType>(['steve', 'alex', 'microsoft', 'custom'])

const initialSkinType: SkinType | null = (() => {
  const raw = readLocalStorage('mc_selected_skin_type')
  return raw && VALID_SKIN_TYPES.has(raw as SkinType) ? (raw as SkinType) : null
})()

function loadAccountSkinTypes(): Record<string, SkinType> {
  try {
    const raw = readLocalStorage('mc_account_skin_types')
    if (!raw) return {}
    const parsed: unknown = JSON.parse(raw)
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) return {}
    const out: Record<string, SkinType> = {}
    for (const [k, v] of Object.entries(parsed as Record<string, unknown>)) {
      if (typeof v === 'string' && VALID_SKIN_TYPES.has(v as SkinType)) {
        out[k] = v as SkinType
      }
    }
    return out
  } catch {
    return {}
  }
}

const initialAccountSkinTypes: Record<string, SkinType> = loadAccountSkinTypes()

function loadAccountVariants(storageKey: string): Record<string, 'classic' | 'slim'> {
  try {
    const raw = readLocalStorage(storageKey)
    if (!raw) return {}
    const parsed: unknown = JSON.parse(raw)
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) return {}
    const out: Record<string, 'classic' | 'slim'> = {}
    for (const [k, v] of Object.entries(parsed as Record<string, unknown>)) {
      if (v === 'classic' || v === 'slim') {
        out[k] = v
      }
    }
    return out
  } catch {
    return {}
  }
}

function loadPresetVariants(): Record<
  string,
  Partial<Record<'steve' | 'alex', 'classic' | 'slim'>>
> {
  try {
    const raw = readLocalStorage('mc_preset_variants')
    if (!raw) return {}
    const parsed: unknown = JSON.parse(raw)
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) return {}
    const out: Record<string, Partial<Record<'steve' | 'alex', 'classic' | 'slim'>>> = {}
    for (const [scopeId, value] of Object.entries(parsed as Record<string, unknown>)) {
      if (!value || typeof value !== 'object' || Array.isArray(value)) continue
      const entry = value as Record<string, unknown>
      const next: Partial<Record<'steve' | 'alex', 'classic' | 'slim'>> = {}
      if (entry.steve === 'classic' || entry.steve === 'slim') {
        next.steve = entry.steve
      }
      if (entry.alex === 'classic' || entry.alex === 'slim') {
        next.alex = entry.alex
      }
      if (next.steve || next.alex) {
        out[scopeId] = next
      }
    }
    return out
  } catch {
    return {}
  }
}

function loadCustomSkinsByAccount(): Record<string, string> {
  try {
    const raw = readLocalStorage('mc_custom_skins_by_account')
    if (!raw) return {}
    const parsed: unknown = JSON.parse(raw)
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) return {}
    const out: Record<string, string> = {}
    for (const [k, v] of Object.entries(parsed as Record<string, unknown>)) {
      if (typeof v === 'string' && v.trim().length > 0) {
        out[k] = v
      }
    }
    return out
  } catch {
    return {}
  }
}

export const GUEST_SKIN_SCOPE = '__guest__'

export function getSkinScopeId(accountId?: string | null): string {
  return accountId && accountId.trim().length > 0 ? accountId : GUEST_SKIN_SCOPE
}

const initialCustomSkinsByAccount = loadCustomSkinsByAccount()
const initialMojangVariants = loadAccountVariants('mc_mojang_variants')
const initialCustomVariants = loadAccountVariants('mc_custom_variants')
const initialPresetVariants = loadPresetVariants()

const initialCustomSkin: string | null = readLocalStorage('mc_custom_skin')

const initialSkinSlim: boolean = readLocalStorage('mc_skin_slim') === 'true'

export const useAppStore = create<AppState>((set) => ({
  selectedInstanceId: null,
  selectedSkin: initialSkin,
  selectedSkinType: initialSkinType,
  accountSkinTypes: initialAccountSkinTypes,
  customSkinsByAccount: initialCustomSkinsByAccount,
  mojangVariantsByAccount: initialMojangVariants,
  customVariantsByAccount: initialCustomVariants,
  presetVariantsByAccount: initialPresetVariants,
  skinSlim: initialSkinSlim,
  customSkinUrl: initialCustomSkin,
  launchInstanceId: null,
  lastLaunchInstanceId: null,
  launchTaskId: null,
  launchProgress: null,
  launchLogs: [],
  cleanupTaskId: null,
  cleanupStarting: false,
  updateTaskId: null,
  updateProgress: null,
  updateErrorMsg: null,
  isGameRunning: false,
  consoleLines: [],
  launcherLogs: [],
  lastLaunchError: null,
  toasts: [],
  breadcrumb: null,
  settingsOpen: false,
  settingsSection: 'general',
  sidebarExpanded: false,
  commandPaletteOpen: false,
  installJobs: [],
  setBreadcrumb: (trail) => {
    set({ breadcrumb: trail })
  },
  openSettingsModal: (section) => {
    set((state) => ({
      settingsOpen: true,
      settingsSection: section ?? state.settingsSection,
    }))
  },
  closeSettingsModal: () => {
    set({ settingsOpen: false })
  },
  setSidebarExpanded: (expanded) => {
    set({ sidebarExpanded: expanded })
  },
  setCommandPaletteOpen: (open) => {
    set({ commandPaletteOpen: open })
  },
  upsertInstallJob: (job) => {
    set((state) => {
      const logEntry = job.progress?.detail ?? job.progress?.stage
      const existing = state.installJobs.findIndex((entry) => entry.taskId === job.taskId)
      if (existing === -1) {
        const logs = job.logs ?? appendProgressLog([], logEntry)
        return { installJobs: [...state.installJobs, { ...job, logs }] }
      }
      const next = [...state.installJobs]
      const prev = next[existing]
      const logs = job.logs ?? appendProgressLog(prev?.logs, logEntry)
      next[existing] = { ...job, logs }
      return { installJobs: next }
    })
  },
  removeInstallJob: (taskId) => {
    set((state) => ({
      installJobs: state.installJobs.filter((entry) => entry.taskId !== taskId),
    }))
  },
  setSelectedInstance: (instanceId) => {
    set({ selectedInstanceId: instanceId })
  },
  setSelectedSkin: (skin) => {
    if (typeof window !== 'undefined') {
      try {
        window.localStorage.setItem('mc_selected_skin', skin)
      } catch {
      }
    }
    set({ selectedSkin: skin })
  },
  setSelectedSkinType: (type) => {
    if (typeof window !== 'undefined') {
      try {
        if (type) {
          window.localStorage.setItem('mc_selected_skin_type', type)
        } else {
          window.localStorage.removeItem('mc_selected_skin_type')
        }
      } catch {
      }
    }
    set({ selectedSkinType: type })
  },
  setAccountSkinType: (accountId, type) => {
    set((state) => {
      const next = { ...state.accountSkinTypes }
      if (type) {
        next[accountId] = type
      } else {
        delete next[accountId]
      }
      if (typeof window !== 'undefined') {
        try {
          window.localStorage.setItem('mc_account_skin_types', JSON.stringify(next))
        } catch {
        }
      }
      return { accountSkinTypes: next }
    })
  },
  setAccountCustomSkin: (accountId, url) => {
    set((state) => {
      const next = { ...state.customSkinsByAccount }
      if (url) {
        next[accountId] = url
      } else {
        delete next[accountId]
      }
      if (typeof window !== 'undefined') {
        try {
          window.localStorage.setItem('mc_custom_skins_by_account', JSON.stringify(next))
        } catch {
        }
      }
      return { customSkinsByAccount: next }
    })
  },
  setMojangVariant: (accountId, variant) => {
    set((state) => {
      const next = { ...state.mojangVariantsByAccount }
      if (variant) {
        next[accountId] = variant
      } else {
        delete next[accountId]
      }
      if (typeof window !== 'undefined') {
        try {
          window.localStorage.setItem('mc_mojang_variants', JSON.stringify(next))
        } catch {
        }
      }
      return { mojangVariantsByAccount: next }
    })
  },
  setCustomVariant: (accountId, variant) => {
    set((state) => {
      const next = { ...state.customVariantsByAccount }
      if (variant) {
        next[accountId] = variant
      } else {
        delete next[accountId]
      }
      if (typeof window !== 'undefined') {
        try {
          window.localStorage.setItem('mc_custom_variants', JSON.stringify(next))
        } catch {
        }
      }
      return { customVariantsByAccount: next }
    })
  },
  setPresetVariant: (scopeId, preset, variant) => {
    set((state) => {
      const next = {
        ...state.presetVariantsByAccount,
        [scopeId]: {
          ...state.presetVariantsByAccount[scopeId],
          [preset]: variant,
        },
      }
      if (typeof window !== 'undefined') {
        try {
          window.localStorage.setItem('mc_preset_variants', JSON.stringify(next))
        } catch {
        }
      }
      return { presetVariantsByAccount: next }
    })
  },
  clearAccountSkinState: (accountId) => {
    if (!accountId) return
    set((state) => {
      const nextAccountSkinTypes = { ...state.accountSkinTypes }
      delete nextAccountSkinTypes[accountId]
      const nextCustomSkins = { ...state.customSkinsByAccount }
      delete nextCustomSkins[accountId]
      const nextMojangVariants = { ...state.mojangVariantsByAccount }
      delete nextMojangVariants[accountId]
      const nextCustomVariants = { ...state.customVariantsByAccount }
      delete nextCustomVariants[accountId]
      const nextPresetVariants = { ...state.presetVariantsByAccount }
      delete nextPresetVariants[accountId]
      if (typeof window !== 'undefined') {
        try {
          window.localStorage.setItem('mc_account_skin_types', JSON.stringify(nextAccountSkinTypes))
          window.localStorage.setItem('mc_custom_skins_by_account', JSON.stringify(nextCustomSkins))
          window.localStorage.setItem('mc_mojang_variants', JSON.stringify(nextMojangVariants))
          window.localStorage.setItem('mc_custom_variants', JSON.stringify(nextCustomVariants))
          window.localStorage.setItem('mc_preset_variants', JSON.stringify(nextPresetVariants))
        } catch {
        }
      }
      return {
        accountSkinTypes: nextAccountSkinTypes,
        customSkinsByAccount: nextCustomSkins,
        mojangVariantsByAccount: nextMojangVariants,
        customVariantsByAccount: nextCustomVariants,
        presetVariantsByAccount: nextPresetVariants,
      }
    })
  },
  setSkinSlim: (slim) => {
    if (typeof window !== 'undefined') {
      try {
        window.localStorage.setItem('mc_skin_slim', slim ? 'true' : 'false')
      } catch {
      }
    }
    set({ skinSlim: slim })
  },
  setCustomSkinUrl: (url) => {
    if (typeof window !== 'undefined') {
      try {
        if (url) {
          window.localStorage.setItem('mc_custom_skin', url)
        } else {
          window.localStorage.removeItem('mc_custom_skin')
        }
      } catch {
      }
    }
    set({ customSkinUrl: url })
  },
  setLaunchInstanceId: (instanceId) => set({ launchInstanceId: instanceId }),
  setLastLaunchInstanceId: (instanceId) => set({ lastLaunchInstanceId: instanceId }),
  setLaunchTaskId: (taskId) =>
    set((state) => ({
      launchTaskId: taskId,
      lastLaunchError: taskId ? null : state.lastLaunchError,
    })),
  setLaunchProgress: (progress) =>
    set((state) => ({
      launchProgress: progress,
      launchLogs:
        progress === null
          ? []
          : appendProgressLog(state.launchLogs, progress.detail ?? progress.stage),
    })),
  restoreLaunchLogs: (logs) =>
    set((state) => ({
      launchLogs: logs.length > 0 ? logs.slice(-MAX_PROGRESS_LOG_LINES) : state.launchLogs,
    })),
  setCleanupTaskId: (taskId) => set({ cleanupTaskId: taskId }),
  setCleanupStarting: (cleanupStarting) => set({ cleanupStarting }),
  setUpdateTaskId: (taskId) =>
    set((state) => ({
      updateTaskId: taskId,
      updateProgress: taskId === null ? null : state.updateProgress,
    })),
  setUpdateProgress: (progress) => set({ updateProgress: progress }),
  setUpdateErrorMsg: (msg) => set({ updateErrorMsg: msg }),
  setIsGameRunning: (isGameRunning) => set({ isGameRunning }),
  pushConsoleLines: (lines) => {
    if (lines.length === 0) return
    set((state) => {
      const keep = 1_500 - Math.min(lines.length, 1_500)
      const next = state.consoleLines.length + lines.length <= 1_500
        ? [...state.consoleLines, ...lines]
        : [...(keep > 0 ? state.consoleLines.slice(-keep) : []), ...lines.slice(-1_500)]
      return { consoleLines: next }
    })
  },
  clearConsole: () => set({ consoleLines: [] }),
  pushLauncherLogs: (lines) => {
    if (lines.length === 0) return
    set((state) => {
      const keep = 1_500 - Math.min(lines.length, 1_500)
      const next = state.launcherLogs.length + lines.length <= 1_500
        ? [...state.launcherLogs, ...lines]
        : [...(keep > 0 ? state.launcherLogs.slice(-keep) : []), ...lines.slice(-1_500)]
      return { launcherLogs: next }
    })
  },
  setLauncherLogs: (lines) => set({ launcherLogs: lines.slice(-1_500) }),
  clearLauncherLogs: () => set({ launcherLogs: [] }),
  setLastLaunchError: (err) => set({ lastLaunchError: err }),
  pushToast: (message, tone = 'info') => {
    set((state) => {
      const next = [...state.toasts, { id: nextToastId++, message, tone }]
      return { toasts: next.length > 8 ? next.slice(-8) : next }
    })
  },
  dismissToast: (id) => {
    set((state) => ({ toasts: state.toasts.filter((toast) => toast.id !== id) }))
  },
}))
