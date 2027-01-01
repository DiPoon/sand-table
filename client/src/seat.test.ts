import { expect, it } from "vitest";
import { seatedHere, takeSeat } from "./seat";

/** As much of the locks of a browser as is used: shared ones, held until their promise is done. */
function browser(): LockManager {
  const held: LockInfo[] = [];
  return {
    request: async (name: string, options: LockOptions, callback: () => Promise<void>) => {
      const lock = { name, mode: options.mode };
      held.push(lock);
      await callback();
      held.splice(held.indexOf(lock), 1);
    },
    query: async () => ({ held: [...held], pending: [] }),
  } as unknown as LockManager;
}

it("knows of the seats that the tabs of this browser hold, match by match", async () => {
  const locks = browser();
  expect(await seatedHere("a", locks)).toBe(false);
  const [first, second] = [takeSeat("a", locks), takeSeat("a", locks)];
  expect([await seatedHere("a", locks), await seatedHere("b", locks)]).toEqual([true, false]);
  first();
  await Promise.resolve();
  expect(await seatedHere("a", locks), "the other one still sits there").toBe(true);
  second();
  await new Promise((done) => setTimeout(done));
  expect(await seatedHere("a", locks)).toBe(false);
});
