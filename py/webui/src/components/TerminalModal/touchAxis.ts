/** Direction lock for a one-finger drag over the terminal. No imports: tests/touchAxis.test.ts runs it under node. */

export type DragAxis = "x" | "y";

/** Movement (px) a finger must travel from its start before the drag gets a direction. */
export const DRAG_SLOP_PX = 6;

/** `dx`/`dy` are measured from the touch start. null = too small to tell yet; a tie counts as vertical. */
export function lockDragAxis(dx: number, dy: number): DragAxis | null {
  const ax = Math.abs(dx);
  const ay = Math.abs(dy);
  if (Math.max(ax, ay) < DRAG_SLOP_PX) return null;
  return ax > ay ? "x" : "y";
}
