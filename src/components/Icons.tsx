interface IconProps {
  size?: number;
  className?: string;
}

const baseProps = (size: number, className?: string) => ({
  xmlns: 'http://www.w3.org/2000/svg',
  width: size,
  height: size,
  viewBox: '0 0 24 24',
  fill: 'none',
  stroke: 'currentColor',
  strokeWidth: 1.75,
  strokeLinecap: 'square' as const,
  strokeLinejoin: 'miter' as const,
  className,
  'aria-hidden': true as const,
});

export function IconMic({ size = 16, className }: IconProps) {
  return (
    <svg {...baseProps(size, className)}>
      <rect x="9" y="3" width="6" height="10" rx="1" />
      <path d="M5 10v2a7 7 0 0 0 14 0v-2" />
      <line x1="12" y1="19" x2="12" y2="21" />
      <line x1="9" y1="21" x2="15" y2="21" />
    </svg>
  );
}

export function IconMicOff({ size = 16, className }: IconProps) {
  return (
    <svg {...baseProps(size, className)}>
      <rect x="9" y="3" width="6" height="10" rx="1" />
      <path d="M5 10v2a7 7 0 0 0 14 0v-2" />
      <line x1="12" y1="19" x2="12" y2="21" />
      <line x1="3" y1="21" x2="21" y2="3" />
    </svg>
  );
}

export function IconPlayPreview({ size = 16, className }: IconProps) {
  return (
    <svg {...baseProps(size, className)}>
      <rect x="3" y="4" width="18" height="16" rx="1" />
      <polygon points="10,8.5 16,12 10,15.5" fill="currentColor" stroke="none" />
    </svg>
  );
}

export function IconSettings({ size = 16, className }: IconProps) {
  return (
    <svg {...baseProps(size, className)}>
      <line x1="4" y1="7" x2="20" y2="7" />
      <rect x="7" y="4.5" width="4" height="5" fill="currentColor" stroke="none" />
      <line x1="4" y1="17" x2="20" y2="17" />
      <rect x="13" y="14.5" width="4" height="5" fill="currentColor" stroke="none" />
    </svg>
  );
}

export function IconStop({ size = 16, className }: IconProps) {
  return (
    <svg {...baseProps(size, className)}>
      <rect x="6" y="6" width="12" height="12" fill="currentColor" stroke="none" />
    </svg>
  );
}

export function IconSend({ size = 16, className }: IconProps) {
  return (
    <svg {...baseProps(size, className)}>
      <line x1="5" y1="12" x2="19" y2="12" />
      <polyline points="13,6 19,12 13,18" />
    </svg>
  );
}

export function IconCheck({ size = 16, className }: IconProps) {
  return (
    <svg {...baseProps(size, className)}>
      <polyline points="4,12.5 9.5,18 20,6.5" />
    </svg>
  );
}

export function IconClose({ size = 16, className }: IconProps) {
  return (
    <svg {...baseProps(size, className)}>
      <line x1="6" y1="6" x2="18" y2="18" />
      <line x1="18" y1="6" x2="6" y2="18" />
    </svg>
  );
}

export function IconChevron({
  size = 16,
  open = false,
  className,
}: IconProps & { open?: boolean }) {
  return (
    <svg
      {...baseProps(size, className)}
      style={{
        transform: open ? 'rotate(90deg)' : 'rotate(0deg)',
        transition: 'transform 150ms cubic-bezier(0.16, 1, 0.3, 1)',
      }}
    >
      <polyline points="9,6 15,12 9,18" />
    </svg>
  );
}

export function IconRefresh({ size = 16, className }: IconProps) {
  return (
    <svg {...baseProps(size, className)}>
      <path d="M20 12a8 8 0 1 1-2.34-5.66" />
      <polyline points="20,4 20,9 15,9" />
    </svg>
  );
}

export function IconShield({ size = 16, className }: IconProps) {
  return (
    <svg {...baseProps(size, className)}>
      <path d="M12 3l8 3.2v5.6c0 4.6-3.2 8.2-8 9.2-4.8-1-8-4.6-8-9.2V6.2L12 3z" />
      <line x1="12" y1="8.5" x2="12" y2="13" />
      <rect x="11.1" y="15.2" width="1.8" height="1.8" fill="currentColor" stroke="none" />
    </svg>
  );
}

export function IconDownload({ size = 16, className }: IconProps) {
  return (
    <svg {...baseProps(size, className)}>
      <line x1="12" y1="4" x2="12" y2="15" />
      <polyline points="7,10.5 12,15.5 17,10.5" />
      <line x1="5" y1="20" x2="19" y2="20" />
    </svg>
  );
}

export function IconTrash({ size = 16, className }: IconProps) {
  return (
    <svg {...baseProps(size, className)}>
      <line x1="4" y1="7" x2="20" y2="7" />
      <path d="M9 7V4h6v3" />
      <path d="M6 7l1 13h10l1-13" />
    </svg>
  );
}

export function IconExternal({ size = 14, className }: IconProps) {
  return (
    <svg {...baseProps(size, className)}>
      <path d="M14 5h5v5" />
      <line x1="10" y1="14" x2="19" y2="5" />
      <path d="M19 14v5H5V5h5" />
    </svg>
  );
}
