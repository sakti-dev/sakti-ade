import { expect, open, test } from "nsh/test";

const healthUrl = "http://127.0.0.1:47735/v1/health";
const healthy = { body: { protocol_version: 1, status: "ok" } };

test("checks Host on open and retries after a connection failure", async () => {
  let hostOnline = false;
  const app = await open("./App.tsx", {
    network: {
      [healthUrl]: () => (hostOnline ? healthy : { error: "Connection refused" }),
    },
  });
  await app.waitFor("Host unavailable");

  hostOnline = true;
  await app.press("Check again");
  await app.waitFor("Host connected");

  expect(app.requests().map(({ method, url }) => [method, url])).toEqual([
    ["GET", healthUrl],
    ["GET", healthUrl],
  ]);
});

test("re-enables retry when the Host does not finish responding", async () => {
  const app = await open("./App.tsx", {
    network: { [healthUrl]: { ...healthy, open: true } },
    clock: {},
  });
  expect(app.texts()).toContain("Checking connection…");
  expect(app.enabled("Check again")).toBe(false);
  await app.wait(5_100);
  await app.waitFor("Host unavailable");
  expect(app.enabled("Check again")).toBe(true);
});

for (const [name, response, label] of [
  ["incompatible version", { body: { protocol_version: 2, status: "ok" } }, "Incompatible Host version"],
  ["unknown status", { body: { protocol_version: 1, status: "unknown" } }, "Invalid Host response"],
  ["invalid JSON", { body: "<html>" }, "Invalid Host response"],
  ["HTTP error", { status: 503 }, "Host unavailable"],
] as const) {
  test(`reports ${name}`, async () => {
    const app = await open("./App.tsx", { network: { [healthUrl]: response } });
    await app.waitFor(label);
  });
}
