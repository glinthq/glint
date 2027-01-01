// How often the server asks the store for its previews, as lib/sources.ts has it. What a source does with such a rule
// is test/remote.test.ts.
import { mock, test } from "node:test";
import assert from "node:assert/strict";
import { generateKeyPairSync, sign } from "node:crypto";
import { readFileSync } from "node:fs";

const MIN = 60 * 1000;
const ID = "icons-catppuccin";

test("previews made again for the same versions are on the site after an hour", async () => {
  mock.timers.enable({ apis: ["Date"], now: Date.parse("2026-12-29T12:00:00Z") });
  const { publicKey, privateKey } = generateKeyPairSync("ed25519");
  process.env.GLINT_STORE_SOURCE = "https://store.example";
  process.env.GLINT_STORE_PREVIEWS = "https://store.example/previews.json";
  process.env.GLINT_STORE_KEY = publicKey.export({ type: "spki", format: "der" }).subarray(-32).toString("base64");

  const file = JSON.parse(readFileSync(new URL("./previews.json", import.meta.url), "utf8"));
  const pack = file.extensions[ID];
  const manifest = {
    id: ID, name: "Catppuccin Icons", version: pack.version, publisher: "ada", description: "Icons.", license: "MIT",
    glint: ">=0.8.0", contributes: { iconThemes: [{ id: "catppuccin", label: "Catppuccin", path: "./icons.json" }] },
  };
  const payload = JSON.stringify({
    format: 1, sequence: 8, published: "2026-12-28T13:10:44Z", expires: "2027-01-27T13:10:44Z", withdrawn: [],
    extensions: [{
      id: ID, byGlint: false, publisher: { name: "ada", github: "ada" },
      versions: [{ manifest, published: "2026-12-16T19:57:51Z", downloads: {} }],
    }],
  });
  const index = JSON.stringify({ payload, signature: sign(null, Buffer.from(payload), privateKey).toString("base64") });
  let asked = 0;
  mock.method(globalThis, "fetch", async (url: string) => {
    if (url.endsWith("/index.json")) return new Response(index);
    asked++;
    return new Response(JSON.stringify(file));
  });

  const { previews, store } = await import("../lib/sources.ts");
  const settle = () => new Promise((resolve) => setTimeout(resolve, 5));
  const count = async () => (await previews())?.packs.get(ID)?.icons[0].count;
  assert.equal((await store())?.extensions[0].category, "icons");
  pack.icons[0].count = 664;
  assert.equal(await count(), 664);

  pack.icons[0].count = 332;
  mock.timers.tick(59 * MIN);
  assert.equal(await count(), 664);
  await settle();
  assert.equal(asked, 1, "no pack of the index lacks its previews: they are not asked for as often as the index");
  mock.timers.tick(MIN);
  assert.equal(await count(), 664, "the old ones at once, the new ones in the background");
  await settle();
  assert.equal(await count(), 332);
  assert.equal(asked, 2);
});
