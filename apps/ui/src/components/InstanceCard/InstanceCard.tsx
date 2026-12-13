import type { ReactNode } from 'react'
import { Play, Settings2 } from 'lucide-react'
import { useNavigate } from 'react-router'
import type { Instance } from '@mc/shared'
import { useI18n } from '../../i18n'
import { InstanceIcon } from '../InstanceIcon/InstanceIcon'
import { Spinner } from '../Spinner/Spinner'
import { formatLoaderBadge } from '../../utils/launcher-helpers'
import styles from './InstanceCard.module.css'

export interface InstanceCardProps {
  instance: Instance
  onLaunch(instance: Instance): void
  isLaunching?: boolean
  isRunning?: boolean
  disablePlay?: boolean
}

/**
 * Kartu instance. Menampilkan icon modpack creator jika instance merupakan modpack,
 * atau icon default grass block untuk instance standar/vanilla.
 */
export function InstanceCard({
  instance,
  onLaunch,
  isLaunching,
  isRunning,
  disablePlay = false,
}: InstanceCardProps): ReactNode {
  const { t } = useI18n()
  const navigate = useNavigate()
  const isBusy = Boolean(isLaunching || isRunning)
  const playDisabled = isBusy || disablePlay || !instance.minecraftVersion
  const playLabel = isRunning
    ? t('home.running')
    : isLaunching
      ? t('home.launching')
      : t('instances.play')

  return (
    <article className={styles.card} data-testid={`instance-card-${instance.id}`}>
      <a
        href={`#/instances/${instance.id}`}
        className={styles.cardLink}
        aria-label={`${instance.name}, ${t('instances.detail')}`}
        onClick={(event) => {
          event.preventDefault()
          navigate(`/instances/${instance.id}`)
        }}
      />

      <InstanceIcon instance={instance} size={36} className={styles.icon} />

      <div className={styles.body}>
        <h3 className={styles.name} title={instance.name}>
          {instance.name}
        </h3>
        <p className={styles.subtitle}>
          {formatLoaderBadge(instance)} {instance.minecraftVersion}
        </p>
      </div>

      <div className={styles.actions}>
        {/* Tombol pertama membuka detail, supaya alurnya sama untuk pengguna keyboard. */}
        <button
          type="button"
          className={styles.iconButton}
          onClick={() => navigate(`/instances/${instance.id}`)}
          title={t('instances.detail')}
          aria-label={t('instances.detail')}
        >
          <Settings2 size={15} aria-hidden />
        </button>
        <button
          type="button"
          className={`${styles.actionButton} ${isRunning ? styles.runningButton : ''}`}
          onClick={() => onLaunch(instance)}
          disabled={playDisabled}
          aria-label={playLabel}
          title={playLabel}
        >
          {isLaunching && !isRunning ? (
            <Spinner size={14} />
          ) : (
            <Play size={14} fill="currentColor" aria-hidden />
          )}
          <span>{playLabel}</span>
        </button>
      </div>
    </article>
  )
}
