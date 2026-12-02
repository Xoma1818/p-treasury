/** Границы поверх дуг: сквозь них по-прежнему можно нажать на сектор. */
export function RingDividers({ amounts, total, center, inner, outer, startAngle }: {
  amounts: number[]; total: number; center: number; inner: number; outer: number; startAngle: number;
}) {
  const positive = amounts.filter(amount => amount > 0);
  if (positive.length < 2 || total <= 0) return null;
  const circumference = 2 * Math.PI * inner;
  let before = 0;
  return (
    <g className="ring-dividers" stroke="var(--card)" pointerEvents="none" aria-hidden="true">
      {positive.map((amount, i) => {
        const previous = positive[i === 0 ? positive.length - 1 : i - 1];
        // Даже у самой маленькой доли остаётся цвет между двумя границами.
        const width = Math.min(1.75, circumference * (Math.min(previous, amount) / total) / 2);
        const angle = startAngle + 360 * (before / total);
        before += amount;
        return <line key={i} x1={center + inner} x2={center + outer} y1={center} y2={center}
          strokeWidth={width} transform={`rotate(${angle} ${center} ${center})`} />;
      })}
    </g>
  );
}
