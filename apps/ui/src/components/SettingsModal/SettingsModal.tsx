import type { ReactNode } from 'react'
import { Dialog } from 'radix-ui'
import { useAppStore } from '../../stores/app-store'
import { useI18n } from '../../i18n'
import { SettingsPanel } from '../../screens/Settings'
import styles from './SettingsModal.module.css'

/** Modal overlay Pengaturan bergaya SaaS dashboard dengan kaca buram selektif. */
export function SettingsModal(): ReactNode {
  const { t } = useI18n()
  const settingsOpen = useAppStore((state) => state.settingsOpen)
  const settingsSection = useAppStore((state) => state.settingsSection)
  const closeSettingsModal = useAppStore((state) => state.closeSettingsModal)

  return (
    <Dialog.Root
      open={settingsOpen}
      onOpenChange={(open) => {
        if (!open) closeSettingsModal()
      }}
    >
      <Dialog.Portal>
        <Dialog.Overlay className={styles.overlay} />
        <Dialog.Content
          className={styles.content}
          aria-describedby={undefined}
          aria-label={t('settings.title')}
        >
          <Dialog.Title className={styles.srOnly}>{t('settings.title')}</Dialog.Title>
          <SettingsPanel onClose={closeSettingsModal} initialSection={settingsSection} />
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  )
}
