import { expect, open, test } from "nsh/test";

const healthUrl = "http://127.0.0.1:47735/v1/health";
const planUrl = "http://127.0.0.1:47735/v1/plan";
const turnsUrl = planUrl + "/turns";
const input = "id:plan-message";
const id = "eb03fdb1-9449-4e94-8808-21b6725767ad";
const empty = { body: { turns: [] } };
const healthy = { body: { protocol_version: 1, status: "ok" } };

test("checks Host on open and retries after a connection failure", async () => {
  let hostOnline = false;
  const app = await open("./App.tsx", {
    network: {
      [healthUrl]: () => (hostOnline ? healthy : { error: "Connection refused" }),
      [planUrl]: empty,
    },
  });
  await app.waitFor("Host unavailable");

  hostOnline = true;
  await app.press("Check again");
  await app.waitFor("Host connected");

  expect(app.requests().map(({ method, url }) => [method, url])).toEqual([
    ["GET", healthUrl],
    ["GET", healthUrl],
    ["GET", planUrl],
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

function runningTurn(request_id = id, user_text = "Remember Cedar", assistant_text = "") {
  return { request_id, user_text, assistant_text, status: "running", error_code: null };
}

test("opens empty Plan and renders incremental reply after keyboard send", async () => {
  let accepted: ReturnType<typeof runningTurn> | undefined;
  let reads = 0;
  const app = await open("./App.tsx", {
    clock: {},
    network: {
      [healthUrl]: healthy,
      [planUrl]: () => {
        if (!accepted) return empty;
        if (++reads === 1) return { body: { turns: [{ ...accepted, assistant_text: "Stored" }] } };
        return { body: { turns: [{ ...accepted, status: "completed", assistant_text: "Stored Cedar." }] } };
      },
      [`POST ${turnsUrl}`]: (request) => {
        const sent = JSON.parse(request.body!);
        accepted = runningTurn(sent.request_id, sent.text);
        return { status: 202, body: accepted };
      },
    },
  });
  await app.waitFor("Start a conversation with Plan.");
  expect(app.enabled("Send")).toBe(false);
  await app.type(input, "Remember Cedar");
  expect(app.enabled("Send")).toBe(true);
  await app.submit(input);
  await app.waitFor("Waiting for Plan…");
  expect(app.enabled("Send")).toBe(false);
  await app.wait(510);
  await app.waitFor("Stored");
  await app.wait(510);
  await app.waitFor("Stored Cedar.");
  expect(app.requests().filter(({ method }) => method === "POST").length).toBe(1);
  expect(accepted?.user_text).toBe("Remember Cedar");
});

test("a fresh launch reads an existing turn and never submits it again", async () => {
  const initial = runningTurn(id, "Remember Cedar", "Stored");
  let turn = initial;
  const options = {
    clock: {},
    network: {
      [healthUrl]: healthy,
      [planUrl]: () => ({ body: { turns: [turn] } }),
    },
  };
  const active = await open("./App.tsx", options);
  await active.waitFor("Stored");
  await active.waitFor("Waiting for Plan…");
  active.dispose();

  turn = { ...initial, status: "completed", assistant_text: "Stored Cedar." };
  const reopened = await open("./App.tsx", options);
  await reopened.waitFor("Stored Cedar.");
  expect(reopened.texts().filter((text) => text === "Remember Cedar").length).toBe(1);
  expect(reopened.requests().map(({ method }) => method)).toEqual(["GET", "GET"]);
});

test("refreshes and reuses exactly the same ID when retrying an unconfirmed send", async () => {
  const attempts: { request_id: string; text: string }[] = [];
  let accepted: ReturnType<typeof runningTurn> | undefined;
  const app = await open("./App.tsx", {
    clock: {},
    network: {
      [healthUrl]: healthy,
      [planUrl]: () => accepted ? { body: { turns: [accepted] } } : empty,
      [`POST ${turnsUrl}`]: (request) => {
        const sent = JSON.parse(request.body!);
        attempts.push(sent);
        if (attempts.length === 1) return { error: "Response lost" };
        accepted = runningTurn(sent.request_id, sent.text);
        return { status: 202, body: accepted };
      },
    },
  });
  await app.waitFor("Start a conversation with Plan.");
  await app.type(input, "Remember Cedar");
  await app.press("Send");
  await app.waitFor("Couldn’t confirm delivery. Check the transcript before sending again.");
  await app.wait(510);
  await app.waitFor("Host connected");
  expect(app.enabled("Send")).toBe(true);
  await app.press("Send");
  await app.waitFor("Waiting for Plan…");
  expect(attempts.length).toBe(2);
  expect(attempts[1]).toEqual(attempts[0]);
  const flows = app.requests().filter(({ url }) => url !== healthUrl);
  expect(flows.slice(-2).map(({ method }) => method)).toEqual(["GET", "POST"]);
});

test("recognizes an accepted turn after a lost response without posting again", async () => {
  let accepted: ReturnType<typeof runningTurn> | undefined;
  const app = await open("./App.tsx", {
    clock: {},
    network: {
      [healthUrl]: healthy,
      [planUrl]: () => accepted ? { body: { turns: [accepted] } } : empty,
      [`POST ${turnsUrl}`]: (request) => {
        const sent = JSON.parse(request.body!);
        accepted = runningTurn(sent.request_id, sent.text);
        return { error: "Response lost" };
      },
    },
  });
  await app.waitFor("Start a conversation with Plan.");
  await app.type(input, "Remember Cedar");
  await app.press("Send");
  await app.waitFor("Reconnecting to Host…");
  await app.wait(510);
  await app.waitFor("Waiting for Plan…");
  await app.waitFor("Remember Cedar");
  expect(app.requests().filter(({ method }) => method === "POST").length).toBe(1);
});

test("keeps partial text during a polling failure and recovers", async () => {
  let offline = false;
  let turn = runningTurn(id, "Remember Cedar", "Stored");
  const app = await open("./App.tsx", {
    clock: {},
    network: {
      [healthUrl]: healthy,
      [planUrl]: () => offline ? { error: "Connection lost" } : { body: { turns: [turn] } },
    },
  });
  await app.waitFor("Stored");
  offline = true;
  await app.wait(510);
  await app.waitFor("Reconnecting to Host…");
  expect(app.texts()).toContain("Stored");
  expect(app.enabled("Send")).toBe(false);
  offline = false;
  turn = { ...turn, status: "completed", assistant_text: "Stored Cedar." };
  await app.wait(510);
  await app.waitFor("Stored Cedar.");
  await app.waitFor("Host connected");
});

test("does not use a malformed Plan snapshot", async () => {
  const app = await open("./App.tsx", {
    clock: {},
    network: {
      [healthUrl]: healthy,
      [planUrl]: { body: { turns: [{ ...runningTurn(), error_code: "host_interrupted" }] } },
    },
  });
  await app.waitFor("Reconnecting to Host…");
  expect(app.enabled("Send")).toBe(false);
});
