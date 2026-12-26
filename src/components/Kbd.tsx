import type { ReactNode } from 'react';

interface KbdProps {
  children: ReactNode;
  variant?: 'dark' | 'light' | 'accent';
  className?: string;
}

/** Crisp physical keycap micro-UI primitive. */
export function Kbd({ children, variant = 'dark', className = '' }: KbdProps) {
  const styles =
    variant === 'light'
      ? 'border-[#DFDDD5] bg-[#F3F2EE] text-[#111113]'
      : variant === 'accent'
        ? 'border-[#111113]/25 bg-[#111113]/15 text-[#111113]'
        : 'border-[#2E2E32] bg-[#1C1C1F] text-[#F4F4F0]';

  return (
    <kbd
      className={`inline-flex items-center rounded-[4px] border px-[5px] py-[1px] font-mono text-[10px] font-medium leading-[1.35] tracking-tight ${styles} ${className}`}
    >
      {children}
    </kbd>
  );
}
