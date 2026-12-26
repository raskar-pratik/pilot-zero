interface PilotZeroMarkProps {
  size?: number;
  className?: string;
}

/** Compact inline Swiss industrial slashed-zero mark (#F4F4F0 / #FF4F00). */
export function PilotZeroMark({ size = 18, className }: PilotZeroMarkProps) {
  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      width={size}
      height={size}
      viewBox="0 0 64 64"
      className={className}
      aria-label="Pilot Zero"
      role="img"
    >
      <rect width="64" height="64" rx="10" fill="#111113" />
      <path
        fill="#F4F4F0"
        fillRule="evenodd"
        d="M32 10C43 10 50 17 50 28V36C50 47 43 54 32 54C21 54 14 47 14 36V28C14 17 21 10 32 10ZM32 20C26.5 20 23.5 23.5 23.5 29V35C23.5 40.5 26.5 44 32 44C37.5 44 40.5 40.5 40.5 35V29C40.5 23.5 37.5 20 32 20Z"
      />
      <line x1="9" y1="53" x2="53" y2="9" stroke="#111113" strokeWidth="5.5" />
      <rect x="33" y="20" width="8.5" height="8.5" fill="#FF4F00" />
    </svg>
  );
}
