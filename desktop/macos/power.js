// Keep active tool feedback prompt; back off only when no source is busy.
export function pollDelay(pair, lowPower) {
  if (pair.some(s => s?.running)) return 1000
  if (pair.some(Boolean)) return lowPower ? 2500 : 1500
  return lowPower ? 4000 : 2500
}
