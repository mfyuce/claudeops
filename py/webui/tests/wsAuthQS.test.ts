/** node --experimental-strip-types --test py/webui/tests/wsAuthQS.test.ts: bilet alınamazsa kalıcı token URL'ye düşmez. */
import { test } from "node:test";
import assert from "node:assert/strict";

(globalThis as any).location = { search: "?token=PERMA" };
const { wsAuthQS } = await import("../src/api/client.ts");

function stub(status: number, body: unknown = {}) {
  (globalThis as any).fetch = async () => ({ ok: status >= 200 && status < 300, status, json: async () => body });
}

test("bilet varsa ticket kullanılır", async () => {
  stub(200, { ticket: "T1" });
  assert.equal(await wsAuthQS(), "ticket=T1");
});
test("eski sunucu (404) geriye uyum: token", async () => {
  stub(404);
  assert.equal(await wsAuthQS(), "token=PERMA");
});
for (const st of [403, 500, 502, 503]) {
  test(`geçici arıza (${st}) kalıcı token'ı URL'ye koymaz`, async () => {
    stub(st);
    await assert.rejects(wsAuthQS());
  });
}
test("ağ hatası kalıcı token'ı URL'ye koymaz", async () => {
  (globalThis as any).fetch = async () => { throw new TypeError("network"); };
  await assert.rejects(wsAuthQS());
});
test("boş bilet gövdesi reddedilir", async () => {
  stub(200, {});
  await assert.rejects(wsAuthQS());
});
