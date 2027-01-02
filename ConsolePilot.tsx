import { mount, Text, View } from "nsh";
import { Window } from "nsh/desktop";
import { ConsolePilot, ImportNodeButton } from "xun-desktop/native";

function FirstNode() {
  return (
    <View testID="console-empty-guidance" class="w-full flex-col items-center gap-2 p-4">
      <Text testID="console-empty-line" class="text-base font-semibold text-foreground">
        添加第一个节点
      </Text>
      <ImportNodeButton testID="tsx-import-node" />
    </View>
  );
}

mount(() => (
  <Window id="main" defaultPosition="center" restoreBounds={false}>
    <ConsolePilot firstNode={<FirstNode />} />
  </Window>
));
