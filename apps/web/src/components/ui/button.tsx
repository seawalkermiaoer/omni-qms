import * as React from 'react'
import { Slot } from '@radix-ui/react-slot'
import { cva, type VariantProps } from 'class-variance-authority'
import { cn } from '@/lib/utils'

const buttonVariants = cva(
  'ui-btn inline-flex items-center justify-center gap-1.5 whitespace-nowrap rounded-[6px] text-xs font-medium leading-none transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--signal-ring)] disabled:pointer-events-none disabled:opacity-50 [&_svg]:pointer-events-none [&_svg]:shrink-0 cursor-pointer',
  {
    variants: {
      variant: {
        default:
          'bg-[var(--signal)] text-[var(--signal-on)] border border-transparent shadow-[inset_0_1px_0_rgba(255,255,255,0.16),0_1px_2px_rgba(15,23,42,0.08)] hover:bg-[var(--signal-hover)]',
        secondary:
          'bg-[var(--surface-subtle)] text-[var(--ink)] border border-[var(--rule-strong)] shadow-[0_1px_2px_rgba(15,23,42,0.04)] hover:bg-[var(--hover)]',
        outline:
          'bg-[var(--surface)] text-[var(--ink)] border border-[var(--rule-strong)] shadow-[0_1px_2px_rgba(15,23,42,0.04)] hover:bg-[var(--hover)]',
        ghost:
          'bg-transparent text-[var(--muted)] border border-transparent hover:bg-[var(--hover)] hover:text-[var(--ink)]',
        destructive:
          'bg-[var(--danger-tint)] text-[var(--blocked)] border border-[var(--danger-border)] hover:bg-[var(--blocked)] hover:text-white',
      },
      size: {
        xs: 'h-7 px-2.5 text-[11px]',
        sm: 'h-8 px-3 text-xs',
        default: 'h-8 px-3.5 text-xs',
        icon: 'h-8 w-8 p-0',
      },
    },
    defaultVariants: {
      variant: 'default',
      size: 'sm',
    },
  },
)

export interface ButtonProps
  extends React.ButtonHTMLAttributes<HTMLButtonElement>,
    VariantProps<typeof buttonVariants> {
  asChild?: boolean
}

export const Button = React.forwardRef<HTMLButtonElement, ButtonProps>(
  ({ className, variant, size, asChild = false, ...props }, ref) => {
    const Comp = asChild ? Slot : 'button'
    return (
      <Comp
        ref={ref}
        className={cn(buttonVariants({ variant, size }), className)}
        {...props}
      />
    )
  },
)
Button.displayName = 'Button'
