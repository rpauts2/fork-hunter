import { useMemo, useState } from 'react'
import { motion } from 'framer-motion'
import { RefreshCw, GitBranch, Search, Clock3, AlertCircle } from 'lucide-react'
import type { CorridorOpportunity } from '../types'

interface CorridorsPageProps {
  corridors: CorridorOpportunity[]
  onRefresh: () => void
}

const container = { hidden: { opacity: 0 }, show: { opacity: 1, transition: { staggerChildren: 0.04 } } }
const item = { hidden: { opacity: 0, y: 12 }, show: { opacity: 1, y: 0, transition: { duration: 0.2 } } }

const formatDate = (value: string) => {
  const date = new Date(value)
  if (!Number.isFinite(date.getTime())) return 'Время неизвестно'
  return date.toLocaleString('ru-RU', {
    day: '2-digit',
    month: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
  })
}

const formatNumber = (value: number, digits = 2) =>
  new Intl.NumberFormat('ru-RU', { minimumFractionDigits: digits, maximumFractionDigits: digits }).format(value)

const hasEstimate = (value: number) => Number.isFinite(value) && value > 0

export function CorridorsPage({ corridors, onRefresh }: CorridorsPageProps) {
  const [search, setSearch] = useState('')
  const [selectedBookmaker, setSelectedBookmaker] = useState('Все БК')

  const bookmakers = useMemo(
    () => ['Все БК', ...new Set(corridors.flatMap(corridor => corridor.legs.map(leg => leg.bookmaker)))],
    [corridors],
  )

  const filtered = useMemo(() => corridors.filter(corridor => {
    const query = search.trim().toLowerCase()
    if (query && ![
      corridor.home_team,
      corridor.away_team,
      corridor.league,
      corridor.market,
    ].some(value => value.toLowerCase().includes(query))) return false

    if (selectedBookmaker !== 'Все БК'
      && !corridor.legs.some(leg => leg.bookmaker === selectedBookmaker)) return false

    return true
  }), [corridors, search, selectedBookmaker])

  const estimatedCount = filtered.filter(corridor => hasEstimate(corridor.expected_roi)).length
  const averageWidth = filtered.length
    ? filtered.reduce((sum, corridor) => sum + Math.abs(corridor.line_high - corridor.line_low), 0) / filtered.length
    : 0

  return (
    <motion.div variants={container} initial="hidden" animate="show" className="space-y-6">
      <motion.div variants={item} className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-2xl font-bold text-text-primary">Коридоры</h1>
          <p className="text-sm text-text-secondary mt-1">
            {filtered.length} реальных сигналов • {estimatedCount} с рассчитанной оценкой • Средний разрыв: {formatNumber(averageWidth)}
          </p>
        </div>
        <button onClick={onRefresh} className="btn btn-secondary text-sm flex items-center gap-2">
          <RefreshCw size={15} /> Обновить
        </button>
      </motion.div>

      <div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
        <motion.div variants={item} className="rounded-card border border-border bg-surface p-4">
          <div className="text-xs text-text-secondary">Найдено коридоров</div>
          <div className="text-2xl font-bold text-text-primary mt-1">{filtered.length}</div>
        </motion.div>
        <motion.div variants={item} className="rounded-card border border-border bg-surface p-4">
          <div className="text-xs text-text-secondary">Есть оценка ROI</div>
          <div className="text-2xl font-bold text-text-primary mt-1">{estimatedCount}</div>
        </motion.div>
        <motion.div variants={item} className="rounded-card border border-border bg-surface p-4">
          <div className="text-xs text-text-secondary">Средний разрыв линий</div>
          <div className="text-2xl font-bold text-text-primary mt-1">{formatNumber(averageWidth)}</div>
        </motion.div>
      </div>

      <motion.div variants={item} className="flex flex-wrap items-center gap-3">
        <div className="relative">
          <Search size={16} className="absolute left-3 top-1/2 -translate-y-1/2 text-text-muted" />
          <input
            type="text"
            placeholder="Поиск матча или рынка..."
            value={search}
            onChange={event => setSearch(event.target.value)}
            className="input pl-9 w-64"
          />
        </div>
        <select value={selectedBookmaker} onChange={event => setSelectedBookmaker(event.target.value)} className="input w-40">
          {bookmakers.map(bookmaker => <option key={bookmaker}>{bookmaker}</option>)}
        </select>
      </motion.div>

      <motion.div variants={item} className="grid grid-cols-1 lg:grid-cols-2 gap-4">
        {filtered.map(corridor => (
          <motion.div
            key={corridor.id}
            className="rounded-card border border-border bg-surface p-5 hover:border-accent/30 transition-all"
            whileHover={{ y: -2 }}
          >
            <div className="flex items-start justify-between gap-3 mb-4">
              <div className="min-w-0">
                <h3 className="font-semibold text-text-primary">
                  {corridor.home_team} — {corridor.away_team}
                </h3>
                <div className="text-xs text-text-secondary mt-1">
                  {corridor.league || corridor.sport} • {corridor.market}
                </div>
              </div>
              <div className="shrink-0 rounded-lg bg-background border border-border px-2 py-1 text-xs font-semibold text-text-primary">
                Разрыв {formatNumber(Math.abs(corridor.line_high - corridor.line_low))}
              </div>
            </div>

            <div className="grid grid-cols-2 gap-3 mb-4">
              {corridor.legs.map((leg, index) => (
                <div key={corridor.id + '-' + index} className="rounded-lg bg-background border border-border p-3 min-w-0">
                  <div className="text-xs text-text-muted mb-1">{leg.bookmaker}</div>
                  <div className="text-sm font-medium text-text-primary break-words">{leg.selection}</div>
                  <div className="text-sm text-accent mt-1">@{formatNumber(leg.odds)}</div>
                  <div className="text-xs text-text-muted mt-1">Линия {formatNumber(leg.line)}</div>
                </div>
              ))}
            </div>

            <div className="grid grid-cols-3 gap-3 text-center">
              <div className="rounded bg-background p-2">
                <div className="text-sm font-medium text-text-primary">
                  {formatNumber(corridor.line_low)}–{formatNumber(corridor.line_high)}
                </div>
                <div className="text-[10px] text-text-muted">Диапазон</div>
              </div>
              <div className="rounded bg-background p-2">
                <div className="text-sm font-medium text-text-primary">
                  {hasEstimate(corridor.double_win_probability) ? formatNumber(corridor.double_win_probability, 1) + '%' : 'Не оценена'}
                </div>
                <div className="text-[10px] text-text-muted">Вероятность</div>
              </div>
              <div className="rounded bg-background p-2">
                <div className="text-sm font-medium text-text-primary">
                  {hasEstimate(corridor.expected_roi) ? formatNumber(corridor.expected_roi, 1) + '%' : 'Не рассчитан'}
                </div>
                <div className="text-[10px] text-text-muted">Ожидаемый ROI</div>
              </div>
            </div>

            <div className="flex items-center justify-between mt-4 pt-3 border-t border-border text-xs text-text-muted">
              <span className="flex items-center gap-1"><Clock3 size={12} /> {formatDate(corridor.detected_at)}</span>
              <span>{corridor.sport}</span>
            </div>
          </motion.div>
        ))}
      </motion.div>

      {filtered.length === 0 && (
        <motion.div variants={item} className="rounded-card border border-border bg-surface text-center py-16">
          {corridors.length === 0
            ? <AlertCircle size={42} className="mx-auto text-text-muted opacity-30 mb-4" />
            : <GitBranch size={42} className="mx-auto text-text-muted opacity-30 mb-4" />}
          <p className="text-text-secondary">
            {corridors.length === 0 ? 'Backend пока не обнаружил коридоров' : 'По заданным фильтрам коридоров нет'}
          </p>
          <p className="text-sm text-text-muted mt-1">Демонстрационные записи не используются</p>
        </motion.div>
      )}
    </motion.div>
  )
}
