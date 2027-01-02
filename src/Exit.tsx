import { Text, View } from "nsh";
import { Hint } from "./ui/Hint";
import {
  ExitActions, ExitChecks, ExitConfirmationActions, ExitOverlay, ExitRisks, ExitSummary,
} from "xun-desktop/native";

export function Exit() {
  return (
    <ExitOverlay
      results={
        <View testID="exit-results" class="min-h-0 flex-col gap-3">
          <ExitSummary />
          <ExitChecks />
          <ExitActions />
        </View>
      }
      confirmation={
        <View testID="exit-confirmation" class="min-h-0 flex-col gap-3">
          <Text class="text-lg font-semibold text-foreground">仍然退出？</Text>
          <Hint>以下状态会保留；退出应用后无法再自动处理：</Hint>
          <ExitRisks />
          <ExitConfirmationActions />
        </View>
      }
    />
  );
}
