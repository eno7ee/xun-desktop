import { View } from "nsh";
import {
  ChoiceCard, ChoiceDivider, ConnectionStage, CurrentNode, LocalListeners, PrivateConnection,
  PrivateHeader, PrivateSummary, PrivateWarning, PrivacyScreen, ProbeReceipt, ProxyWarning,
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

export function Console(props: { split: boolean; firstNode: JSX.Element }) {
  return (
    <ConnectionStage split={props.split} firstNode={props.firstNode}
      profile={<Profile />} choices={<Choices />} />
  );
}

export function Privacy() {
  return (
    <PrivacyScreen>
      <PrivateHeader />
      <PrivateConnection />
      <PrivateSummary />
      <PrivateWarning />
    </PrivacyScreen>
  );
}
