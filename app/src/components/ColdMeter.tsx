import { COLD_LABELS, coldLevel, fmtInt } from "../lib/format";

/**
 * 断联温度条：越久没聊，点亮的小条越多、颜色越冷。
 * 一眼扫过去就知道哪些人快凉了。
 */
export default function ColdMeter({ days }: { days: number | null }) {
  const level = coldLevel(days);
  return (
    <span
      className="cold"
      data-level={level ?? 5}
      title={level === null ? "" : `断联${COLD_LABELS[level]}`}
    >
      <span className="bars" aria-hidden>
        {[0, 1, 2, 3, 4].map((i) => (
          <i key={i} />
        ))}
      </span>
      <span className="mono cold-days">
        {days === null ? "—" : <>{fmtInt(days)}<small> 天</small></>}
      </span>
    </span>
  );
}
