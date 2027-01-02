import { signal, Text, View, windowSize } from "nsh";
import {
  AddNode, CloseRecords, ErrorRecords, ImportNodeButton, MainTitle, MoreMenu,
  Notifications, PanelToggle, QuickSwitch, RecordEntry,
} from "xun-desktop/native";
import { Console } from "./Console";
import { Editor, Nodes } from "./Nodes";
import { Hint } from "./ui/Hint";

function RecordHeader() {
  return (
    <View class="w-full gap-3">
      <View class="flex-row items-center gap-2">
        <Text class="text-base font-semibold text-foreground flex-1">错误记录</Text>
        <CloseRecords />
      </View>
      <Hint>记录仅在本次运行期间保留，详情可能包含敏感信息。</Hint>
    </View>
  );
}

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

export function Workspace(props: { advanced: boolean; populated: boolean }) {
  const compact = () => windowSize().height < 660;
  const split = () => props.advanced && windowSize().width >= 860;
  const narrow = () => props.advanced && !split() && Math.abs(windowSize().width - 560) > 1;
  const nodesOpen = signal(false);
  const panelOnly = () => narrow() && nodesOpen();
  const showPanel = () => split() || panelOnly();
  return (
    <View testID="console-root" class="flex-1 min-h-0 flex-col">
      <ErrorRecords header={<RecordHeader />} />
      <MainTitle />
      <View testID="console-menu-row"
        class="relative w-full shrink-0 flex-row items-center justify-end gap-2 px-6"
        style={{ zIndex: 1, marginTop: compact() ? 4 : 12 }}>
        <View class="relative flex-1 min-w-0 h-8">
          <Notifications />
        </View>
        <RecordEntry />
        <If when={narrow()}>
          <PanelToggle label={nodesOpen() ? "返回控制台" : "管理节点"}
            onToggle={() => nodesOpen.set(!nodesOpen())} />
        </If>
        <If when={!showPanel() && props.populated}>
          <AddNode />
        </If>
        <MoreMenu />
      </View>
      <View class="flex-1 min-h-0 min-w-0 flex-row w-full self-center px-6 gap-6"
        style={{ maxWidth: 1200 }}>
        <If when={!panelOnly()}>
          <View class="min-w-0 min-h-0"
            style={{ flexBasis: 0, flexGrow: 6, maxWidth: split() ? 568 : narrow() ? undefined : 512 }}>
            <Console split={split()} firstNode={<FirstNode />} />
          </View>
        </If>
        <If when={showPanel()}>
          <View class="min-w-0 min-h-0" style={{ flexBasis: 0, flexGrow: 5, paddingVertical: compact() ? 8 : 16 }}>
            <Nodes />
          </View>
        </If>
      </View>
      <QuickSwitch />
      <Editor />
    </View>
  );
}
