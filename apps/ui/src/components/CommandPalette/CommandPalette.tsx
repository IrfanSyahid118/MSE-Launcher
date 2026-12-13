import { useEffect, useMemo, useState } from 'react'
import type { ReactNode } from 'react'
import {
  Camera,
  Command,
  Compass,
  House,
  Library,
  Search,
  Server,
  Settings,
  Shirt,
  Terminal,
  UserRound,
} from 'lucide-react'
import { Dialog } from 'radix-ui'
import { AnimatePresence, motion, useReducedMotion } from 'motion/react'
import { useNavigate } from 'react-router'
import { useI18n } from '../../i18n'
import { useAppStore } from '../../stores/app-store'
import styles from './CommandPalette.module.css'

interface PaletteCommand {
  id: string
  label: string
  path?: string
  action?: () => void
  icon: typeof House
}

export function CommandPalette(): ReactNode {
  const { t } = useI18n()
  const navigate = useNavigate()
  const reducedMotion = useReducedMotion()
  const open = useAppStore((state) => state.commandPaletteOpen)
  const setOpen = useAppStore((state) => state.setCommandPaletteOpen)
  const openSettingsModal = useAppStore((state) => state.openSettingsModal)
  const [query, setQuery] = useState('')

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent): void => {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'k') {
        event.preventDefault()
        setOpen(!useAppStore.getState().commandPaletteOpen)
      } else if ((event.ctrlKey || event.metaKey) && event.key === ',') {
        event.preventDefault()
        setOpen(false)
        openSettingsModal('general')
      }
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [openSettingsModal, setOpen])

  const commands = useMemo<PaletteCommand[]>(
    () => [
      { id: 'home', label: t('nav.home'), path: '/', icon: House },
      { id: 'mods', label: t('nav.mods'), path: '/browse', icon: Compass },
      { id: 'servers', label: t('nav.servers'), path: '/servers', icon: Server },
      { id: 'wardrobe', label: t('nav.wardrobe'), path: '/skins', icon: Shirt },
      { id: 'instances', label: t('nav.instances'), path: '/instances', icon: Library },
      { id: 'screenshots', label: t('nav.screenshots'), path: '/screenshots', icon: Camera },
      { id: 'console', label: t('nav.console'), path: '/console', icon: Terminal },
      { id: 'accounts', label: t('nav.accounts'), path: '/accounts', icon: UserRound },
      {
        id: 'settings',
        label: t('nav.settings'),
        action: () => openSettingsModal('general'),
        icon: Settings,
      },
    ],
    [openSettingsModal, t],
  )
  const filtered = commands.filter((item) =>
    item.label.toLocaleLowerCase().includes(query.toLocaleLowerCase()),
  )

  const [activeIndex, setActiveIndex] = useState(0)

  useEffect(() => {
    if (!open) {
      setQuery('')
      setActiveIndex(0)
    }
  }, [open])

  const activeItem = filtered[activeIndex]
  const activeOptionId = activeItem ? `cmd-opt-${activeItem.id}` : undefined

  const handleOpenChange = (next: boolean): void => {
    setOpen(next)
  }

  const select = (item: PaletteCommand): void => {
    if (item.action) {
      item.action()
    } else if (item.path) {
      navigate(item.path)
    }
    handleOpenChange(false)
  }

  return (
    <Dialog.Root open={open} onOpenChange={handleOpenChange}>
      <AnimatePresence>
        {open ? (
          <Dialog.Portal forceMount>
            <Dialog.Overlay forceMount asChild>
              <motion.div
                className={styles.overlay}
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                exit={{ opacity: 0 }}
              />
            </Dialog.Overlay>
            <Dialog.Content forceMount asChild aria-describedby={undefined}>
              <motion.section
                className={styles.content}
                initial={reducedMotion ? { opacity: 0 } : { opacity: 0, y: -12, scale: 0.98 }}
                animate={{ opacity: 1, y: 0, scale: 1 }}
                exit={reducedMotion ? { opacity: 0 } : { opacity: 0, y: -8, scale: 0.98 }}
                transition={{ type: 'spring', stiffness: 500, damping: 36 }}
              >
                <Dialog.Title className={styles.title}>{t('command.title')}</Dialog.Title>
                <div className={styles.searchRow}>
                  <Search size={17} aria-hidden />
                  <input
                    autoFocus
                    value={query}
                    onChange={(event) => {
                      setQuery(event.target.value)
                      setActiveIndex(0)
                    }}
                    onKeyDown={(event) => {
                      if (filtered.length === 0) return
                      if (event.key === 'ArrowDown') {
                        event.preventDefault()
                        setActiveIndex((idx) => (idx + 1) % filtered.length)
                      } else if (event.key === 'ArrowUp') {
                        event.preventDefault()
                        setActiveIndex((idx) => (idx - 1 + filtered.length) % filtered.length)
                      } else if (event.key === 'Enter') {
                        const target = filtered[activeIndex] ?? filtered[0]
                        if (target) {
                          event.preventDefault()
                          select(target)
                        }
                      }
                    }}
                    placeholder={t('command.searchPlaceholder')}
                    aria-label={t('command.searchAria')}
                    aria-activedescendant={activeOptionId}
                  />
                  <kbd>Esc</kbd>
                </div>
                <div className={styles.list} role="listbox" aria-label={t('command.title')}>
                  {filtered.length ? (
                    filtered.map((item, idx) => {
                      const Icon = item.icon
                      const isSelected = idx === activeIndex
                      return (
                        <button
                          key={item.id}
                          id={`cmd-opt-${item.id}`}
                          type="button"
                          role="option"
                          aria-selected={isSelected}
                          className={styles.item}
                          onClick={() => select(item)}
                        >
                          <Icon size={17} aria-hidden />
                          <span>{item.label}</span>
                        </button>
                      )
                    })
                  ) : (
                    <p className={styles.empty}>{t('command.empty')}</p>
                  )}
                </div>
                <footer className={styles.footer}>
                  <Command size={13} aria-hidden /> <span>{t('command.shortcutHint')}</span>
                </footer>
              </motion.section>
            </Dialog.Content>
          </Dialog.Portal>
        ) : null}
      </AnimatePresence>
    </Dialog.Root>
  )
}
