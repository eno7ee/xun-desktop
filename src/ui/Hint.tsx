import { Text } from "nsh";

export function Hint(props: { children: string }) {
  return (
    <Text class="text-muted-foreground" style={{ fontSize: 13, lineHeight: 18 }}>
      {props.children}
    </Text>
  );
}
