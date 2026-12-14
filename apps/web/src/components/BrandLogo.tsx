interface BrandLogoProps {
  className?: string
  size?: number
}

/**
 * OMNI-QMS Brand Mark — Proposal 02 (SM3 Chain-Link Q).
 * Interlocking arcs represent Source System Facts + QMS Quality Decisions,
 * anchored by the diagonal SM3 hash-chain tail node.
 */
export function BrandLogo({ className, size = 34 }: BrandLogoProps) {
  return (
    <svg
      className={className}
      width={size}
      height={size}
      viewBox="0 0 96 96"
      fill="none"
      aria-hidden="true"
    >
      <rect x="3" y="3" width="90" height="90" rx="22" fill="#0f2538" stroke="#14b8a6" strokeWidth="2.5" />
      <path
        d="M26 48C26 35.85 35.85 26 48 26C56.5 26 63.8 30.8 67.5 37.8"
        stroke="#FFFFFF"
        strokeWidth="9.5"
        strokeLinecap="round"
      />
      <path
        d="M70 48C70 60.15 60.15 70 48 70C39.5 70 32.2 65.2 28.5 58.2"
        stroke="#2dd4bf"
        strokeWidth="9.5"
        strokeLinecap="round"
      />
      <path d="M55 55L74 74" stroke="#FFFFFF" strokeWidth="9.5" strokeLinecap="round" />
      <circle cx="74" cy="74" r="5" fill="#2dd4bf" />
    </svg>
  )
}
