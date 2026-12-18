/** pviz logo: three pastel architecture nodes linked by a clean orthogonal DAG,
 *  framed by dashed group-frame corners and a live pulse dot. */
export function Logo() {
  return (
    <div className="pviz-logo">
      <svg width="56" height="56" viewBox="0 0 100 100" fill="none" aria-hidden>
        {/* Dashed architectural group frame corners */}
        <g
          className="pviz-logo-brackets"
          strokeWidth="2.2"
          strokeLinecap="round"
          strokeLinejoin="round"
        >
          <path d="M 7 15 V 10 Q 7 7 10 7 H 15" />
          <path d="M 7 20.5 V 25" />
          <path d="M 20.5 7 H 25" />
          <path d="M 85 7 H 90 Q 93 7 93 10 V 15" />
          <path d="M 75 7 H 79.5" />
          <path d="M 93 20.5 V 25" />
          <path d="M 7 85 V 90 Q 7 93 10 93 H 15" />
          <path d="M 7 75 V 79.5" />
          <path d="M 20.5 93 H 25" />
          <path d="M 85 93 H 90 Q 93 93 93 90 V 85" />
          <path d="M 75 93 H 79.5" />
          <path d="M 93 75 V 79.5" />
        </g>

        {/* Orthogonal DAG arrows: blue -> green, blue -> yellow, green -> yellow */}
        <g stroke="currentColor" strokeWidth="2.6" strokeLinecap="round" strokeLinejoin="round">
          <path d="M 49 25.5 H 63.5 Q 68.5 25.5 68.5 30.5 V 37.4" />
          <path d="M 64.8 33.9 L 68.5 37.9 L 72.2 33.9" />
          <path d="M 28 36 V 59.4" />
          <path d="M 24.3 55.9 L 28 59.9 L 31.7 55.9" />
          <path d="M 68.5 60 V 68.5 Q 68.5 73.5 63.5 73.5 H 43.6" />
          <path d="M 47.1 69.8 L 43.1 73.5 L 47.1 77.2" />
        </g>

        {/* Architecture nodes + live pulse dot */}
        <rect x="15" y="15" width="34" height="21" rx="5" fill="#a5d8ff" stroke="currentColor" strokeWidth="2.6" strokeLinejoin="round" />
        <rect x="51" y="40" width="35" height="20" rx="10" fill="#b2f2bb" stroke="currentColor" strokeWidth="2.6" strokeLinejoin="round" />
        <rect x="15" y="62" width="26" height="23" rx="5" fill="#ffec99" stroke="currentColor" strokeWidth="2.6" strokeLinejoin="round" />
        <circle className="pviz-logo-dot" cx="80" cy="21" r="4.4" />
      </svg>
      <span>pviz</span>
    </div>
  );
}
