/** Joins truthy class names; keeps component call sites free of template-literal noise. */
export function cx(...parts: Array<string | false | null | undefined>): string {
  return parts.filter(Boolean).join(' ')
}
