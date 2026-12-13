/** Ringkasan hasil pembersihan data unduhan bersama setelah instance dihapus. */
export interface CleanupSummary {
  removedFiles: number
  freedBytes: number
  /** Files queued for removal on the next launcher start (e.g. locked WebView2 cache). */
  scheduledFiles?: number | undefined
  scheduledBytes?: number | undefined
  warnings: string[]
}
