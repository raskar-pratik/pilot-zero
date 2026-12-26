interface SwitchProps {
  checked: boolean;
  onChange: (checked: boolean) => void;
  ariaLabel: string;
  accent?: 'dark' | 'orange';
}

/** Flat mechanical rectangular toggle switch (4px radius). */
export function Switch({ checked, onChange, ariaLabel, accent = 'dark' }: SwitchProps) {
  const activeBg = accent === 'orange' ? 'bg-[#FF4F00] border-[#FF4F00]' : 'bg-[#111113] border-[#111113]';
  const inactiveBg = 'bg-[#E9E7E0] border-[#CFCBC0]';

  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={ariaLabel}
      onClick={() => onChange(!checked)}
      className={`pz-btn relative inline-flex h-[20px] w-[36px] shrink-0 cursor-pointer items-center rounded-[4px] border p-[2px] ${
        checked ? activeBg : inactiveBg
      }`}
    >
      <span
        className={`h-[14px] w-[14px] rounded-[2px] transition-transform duration-150 ${
          checked ? 'translate-x-[16px] bg-[#FFFFFF]' : 'translate-x-0 bg-[#FFFFFF] border border-[#CFCBC0]'
        }`}
      />
    </button>
  );
}
