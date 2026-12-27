/** What a student has open. Drawn, not captured: there are no real screens here. */
export type Work = "essay" | "web" | "sheet" | "code" | "drawing" | "graph";

const lines = (widths: number[], left: number, top: number, gap: number) =>
  widths.map((width, index) => (
    <rect key={index} x={left} y={top + index * gap} width={width} height="4" rx="1" />
  ));

const pictures: Record<Work, React.ReactNode> = {
  essay: (
    <>
      <rect className="paper" x="34" y="14" width="92" height="86" />
      <rect className="strong" x="44" y="22" width="46" height="6" rx="1" />
      <g className="faint">{lines([72, 68, 72, 50], 44, 36, 9)}</g>
      <rect className="faint typing" x="44" y="72" width="60" height="4" rx="1" />
    </>
  ),
  web: (
    <>
      <rect className="faint" x="8" y="14" width="144" height="7" rx="3" />
      <rect className="picture" x="8" y="27" width="66" height="44" />
      <path className="hill" d="M8 71 26 48l14 14 12-10 22 19z" />
      <g className="faint">{lines([66, 58, 66, 40], 84, 29, 9)}</g>
      <g className="faint">{lines([144, 120], 8, 80, 8)}</g>
    </>
  ),
  sheet: (
    <>
      <g className="grid-lines">
        {[0, 1, 2, 3, 4, 5, 6].map((row) => (
          <path key={row} d={`M6 ${18 + row * 12}h86`} />
        ))}
        {[0, 1, 2, 3].map((column) => (
          <path key={column} d={`M${6 + column * 28.6} 18v72`} />
        ))}
      </g>
      <g className="bars">
        {[38, 56, 24, 66, 46].map((height, index) => (
          <rect
            key={index}
            x={100 + index * 11}
            y={90 - height}
            width="8"
            height={height}
            style={{ animationDelay: `${index * -0.9}s` }}
          />
        ))}
      </g>
    </>
  ),
  code: (
    <>
      <rect className="dark" x="0" y="10" width="160" height="90" />
      <g className="code-a">{lines([34, 22], 10, 20, 32)}</g>
      <g className="code-b">
        <rect x="20" y="28" width="58" height="4" rx="1" />
        <rect x="20" y="36" width="44" height="4" rx="1" />
        <rect x="20" y="60" width="70" height="4" rx="1" />
        <rect className="typing" x="30" y="68" width="52" height="4" rx="1" />
      </g>
      <g className="code-c">{lines([28], 82, 28, 8)}</g>
    </>
  ),
  drawing: (
    <>
      <rect className="paper" x="22" y="16" width="130" height="78" />
      <circle className="sunny" cx="120" cy="36" r="10" />
      <path className="hill" d="M22 94V74l34-26 28 22 20-14 48 30v8z" />
      <path className="stroke drawing" d="M34 84c20-14 38 8 58-4s30-4 48 0" />
      <g className="faint">{lines([8, 8, 8, 8], 6, 20, 12)}</g>
    </>
  ),
  graph: (
    <>
      <path className="axis" d="M20 18v68h126" />
      <path className="stroke drawing" d="M20 76c22 0 26-46 48-46s24 34 44 34 18-30 34-34" />
      <g className="faint">{lines([30], 104, 20, 8)}</g>
    </>
  ),
};

export function Screen({ work }: { work: Work }) {
  return (
    <svg className={`screen screen-${work}`} viewBox="0 0 160 100" aria-hidden="true">
      <rect className="desktop" width="160" height="100" />
      {pictures[work]}
      <rect className="bar" width="160" height="10" />
      <circle className="dot" cx="7" cy="5" r="1.8" />
      <circle className="dot" cx="14" cy="5" r="1.8" />
    </svg>
  );
}
