import { expect, open, test } from "nsh/test";

const action = "id:console-empty-guidance >> role:button[导入节点…]";

test("首个节点：键盘打开导入，取消后可从原入口重新打开", async () => {
  const app = await open("./TestApp.tsx", {
    platform: "linux",
    width: 560,
    height: 720,
  });
  await app.waitFor("id:console-stage");
  await app.waitFor("id:console-import-first");
  expect(app.windowIds()).toEqual(["main"]);
  expect(app.count(action)).toBe(1);
  expect(app.texts("id:console-empty-line")).toContain("添加第一个节点");
  expect(app.layout(action)?.clipped).toBe(false);
  const background = () => app.viewStyle(action)?.backgroundColor;
  const resting = background();
  expect(resting).toBeTruthy();
  for (let i = 0; i < 32 && background() === resting; i++) {
    await app.keyboard.press("tab");
  }
  expect(background()).not.toBe(resting);
  await app.keyboard.press("enter");
  await app.waitFor("id:paste-input");
  expect(app.count("id:import-links")).toBe(1);
  expect(app.count("id:import-qr")).toBe(1);
  await app.type("id:paste-input", "示例草稿");
  await app.press("text:取消");
  await app.waitFor("id:paste-input", { state: "gone" });
  await app.press(action);
  await app.waitFor("id:paste-input");
  expect(app.value("id:paste-input")).toBe("示例草稿");
  let prompt = "";
  app.onDialog(dialog => {
    prompt = dialog.title ?? "";
    return "返回编辑";
  });
  await app.quitRequest();
  await app.waitUntil(() => prompt === "放弃未保存的更改并退出？");
  expect(app.quit()).toBe(false);
  expect(app.value("id:paste-input")).toBe("示例草稿");
});

test("空挂载目录不采用外部内核，缺内核引导直达维护页", async () => {
  const app = await open("./TestApp.tsx", { platform: "linux", width: 560, height: 720 });
  const install = "id:console-kernel-missing >> role:button[前往安装…]";
  await app.waitFor(install);
  expect(app.count(install)).toBe(1);
  await app.press(install);
  await app.waitFor("id:settings-kernel-version");
  expect(app.windowIds()).toEqual(["main", "settings"]);
  expect(app.texts("id:settings-page-title")).toContain("内核");
  await closeSettings(app);
  expect(app.enabled(install)).toBe(true);
});

test("隐私显示移除工作台内容，退出后可编辑手动表单", async () => {
  const app = await open("./TestApp.tsx", { platform: "linux", width: 560, height: 720 });
  await app.waitFor("id:console-menu");
  await app.press("id:console-menu");
  await app.press("id:share-view");
  await app.waitFor("id:leave-share-view");
  expect(app.count("id:console-root")).toBe(0);
  expect(app.count("id:console-menu")).toBe(0);
  await app.press("id:leave-share-view");
  await app.waitFor(action);
  await app.press(action);
  await app.waitFor("text:手动填写");
  await app.press("text:手动填写");
  await app.waitFor("id:m-address");
  await app.type("id:m-address", "demo.example.test");
  await app.press("id:m-network");
  await app.press("role:option[WS]");
  await app.waitFor("id:m-path");
  await app.type("id:m-path", "/sample");
  await app.press("id:m-network");
  await app.press("role:option[TCP]");
  await app.waitFor("id:m-path", { state: "gone" });
  await app.press("id:m-network");
  await app.press("role:option[WS]");
  await app.waitFor("id:m-path");
  expect(app.value("id:m-path")).toBe("/sample");
  await app.press("id:m-security");
  await app.press("role:option[REALITY]");
  await app.waitFor("id:m-pbk");
  await app.press("role:button[导入]");
  await app.waitFor("text:UUID 不能为空");
  await app.waitFor("text:端口需为 1–65535 的数字");
  expect(app.value("id:m-address")).toBe("demo.example.test");
  await app.press("text:取消");
  await app.waitFor("id:node-import-card", { state: "gone" });
});

test("设置六个分区独立挂载，端口草稿跨分区及关窗保留", async () => {
  const app = await open("./TestApp.tsx", { platform: "linux", width: 560, height: 720 });
  const settings = async () => {
    await app.waitFor("id:console-menu");
    await app.press("id:console-menu");
    await app.waitFor("role:menuitem[设置…]");
    await app.press("role:menuitem[设置…]");
    await app.waitFor("id:settings-nav-item-general");
    expect(app.count("id:settings-rail")).toBe(1);
    expect(app.windowIds()).toEqual(["main", "settings"]);
  };
  await settings();
  await app.press("id:settings-nav-item-network");
  await app.waitFor("id:http-port");
  await app.clear("id:http-port");
  await app.type("id:http-port", "99999");
  for (const [section, marker] of [
    ["kernel", "id:settings-kernel-version"],
    ["routing", "text:从预设添加"],
    ["diagnostics", "id:diagnostic-probe"],
    ["about", "id:about-app-version"],
    ["general", "text:启动与窗口"],
  ]) {
    await app.press(`id:settings-nav-item-${section}`);
    await app.waitFor(marker);
    expect(app.count("id:http-port")).toBe(0);
    if (section === "routing") {
      await app.press("role:button[添加规则]");
      await app.waitFor("id:rule-pattern");
      await app.type("id:rule-pattern", "example.test");
      await app.press("role:button[取消]");
      await app.waitFor("id:rule-pattern", { state: "gone" });
      await app.press("label:分流分区：分流试算");
      await app.waitFor("id:explain-target");
      await app.type("id:explain-target", "demo.example.test:443");
      await app.press("label:分流分区：解析测试");
      await app.waitFor("id:dns-diag-target");
      await app.type("id:dns-diag-target", "example.test");
      await app.press("label:分流分区：DNS");
      await app.waitFor("id:dns-diag-target", { state: "gone" });
      await app.waitFor("id:settings-dns");
      await app.press("role:button[添加服务器]");
      await app.waitFor("id:dns-address");
      await app.type("id:dns-address", "https://dns.example.test/dns-query");
      await app.press("role:button[加入草稿]");
      await app.waitFor("text:https://dns.example.test/dns-query");
      await app.press("id:dns-advanced");
      await app.waitFor("id:dns-draft-fact");
      expect(app.count("id:dns-diag-evidence")).toBe(0);
      await app.press("label:分流分区：解析测试");
      await app.waitFor("id:dns-diag-target");
      expect(app.value("id:dns-diag-target")).toBe("example.test");
      expect(app.count("id:dns-diag-evidence")).toBe(0);
      await app.press("label:分流分区：分流试算");
      await app.waitFor("id:explain-target");
      expect(app.value("id:explain-target")).toBe("demo.example.test:443");
      await app.press("label:分流分区：DNS");
      await app.waitFor("text:https://dns.example.test/dns-query");
      await app.press("role:button[放弃更改]");
      await app.waitFor("text:使用系统解析");
    }
    if (section === "diagnostics") {
      await app.waitFor("text:已保存配置");
      await app.press("label:诊断视图：偏好");
      await app.waitFor("text:探测档位");
      await app.press("label:诊断视图：概览");
      await app.waitFor("id:diagnostic-probe");
      await app.press("role:button[预览报告…]");
      await app.waitFor("id:diagnostic-preview");
      await app.press("label:报告格式：JSON");
      await app.waitUntil(() => app.texts("id:diagnostic-preview").join("").includes("schema_version"));
      const report = JSON.parse(app.texts("id:diagnostic-preview").join(""));
      expect(report.privacy).toBe("allowlist_only");
      await app.press("role:button[取消]");
      await app.waitFor("id:diagnostic-preview", { state: "gone" });
      await app.press("label:诊断视图：日志");
      const toolbar = "id:diagnostics-log-toolbar";
      await app.waitFor(toolbar);
      expect(app.count(toolbar + " >> id:log-search")).toBe(1);
      expect(app.count(toolbar + " >> label:日志操作")).toBe(1);
      await app.type("id:log-search", "socks-in");
      await app.press("label:诊断视图：事件");
      await app.waitFor("label:事件筛选：仅异常");
      expect(app.count(toolbar)).toBe(0);
      await app.press("label:诊断视图：日志");
      await app.waitFor(toolbar);
      expect(app.value(toolbar + " >> id:log-search")).toBe("socks-in");
      expect(app.count(toolbar + " >> label:日志操作")).toBe(1);
    }
  }
  await app.window("settings").pressClose();
  await app.waitUntil(() => app.windowIds().length === 1);
  await settings();
  await app.press("id:settings-nav-item-network");
  await app.waitFor("id:http-port");
  expect(app.value("id:http-port")).toBe("99999");
  await app.press("text:放弃更改");
  await app.waitUntil(() => app.value("id:http-port") !== "99999");
});

test("高级视图导入后可筛选节点、打开并关闭快速切换", async () => {
  const app = await open("./TestApp.tsx", { platform: "linux", width: 560, height: 720 });
  await app.waitFor("id:console-menu");
  await app.press("id:console-menu");
  await app.press("role:menuitemradio[高级视图]");
  await app.waitFor("id:console-panel-import");
  expect(app.count("id:node-panel-header")).toBe(1);
  await app.press("id:console-panel-import >> role:button[导入节点…]");
  await app.waitFor("id:paste-input");
  await app.type("id:paste-input", node("示例节点"));
  await app.waitFor("text:示例节点");
  await app.press("role:button[导入]");
  await app.waitFor("id:node-import-card", { state: "gone", timeout: 15000 });
  await app.waitFor("text:节点 · 1");
  await app.waitFor("id:console-section-stats-head");
  const collapsed = "role:button[本地端口分区，当前收起]";
  const expanded = "role:button[本地端口分区，当前展开]";
  const before = app.count(collapsed) ? collapsed : expanded;
  await app.press("id:console-section-stats-head");
  await app.waitFor(before === collapsed ? expanded : collapsed);
  await app.press("id:console-section-stats-head");
  await app.waitFor(before);
  await app.press("id:toggle-search");
  await app.waitFor("id:search");
  await app.press("id:batch-mode");
  await app.waitFor("id:batch-select-all");
  expect(app.enabled("id:batch-delete")).toBe(false);
  await app.press("id:batch-select-all");
  await app.waitFor("text:已选 1 个");
  await app.type("id:search", "不存在");
  await app.waitFor("text:节点 · 0/1");
  expect(app.enabled("id:batch-select-all")).toBe(false);
  expect(app.enabled("id:batch-export")).toBe(true);
  await app.clear("id:search");
  await app.press("id:batch-mode");
  await app.waitFor("id:console-panel >> text:示例节点");
  for (const reveal of [true, false]) {
    await app.press("label:示例节点 的更多操作");
    await app.waitFor("id:row-menu-qr");
    await app.press("id:row-menu-qr");
    await app.waitFor("id:qr-hidden");
    expect(app.count("id:qr-warning")).toBe(1);
    expect(app.count("id:qr-image")).toBe(0);
    expect(app.count("id:qr-copy")).toBe(0);
    expect(app.count("id:qr-save")).toBe(0);
    if (reveal) {
      await app.press("id:qr-reveal");
      await app.waitFor("id:qr-image");
      expect(app.enabled("id:qr-copy")).toBe(true);
      expect(app.enabled("id:qr-save")).toBe(true);
      expect(app.layout("id:qr-image")?.clipped).toBe(false);
    }
    await app.press("id:qr-share-card >> role:button[关闭]");
    await app.waitFor("id:qr-share-card", { state: "gone" });
  }
  await app.keyboard.press("mod+k");
  await app.waitFor("id:quick-switch");
  await app.waitFor("id:switch-shortcuts");
  await app.waitFor("label:Enter 切换");
  await app.keyboard.press("escape");
  await app.waitFor("id:quick-switch", { state: "gone" });
  await app.type("id:search", "示例");
  await app.press("id:console-menu");
  await app.press("id:share-view");
  await app.waitFor("id:private-node-label");
  for (const selector of ["text:/示例节点/", "label:/示例节点/", "text:/fresh.example.test/",
    "id:search", "id:console-profile", "id:console-panel", "id:console-choices"]) {
    expect(app.count(selector)).toBe(0);
  }
  await app.keyboard.press("mod+k");
  await app.keyboard.press("mod+,");
  expect(app.count("id:quick-switch")).toBe(0);
  expect(app.windowIds()).toEqual(["main"]);
  await app.press("id:leave-share-view");
  await app.waitFor("id:search");
  expect(app.value("id:search")).toBe("示例");
  expect(app.count("id:console-profile")).toBe(1);
  expect(app.count("id:console-choices")).toBe(1);
});

test("切换视图时只有一个导入入口，返回后仍然可用", async () => {
  const app = await open("./TestApp.tsx", {
    platform: "linux",
    width: 560,
    height: 720,
    colorScheme: "dark",
    fontScale: 1.25,
    reducedMotion: true,
  });
  await app.waitFor("id:console-import-first");
  const main = app.window("main");
  const menuTop = () => app.layout("id:console-menu-row")!.y;
  const regularTop = menuTop();
  await app.setViewport(560, 600);
  expect(main.state()?.contentBounds.size.height).toBe(600);
  expect(regularTop - menuTop()).toBe(8);
  expect(app.layout(action)?.clipped).toBe(false);
  for (const [label, width, entry] of [
    ["高级视图", 960, "id:console-panel-import"],
    ["默认视图", 560, "id:console-import-first"],
  ] as const) {
    await app.press("id:console-menu");
    const item = `role:menuitemradio[${label}]`;
    await app.waitFor(item);
    await app.press(item);
    await app.waitFor(item, { state: "gone" });
    await app.waitFor(entry);
    await app.waitUntil(() => main.state()?.contentBounds.size.width === width
      && app.layout("id:console-menu-row")?.width === width
      && (app.layout("id:console-menu")?.x ?? 0) > width - 100);
    expect(app.count("role:button[导入节点…]")).toBe(1);
    expect(app.layout("role:button[导入节点…]")?.clipped).toBe(false);
    if (width === 960) {
      await app.setViewport(780, 600);
      await app.waitFor("role:button[管理节点]");
      expect(app.count("id:console-panel")).toBe(0);
      expect(app.count(action)).toBe(1);
      await app.press("role:button[管理节点]");
      await app.waitFor("id:console-panel-import");
      expect(app.count("id:console-stage")).toBe(0);
      await app.press("role:button[返回控制台]");
      await app.waitFor(action);
      await app.setViewport(960, 720);
      await app.waitFor("id:console-panel-import");
    }
  }
  await app.press(action);
  await app.waitFor("id:paste-input");
});

test("规则导入导出和 Hosts 编辑共用分流草稿，取消后不写入", async () => {
  const app = await open("./TestApp.tsx", { platform: "linux", width: 560, height: 720 });
  await openSettings(app, "routing", "text:从预设添加");
  await app.press("text:更多");
  await app.press("text:导入规则…");
  await app.waitFor("id:rule-import-input");
  await app.type("id:rule-import-input", JSON.stringify({
    format: "xun-routing-rules", version: 1,
    rules: [{ kind: "domain", pattern: "draft.example.test", action: "block", enabled: true }],
  }));
  await app.waitFor("id:rule-import-preview");
  await app.press("role:button[应用到草稿]");
  await app.waitFor("id:rule-import-input", { state: "gone" });
  await app.press("text:更多");
  await app.press("text:导出规则…");
  await app.waitFor("id:rule-export-json");
  expect(app.texts("id:rule-export-json").join("")).toContain("draft.example.test");
  await app.press("id:settings-form-actions >> role:button[取消]");
  await app.waitFor("id:rule-export-json", { state: "gone" });
  await app.press("label:分流分区：DNS");
  await app.waitFor("text:添加映射");
  await app.press("text:添加映射");
  await app.waitFor("id:dns-host-domain");
  await app.type("id:dns-host-domain", "domain:host.example.test");
  await app.press("id:settings-form-actions >> role:button[取消]");
  await app.waitFor("id:dns-host-domain", { state: "gone" });
  expect(app.count("text:/host.example.test/")).toBe(0);
  await app.press("id:settings-save-reset >> role:button[放弃更改]");
  await app.waitFor("text:设置未保存", { state: "gone" });
  await app.press("label:分流分区：规则");
  await app.waitFor("text:从预设添加");
  expect(app.count("text:/draft.example.test/")).toBe(0);
});

test("关窗收起规则导入和导出，仅在继续编辑后恢复未应用的 JSON", async () => {
  const app = await open("./TestApp.tsx", { platform: "linux", width: 560, height: 720 });
  await openSettings(app, "routing", "text:从预设添加");
  await app.press("text:更多");
  await app.press("text:导入规则…");
  await app.waitFor("id:rule-import-input");
  const raw = JSON.stringify([{ kind: "domain", pattern: "pending.example.test", action: "block" }]);
  await app.type("id:rule-import-input", raw);
  await app.waitFor("id:rule-import-preview");
  await closeSettings(app);
  await openSettings(app, "routing", "id:routing-pending-form");
  expect(app.count("id:settings-form-card")).toBe(0);
  expect(app.count("id:settings-save-reset")).toBe(0);
  await app.press("role:button[继续编辑]");
  await app.waitFor("id:rule-import-preview");
  expect(app.value("id:rule-import-input")).toBe(raw);
  await app.press("role:button[应用到草稿]");
  await app.waitFor("text:设置未保存");
  await app.press("text:更多");
  await app.press("text:导出规则…");
  await app.waitFor("id:rule-export-json");
  expect(app.texts("id:rule-export-json").join("")).toContain("pending.example.test");
  await closeSettings(app);
  await openSettings(app, "routing", "text:设置未保存");
  expect(app.count("id:settings-form-card")).toBe(0);
  expect(app.count("id:routing-pending-form")).toBe(0);
  await app.press("text:更多");
  await app.press("text:导入规则…");
  await app.waitFor("id:rule-import-input");
  expect(app.value("id:rule-import-input")).toBe("");
  expect(app.count("id:settings-form-card")).toBe(1);
});

const node = (name: string, port = 443) => `vless://b831381d-6324-4d53-ad4f-8cda48b30811@fresh.example.test:${port}`
  + "?type=tcp&security=reality&pbk=ADGUQsFFkQEMLnEeykWWFJ_Iwyk4zb3LSwCVrBIt1Hg"
  + `&sid=6ba85179&sni=www.example.test&fp=chrome#${name}`;
const openMenu = async (app: Awaited<ReturnType<typeof open>>) => {
  await app.waitFor("id:console-menu");
  await app.press("id:console-menu");
  await app.waitFor("role:menuitem[设置…]");
};
const openSettings = async (app: Awaited<ReturnType<typeof open>>, section: string, marker: string) => {
  await openMenu(app);
  await app.press("role:menuitem[设置…]");
  await app.waitFor(`id:settings-nav-item-${section}`);
  if (section !== "general") {
    await app.press(`id:settings-nav-item-${section}`);
  }
  await app.waitFor(marker);
};
const closeSettings = async (app: Awaited<ReturnType<typeof open>>) => {
  await app.window("settings").pressClose();
  await app.waitFor("id:settings-nav-item-general", { state: "gone" });
  expect(app.windowIds()).toEqual(["main"]);
};

test("批量删除可取消并保留选择，确认后移除节点", async () => {
  const app = await open("./TestApp.tsx", { platform: "linux", width: 560, height: 720 });
  await openMenu(app);
  await app.press("role:menuitemradio[高级视图]");
  await app.waitFor("id:console-panel-import");
  await app.press("id:console-panel-import >> role:button[导入节点…]");
  await app.waitFor("id:paste-input");
  await app.type("id:paste-input", `${node("待删节点")}\n${node("另一个节点", 8443)}`);
  await app.waitFor("text:待删节点");
  await app.waitFor("text:另一个节点");
  await app.press("role:button[导入 2 个节点]");
  await app.waitFor("id:node-import-card", { state: "gone", timeout: 15000 });
  await app.waitFor("text:节点 · 2");
  await app.press("id:toggle-search");
  await app.waitFor("id:search");
  await app.press("id:batch-mode");
  await app.waitFor("id:batch-select-all");
  await app.press("id:batch-select-all");
  await app.waitFor("text:已选 2 个");
  await app.type("id:search", "待删节点");
  await app.waitFor("text:节点 · 1/2");
  const panel = "id:batch-delete-card";
  await app.press("id:batch-delete");
  await app.waitFor(panel);
  expect(app.count(panel + " >> id:batch-delete-summary")).toBe(1);
  expect(app.texts(panel).join("")).toContain("已选 2 个（筛选外 1 个） · 将删除 2 个 · 保留 0 个");
  expect(app.texts(panel).join("")).toContain("待删节点 · fresh.example.test:443");
  expect(app.texts(panel).join("")).toContain("另一个节点 · fresh.example.test:8443");
  expect(app.texts(panel).join("")).toContain("将删除 · 筛选外");
  expect(app.enabled(panel + " >> role:button[删除 2 个节点]")).toBe(true);
  await app.press(panel + " >> role:button[取消]");
  await app.waitFor(panel, { state: "gone" });
  await app.waitFor("text:已选 2 个");
  expect(app.value("id:search")).toBe("待删节点");
  await app.press("id:batch-delete");
  await app.waitFor(panel);
  await app.press(panel + " >> role:button[删除 2 个节点]");
  await app.waitFor(panel, { state: "gone" });
  await app.waitFor("text:已删除 2 个节点");
  await app.waitFor("text:节点 · 0");
  await app.waitFor("id:batch-mode", { state: "gone" });
  await app.waitFor("id:batch-select-all", { state: "gone" });
  await app.waitFor("id:console-panel-import");
  expect(app.count("id:search")).toBe(0);
  expect(app.count("id:console-profile")).toBe(0);
});

test("设置窗口与隐私显示互斥，关闭设置保留草稿且不退出主窗", async () => {
  const app = await open("./TestApp.tsx", { platform: "linux", width: 560, height: 720 });
  await openMenu(app);
  expect(app.enabled("id:share-view")).toBe(true);
  await app.press("role:menuitem[设置…]");
  await app.waitFor("id:settings-nav-item-general");
  await openMenu(app);
  await app.waitFor("role:menuitem[关闭设置后可开启隐私显示]");
  expect(app.enabled("id:share-view")).toBe(false);
  await app.keyboard.press("escape");
  await app.waitFor("id:share-view", { state: "gone" });
  await app.press("id:settings-nav-item-network");
  await app.waitFor("id:http-port");
  const originalPort = app.value("id:http-port");
  expect(originalPort).toBeTruthy();
  const draftPort = originalPort === "19999" ? "19998" : "19999";
  await app.clear("id:http-port");
  await app.type("id:http-port", draftPort);
  await app.waitFor("text:端口未保存");
  await closeSettings(app);
  await openMenu(app);
  expect(app.enabled("id:share-view")).toBe(true);
  await app.press("id:share-view");
  await app.waitFor("id:private-content");
  expect(app.count("id:console-root")).toBe(0);
  await app.keyboard.press("mod+,");
  expect(app.windowIds()).toEqual(["main"]);
  await app.press("id:leave-share-view");
  await openSettings(app, "network", "id:http-port");
  expect(app.value("id:http-port")).toBe(draftPort);
  await app.press("id:settings-save-reset >> role:button[放弃更改]");
  await app.waitUntil(() => app.value("id:http-port") === originalPort);
  await closeSettings(app);
  expect(app.quit()).toBe(false);
  await app.waitFor(action);
  expect(app.enabled("id:console-menu")).toBe(true);
});

test("主窗关闭与退出操作对草稿分别处理取消和放弃确认", async () => {
  const app = await open("./TestApp.tsx", { platform: "linux", width: 560, height: 720 });
  await openSettings(app, "network", "id:http-port");
  const originalPort = app.value("id:http-port");
  expect(originalPort).toBeTruthy();
  const draftPort = originalPort === "19999" ? "19998" : "19999";
  await app.clear("id:http-port");
  await app.type("id:http-port", draftPort);
  await app.waitFor("text:端口未保存");
  await closeSettings(app);
  const claims: { title: string; message: string; buttons: string[] }[] = [];
  let answer = "返回编辑";
  app.onDialog(dialog => {
    claims.push({ title: dialog.title ?? "", message: dialog.message ?? "", buttons: dialog.buttons });
    return answer;
  });
  await app.window("main").pressClose();
  await app.waitUntil(() => claims.length === 1);
  expect(claims[0].title).toBe("放弃未保存的更改并退出？");
  expect(claims[0].buttons).toHaveLength(2);
  expect(claims[0].buttons).toContain("返回编辑");
  expect(claims[0].buttons).toContain("放弃并退出");
  expect(claims[0].message).toContain("本地端口");
  expect(app.quit()).toBe(false);
  await app.waitFor("id:console-root");
  await openSettings(app, "network", "id:http-port");
  expect(app.value("id:http-port")).toBe(draftPort);
  await closeSettings(app);
  await openMenu(app);
  await app.waitFor("role:menuitem[退出应用]");
  await app.press("role:menuitem[退出应用]");
  await app.waitUntil(() => claims.length === 2);
  expect(claims[1]).toEqual(claims[0]);
  expect(app.quit()).toBe(false);
  answer = "放弃并退出";
  await app.quitRequest();
  await app.waitUntil(() => app.quit());
  expect(claims).toHaveLength(3);
  expect(claims[2]).toEqual(claims[0]);
});

test("日志工具栏预览脱敏报告，切换格式后再次打开重置为 Markdown", async () => {
  const app = await open("./TestApp.tsx", { platform: "linux", width: 560, height: 720 });
  await openSettings(app, "diagnostics", "id:diagnostic-probe");
  await app.press("label:诊断视图：日志");
  await app.waitFor("id:diagnostics-log-toolbar");
  await app.type("id:log-search", "private.example.test");
  await app.press("id:diagnostics-log-toolbar >> label:日志操作");
  await app.waitFor("text:复制保留日志中的筛选结果（可能含敏感信息）");
  await app.press("role:button[脱敏诊断报告…]");
  const report = () => app.texts("id:diagnostic-preview").join("");
  await app.waitFor("id:diagnostic-preview");
  expect(report()).not.toContain("private.example.test");
  await app.press("label:报告格式：JSON");
  await app.waitUntil(() => report().includes("schema_version"));
  expect(JSON.parse(report()).privacy).toBe("allowlist_only");
  await app.press("role:button[取消]");
  await app.waitFor("id:diagnostic-preview", { state: "gone" });
  await app.press("role:button[预览报告…]");
  await app.waitFor("id:diagnostic-preview");
  expect(report()).toContain("# XUN Desktop · 脱敏诊断");
});
