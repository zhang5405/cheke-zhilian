import { useState, type ReactNode } from "react";
import Workbench from "./pages/Workbench";
import Customers from "./pages/Customers";
import Vehicles from "./pages/Vehicles";
import Match from "./pages/Match";
import Scripts from "./pages/Scripts";
import Settings from "./pages/Settings";

export type PageKey = "workbench" | "customers" | "vehicles" | "match" | "scripts" | "settings";

/** 现在停在哪一页，带着什么。`q` 是页面之间递的东西，比如从车源页带着一台车去匹配中心 */
export interface Route {
  page: PageKey;
  q: Record<string, string>;
}

/** `go("match", { vehicle: "12" })`：去匹配中心，直接给这台车找人 */
export type Go = (page: PageKey, q?: Record<string, string>) => void;

/** 六页，顺序和规划第九部分一致 */
const NAV: { key: PageKey; label: string; render: (go: Go, route: Route) => ReactNode }[] = [
  { key: "workbench", label: "工作台", render: (go, route) => <Workbench route={route} go={go} /> },
  { key: "customers", label: "客户", render: (go, route) => <Customers onGo={go} route={route} /> },
  { key: "vehicles", label: "车源", render: (go, route) => <Vehicles active={route.page === "vehicles"} onGo={go} /> },
  { key: "match", label: "匹配中心", render: (go, route) => <Match route={route} go={go} /> },
  { key: "scripts", label: "话术", render: (go, route) => <Scripts route={route} go={go} /> },
  { key: "settings", label: "设置", render: () => <Settings /> },
];

/**
 * 在浏览器里用 `#demo/页名` 可以直接打开某一页看效果（配虚构数据）。
 * 页名后面还可以跟几对「名字/值」，比如 `#demo/match/vehicle/2`，由那一页自己解释。
 */
function initialRoute(): Route {
  const [name, ...rest] = location.hash.replace(/^#demo\/?/, "").split("/");
  const page = NAV.find((n) => n.key === name)?.key ?? "workbench";
  const q: Record<string, string> = {};
  rest.forEach((part, i) => {
    if (i % 2 === 0) q[part] = rest[i + 1] ?? "";
  });
  return { page, q };
}

export default function Shell() {
  const [route, setRoute] = useState<Route>(initialRoute);
  const go: Go = (page, q) => setRoute({ page, q: q ?? {} });

  return (
    <div className="shell">
      <aside className="side">
        <div className="brand">
          <h1>车客智联</h1>
          <p>WeChat to Customers</p>
        </div>
        <nav className="nav" aria-label="主导航">
          {NAV.map((n, i) => (
            <button
              key={n.key}
              type="button"
              aria-current={route.page === n.key ? "page" : undefined}
              onClick={() => go(n.key)}
            >
              <span className="idx" aria-hidden>
                {String(i + 1).padStart(2, "0")}
              </span>
              {n.label}
            </button>
          ))}
        </nav>
        <div className="side-foot">
          数据存在本机 · 模型自己配
          <br />
          v0.1 开发中
        </div>
      </aside>
      <main className="main">
        {/* 六页一直挂着，切走再切回来，扫出来的联系人还在 */}
        {NAV.map((n) => (
          <div key={n.key} className="page-slot" hidden={route.page !== n.key}>
            {n.render(go, route)}
          </div>
        ))}
      </main>
    </div>
  );
}
