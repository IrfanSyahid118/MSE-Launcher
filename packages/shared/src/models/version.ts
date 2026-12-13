export type MinecraftVersionType = 'release' | 'snapshot' | 'old_beta' | 'old_alpha'

/** Ringkasan versi untuk pemilih versi di UI. */
export interface MinecraftVersionInfo {
  id: string
  type: MinecraftVersionType
  releaseTime: string
  /** true jika `shared/versions/<id>/<id>.json` sudah ada di disk. */
  installed: boolean
}

/** Satu versi loader yang bisa dipilih untuk sebuah versi Minecraft. */
export interface LoaderVersionInfo {
  version: string
  stable: boolean
}

/**
 * Daftar versi Minecraft yang didukung tiap loader. `null` berarti daftar
 * tidak bisa diambil (misalnya sedang offline), bukan berarti tidak ada versi.
 */
export interface LoaderGameSupport {
  fabric: string[] | null
  quilt: string[] | null
  forge: string[] | null
  neoforge: string[] | null
}

interface ParsedMcVersion {
  isSnapshot: boolean
  nums: number[]
  preRank: number // 0 = release, 1 = rc, 2 = pre, 3 = snapshot/other
  preNum: number
  raw: string
}

function parseMcVersion(version: string): ParsedMcVersion {
  const trimmed = version.trim()
  const snap = /^(\d{2})w(\d{2})([a-z])$/i.exec(trimmed)
  if (snap) {
    const year = 2000 + Number.parseInt(snap[1] ?? '0', 10)
    const week = Number.parseInt(snap[2] ?? '0', 10)
    const letter = (snap[3] ?? 'a').toLowerCase().charCodeAt(0) - 96
    // Approximate release major for Mojang year-week snapshots (1.13 = 18w07a+).
    if (year < 2018 || (year === 2018 && week < 7)) {
      return { isSnapshot: true, nums: [1, 12, week, letter], preRank: 3, preNum: 0, raw: trimmed }
    }
    return { isSnapshot: true, nums: [1, 13, year, week, letter], preRank: 3, preNum: 0, raw: trimmed }
  }

  const [core = '', qualifier = ''] = trimmed.split('-', 2)
  const nums = core.split('.').map((part) => {
    const n = Number.parseInt(part, 10)
    return Number.isNaN(n) ? 0 : n
  })

  if (!qualifier) {
    return { isSnapshot: false, nums, preRank: 0, preNum: 0, raw: trimmed }
  }
  const rcMatch = /^rc(\d+)$/i.exec(qualifier)
  if (rcMatch) {
    return { isSnapshot: false, nums, preRank: 1, preNum: Number.parseInt(rcMatch[1] ?? '0', 10), raw: trimmed }
  }
  const preMatch = /^pre(\d+)$/i.exec(qualifier)
  if (preMatch) {
    return { isSnapshot: false, nums, preRank: 2, preNum: Number.parseInt(preMatch[1] ?? '0', 10), raw: trimmed }
  }
  return { isSnapshot: false, nums, preRank: 3, preNum: 0, raw: trimmed }
}

/** Bandingkan dua versi (Minecraft, mod, atau modpack) secara numerik per segmen, terbaru lebih dulu. */
export function compareMinecraftVersions(left: string, right: string): number {
  const l = parseMcVersion(left)
  const r = parseMcVersion(right)
  const length = Math.max(l.nums.length, r.nums.length)
  for (let i = 0; i < length; i++) {
    const lNum = l.nums[i] ?? 0
    const rNum = r.nums[i] ?? 0
    if (lNum !== rNum) {
      return rNum - lNum
    }
  }
  if (l.preRank !== r.preRank) {
    return l.preRank - r.preRank
  }
  if (l.preNum !== r.preNum) {
    return r.preNum - l.preNum
  }
  return r.raw.localeCompare(l.raw)
}

/** Apakah versi Minecraft ini mendukung Datapack (diperkenalkan di 1.13 / 18w01a+). */
export function supportsDatapacks(minecraftVersion: string): boolean {
  if (!minecraftVersion) return false
  const parsed = parseMcVersion(minecraftVersion)
  if (parsed.isSnapshot) {
    return (parsed.nums[1] ?? 0) >= 13
  }
  return (parsed.nums[0] ?? 0) > 1 || ((parsed.nums[0] ?? 0) === 1 && (parsed.nums[1] ?? 0) >= 13)
}

/**
 * Cek apakah sebuah versi konten cocok dengan versi Minecraft target,
 * termasuk penanganan kasus upload liar (author mencentang 'Select All' 900 versi).
 */
export function isVersionCompatibleWithMinecraft(
  gameVersions: string[],
  targetMinecraftVersion: string,
  versionNumber?: string,
  versionName?: string,
): boolean {
  if (!targetMinecraftVersion) return true
  if (gameVersions.length > 0 && !gameVersions.includes(targetMinecraftVersion)) {
    return false
  }

  // Heuristic for mass-tagged ("Select All") uploads that claim dozens of versions.
  if (
    gameVersions.length > 25 ||
    (gameVersions.length > 10 &&
      gameVersions.some((v) => v.startsWith('rd-') || v.startsWith('c0.')))
  ) {
    const textToScan = `${versionNumber ?? ''} ${versionName ?? ''}`
    const matches = textToScan.match(/\b(1\.\d+(?:\.\d+)?)\b/g)
    if (matches && matches.length > 0) {
      const targetMajorMinor = targetMinecraftVersion.split('.').slice(0, 2).join('.')
      const hasMatchingMc = matches.some((m) => {
        const mMajorMinor = m.split('.').slice(0, 2).join('.')
        return m === targetMinecraftVersion || mMajorMinor === targetMajorMinor
      })
      if (!hasMatchingMc) {
        return false
      }
    }
  }

  return true
}
