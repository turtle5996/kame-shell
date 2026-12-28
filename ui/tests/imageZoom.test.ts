import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { clampScale, computeFitScale, MAX_IMAGE_SCALE, MIN_IMAGE_SCALE, zoomOffsetForFocal } from "../src/imageZoom.ts";

describe("imageZoom", () => {
  it("shrinks oversized images to fit within padded stage", () => {
    const scale = computeFitScale({ w: 4000, h: 2000 }, { w: 1064, h: 664 }, 32);
    // avail: 1000 x 600 -> min(1000/4000, 600/2000) = 0.25
    assert.equal(scale, 0.25);
  });

  it("caps small images at 100% instead of upscaling", () => {
    const scale = computeFitScale({ w: 300, h: 200 }, { w: 1200, h: 800 }, 32);
    assert.equal(scale, 1);
  });

  it("clamps zoom scale to min and max bounds", () => {
    assert.equal(clampScale(0.001), MIN_IMAGE_SCALE);
    assert.equal(clampScale(100), MAX_IMAGE_SCALE);
    assert.equal(clampScale(1.5), 1.5);
  });

  it("keeps the focal point stationary when zooming", () => {
    const next = zoomOffsetForFocal(1, 2, { x: 0, y: 0 }, { x: 100, y: -50 });
    assert.deepEqual(next, { x: -100, y: 50 });
  });
});
