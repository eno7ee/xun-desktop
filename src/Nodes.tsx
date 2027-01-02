import { View } from "nsh";
import {
  ImportDialog, ImportFooter, ImportHeader, ImportSources, LinkInput, LinkPreview, ManualEditor,
  ManualRow, NodeBatchBar, NodeListBody, NodePanel, NodePanelActions, NodePanelCount, NodePanelFilter,
  NodeShareDialog, ValidationNote,
} from "xun-desktop/native";

export function Nodes() {
  return (
    <NodePanel>
      <View testID="node-panel-header" class="flex-row flex-wrap items-center gap-2 py-2 shrink-0">
        <NodePanelCount />
        <NodePanelActions />
      </View>
      <NodeBatchBar />
      <NodePanelFilter />
      <NodeListBody />
      <NodeShareDialog />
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
