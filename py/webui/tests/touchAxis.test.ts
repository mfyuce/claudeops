/** Run (Node >= 22.6): node --experimental-strip-types --test py/webui/tests/touchAxis.test.ts */
import { test } from "node:test";
import assert from "node:assert/strict";
import { DRAG_SLOP_PX, lockDragAxis } from "../src/components/TerminalModal/touchAxis.ts";

test("below the slop there is no direction yet", () => {
  assert.equal(lockDragAxis(0, 0), null);
  assert.equal(lockDragAxis(DRAG_SLOP_PX - 1, -(DRAG_SLOP_PX - 1)), null);
});

test("the dominant direction wins, whatever its sign", () => {
  assert.equal(lockDragAxis(DRAG_SLOP_PX, 0), "x");
  assert.equal(lockDragAxis(-40, 12), "x");
  assert.equal(lockDragAxis(0, -DRAG_SLOP_PX), "y");
  assert.equal(lockDragAxis(12, 40), "y");
});

test("a diagonal tie stays vertical (the history scroll)", () => {
  assert.equal(lockDragAxis(10, 10), "y");
  assert.equal(lockDragAxis(-10, 10), "y");
});
