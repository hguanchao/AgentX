import { forwardRef, type HTMLAttributes } from 'react'
import { cx } from './cx'
import styles from './Popover.module.css'

/** Shared floating panel chrome for popovers / pickers (overlay color, radius, shadow, motion). */
export const PopoverPanel = forwardRef<HTMLDivElement, HTMLAttributes<HTMLDivElement>>(
  function PopoverPanel({ className, children, ...rest }, ref) {
    return (
      <div ref={ref} {...rest} className={cx(styles.panel, className)}>
        {children}
      </div>
    )
  },
)
