import * as React from 'react'
import { cva, type VariantProps } from 'class-variance-authority'
import { cn } from '@/lib/utils'

const badgeVariants = cva(
  'inline-flex items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-[11px] font-semibold leading-4 whitespace-nowrap transition-colors',
  {
    variants: {
      variant: {
        default: 'border-[var(--rule)] bg-[var(--surface-subtle)] text-[var(--slate)]',
        accent: 'border-[var(--signal-border)] bg-[var(--tint)] text-[var(--signal-text)]',
        success: 'border-[var(--verified-border)] bg-[var(--verified-tint)] text-[var(--verified)]',
        warning: 'border-[var(--warning-border)] bg-[var(--warning-tint)] text-[var(--warning)]',
        destructive: 'border-[var(--danger-border)] bg-[var(--danger-tint)] text-[var(--blocked)]',
        info: 'border-[var(--info-border)] bg-[var(--info-tint)] text-[var(--info)]',
        outline: 'border-[var(--rule-strong)] bg-transparent text-[var(--slate)]',
      },
    },
    defaultVariants: {
      variant: 'default',
    },
  },
)

export interface BadgeProps
  extends React.HTMLAttributes<HTMLSpanElement>,
    VariantProps<typeof badgeVariants> {}

export function Badge({ className, variant, ...props }: BadgeProps) {
  return <span className={cn(badgeVariants({ variant }), className)} {...props} />
}
