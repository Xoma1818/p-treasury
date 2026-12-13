/** Иллюстрация не перекрывает управление и не участвует в расчёте. */
export function PulseBay() {
  return (
    <div className="pulse-bay" aria-hidden="true">
      <div className="sky" />
      <svg className="birds" viewBox="0 0 124 48" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round">
        <path d="M5 26q6 0 10 5 5-7 14-7M41 19q8-1 14 6 6-10 18-11M92 5q6-1 11 4Q109 2 116 3" />
      </svg>
      <div className="boat">
        <svg viewBox="0 0 72 110">
          <path d="M12 85 Q39 90 66 81 L56 91 Q36 95 18 93Z" fill="#132c3d" />
          <path d="M42 3 L41 83 L15 81 Q34 55 42 3Z" fill="#fffdf3" />
          <path d="M43 18 L46 82 L66 77 Z" fill="#fff0cb" />
          <path d="M44 21l2 60 8-2Z" fill="#edb278" />
          <path d="M42 45l-1 38-25-2Z" fill="#dcdfce" opacity=".8" />
          <path d="M42 2v88" stroke="#1c2f3c" />
          <path d="M42 3l-9 5 9 2Z" fill="#ff643c" />
          <path d="M7 95h61M17 98h41M29 102h21" stroke="#fcffea" opacity=".73" strokeWidth="1.7" />
        </svg>
      </div>
    </div>
  );
}
