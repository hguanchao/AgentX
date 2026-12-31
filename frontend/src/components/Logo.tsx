import logoUrl from '@/assets/agentx-logo.png'

interface LogoProps {
  className?: string
}

export function Logo({ className }: LogoProps) {
  return <img className={className} src={logoUrl} alt="" aria-hidden="true" />
}
