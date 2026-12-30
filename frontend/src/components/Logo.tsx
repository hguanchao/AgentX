interface LogoProps {
  className?: string
}

// AntX mark: four gateway lines converge on a central node, with the negative
// space hinting at the letter X.
export function Logo({ className }: LogoProps) {
  return (
    <svg className={className} viewBox="0 0 32 32" fill="none" aria-hidden="true">
      <path d="M6 7.5C11.5 9.5 14 12.5 16 16" stroke="#6E73F7" strokeWidth="2" strokeLinecap="round" />
      <path d="M26 7.5C20.5 9.5 18 12.5 16 16" stroke="#6E73F7" strokeWidth="2" strokeLinecap="round" />
      <path d="M6 24.5C11.5 22.5 14 19.5 16 16" stroke="#5F6775" strokeWidth="2" strokeLinecap="round" />
      <path d="M26 24.5C20.5 22.5 18 19.5 16 16" stroke="#5F6775" strokeWidth="2" strokeLinecap="round" />
      <circle cx="16" cy="16" r="3.2" fill="#6E73F7" />
    </svg>
  )
}