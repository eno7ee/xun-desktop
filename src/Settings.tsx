import { Scroll, Text, View } from "nsh";
import type { JSX } from "nsh/types";
import {
  DiagnosticContent, DiagnosticPanel, DnsPanel, RecordEntry, RoutingGroup, RoutingPanel,
  SettingsBlock as Block, type DiagnosticTab, type RoutingTab,
  SettingsBrand, SettingsNavItem, SettingsWindow, type SettingsSection,
} from "xun-desktop/native";

function Rail(props: { name: string }) {
  return (
    <Scroll testID="settings-rail" class="flex-1 flex-col gap-1">
      <View class="flex-row items-center gap-2 p-3">
        <SettingsBrand />
        <Text class="text-sm font-semibold text-foreground">{props.name}</Text>
      </View>
      <SettingsNavItem section="general" />
      <SettingsNavItem section="network" />
      <SettingsNavItem section="kernel" />
      <SettingsNavItem section="routing" />
      <SettingsNavItem section="diagnostics" />
      <SettingsNavItem section="about" />
    </Scroll>
  );
}

function ScrollingPage(props: { children: JSX.Element; footer?: JSX.Element }) {
  return (
    <View class="flex-1 min-h-0 w-full flex-col gap-4" style={{ maxWidth: 760 }}>
      <Scroll class="flex-1 min-h-0">
        <View class="w-full flex-col gap-5">{props.children}</View>
      </Scroll>
      {props.footer}
    </View>
  );
}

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
              <Block kind="divider" />
              <Block kind="dnsPolicy" />
              <Block kind="dnsHosts" />
              <Block kind="divider" />
              <Block kind="dnsAdvanced" />
            </View>
          </DnsPanel>
        ) : tab === "explain" ? <Block kind="explain" /> : <Block kind="resolve" />}
      </RoutingGroup>
    </Scroll>
  );
}

function diagnosticTab(tab: DiagnosticTab) {
  switch (tab) {
    case "overview":
      return (
        <ScrollingPage>
          <Block kind="kernelFailure" />
          <Block kind="probeSummary" />
          <Block kind="sessionSummary" />
          <Block kind="savedSummary" />
        </ScrollingPage>
      );
    case "events": return <Block kind="events" />;
    case "logs": return <Block kind="logs" />;
    case "preferences": return <Block kind="preferences" />;
  }
}

function page(section: SettingsSection) {
  switch (section) {
    case "general":
      return (
        <ScrollingPage>
          <Block kind="startup" />
          <Block kind="appearance" />
          <Block kind="notifications" />
          <Block kind="fonts" />
        </ScrollingPage>
      );
    case "network":
      return (
        <ScrollingPage>
          <Block kind="ports" />
          <Block kind="proxy" />
        </ScrollingPage>
      );
    case "kernel":
      return (
        <ScrollingPage footer={<Block kind="saveAssets" />}>
          <Block kind="version" />
          <Block kind="inspection" />
          <Block kind="assets" />
        </ScrollingPage>
      );
    case "routing":
      return (
        <View class="flex-1 min-h-0 flex-col gap-3">
          <Block kind="routingTabs" />
          <RoutingPanel renderTab={routingTab} />
          <Block kind="restore" />
          <Block kind="divider" />
          <Block kind="saveRouting" />
        </View>
      );
    case "diagnostics":
      return (
        <DiagnosticPanel>
          <View class="flex-1 min-h-0 flex-col gap-3">
            <View class="flex-row items-center flex-wrap justify-between gap-2">
              <Block kind="diagnosticTabs" />
              <View class="flex-row flex-wrap items-center gap-2">
                <RecordEntry />
                <Block kind="reportActions" />
              </View>
            </View>
            <Block kind="reportPreview" />
            <DiagnosticContent renderTab={diagnosticTab} />
            <Block kind="saveDiagnostics" />
          </View>
        </DiagnosticPanel>
      );
    case "about":
      return (
        <ScrollingPage>
          <Block kind="identity" />
          <Block kind="updates" />
          <Block kind="project" />
          <Block kind="licenses" />
        </ScrollingPage>
      );
  }
}

export function Settings() {
  return <SettingsWindow renderRail={name => <Rail name={name} />} renderPage={page} />;
}
