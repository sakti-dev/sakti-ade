import { Effect, Ref, Semaphore } from "effect";

/**
 * Per-key mutual exclusion for effects that touch the same entity.
 *
 * Ported from T3 Code's `packages/shared/src/KeyedLock.ts`: one 1-permit
 * semaphore per key, reference-counted so an idle key's entry is dropped once
 * its last holder releases.
 */

export interface KeyedLock<Key> {
  readonly withLock: <A, E, R>(
    key: Key,
    effect: Effect.Effect<A, E, R>
  ) => Effect.Effect<A, E, R>;
  readonly activeKeys: Effect.Effect<readonly Key[]>;
}

interface LockEntry<Key> {
  readonly semaphore: Semaphore.Semaphore;
  readonly users: number;
  readonly key: Key;
}

/**
 * Not reentrant: taking a key while already holding it deadlocks.
 */
export const make = <Key>(): Effect.Effect<KeyedLock<Key>> =>
  Effect.gen(function* makeKeyedLock() {
    const locks = yield* Ref.make<ReadonlyMap<Key, LockEntry<Key>>>(new Map());

    const acquire = (key: Key): Effect.Effect<Semaphore.Semaphore> =>
      Effect.flatMap(Semaphore.make(1), (candidate) =>
        Ref.modify(locks, (current) => {
          const existing = current.get(key);
          const semaphore = existing?.semaphore ?? candidate;
          const next = new Map(current).set(key, {
            key,
            semaphore,
            users: (existing?.users ?? 0) + 1,
          });
          return [semaphore, next] as const;
        })
      );

    const release = (key: Key): Effect.Effect<void> =>
      Ref.update(locks, (current) => {
        const existing = current.get(key);
        if (existing === undefined) {
          return current;
        }
        const next = new Map(current);
        if (existing.users === 1) {
          next.delete(key);
        } else {
          next.set(key, { ...existing, users: existing.users - 1 });
        }
        return next;
      });

    return {
      activeKeys: Effect.map(Ref.get(locks), (current) => [...current.keys()]),
      withLock: (key, effect) =>
        Effect.acquireUseRelease(
          acquire(key),
          (semaphore) => semaphore.withPermit(effect),
          () => release(key)
        ),
    } satisfies KeyedLock<Key>;
  });
