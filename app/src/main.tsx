import React from "react";
import ReactDOM from "react-dom/client";
import { ConfigProvider } from "antd";
import zhCN from "antd/locale/zh_CN";
import dayjs from "dayjs";
import "dayjs/locale/zh-cn";
import "@fontsource/ibm-plex-sans/latin-400.css";
import "@fontsource/ibm-plex-sans/latin-500.css";
import "@fontsource/ibm-plex-sans/latin-600.css";
import "@fontsource/ibm-plex-mono/latin-400.css";
import "@fontsource/ibm-plex-mono/latin-500.css";
import "lxgw-wenkai-screen-webfont/lxgwwenkaiscreen.css";
import "./styles.css";
import Shell from "./Shell";

dayjs.locale("zh-cn");

/** 和 styles.css 里的变量是同一套颜色，改一处要改两处 */
const theme = {
  colorPrimary: "#1f6b52",
  colorInfo: "#1f6b52",
  colorLink: "#1f6b52",
  colorBgLayout: "#f3efe6",
  colorBgContainer: "#fbfaf6",
  colorBgElevated: "#fffefb",
  colorText: "#1e1d19",
  colorTextSecondary: "#4a473f",
  colorTextTertiary: "#8a8477",
  colorBorder: "#d5cfc0",
  colorBorderSecondary: "#e3ded2",
  borderRadius: 6,
  fontSize: 14,
  fontFamily: '"IBM Plex Sans", "Microsoft YaHei UI", "Microsoft YaHei", "PingFang SC", sans-serif',
};

/**
 * 无头浏览器截图时动画停在第一帧，弹窗是看不见的。
 * 开发服务器里网址加上 `?still` 就关掉动画，截到的是最终的样子。
 */
const STILL = import.meta.env.DEV && new URLSearchParams(location.search).has("still");

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <ConfigProvider locale={zhCN} theme={{ token: { ...theme, motion: !STILL } }}>
      <Shell />
    </ConfigProvider>
  </React.StrictMode>,
);
