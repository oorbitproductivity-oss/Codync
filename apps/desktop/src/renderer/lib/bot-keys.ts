/** The item `by` places from `current` in `list`, stopping at either end; the first (or last) one when none is current. */
export function stepped<T>(list: readonly T[], current: number, by: 1 | -1): T | undefined {
  if (!list.length) return undefined
  if (current < 0) return by > 0 ? list[0] : list[list.length - 1]
  return list[Math.min(Math.max(current + by, 0), list.length - 1)]
}

/** The `n`th item (1-based), browser-tab style: 9 is always the last one. */
export function nth<T>(list: readonly T[], n: number): T | undefined {
  if (!list.length || n < 1) return undefined
  return n >= 9 ? list[list.length - 1] : list[n - 1]
}
