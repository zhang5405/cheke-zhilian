import type { CSSProperties, ReactNode } from "react";

/** 进场动画按顺序错开：`--i` 是第几个 */
export const stagger = (i: number) => ({ "--i": i } as CSSProperties);

export default function PageShell({
  title, lede, aside, children,
}: {
  title: string;
  lede?: string;
  aside?: ReactNode;
  children: ReactNode;
}) {
  return (
    <div className="page">
      <header className="page-head rise" style={stagger(0)}>
        <div>
          <h2>{title}</h2>
          {lede && <p className="lede">{lede}</p>}
        </div>
        {aside && <div className="page-aside">{aside}</div>}
      </header>
      {children}
    </div>
  );
}
