import type { ReactNode } from 'react'
import { Link, NavLink } from 'react-router'
import { ChevronDown, PanelLeft, Search } from 'lucide-react'
import type { Account } from '@mc/shared'
import { useI18n } from '../../i18n'
import { useInstances } from '../../api/queries'
import { useAppStore } from '../../stores/app-store'
import type { BreadcrumbSegment } from '../../stores/app-store'
import { formatLoaderBadge, resolveActiveInstance } from '../../utils/launcher-helpers'
import mseLogo from '../../assets/mse-logo.png'
import { AccountMenu } from '../AccountMenu/AccountMenu'
import { PlayerHeadAvatar } from '../MinecraftSkin/PlayerHeadAvatar'
import styles from './TitleBar.module.css'

export interface TitleBarProps {
  trail: BreadcrumbSegment[]
  account: Account | null
  loading: boolean
}

/** Bilah navigasi atas bergaya dashboard modern: toggle rail, tab navigasi, pencarian Ctrl+K, akun, dan logo MSE di kanan atas. */
export function TitleBar({ trail: _trail, account, loading }: TitleBarProps): ReactNode {
  const { t } = useI18n()
  const isGameRunning = useAppStore((state) => state.isGameRunning)
  const launchTaskId = useAppStore((state) => state.launchTaskId)
  const launchProgress = useAppStore((state) => state.launchProgress)
  const launchInstanceId = useAppStore((state) => state.launchInstanceId)
  const selectedInstanceId = useAppStore((state) => state.selectedInstanceId)
  const sidebarExpanded = useAppStore((state) => state.sidebarExpanded)
  const setSidebarExpanded = useAppStore((state) => state.setSidebarExpanded)
  const setCommandPaletteOpen = useAppStore((state) => state.setCommandPaletteOpen)
  const instancesQuery = useInstances()

  const instances = instancesQuery.data ?? []
  const activeInstance = resolveActiveInstance(instances, launchInstanceId ?? selectedInstanceId)
  const activeLabel = activeInstance
    ? `${formatLoaderBadge(activeInstance)} ${activeInstance.minecraftVersion}`
    : null
  const percent =
    launchProgress?.total && launchProgress.total > 0
      ? Math.max(0, Math.min(100, Math.round((launchProgress.completed / launchProgress.total) * 100)))
      : null

  const navTabs = [
    { to: '/', label: t('nav.home'), end: true, testId: 'nav-home' },
    { to: '/browse', label: t('nav.mods'), end: false, testId: 'nav-browse' },
    { to: '/servers', label: t('nav.servers'), end: false, testId: 'nav-servers' },
    { to: '/skins', label: t('nav.wardrobe'), end: false, testId: 'nav-skins' },
    { to: '/instances', label: t('nav.instances'), end: false, testId: 'nav-instances' },
  ]

  return (
    <header className={styles.titlebar}>
      <div className={styles.left}>
        <Link
          to="/"
          className={styles.mseLogo}
          aria-label={t('app.name')}
          title={t('app.name')}
          data-testid="topbar-mse-logo"
        >
          <img src={mseLogo} alt={t('app.name')} width={26} height={26} />
        </Link>

        <button
          type="button"
          className={`${styles.railToggle} ${sidebarExpanded ? styles.railToggleActive : ''}`}
          onClick={() => setSidebarExpanded(!sidebarExpanded)}
          aria-expanded={sidebarExpanded}
          aria-label={t('nav.toggleSidebar')}
          title={t('nav.toggleSidebar')}
          data-testid="sidebar-toggle"
        >
          <PanelLeft size={16} aria-hidden />
        </button>

        <nav className={styles.navPill} aria-label={t('app.name')}>
          {navTabs.map((tab) => (
            <NavLink
              key={tab.to}
              to={tab.to}
              end={tab.end}
              data-testid={tab.testId}
              className={({ isActive }) =>
                `${styles.navTab} ${isActive ? styles.navTabActive : ''}`
              }
            >
              <span>{tab.label}</span>
            </NavLink>
          ))}
        </nav>
      </div>

      <div className={styles.right}>
        {launchTaskId || isGameRunning ? (
          <div
            className={styles.statusPill}
            role="status"
            aria-live="polite"
            title={
              launchTaskId
                ? launchProgress?.stage ?? activeLabel ?? undefined
                : activeInstance?.name
            }
          >
            <span className={styles.statusDot} aria-hidden />
            <span className={styles.statusText}>
              {isGameRunning
                ? activeInstance?.name ?? t('titlebar.instanceRunning')
                : `${percent ?? 0}%`}
            </span>
          </div>
        ) : null}

        <button
          type="button"
          className={styles.searchTrigger}
          onClick={() => setCommandPaletteOpen(true)}
          aria-label={t('command.searchAria')}
          data-testid="topbar-search"
        >
          <Search size={14} className={styles.searchIcon} aria-hidden />
          <span className={styles.searchPlaceholder}>{t('common.searchShort')}</span>
          <kbd className={styles.searchKbd}>Ctrl K</kbd>
        </button>

        {loading ? (
          <span className={styles.loading}>{t('common.loading')}</span>
        ) : account ? (
          <AccountMenu
            trigger={
              <button type="button" className={styles.account} aria-label={t('titlebar.account')}>
                <PlayerHeadAvatar
                  account={account}
                  isActiveAccount
                  size={24}
                  className={styles.avatar}
                />
                <span className={styles.accountText}>
                  <span className={styles.username}>{account.username}</span>
                  <span className={styles.accountType}>
                    {account.type === 'offline'
                      ? t('account.type.offline')
                      : t('account.type.microsoft')}
                  </span>
                </span>
                <ChevronDown size={13} className={styles.chevron} aria-hidden />
              </button>
            }
          />
        ) : (
          <AccountMenu
            trigger={
              <button type="button" className={styles.account} aria-label={t('account.create')}>
                <span className={`${styles.avatar} ${styles.avatarEmpty}`} aria-hidden>
                  +
                </span>
                <span className={styles.accountText}>
                  <span className={styles.username}>{t('account.none')}</span>
                  <span className={styles.accountType}>{t('account.create')}</span>
                </span>
                <ChevronDown size={13} className={styles.chevron} aria-hidden />
              </button>
            }
          />
        )}
      </div>
    </header>
  )
}
