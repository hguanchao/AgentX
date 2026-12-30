/** Formats a bind host and port into a URL authority, bracketing IPv6 literals. */
export function formatHostPort(bind: string, port: number): string {
  const host = bind.trim()
  const bracketed = host.includes(':') && !host.startsWith('[') ? `[${host}]` : host
  return `${bracketed}:${port}`
}

/** Builds the gateway origin without a trailing slash. */
export function gatewayRootUrl(bind: string, port: number): string {
  return `http://${formatHostPort(bind, port)}`
}
