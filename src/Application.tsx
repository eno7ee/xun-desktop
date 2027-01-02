import { signal, View } from "nsh";
import { Window } from "nsh/desktop";
import {
  Desktop, EscapeShortcut, SelectShortcut, SwitchShortcut,
} from "xun-desktop/native";
import { Exit } from "./Exit";
import { Privacy } from "./Console";
import { Settings } from "./Settings";
import { Workspace } from "./Workspace";

export function Application(props: { isolated?: boolean }) {
  const state = signal({ sharing: false, advanced: false, populated: false });
  return (
    <Window id="main" defaultPosition="center" restoreBounds={false}>
      <Desktop isolated={props.isolated ?? false} onPresentation={next => state.set(next)}
        renderShortcuts={keys => (
          <View testID="switch-shortcuts" class="flex-row flex-wrap items-center gap-3">
            <If when={keys.canSwitch}>
              <SelectShortcut />
              <SwitchShortcut />
            </If>
            <EscapeShortcut searching={keys.searching} />
          </View>
        )}
        renderBody={layout => (
          <View class="relative flex-1 min-h-0 min-w-0">
            <If when={state().sharing} else={
              <Workspace layout={layout} advanced={state().advanced} populated={state().populated} />
            }>
              <Privacy />
            </If>
            <Exit />
            <Settings />
          </View>
        )} />
    </Window>
  );
}
