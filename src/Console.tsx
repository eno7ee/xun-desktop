import { Text, View } from "nsh";
import {
  ChoiceCard, ChoiceDivider, ChooseNode, ConnectionStage, CurrentNode, InstallKernel,
  KernelStatus, KernelToggle, LocalListeners, PrivateConnection,
  PrivateHeader, PrivateSummary, PrivateWarning, PrivacyScreen, ProbeReceipt, ProxyWarning,
  PrivateStatus, PrivateIdentity, PrivateDetails, PrivateCopy, Hairline,
  RoutingChoice, SystemProxyChoice, TrafficTape,
} from "xun-desktop/native";
import type { JSX } from "nsh/types";

function Profile() {
  return (
    <View testID="console-profile" class="w-full flex-col">
      <CurrentNode />
      <View testID="console-facts" class="w-full flex-col gap-1">
        <ProbeReceipt />
        <TrafficTape />
        <LocalListeners />
      </View>
    </View>
  );
}

function Choices() {
  return (
    <View testID="console-choices" class="w-full flex-col gap-1">
      <ProxyWarning />
      <ChoiceCard>
        <RoutingChoice />
        <ChoiceDivider />
        <SystemProxyChoice />
      </ChoiceCard>
    </View>
  );
}

export function Console(props: { compact: boolean; split: boolean; firstNode: JSX.Element }) {
  return (
    <ConnectionStage split={props.split} firstNode={props.firstNode}
      controls={
        <View class="flex-row flex-wrap items-center justify-center"
          style={{ gap: props.compact ? 12 : 8 }}>
          <KernelToggle />
          <KernelStatus />
        </View>
      }
      missing={
        <View testID="console-kernel-missing" class="flex-row flex-wrap items-center justify-center gap-2">
          <Text class="text-sm text-muted-foreground">未安装内核</Text>
          <InstallKernel />
        </View>
      }
      unselected={
        <View testID="console-unselected-guidance" class="mt-3 flex-col items-center gap-2">
          <Text testID="console-unselected-line" class="text-sm text-muted-foreground">启动前请选择节点</Text>
          <ChooseNode />
        </View>
      }
      profile={<Profile />} choices={<Choices />} />
  );
}

export function Privacy() {
  return (
    <PrivacyScreen>
      <PrivateHeader />
      <PrivateConnection>
        <PrivateStatus />
        <PrivateIdentity />
        <TrafficTape />
        <View class="h-3" />
      </PrivateConnection>
      <PrivateSummary>
        <PrivateDetails />
        <Hairline />
        <PrivateCopy />
      </PrivateSummary>
      <PrivateWarning />
    </PrivacyScreen>
  );
}
