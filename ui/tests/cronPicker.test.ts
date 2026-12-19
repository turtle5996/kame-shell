import assert from "node:assert/strict";
import { test } from "node:test";
import { fromCron, toCron } from "../src/cronPicker.ts";

test("picked schedules become cron", () => {
  assert.equal(toCron({ hourly: true, hour: 0, minute: 15, days: [] }), "15 * * * *");
  assert.equal(toCron({ hourly: false, hour: 9, minute: 0, days: [0, 1, 2, 3, 4, 5, 6] }), "0 9 * * *");
  assert.equal(toCron({ hourly: false, hour: 13, minute: 30, days: [5, 1] }), "30 13 * * MON,FRI");
});

test("simple cron reads back, the rest is left to writing", () => {
  assert.deepEqual(fromCron("0 9 * * MON-FRI")?.days, [1, 2, 3, 4, 5]);
  assert.deepEqual(fromCron("0  15 * * sun"), { hourly: false, hour: 15, minute: 0, days: [0] });
  assert.deepEqual(fromCron("0 8 * * 5-7")?.days, [0, 5, 6]);
  assert.equal(fromCron("5 * * * *")?.hourly, true);
  for (const cron of ["*/15 * * * *", "0 0 1 * *", "@daily", "0 9-17 * * *", "0 9 * * MON-XYZ"]) {
    assert.equal(fromCron(cron), undefined, cron);
  }
});
