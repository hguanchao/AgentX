/** Normalizes an unknown thrown value into the message shown in toasts and inline errors. */
export function errorText(err: unknown): string {
  return err instanceof Error ? err.message : String(err)
}
