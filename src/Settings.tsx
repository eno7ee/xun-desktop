import { Scroll, Text, View } from "nsh";
import type { JSX } from "nsh/types";
import { General } from "./General";
import { RoutingWorkspace } from "./Routing";
import {
  DiagnosticContent, DiagnosticPanel, DiagnosticRow, KernelVersion, LogSurface, RecordEntry, SettingsGroup,
  Hairline, SettingsBlock as Block, type DiagnosticTab,
  InboundPorts, SocksPort, HttpPort, PortActions, CopySummary, PreviewReport,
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
    case "events":
      return (
        <View class="flex-1 min-h-0 flex-col gap-2">
          <View class="flex-row items-center justify-between">
            <Text class="text-xs text-muted-foreground">本次会话</Text>
            <DiagnosticRow field="eventFilter" />
          </View>
          <ScrollingPage><DiagnosticRow field="eventList" /></ScrollingPage>
        </View>
      );
    case "logs":
      return (
        <LogSurface>
          <View testID="diagnostics-log-toolbar" class="flex-row flex-wrap items-center gap-2 px-4 py-3 shrink-0">
            <DiagnosticRow field="search" />
            <DiagnosticRow field="level" />
            <DiagnosticRow field="actions" />
          </View>
          <DiagnosticRow field="dropped" />
          <View testID="diagnostics-log-body" class="flex-1 min-h-0">
            <DiagnosticRow field="lines" />
          </View>
          <DiagnosticRow field="footer" />
        </LogSurface>
      );
    case "preferences":
      return (
        <ScrollingPage>
          <SettingsGroup title="日志与探测" note="记录级别 · 重启内核生效">
            <DiagnosticRow field="logPreference" />
            <Hairline />
            <DiagnosticRow field="probePreference" />
          </SettingsGroup>
        </ScrollingPage>
      );
  }
}

function page(section: SettingsSection) {
  switch (section) {
    case "general":
      return (
        <ScrollingPage>
          <General />
        </ScrollingPage>
      );
    case "network":
      return (
        <ScrollingPage>
          <InboundPorts>
            <SocksPort />
            <Hairline />
            <HttpPort />
            <PortActions />
          </InboundPorts>
          <SettingsGroup title="系统代理">
            <Block kind="proxyStatus" />
            <Block kind="proxyNotice" />
            <Block kind="protocols" />
            <Hairline />
            <Block kind="bypass" />
          </SettingsGroup>
        </ScrollingPage>
      );
    case "kernel":
      return (
        <ScrollingPage footer={<Block kind="saveAssets" />}>
          <KernelVersion>
            <View testID="about-update-card" class="flex-row flex-wrap items-center justify-between gap-3">
              <Block kind="versionInfo" />
              <Block kind="updateActions" />
            </View>
          </KernelVersion>
          <Block kind="inspection" />
          <Block kind="assets" />
        </ScrollingPage>
      );
    case "routing":
      return (
        <View class="flex-1 min-h-0 flex-col gap-3">
          <Block kind="routingTabs" />
          <RoutingWorkspace />
          <Block kind="restore" />
          <Hairline />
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
                <View class="flex-row items-center gap-1">
                  <CopySummary />
                  <PreviewReport />
                </View>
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
