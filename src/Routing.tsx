import { Scroll, View } from "nsh";
import {
  DnsPanel, Hairline, RoutingDialog, RoutingGroup, RoutingPanel,
  SettingsBlock as Block, type RoutingTab,
} from "xun-desktop/native";

function routingTab(tab: RoutingTab) {
  if (tab === "rules") {
    return (
      <RoutingGroup class="flex-1 min-h-0">
        <Block kind="modeBanner" />
        <Block kind="rules" />
      </RoutingGroup>
    );
  }
  return (
    <Scroll class="flex-1 min-h-0">
      <RoutingGroup>
        {tab === "dns" ? (
          <DnsPanel>
            <View testID="settings-dns" class="gap-3">
              <Block kind="dnsServers" />
              <Block kind="dnsPresets" />
              <Hairline />
              <Block kind="dnsPolicy" />
              <Block kind="dnsHosts" />
              <Hairline />
              <Block kind="dnsAdvanced" />
            </View>
          </DnsPanel>
        ) : tab === "explain" ? (
          <Block kind="explain" />
        ) : (
          <Block kind="resolve" />
        )}
      </RoutingGroup>
    </Scroll>
  );
}

export function RoutingWorkspace() {
  return (
    <RoutingPanel renderTab={routingTab}>
      <RoutingDialog kind="rule" />
      <RoutingDialog kind="server" />
      <RoutingDialog kind="host" />
      <RoutingDialog kind="import" />
      <RoutingDialog kind="export" />
    </RoutingPanel>
  );
}
