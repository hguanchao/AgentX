export type ReduceMotionPreference = 'system' | 'on' | 'off'

/** Applies the user's motion preference to the document root. */
export function applyReduceMotion(preference: ReduceMotionPreference): void {
  if (typeof document === 'undefined') return
  if (preference === 'system') {
    delete document.documentElement.dataset.reduceMotion
  } else {
    document.documentElement.dataset.reduceMotion = preference
  }
}

/** Returns whether animations should be reduced for the current user/os preference. */
export function prefersReducedMotion(): boolean {
  if (typeof document !== 'undefined') {
    const preference = document.documentElement.dataset.reduceMotion
    if (preference === 'on') return true
    if (preference === 'off') return false
  }
  return (
    typeof window !== 'undefined' &&
    window.matchMedia('(prefers-reduced-motion: reduce)').matches
  )
}
