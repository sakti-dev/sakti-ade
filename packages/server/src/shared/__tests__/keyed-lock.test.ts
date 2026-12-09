import { Effect } from "effect";
import { describe, expect, it } from "vite-plus/test";

import { make } from "../keyed-lock.ts";

interface Sample {
  readonly index: number;
  readonly key: string;
}

const samples: readonly Sample[] = Array.from(
  { length: 10 },
  (_unused, index) => ({
    index,
    key: index % 2 === 0 ? "a" : "b",
  })
);

describe("KeyedLock", () => {
  it("serializes one key while letting different keys overlap", async () => {
    const events: string[] = [];
    const remaining = await Effect.runPromise(
      Effect.gen(function* runSamples() {
        const lock = yield* make<string>();
        yield* Effect.forEach(
          samples,
          (sample) =>
            lock.withLock(
              sample.key,
              Effect.gen(function* holdLock() {
                events.push(`start:${sample.key}:${sample.index}`);
                yield* Effect.sleep("10 millis");
                events.push(`end:${sample.key}:${sample.index}`);
              })
            ),
          { concurrency: "unbounded" }
        );
        return yield* lock.activeKeys;
      })
    );

    for (const key of ["a", "b"]) {
      const forKey = events.filter((event) => event.split(":")[1] === key);
      expect(forKey).toHaveLength(10);
      for (const [position, event] of forKey.entries()) {
        expect(event.startsWith(position % 2 === 0 ? "start:" : "end:")).toBe(
          true
        );
      }
    }

    const firstStarts = events
      .filter((event) => event.startsWith("start:"))
      .slice(0, 2);
    expect(firstStarts.map((event) => event.split(":")[1])).toEqual(["a", "b"]);
    expect(remaining).toEqual([]);
  });

  it("reports the keys currently held and forgets them once released", async () => {
    await Effect.runPromise(
      Effect.gen(function* observeActiveKeys() {
        const lock = yield* make<string>();
        expect(yield* lock.activeKeys).toEqual([]);

        yield* Effect.all([
          lock.withLock(
            "a",
            Effect.gen(function* holdA() {
              expect(yield* lock.activeKeys).toEqual(["a"]);
              yield* Effect.sleep("10 millis");
            })
          ),
          lock.withLock(
            "b",
            Effect.gen(function* holdB() {
              yield* Effect.sleep("10 millis");
            })
          ),
        ]);

        expect(yield* lock.activeKeys).toEqual([]);
      })
    );
  });

  it("passes the effect's value through and releases the key when it fails", async () => {
    const value = await Effect.runPromise(
      Effect.gen(function* runWithFailure() {
        const lock = yield* make<string>();
        const ok = yield* lock.withLock("a", Effect.succeed(7));
        const failed = yield* lock
          .withLock("a", Effect.fail("boom" as const))
          .pipe(Effect.catch((error) => Effect.succeed(`caught:${error}`)));
        return { failed, ok, remaining: yield* lock.activeKeys };
      })
    );

    expect(value).toEqual({ failed: "caught:boom", ok: 7, remaining: [] });
  });
});
