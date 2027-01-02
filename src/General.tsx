import { platform, View } from "nsh";
import { GeneralRow as Row, Hairline, SettingsGroup } from "xun-desktop/native";

export function General() {
  return (
    <View class="w-full flex-col gap-5">
      <SettingsGroup title="启动与窗口">
        <Row field="autoConnect" />
        <Hairline />
        <If when={platform.os === "windows" || platform.os === "macos"}>
          <Row field="startMinimized" />
          <Hairline />
        </If>
        <Row field="closeToTray" />
        <Hairline />
        <Row field="login" />
      </SettingsGroup>
      <SettingsGroup title="外观">
        <Row field="appearance" />
        <Hairline />
        <Row field="accent" />
      </SettingsGroup>
      <SettingsGroup title="通知">
        <Row field="notifications" />
      </SettingsGroup>
      <SettingsGroup title="字体与排版">
        <Row field="fonts" />
      </SettingsGroup>
    </View>
  );
}
