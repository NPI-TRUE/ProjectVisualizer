/** pviz logo: three connected boxes + wordmark in the hand-drawn font. */
export function Logo() {
  return (
    <div className="pviz-logo">
      <svg width="46" height="46" viewBox="0 0 46 46" fill="none" aria-hidden>
        <rect x="3" y="5" width="16" height="12" rx="3" fill="#a5d8ff" stroke="currentColor" strokeWidth="2" />
        <rect x="27" y="5" width="16" height="12" rx="3" fill="#ffec99" stroke="currentColor" strokeWidth="2" />
        <rect x="15" y="29" width="16" height="12" rx="3" fill="#b2f2bb" stroke="currentColor" strokeWidth="2" />
        <path d="M19 11h8M11 17l8 12M35 17l-8 12" stroke="currentColor" strokeWidth="2" strokeLinecap="round" />
      </svg>
      <span>pviz</span>
    </div>
  );
}
