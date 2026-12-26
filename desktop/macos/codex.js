import { codexUsage } from '../../assets/src/ui/usage.js'

// Windows may show placeholders. On Mac, show only the quota windows
// supplied by this snapshot, independent of subscription name and order.
export function macCodexUsage(snapshot, now = Date.now()) {
  const row = codexUsage(snapshot, now)
  row.metrics = row.metrics.filter(([, value]) => value !== '—')
  return row
}

export function macActivity(snapshot) {
  if (!snapshot.running) return '待机'
  if (snapshot.phase === 'thinking') return '思考中'
  if (snapshot.phase === 'tool') return '调用工具'
  return '工作中'
}
