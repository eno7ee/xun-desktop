import { expect, open, test } from "nsh/test";

const action = "id:console-empty-guidance >> role:button[导入节点…]";

test("首个节点：键盘打开导入，取消后可从原入口重新打开", async () => {
  const app = await open("./ConsolePilot.tsx", {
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
  await app.type("id:paste-input", "示例草稿");
  await app.press("text:取消");
  await app.waitFor("id:paste-input", { state: "gone" });
  await app.press(action);
  await app.waitFor("id:paste-input");
  expect(app.value("id:paste-input")).toBe("示例草稿");
});

test("切换视图时只有一个导入入口，返回后仍然可用", async () => {
  const app = await open("./ConsolePilot.tsx", {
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
