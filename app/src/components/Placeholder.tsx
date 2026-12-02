import { Tag } from "antd";
import type { CSSProperties } from "react";
import { stagger } from "./PageShell";

/** 还没做的功能：说清楚会有什么，不放假数据充数。 */
export default function Placeholder({
  title, items, style,
}: {
  title: string;
  items: { t: string; d: string }[];
  style?: CSSProperties;
}) {
  return (
    <section className="card placeholder rise" style={style ?? stagger(1)}>
      <h3>{title}</h3>
      <ul>
        {items.map((x) => (
          <li key={x.t}>
            <b>{x.t}</b>
            <span>{x.d}</span>
            <Tag className="tag none">建设中</Tag>
          </li>
        ))}
      </ul>
    </section>
  );
}
