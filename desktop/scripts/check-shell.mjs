import assert from "node:assert/strict";
import { chromium } from "playwright";
import { preview } from "vite";
import { tmpdir } from "node:os";
import path from "node:path";

// 浏览器只模拟 IPC 边界，真实系统偏好、桌面和更新服务均不会被修改。
const server = await preview({ preview: { host: "127.0.0.1", port: 0 } });
let browser;
try {
  browser = await chromium.launch({ ...(process.platform === "win32" ? { channel: "msedge" } : {}) });
  const page = await browser.newPage({ viewport: { width: 1000, height: 740 } });
  page.setDefaultTimeout(5000);
  const errors = [];
  page.on("pageerror", e => errors.push(e.message));
  const mockDesktop = () => {
    const mac = globalThis.navigator.userAgent.includes("Macintosh");
    const callbacks = new Map();
    const events = new Map();
    let config = { releaseWebviewOnClose: false, autostartEnabled: true };
    let id = 0;
    globalThis.__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: "main" }, currentWebview: { label: "main" } },
      transformCallback(fn) { callbacks.set(++id, fn); return id; },
      unregisterCallback(key) { callbacks.delete(key); },
      async invoke(cmd, args) {
        switch (cmd) {
          case "plugin:event|listen": events.set(args.event, args.handler); return args.handler;
          case "get_app_info": return { version: "0.1.1", platform: mac ? "macos" : "windows" };
          case "mac_main_window_mode": return "windowed";
          case "mac_center_traffic_lights": globalThis.titlebarHeight = args.height; break;
          case "get_config": return { ...config };
          case "get_autostart": return config.autostartEnabled;
          case "set_autostart": return args.enabled;
          case "save_config": config = args.config; break;
          case "install_dir": return "C:/Program Files/Example";
          case "check_update": callbacks.get(events.get("update:uptodate"))?.({}); break;
          case "report_ui_error": throw Error(args.message);
          default: return false;
        }
      },
    };
    globalThis.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener() {} };
  };
  await page.addInitScript(mockDesktop);
  await page.goto(server.resolvedUrls.local[0]);
  const capture = name => page.screenshot({ path: path.join(tmpdir(), "shell-" + name + ".png") });
  await page.getByText("当前版本").waitFor();
  await page.waitForTimeout(300);
  await capture("home");
  const search = page.getByRole("button", { name: "搜索页面与设置" });
  await search.click();
  const input = page.getByRole("combobox");
  await input.waitFor();
  for (const key of ["Tab", "Shift+Tab"]) {
    await input.press(key);
    assert.ok(await input.evaluate(el => el === el.ownerDocument.activeElement), key + " 应留在搜索框");
  }
  await input.fill("kjzq");
  await page.getByRole("option", { name: /开机自启/ }).waitFor();
  await page.waitForTimeout(240);
  await capture("search");
  await input.press("Escape");
  await page.waitForFunction(() => globalThis.document.activeElement?.getAttribute("aria-label") === "搜索页面与设置");
  await page.keyboard.press("Control+k");
  await input.fill("外观");
  await input.press("ArrowDown");
  await input.press("ArrowUp");
  await input.press("Enter");
  await page.getByText("界面风格", { exact: true }).waitFor();
  await page.getByRole("dialog").waitFor({ state: "hidden" });
  assert.equal(await page.evaluate(() => globalThis.document.activeElement.id), "style");
  const boot = page.getByRole("switch", { name: "开机自启" });
  await page.waitForFunction(() => globalThis.document.querySelector('[role="switch"]')?.getAttribute("aria-checked") === "true");
  await page.getByRole("switch", { name: "关窗时释放界面内存" }).click();
  await page.waitForFunction(() => globalThis.document.getElementById("release").querySelector('[role="switch"]').getAttribute("aria-checked") === "true");
  assert.equal(await boot.getAttribute("aria-checked"), "true");
  for (const width of [1000, 560]) {
    await page.setViewportSize({ width, height: width === 560 ? 600 : 740 });
    await page.emulateMedia({ reducedMotion: width === 560 ? "reduce" : "no-preference" });
    for (const [style, name] of [["glass", "柔光玻璃"], ["classic", "经典"]]) {
      await page.getByRole("radio", { name }).click();
      for (const dark of [false, true]) {
        await page.waitForTimeout(260);
        const state = await page.evaluate(() => {
          const root = globalThis.document.documentElement;
          const main = globalThis.document.querySelector("main");
          return [root.dataset.uiStyle, root.classList.contains("dark"), main.scrollWidth - main.clientWidth];
        });
        assert.deepEqual(state, [style, dark, 0]);
        await capture([width, style, dark].join("-"));
        await page.getByRole("button", { name: "切换明暗" }).click();
      }
    }
  }
  await page.getByText("查看更新历史").click();
  await page.getByRole("dialog", { name: "更新历史" }).waitFor();
  await page.keyboard.press("Escape");
  await page.getByRole("dialog").waitFor({ state: "hidden" });
  const mac = await browser.newPage({ userAgent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)",
    viewport: { width: 1000, height: 740 } });
  mac.setDefaultTimeout(5000);
  mac.on("pageerror", e => errors.push(e.message));
  await mac.addInitScript(mockDesktop);
  await mac.goto(server.resolvedUrls.local[0]);
  await mac.waitForFunction(() => globalThis.titlebarHeight === 52 &&
    globalThis.document.documentElement.dataset.macWindowMode === "windowed");
  assert.equal(await mac.getByRole("button", { name: "关闭窗口" }).count(), 0);
  assert.ok((await mac.locator(".app-side-logo").boundingBox()).x >= 80);
  await mac.getByRole("button", { name: "收起工作区导航" }).click();
  await mac.locator(".app-side-logo").waitFor({ state: "hidden" });
  await mac.waitForFunction(() => globalThis.document.querySelector(".app-side").offsetWidth === 56);
  assert.ok((await mac.getByRole("button", { name: "展开工作区导航" }).boundingBox()).x >= 80);
  await mac.keyboard.press("Meta+k");
  await mac.getByRole("combobox").fill("桌面快捷方式");
  await mac.getByText("没有匹配的页面或设置").waitFor();
  assert.deepEqual(errors, []);
  console.log("首页、拼音、快捷键、焦点归还、设置、四种外观、窄屏、更新历史与模拟 macOS 标题栏通过");
} finally {
  await browser?.close();
  server.httpServer.close();
}
