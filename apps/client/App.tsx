import { mount, resource, Text, View } from "nsh";
import { Button } from "nsh/base";
import { checkHost } from "./src/host-connection";

function ConnectionScreen() {
  const connection = resource(({ signal }) => checkHost(signal));

  return (
    <View class="flex-1 items-center justify-center gap-4 bg-background pt-[env(safe-area-inset-top)] pr-[env(safe-area-inset-right)] pb-[env(safe-area-inset-bottom)] pl-[env(safe-area-inset-left)]">
      <Text class="text-2xl text-foreground">Sakti Code</Text>
      <Text class="text-foreground">
        {connection.loading() ? "Checking connection…" : connection()}
      </Text>
      <Button
        class="rounded-(--radius) bg-primary px-4 py-3 active:bg-primary/90"
        disabled={connection.loading()}
        onPress={() => connection.refetch()}
      >
        <Text class="text-primary-foreground">Check again</Text>
      </Button>
    </View>
  );
}

mount(ConnectionScreen);
