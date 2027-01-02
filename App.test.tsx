import { expect, open, test } from "nsh/test";

const action = "id:console-empty-guidance >> role:button[导入节点…]";

test("首个节点：键盘打开导入，取消后可从原入口重新打开", async () => {
  const app = await open("./TestApp.tsx", {
    platform: "linux",
    width: 560,
    height: 720,
  });
  await app.waitFor("id:console-stage");
  await app.waitFor("id:tsx-import-node");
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
      await app.waitFor("id:log-search");
      await app.type("id:log-search", "socks-in");
      await app.press("label:诊断视图：事件");
      await app.waitFor("label:事件筛选：仅异常");
      await app.press("label:诊断视图：日志");
      await app.waitFor("id:log-search");
      expect(app.value("id:log-search")).toBe("socks-in");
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
  await app.type("id:paste-input", "vless://b831381d-6324-4d53-ad4f-8cda48b30811@fresh.example.test:443"
    + "?type=tcp&security=reality&pbk=ADGUQsFFkQEMLnEeykWWFJ_Iwyk4zb3LSwCVrBIt1Hg"
    + "&sid=6ba85179&sni=www.example.test&fp=chrome#示例节点");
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
    expect(app.count("id:qr-image")).toBe(0);
    if (reveal) {
      await app.press("id:qr-reveal");
      await app.waitFor("id:qr-image");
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
  await app.waitFor("id:tsx-import-node");
  const main = app.window("main");
  for (const [label, width, entry] of [
    ["高级视图", 960, "id:console-panel-import"],
    ["默认视图", 560, "id:tsx-import-node"],
  ] as const) {
    await app.press("id:console-menu");
    const item = `role:menuitemradio[${label}]`;
    await app.waitFor(item);
    await app.press(item);
    await app.waitFor(item, { state: "gone" });
    await app.waitFor(entry);
    await app.waitUntil(() => main.state()?.contentBounds.size.width === width);
    expect(app.count("role:button[导入节点…]")).toBe(1);
    expect(app.layout("role:button[导入节点…]")?.clipped).toBe(false);
  }
  await app.press(action);
  await app.waitFor("id:paste-input");
});
