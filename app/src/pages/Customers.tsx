import { useEffect, useState } from "react";
import { Segmented } from "antd";
import PageShell from "../components/PageShell";
import type { Go, Route } from "../Shell";
import Library from "./customers/Library";
import WechatImport from "./customers/WechatImport";

type Tab = "import" | "library";

/** 浏览器里 `#demo/customers/library` 直接打开客户库，`#demo/customers/detail` 顺带打开一个人的详情 */
function initialTab(): Tab {
  const scenario = location.hash.split("/")[2] ?? "";
  return scenario === "library" || scenario === "detail" ? "library" : "import";
}

/** 客户页：左边从微信导入，右边看已经进库的客户 */
export default function Customers({ onGo, route }: { onGo: Go; route: Route }) {
  const [tab, setTab] = useState<Tab>(initialTab);
  // 匹配中心点了「去客户库」：切到客户库，打开那个人的详情
  const [focus, setFocus] = useState<{ id: number; n: number } | null>(null);
  useEffect(() => {
    if (route.page !== "customers" || !route.q.customer) return;
    setTab("library");
    setFocus((prev) => ({ id: Number(route.q.customer), n: (prev?.n ?? 0) + 1 }));
  }, [route.page, route.q.customer]);

  return (
    <PageShell
      title="客户"
      lede="先把微信里的客户导进来，再给进库的客户分析标签。"
      aside={
        <Segmented
          value={tab}
          onChange={(v) => setTab(v as Tab)}
          options={[
            { value: "import", label: "微信导入" },
            { value: "library", label: "客户库" },
          ]}
        />
      }
    >
      {/* 两块一直挂着，切走再切回来，扫出来的联系人和筛选条件都还在 */}
      <div hidden={tab !== "import"}>
        <WechatImport />
      </div>
      <div hidden={tab !== "library"}>
        <Library active={tab === "library"} onGo={onGo} focus={focus} />
      </div>
    </PageShell>
  );
}
