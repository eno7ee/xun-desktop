import { Scroll, Text, View } from "nsh";
import { Hint } from "./ui/Hint";
import {
  ImportDialog, ImportFooter, ImportHeader, ImportSources, LinkInput, LinkPreview, ManualEditor,
  ManualRow, NodeBatchBar, NodeListBody, NodePanel, NodePanelActions, NodePanelCount, NodePanelFilter,
  AddNode, NodeSearchToggle, NodeBatchToggle, NodeProbeAll, NodeShareDialog, ValidationNote,
  QrIdentity, QrWarning, QrCode, QrActions,
} from "xun-desktop/native";

export function Nodes() {
  return (
    <NodePanel>
      <View testID="node-panel-header" class="flex-row flex-wrap items-center gap-2 py-2 shrink-0">
        <NodePanelCount />
        <View class="flex-1 min-w-0 flex-row flex-wrap items-center justify-end gap-2">
          <NodePanelActions>
            <NodeSearchToggle />
            <AddNode />
            <NodeBatchToggle />
          </NodePanelActions>
          <NodeProbeAll />
        </View>
      </View>
      <NodeBatchBar renderSummary={summary => (
        <View testID="batch-delete-summary" class="flex-col gap-3">
          <Text class="text-lg font-semibold text-foreground">批量删除节点</Text>
          <Text class="text-sm font-medium text-foreground">{summary.counts}</Text>
          <Hint>{summary.consequence}</Hint>
        </View>
      )} />
      <NodePanelFilter />
      <NodeListBody />
      <NodeShareDialog>
        <Text class="text-lg font-semibold text-foreground">分享二维码</Text>
        <Scroll testID="qr-body" class="min-h-0" style={{ flexShrink: 1 }}>
          <View class="flex-col gap-3">
            <QrIdentity />
            <QrWarning />
            <QrCode />
          </View>
        </Scroll>
        <QrActions />
      </NodeShareDialog>
    </NodePanel>
  );
}

function Links() {
  return (
    <View testID="import-links" class="flex-1 min-h-0 flex-col gap-2">
      <ImportSources />
      <LinkInput />
      <LinkPreview />
      <ValidationNote />
    </View>
  );
}

function Manual() {
  return (
    <ManualEditor>
      <ManualRow field="endpoint" />
      <ManualRow field="uuid" />
      <ManualRow field="name" />
      <ManualRow field="options" />
      <ManualRow field="transport" />
      <ManualRow field="sni" />
      <ManualRow field="reality" />
    </ManualEditor>
  );
}

export function Editor() {
  return (
    <ImportDialog header={<ImportHeader />} footer={<ImportFooter />}
      renderBody={links => links ? <Links /> : <Manual />} />
  );
}
